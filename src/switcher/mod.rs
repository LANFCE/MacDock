//! macOS-style app switcher on Alt+Tab (like Cmd+Tab): one big icon per running app in a dark frosted panel
//! centred on the screen, the selected app named under its icon. Hold Alt and press Tab / Shift+Tab or the
//! arrow keys to move, release Alt to switch; Esc cancels, Q quits the selected app, H minimizes it; the mouse
//! selects on hover and switches on click. A quick Alt+Tab tap switches to the previous app without ever
//! showing the panel.
//!
//! Alt+` (the key under Esc) brings the next window of the app in front to the front, as Cmd+` does on a Mac; Alt+Shift+`
//! goes back. The app's windows are the ones the switcher groups under one icon.
//!
//! Runs on its own thread, and the low-level keyboard hook (WH_KEYBOARD_LL) on another one that does nothing
//! else, since it must answer within Windows' timeout. The hook only swallows keys and posts messages; the
//! window's thread does the work.
//! The glass is a one-time screen capture under the panel, blurred, through gfx::liquid_glass, with a dark veil.
//! It is built on a thread of its own as soon as Alt+Tab is pressed, and icons come from a loader thread, so
//! neither holds up the panel. The panel fades in and the selection glides between apps (both off with
//! Reduce motion), frames paced to the display by a thread that waits on DwmFlush.

mod hook;
mod layout;
mod paint;
#[cfg(test)]
pub(crate) mod switcher_probe;

use hook::{down, dummy_key, hook_thread, post_checked, Tabs};
pub(crate) use layout::fit_name;
use layout::{app_key, target_monitor};
#[cfg(test)]
use layout::{is_shell_class, listed, name_x};
#[cfg(test)]
use paint::build_glass;
use paint::{icon_loader, Icon, IconJob};

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use tiny_skia::{Color, FillRule, Paint, Pixmap, PixmapMut, PixmapPaint, Transform};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config;
use crate::gfx::{self, Font, Surface};
use crate::shell::{self, AppWindow, Shell};

// DIPs
const ICON: f32 = 82.0;
const CELL_PAD: f32 = 12.0; // selection square around the icon
const PAD: f32 = 16.0; // panel edge to the first cell
const NAME_H: f32 = 30.0; // row under the cells for the selected app's name
const RADIUS: f32 = 26.0;
const MARGIN: f32 = 40.0; // shadow room around the panel
const SHOW_DELAY_MS: u32 = 90; // a quicker Alt+Tab tap switches without flashing the panel
const FADE_MS: f32 = 110.0; // the panel fades in
const SLIDE_MS: f32 = 105.0; // the selection glides to the next app
const GLASS_WAIT: Duration = Duration::from_millis(300); // then the panel shows on plain glass rather than wait on
const ICON_CACHE: usize = 48; // icons kept, apps no longer running included, before the cache is trimmed

const TIMER_SHOW: usize = 1;
const TIMER_POLL: usize = 2; // Alt released but its key-up missed (hook timed out, secure desktop): commit anyway

const WM_SW_TAB: u32 = WM_APP + 1; // wparam 1 = backwards
const WM_SW_MOVE: u32 = WM_APP + 2; // wparam 0 = left, 1 = right
const WM_SW_COMMIT: u32 = WM_APP + 3;
const WM_SW_CANCEL: u32 = WM_APP + 4;
const WM_SW_QUIT: u32 = WM_APP + 5;
const WM_SW_HIDE: u32 = WM_APP + 6;
const WM_SW_ICON: u32 = WM_APP + 7; // icons came back from the loader thread
const WM_SW_FRAME: u32 = WM_APP + 8; // the display took a frame: draw the next one
const WM_SW_CYCLE: u32 = WM_APP + 9; // Alt+`: wparam 1 = backwards

static HWND_SW: AtomicIsize = AtomicIsize::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);
static LIFECYCLE: Mutex<()> = Mutex::new(());
static PACER: Mutex<Option<(std::sync::Arc<AtomicBool>, std::thread::Thread)>> = Mutex::new(None);
static SW_TID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static HOOK_TID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static BACKTICK_OWNED: AtomicBool = AtomicBool::new(false);
static TABS: Tabs = Tabs::new();
static BACKTICK: AtomicBool = AtomicBool::new(true); // Alt+` cycles the app's windows (the AltBacktick setting)
static ANIMATING: AtomicBool = AtomicBool::new(false); // the pacer thread posts WM_SW_FRAME each frame
static FRAME_QUEUED: AtomicBool = AtomicBool::new(false); // one WM_SW_FRAME at a time in the queue
static LOADED: Mutex<Vec<(String, u32, Option<Pixmap>)>> = Mutex::new(Vec::new()); // (key, px, icon) from the loader

struct App {
    key: String,
    name: String,
    wins: Vec<(HWND, u32)>, // front first, owner captured at collection
    icon: String,           // the Icon drawn: the app's, shared by all its windows when listed per window
}

/// An app's name and icon, kept across Alt+Tabs.
impl App {
    fn live_windows(&self) -> Vec<HWND> {
        self.wins.iter().filter_map(|&(h, pid)| (pid != 0 && shell::window_pid(h) == pid).then_some(h)).collect()
    }
}

struct Switcher {
    ticket: usize,
    hwnd: HWND,
    shell: Shell,
    icons: HashMap<String, Icon>,
    icon_px: u32,
    loader: Option<mpsc::Sender<IconJob>>,
    apps: Vec<App>,
    sel: usize,
    shown: bool,
    s: f32,
    pos: (i32, i32),
    size: (u32, u32),
    cell: f32, // device px
    glass: Option<Pixmap>,
    glass_job: Option<mpsc::Receiver<Option<Pixmap>>>, // the glass being built since Alt+Tab was pressed
    surface: Option<Surface>,
    label: Option<(String, u32, Option<Pixmap>)>, // the selected app's name: (app key, panel width, text)
    shown_at: Option<Instant>,                    // fading in since
    slide: Option<(f32, Instant)>,                // the selection gliding from this x since
    vdm: Option<IVirtualDesktopManager>, // None if COM has no virtual desktops: every window is taken as on this one
    mon: isize,                          // HMONITOR the switcher opens on, picked per Alt+Tab
    this_screen: bool,                   // list only the windows on `mon`
    per_window: bool,                    // one entry per window instead of one per app
    vis: usize,                          // cells on the panel
    first: usize,                        // index of the first cell on the panel: the others scroll
}

impl Switcher {
    fn hwnd() -> HWND {
        HWND(HWND_SW.load(Ordering::Relaxed) as *mut _)
    }

    /// Whether the window belongs in this switcher. A COM error keeps the window: better one extra than none.
    fn lists(&self, h: HWND) -> bool {
        let on_desktop = match &self.vdm {
            Some(v) => unsafe { v.IsWindowOnCurrentVirtualDesktop(h) }.map_or(true, |b| b.as_bool()),
            None => true,
        };
        layout::listed(on_desktop, layout::monitor_of(h), self.this_screen, self.mon)
    }

    /// Running apps, most recently used first (the z-order), one entry per app. Icons are not loaded here:
    /// [`want_icons`](Self::want_icons) asks the loader thread, so a new app never holds up Alt+Tab.
    fn collect(&mut self) {
        let wins: Vec<AppWindow> = self.shell.app_windows().into_iter().filter(|w| self.lists(w.hwnd)).collect();
        let mut apps: Vec<App> = Vec::new();
        for w in &wins {
            let key = app_key(w);
            // per app (the default): a second window of an app joins the entry the first one made
            if !self.per_window {
                if let Some(a) = apps.iter_mut().find(|a| a.key == key) {
                    a.wins.push((w.hwnd, w.pid));
                    continue;
                }
            }
            let ic = self.icons.entry(key.clone()).or_insert_with(|| {
                let mut name = shell::friendly_name(w.exe.as_deref(), w.aumid.as_deref(), &w.title);
                if name.eq_ignore_ascii_case("explorer") {
                    name = crate::i18n::t("File Explorer").into();
                } else if name.chars().next().is_some_and(|c| c.is_lowercase()) {
                    let mut c = name.chars();
                    name = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
                    // exe stem "code" -> "Code"
                }
                let src = match (&w.aumid, &w.exe) {
                    (Some(a), _) => format!("shell:AppsFolder\\{a}"),
                    (None, Some(e)) => e.clone(),
                    _ => String::new(),
                };
                Icon { name, src, exe: w.exe.clone(), pm: None, px: 0, asked: 0 }
            });
            if self.per_window {
                // one entry per window, in Z-order: the title names it, the app's icon (shared by its windows)
                // is what it draws. A window with no title is named after its app.
                let title = w.title.trim();
                let name = if title.is_empty() { ic.name.clone() } else { title.to_string() };
                apps.push(App {
                    key: format!("win:{}", w.hwnd.0 as isize),
                    name,
                    icon: key,
                    wins: vec![(w.hwnd, w.pid)],
                });
            } else {
                apps.push(App { key: key.clone(), name: ic.name.clone(), icon: key, wins: vec![(w.hwnd, w.pid)] });
            }
        }
        if self.icons.len() > ICON_CACHE {
            self.icons.retain(|k, _| apps.iter().any(|a| &a.icon == k));
        }
        self.apps = apps;
    }

    /// Ask the loader thread for each listed app's icon not made at the current size yet. Until it comes
    /// back, an icon of another size is drawn scaled, and an app with none gets a faint tile.
    fn want_icons(&mut self) {
        let px = self.icon_px;
        if px == 0 {
            return;
        }
        let tx = match self.loader.as_ref() {
            Some(tx) => tx.clone(),
            None => {
                let Some(tx) = icon_loader() else { return };
                self.loader = Some(tx.clone());
                tx
            }
        };
        for a in &self.apps {
            let Some(ic) = self.icons.get_mut(&a.icon) else { continue };
            if ic.px != px && ic.asked != px {
                ic.asked = px;
                let _ = tx.send(IconJob { key: a.icon.clone(), src: ic.src.clone(), exe: ic.exe.clone(), px });
            }
        }
    }

    /// Take the icons the loader made; redraw if one of them is on the panel.
    fn icons_in(&mut self) {
        let got = std::mem::take(&mut *LOADED.lock().unwrap_or_else(|e| e.into_inner()));
        let mut seen = false;
        for (key, px, pm) in got {
            let Some(ic) = self.icons.get_mut(&key) else { continue };
            if pm.is_some() {
                ic.pm = pm;
            }
            ic.px = px; // a failed load is not asked again at this size; an older icon stays
            seen |= self.apps.iter().any(|a| a.icon == key);
        }
        if seen {
            self.render();
        }
    }

    fn end(&mut self) {
        unsafe {
            TABS.finish(self.ticket);
            let _ = KillTimer(self.hwnd, TIMER_SHOW);
            let _ = KillTimer(self.hwnd, TIMER_POLL);
            if self.shown {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        ANIMATING.store(false, Ordering::Relaxed);
        FRAME_QUEUED.store(false, Ordering::Relaxed); // a frame still queued just draws nothing
        self.shown = false;
        self.glass = None;
        self.glass_job = None;
        self.surface = None;
        self.label = None;
        self.shown_at = None;
        self.slide = None;
        self.apps.clear();
    }

    fn start(&mut self, back: bool) {
        // read per Alt+Tab, so the Settings switch applies to the next one
        (self.this_screen, self.per_window) = config::switcher_options();
        self.first = 0;
        self.mon = target_monitor();
        self.collect();
        if self.apps.is_empty() {
            self.end();
            return;
        }
        self.place();
        self.want_icons();
        self.spawn_glass();
        let n = self.apps.len();
        self.sel = if n == 1 {
            0
        } else if back {
            n - 1
        } else {
            1
        };
        self.reveal();
        // an unrelated key between Alt down and Alt up, or the foreground app opens its menu bar on Alt up
        dummy_key();
        unsafe {
            SetTimer(self.hwnd, TIMER_SHOW, SHOW_DELAY_MS, None);
            SetTimer(self.hwnd, TIMER_POLL, 50, None);
        }
    }

    /// Select app `i`, the square gliding over from where it is now.
    fn select(&mut self, i: usize) {
        if i == self.sel || i >= self.apps.len() {
            return;
        }
        let now = Instant::now();
        self.slide = (self.shown && crate::flyout::motion()).then(|| (self.highlight_x(now), now));
        self.sel = i;
        self.reveal();
        self.render();
    }

    fn step(&mut self, back: bool) {
        let n = self.apps.len();
        if n == 0 {
            return;
        }
        self.select(if back { (self.sel + n - 1) % n } else { (self.sel + 1) % n });
    }

    fn commit(&mut self) {
        let wins = self.apps.get(self.sel).map(App::live_windows).unwrap_or_default();
        self.end();
        let Some(&front) = wins.first() else { return };
        if crate::stage::from_switcher(front) {
            return;
        }
        let hidden = crate::genie::take_hidden(&wins);
        if let Some(&first) = hidden.first() {
            crate::genie::restore_async(first, hidden);
            return;
        }
        // Windows minimized one by one while others stay open are left alone.
        if wins.len() > 1 && wins.iter().all(|&h| unsafe { IsIconic(h).as_bool() } && !crate::stage::parked(h)) {
            crate::genie::restore_all(front, &wins);
        } else {
            shell::activate(front);
        }
    }

    /// Alt+`: the next window of the app in front comes to the front, in Z-order (the previous one with Shift). The
    /// windows are grouped as the switcher groups them; minimized ones are skipped unless all of them are minimized.
    /// Done here on the switcher thread, since the hook has to answer the key quickly.
    fn cycle_app_windows(&mut self, back: bool) {
        let fg = unsafe { GetForegroundWindow() };
        let wins: Vec<AppWindow> = self.shell.app_windows().into_iter().filter(|w| self.lists(w.hwnd)).collect();
        let Some(cur) = wins.iter().find(|w| w.hwnd == fg) else { return };
        let key = app_key(cur);
        let group: Vec<HWND> = wins.iter().filter(|w| app_key(w) == key).map(|w| w.hwnd).collect();
        let live: Vec<HWND> = group.iter().copied().filter(|&h| !unsafe { IsIconic(h).as_bool() }).collect();
        let cycle = if live.is_empty() { group } else { live };
        let n = cycle.len();
        if n < 2 {
            return;
        }
        let next = if back { cycle[1] } else { cycle[n - 1] };
        dummy_key();
        shell::activate(next);
        if back {
            unsafe {
                let _ = SetWindowPos(fg, cycle[n - 1], 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    fn quit_selected(&mut self) {
        if self.sel >= self.apps.len() {
            return;
        }
        let a = self.apps.remove(self.sel);
        let mut targets = a.wins;
        targets.retain(|&(h, pid)| pid != 0 && shell::window_pid(h) == pid);
        self.end();
        if targets.is_empty() {
            return;
        }
        if crate::dock::confirm_close_all(HWND::default(), &a.name, targets.len()) {
            for (h, pid) in targets {
                if pid != 0 && shell::window_pid(h) == pid {
                    shell::close(h);
                }
            }
        }
    }

    fn hide_selected(&mut self) {
        if let Some(a) = self.apps.get(self.sel) {
            let mut wins = a.live_windows();
            wins.retain(|&h| !unsafe { IsIconic(h).as_bool() } && !crate::stage::parked(h));
            crate::genie::remember_hidden(&wins);
            crate::genie::minimize_all(&wins);
        }
    }
}

thread_local! {
    static STATE: std::cell::RefCell<Option<Switcher>> = const { std::cell::RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Switcher) -> R) -> Option<R> {
    STATE.with(|st| st.try_borrow_mut().ok().and_then(|mut b| b.as_mut().map(f)))
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CLOSE => {
            let _ = DestroyWindow(h);
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            HWND_SW.store(0, Ordering::Release);
            TABS.deactivate();
            TABS.release();
            BACKTICK_OWNED.store(false, Ordering::Release);
            ANIMATING.store(false, Ordering::Relaxed);
            FRAME_QUEUED.store(false, Ordering::Relaxed);
            STATE.with(|st| {
                st.borrow_mut().take();
            });
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_SW_TAB => {
            with(|s| {
                s.ticket = lp.0 as usize;
                if s.apps.is_empty() {
                    s.start(wp.0 == 1)
                } else {
                    s.step(wp.0 == 1)
                }
            });
            return LRESULT(0);
        }
        WM_SW_CYCLE => {
            with(|s| s.cycle_app_windows(wp.0 == 1));
            return LRESULT(0);
        }
        WM_SW_MOVE => {
            with(|s| match wp.0 {
                2 => s.select(0),
                3 => s.select(s.apps.len().saturating_sub(1)),
                _ => s.step(wp.0 == 0),
            });
            return LRESULT(0);
        }
        WM_SW_COMMIT => {
            with(|s| s.commit());
            return LRESULT(0);
        }
        WM_SW_CANCEL => {
            with(|s| s.end());
            return LRESULT(0);
        }
        WM_SW_QUIT => {
            with(|s| s.quit_selected());
            return LRESULT(0);
        }
        WM_SW_HIDE => {
            with(|s| s.hide_selected());
            return LRESULT(0);
        }
        WM_SW_ICON => {
            with(|s| s.icons_in());
            return LRESULT(0);
        }
        WM_SW_FRAME => {
            FRAME_QUEUED.store(false, Ordering::Relaxed);
            with(|s| s.render());
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_SHOW => {
            let _ = KillTimer(h, TIMER_SHOW);
            with(|s| s.show(true));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_POLL => {
            if !down(VK_MENU.0 as i32) {
                with(|s| {
                    if !s.apps.is_empty() {
                        s.commit()
                    }
                });
            }
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
            with(|s| {
                if let Some(i) = s.cell_at(x, y) {
                    s.select(i);
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
            with(|s| {
                if let Some(i) = s.cell_at(x, y) {
                    s.sel = i;
                    s.commit();
                }
            });
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// Whether Alt+` cycles windows (the AltBacktick setting): set on the app's thread at start and on each change.
pub fn set_backtick(on: bool) {
    BACKTICK.store(on, Ordering::Relaxed);
}

/// Start the switcher thread: its window, the keyboard hook and a message loop.
pub fn start() {
    let _guard = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
    if STARTED.load(Ordering::Acquire) {
        return;
    }
    STOPPING.store(false, Ordering::Release);
    STARTED.store(true, Ordering::Release);
    if let Err(err) = std::thread::Builder::new().name("switcher".into()).spawn(|| unsafe {
        struct ExitGuard;
        impl Drop for ExitGuard {
            fn drop(&mut self) {
                let hook_tid = HOOK_TID.swap(0, Ordering::AcqRel);
                if hook_tid != 0 {
                    // SAFETY: 通知钩子线程退出并卸载 WH_KEYBOARD_LL。
                    unsafe {
                        let _ = PostThreadMessageW(hook_tid, WM_QUIT, WPARAM(0), LPARAM(0));
                    }
                }
                HWND_SW.store(0, Ordering::Release);
                SW_TID.store(0, Ordering::Release);
                TABS.deactivate();
                TABS.release();
                BACKTICK_OWNED.store(false, Ordering::Release);
                ANIMATING.store(false, Ordering::Relaxed);
                FRAME_QUEUED.store(false, Ordering::Relaxed);
                STATE.with(|st| {
                    st.borrow_mut().take();
                });
                STARTED.store(false, Ordering::Release);
            }
        }
        let _exit = ExitGuard;
        let _com = crate::platform::com::sta();
        let tid = windows::Win32::System::Threading::GetCurrentThreadId();
        SW_TID.store(tid, Ordering::Release);
        if STOPPING.load(Ordering::Acquire) {
            return;
        }
        let hinst = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(err) => {
                crate::platform::report_error("switcher module handle", err);
                return;
            }
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("MacDockSwitcher"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            let err = windows::Win32::Foundation::GetLastError();
            if err.0 != 1410 {
                crate::platform::report_error("register switcher class", windows::core::Error::from(err));
                return;
            }
        }
        if STOPPING.load(Ordering::Acquire) {
            return;
        }
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("MacDockSwitcher"),
            w!("MacDock Switcher"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) {
            Ok(h) => h,
            Err(err) => {
                crate::platform::report_error("create switcher window", err);
                return;
            }
        };
        HWND_SW.store(hwnd.0 as isize, Ordering::Release);
        if STOPPING.load(Ordering::Acquire) {
            let _ = DestroyWindow(hwnd);
            return;
        }
        let vdm: Option<IVirtualDesktopManager> = CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok();
        let sw = Switcher {
            ticket: 0,
            hwnd,
            shell: Shell::default(),
            icons: HashMap::new(),
            icon_px: 0,
            loader: None,
            apps: Vec::new(),
            sel: 0,
            shown: false,
            s: 1.0,
            pos: (0, 0),
            size: (1, 1),
            cell: 1.0,
            glass: None,
            glass_job: None,
            surface: None,
            label: None,
            shown_at: None,
            slide: None,
            vdm,
            mon: target_monitor(),
            this_screen: true,
            per_window: false,
            vis: 0,
            first: 0,
        };
        STATE.with(|st| *st.borrow_mut() = Some(sw));
        with(|s| {
            // ask for the running apps' icons now, so the first Alt+Tab has them
            s.collect();
            s.place();
            s.want_icons();
            s.apps.clear();
        });
        if STOPPING.load(Ordering::Acquire) || !hook_thread() {
            let _ = DestroyWindow(hwnd);
            return;
        }
        let mut msg = MSG::default();
        while crate::platform::messages::next(&mut msg) {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if IsWindow(hwnd).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
    }) {
        STARTED.store(false, Ordering::Release);
        crate::platform::report_error("start switcher thread", err);
    }
}

/// 幂等退出切换器：先复位会话与接收目标防止再吞键，再通知钩子与窗口线程退出并短暂等待钩子卸载。
pub fn shutdown() {
    let pacer = {
        let _guard = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        STOPPING.store(true, Ordering::Release);
        PACER.lock().unwrap_or_else(|e| e.into_inner()).take()
    };
    if let Some((stop, thread)) = pacer {
        stop.store(true, Ordering::Release);
        thread.unpark();
    }
    TABS.deactivate();
    TABS.release();
    BACKTICK_OWNED.store(false, Ordering::Release);
    ANIMATING.store(false, Ordering::Relaxed);
    FRAME_QUEUED.store(false, Ordering::Relaxed);
    let hook_tid = HOOK_TID.load(Ordering::Acquire);
    if hook_tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(hook_tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    let hwnd = HWND_SW.swap(0, Ordering::AcqRel);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(HWND(hwnd as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    } else {
        let sw_tid = SW_TID.load(Ordering::Acquire);
        if sw_tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(sw_tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }
    if hook_tid != 0 || hwnd != 0 || SW_TID.load(Ordering::Acquire) != 0 {
        let deadline = Instant::now() + Duration::from_millis(250);
        while (HOOK_TID.load(Ordering::Acquire) != 0 || SW_TID.load(Ordering::Acquire) != 0)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests;
