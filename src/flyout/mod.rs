//! Menu bar extras (port of Flyout.cs): a dark rounded panel that drops from a menu bar item, takes focus while
//! open (so the Wi-Fi password field gets keys) and closes on Esc or when anything else is clicked.
//!
//! The panels draw themselves immediate-mode: every redraw a `Content` paints into a `Ui` and names the
//! clickable spots it drew, so hit-testing always matches what is on screen.

pub(crate) mod badges;
mod content;
mod glass;
pub(crate) mod ime;
pub(crate) mod menu;
mod ui;
mod zoom;

#[allow(unused_imports)]
pub(crate) use crate::gfx::rgba;
pub use content::{Cmd, Content, FlyEv};
#[cfg(test)]
pub use glass::{control_preview, pointer_preview, snapshot, snapshot_glass, snapshot_stage};
pub use glass::{forget_backdrop, warm_backdrop};
pub use ui::{white, Spot, Ui};

use crate::gfx::{self, Surface};
use crate::{push, Ev};
use tiny_skia::Pixmap;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const MARGIN: f32 = 13.0; // shadow room around the panel
pub const ACCENT: (u8, u8, u8) = (0x0A, 0x84, 0xFF);
pub const ACCENT4: (u8, u8, u8, u8) = (0x0A, 0x84, 0xFF, 0xFF);
const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_FLY_DATA: u32 = WM_APP + 30;
const TIMER_TICK: usize = 1;
const TIMER_TRAY_MENU: usize = 0x55ae;

#[derive(Clone, Copy)]
struct Exit {
    hwnd: HWND,
    kind: crate::menubar::Extra,
    began: std::time::Instant,
    // Panels bake their reveal into the pixels. Launchpad uses the
    // layered window's constant alpha, so fading it must start there.
    opacity: f32,
    stage: bool,
    shown: f32,
}
thread_local! {
    static EXIT:std::cell::Cell<Option<Exit>>=const {std::cell::Cell::new(None)};
}

fn remaining(e: Exit) -> f32 {
    1. - gfx::reveal(e.began.elapsed().as_secs_f32() * 1000. / PANEL_OUT_MS as f32)
}

fn resume_time(alpha: f32) -> f32 {
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..14 {
        let mid = (lo + hi) * 0.5;
        if gfx::reveal(mid) < alpha {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo * PANEL_IN_MS
}

#[test]
fn interrupted_reveal_preserves_opacity() {
    for step in 0..=100 {
        let alpha = step as f32 / 100.;
        assert!((gfx::reveal(resume_time(alpha) / PANEL_IN_MS) - alpha).abs() < 0.001);
    }
}

// Remove the retiring window before capturing glass for its successor.
// Never retain a bitmap, worker or delayed HWND post across panel switches.
pub(crate) fn finish_exit(next: Option<crate::menubar::Extra>) -> f32 {
    let Some(e) = EXIT.take() else { return 0. };
    let resume = if Some(e.kind) == next && (!e.kind.centred() || e.stage) {
        resume_time(e.opacity * e.shown) * if e.stage { STAGE_IN_MS / PANEL_IN_MS } else { 1. }
    } else {
        0.
    };
    unsafe {
        let _ = DestroyWindow(e.hwnd);
    }
    resume
}

pub(crate) fn exiting() -> bool {
    EXIT.get().is_some()
}
pub(crate) fn exit_frame() {
    if let Some(e) = EXIT.get() {
        fade_tick(e.hwnd);
    }
}

fn fade_tick(h: HWND) {
    let Some(e) = EXIT.get().filter(|e| e.hwnd == h) else { return };
    let shown = remaining(e);
    if shown <= 0. || !motion() {
        finish_exit(None);
    } else {
        let alpha = (if e.stage { e.opacity } else { 1. }) * shown;
        gfx::set_alpha(h, (alpha * 255.).round() as u8);
        EXIT.set(Some(Exit { shown, ..e }));
    }
}
/// how long a full-screen panel takes to zoom and fade in
const STAGE_IN_MS: f32 = 240.0;
/// a panel under the menu bar: fade and grow in, fade out
const PANEL_IN_MS: f32 = 170.0;
const PANEL_OUT_MS: u64 = 140;
/// a glass window (the Apps window): springs up from 90% as it fades in
const GLASS_IN_MS: f32 = 260.0;
/// the glass window's corners
pub(crate) const GLASS_R: f32 = 26.0;

/// false while Reduce motion is on: panels appear and go at once.
static MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_motion(on: bool) {
    MOTION.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn motion() -> bool {
    MOTION.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    static LAST_COMPACT: std::cell::Cell<Option<std::time::Instant>> = const {std::cell::Cell::new(None)};
    static PANEL_CLOSED: std::cell::Cell<Option<std::time::Instant>> = const {std::cell::Cell::new(None)};
}
pub fn release_closed_panels() {
    PANEL_CLOSED.with(|last| {
        if last.get().is_some_and(|t| t.elapsed().as_secs() >= 2) {
            last.set(None);
            gfx::release_idle_caches();
            crate::dock::release_unused_icons();
            crate::launchpad::trim_icons();
            LAST_COMPACT.with(|stamp| {
                if stamp.get().is_none_or(|t| t.elapsed().as_secs() >= 30) {
                    stamp.set(Some(std::time::Instant::now()));
                    let _ = crate::genie::release_free_heap();
                }
            });
        }
    });
    glass::clear_backdrop();
    ui::clear_scaled();
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(ret) = ime::message(h, msg, wp, lp) {
        return ret;
    }
    let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
    match msg {
        WM_MOUSEMOVE => push(Ev::Fly(h.0 as isize, FlyEv::Move(x, y))),
        WM_MOUSELEAVE => push(Ev::Fly(h.0 as isize, FlyEv::Leave)),
        WM_DROPFILES => {
            use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
            let drop = HDROP(wp.0 as _);
            let mut pt = windows::Win32::Foundation::POINT::default();
            if DragQueryPoint(drop, &mut pt).as_bool() && DragQueryFileW(drop, u32::MAX, None) == 1 {
                let n = DragQueryFileW(drop, 0, None);
                if (1..32768).contains(&n) {
                    let mut buf = vec![0u16; n as usize + 1];
                    if DragQueryFileW(drop, 0, Some(&mut buf)) == n {
                        if let Ok(path) = String::from_utf16(&buf[..n as usize]) {
                            push(Ev::Fly(h.0 as isize, FlyEv::AppDrop(pt.x, pt.y, path)));
                        }
                    }
                }
            }
            DragFinish(drop);
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if crate::platform::capture::try_capture(h) {
                push(Ev::Fly(h.0 as isize, FlyEv::Down(x, y)));
            }
        }
        WM_LBUTTONUP => {
            // ReleaseCapture 可同步派发 WM_CAPTURECHANGED，先入队 Up 才能提交本次点击。
            push(Ev::Fly(h.0 as isize, FlyEv::Up(x, y)));
            crate::platform::capture::release_if_owned(h);
        }
        WM_CAPTURECHANGED => push(Ev::Fly(h.0 as isize, FlyEv::CancelPress(false))),
        WM_CANCELMODE => push(Ev::Fly(h.0 as isize, FlyEv::CancelPress(true))),
        WM_RBUTTONDOWN => push(Ev::Fly(h.0 as isize, FlyEv::RightDown(x, y))),
        WM_RBUTTONUP => push(Ev::Fly(h.0 as isize, FlyEv::RightUp(x, y))),
        WM_MOUSEWHEEL => push(Ev::Fly(h.0 as isize, FlyEv::Wheel(((wp.0 >> 16) & 0xFFFF) as i16 as i32))),
        WM_MOUSEHWHEEL => {
            push(Ev::Fly(h.0 as isize, FlyEv::HWheel(((wp.0 >> 16) & 0xFFFF) as i16 as i32)));
            return LRESULT(1); // handled, so the driver doesn't fall back to other messages
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32) {
                push(Ev::Fly(h.0 as isize, FlyEv::Char(c)));
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => push(Ev::Fly(h.0 as isize, FlyEv::Key(wp.0 as u32))),
        WM_ACTIVATE if (wp.0 & 0xFFFF) == 0 => push(Ev::Fly(h.0 as isize, FlyEv::Deactivated)),
        WM_NCDESTROY => {
            ime::detach(h);
            if EXIT.get().is_some_and(|e| e.hwnd == h) {
                EXIT.set(None);
            }
        }
        WM_TIMER if wp.0 == crate::backdrop::PANEL_TIMER => push(Ev::Fly(h.0 as isize, FlyEv::Glass)),
        WM_TIMER if wp.0 == TIMER_TRAY_MENU => push(Ev::Fly(h.0 as isize, FlyEv::TrayCheck)),
        WM_TIMER if wp.0 == TIMER_TICK => push(Ev::Fly(h.0 as isize, FlyEv::Tick)),
        // back from minimized (Alt+Tab, the taskbar): paint the layered surface again
        WM_SIZE if wp.0 as u32 == SIZE_RESTORED => push(Ev::Fly(h.0 as isize, FlyEv::Tick)),
        WM_FLY_DATA => push(Ev::Fly(h.0 as isize, FlyEv::Data)),
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

fn create_window(window: bool) -> windows::core::Result<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("MacDockFlyout"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        // a window panel (Settings) is a normal app window: in Alt+Tab, minimizable, not always on top
        let settings_title = crate::shell::wide(crate::i18n::t("Dock Settings"));
        let (ex, title) = if window {
            (WS_EX_LAYERED | WS_EX_APPWINDOW, windows::core::PCWSTR(settings_title.as_ptr()))
        } else {
            (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("MacDock Flyout"))
        };
        CreateWindowExW(
            ex,
            w!("MacDockFlyout"),
            title,
            WS_POPUP | WS_MINIMIZEBOX,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )
    }
}

pub struct Flyout {
    pub hwnd: HWND,
    pub kind: crate::menubar::Extra,
    origin: Option<(HWND, u32)>,
    content: Box<dyn Content>,
    dpi: f32,
    anchor_px: i32, // 菜单栏使用右边缘，底部托盘使用入口中心。
    top_px: i32,
    screen_w_px: i32,
    from_dock: bool,
    notice_area: Option<windows::Win32::Foundation::RECT>,
    pos: (i32, i32),
    mouse: Option<(f32, f32)>, // content coordinates
    hot: Option<u32>,
    press: Option<u32>,
    spots: Vec<Spot>,
    surface: Option<Surface>,
    /// the Launchpad's frame: the backdrop with the content drawn straight over it
    stage_alpha: u8,
    // Reuse the unscaled foreground only during the 170ms reveal.
    opening_layer: Option<Pixmap>,
    /// the glass window's body (shadow, lens of the screen behind it, tint), built once when it opens
    glass: Option<Pixmap>,
    /// the blurred screen behind a growing glass window, and the panel height its glass was cut for
    under: Option<Pixmap>,
    glass_h: f32,
    feed: crate::backdrop::PanelFeed,
    tracking: bool,
    pub stay_open: bool,
    menu_escape: bool,
    tray_menu: Option<crate::fly_tray::MenuWatch>,
    /// a window panel: stays open, can be dragged, minimized and zoomed to fill the screen
    window: bool,
    /// where the user dragged the window to (screen px of its top-left), if anywhere
    moved: Option<(i32, i32)>,
    /// filling the screen (the green light)
    full: bool,
    /// scale and content origin (DIPs) of the last render, for mapping the mouse
    view: (f32, f32, f32),
    /// full screen over the blurred wallpaper (Launchpad), and when it opened (for the zoom in)
    stage: bool,
    resume_ms: f32,
    born: std::time::Instant,
    anim_timer: bool,
    tick_period: u32,
    last_anim: std::time::Instant,
    /// a panel taller than the screen scrolls: how far (DIPs), and how far it can
    scroll: f32,
    overflow: f32,
}

#[test]
fn settings_fit_narrow_work_areas() {
    for width in [768, 1080, 1366, 1440, 1920, 2560, 3840] {
        for dpi in [1., 1.25, 1.5, 1.75, 2.] {
            let s = Flyout::settings_scale(768., width, dpi);
            assert!((768. * s).ceil() <= width as f64 && s <= dpi);
            if width >= 1920 {
                assert_eq!(s, dpi);
            }
        }
    }
}

#[test]
#[ignore = "isolated native panel with synthetic editing state"]
fn panel_shutdown_commits_once_live() {
    struct Pending(std::rc::Rc<std::cell::Cell<u32>>);
    impl Content for Pending {
        fn width(&self) -> f32 {
            180.
        }
        fn draw(&mut self, _ui: &mut Ui) -> f32 {
            90.
        }
        fn closing(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let panel = Flyout::open(crate::menubar::Extra::Settings, Box::new(Pending(count.clone())), 0, 0, 1.).unwrap();
    let hwnd = panel.hwnd;
    assert!(unsafe { IsWindow(hwnd).as_bool() });
    // 真窗口释放捕获时会同步重入窗口过程，正常抬起必须排在取消事件之前。
    unsafe {
        SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), LPARAM(0));
        SendMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), LPARAM(0));
    }
    let mut sequence = Vec::new();
    crate::EVENTS.with_borrow(|events| {
        for event in events {
            if let Ev::Fly(id, e) = event {
                if *id == hwnd.0 as isize {
                    match e {
                        FlyEv::Down(..) => sequence.push("down"),
                        FlyEv::Up(..) => sequence.push("up"),
                        FlyEv::CancelPress(_) => sequence.push("cancel"),
                        _ => {}
                    }
                }
            }
        }
    });
    panel.shutdown();
    assert_eq!(sequence, ["down", "up", "cancel"]);
    assert_eq!(count.get(), 1);
    assert!(!unsafe { IsWindow(hwnd).as_bool() });
    assert!(!exiting());
}

impl Flyout {
    pub fn active_origin(&self) -> Option<(HWND, u32)> {
        self.origin.filter(|_| unsafe { GetForegroundWindow() == self.hwnd })
    }

    pub fn inherit_origin(&mut self, origin: Option<(HWND, u32)>) {
        if !self.kind.centred() && origin.is_some() {
            self.origin = origin;
        }
    }

    pub fn restore_focus(&self) {
        let Some((h, pid)) = self.active_origin() else { return };
        unsafe {
            if pid != 0
                && crate::shell::window_pid(h) == pid
                && IsWindowVisible(h).as_bool()
                && !IsIconic(h).as_bool()
                && windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h).as_bool()
            {
                let _ = SetForegroundWindow(h);
            }
        }
    }
    /// Open under the menu bar item whose right edge is `right_px`; `top_px` is the bar's bottom.
    pub fn open(
        kind: crate::menubar::Extra,
        content: Box<dyn Content>,
        right_px: i32,
        top_px: i32,
        dpi: f64,
    ) -> Option<Flyout> {
        Self::open_at(kind, content, right_px, top_px, dpi, None)
    }
    pub fn above_dock(
        kind: crate::menubar::Extra,
        content: Box<dyn Content>,
        center_x: i32,
        bottom: i32,
    ) -> Option<Self> {
        Self::open_at(kind, content, center_x, 0, 1., Some(bottom))
    }
    fn settings_scale(width: f64, available: i32, scale: f64) -> f64 {
        // Use the same transform for text, shadows, scrolling and hit tests.
        scale.min(((available - 2).max(1) as f64) / (width + 16.))
    }

    fn open_at(
        kind: crate::menubar::Extra,
        content: Box<dyn Content>,
        right_px: i32,
        top_px: i32,
        dpi: f64,
        bottom: Option<i32>,
    ) -> Option<Self> {
        let mut notice =
            (bottom.is_some() || kind == crate::menubar::Extra::Notifications).then(crate::display::cursor_work_area);
        if let (Some((area, _)), Some(edge)) = (&mut notice, bottom) {
            area.bottom = area.bottom.min(edge);
        }
        let settings = kind == crate::menubar::Extra::Settings && bottom.is_none();
        if settings {
            notice = Some(crate::display::cursor_work_area());
        }
        let notice_area = notice.map(|v| v.0);
        let dpi = notice.map_or_else(|| content.centered_work_area().map_or(dpi, |(_, scale)| scale), |v| v.1);
        let (dpi, top_px) = if let Some(r) = notice_area.filter(|_| settings) {
            let scale = Self::settings_scale(content.width() as f64, r.right - r.left, dpi);
            (scale, r.top + (top_px.max(0) as f64).min(80. * scale) as i32)
        } else {
            (dpi, notice_area.map_or(top_px, |r| r.top + (10. * dpi) as i32))
        };
        let window = kind.is_window();
        let prior = unsafe { GetForegroundWindow() };
        let origin = (!kind.centred() && !prior.0.is_null()).then(|| (prior, crate::shell::window_pid(prior)));
        let resume_ms = finish_exit(Some(kind));
        let hwnd = match create_window(window) {
            Ok(hwnd) => hwnd,
            Err(err) => {
                crate::platform::report_error("create flyout window", err);
                return None;
            }
        };
        if settings {
            // DWM can add a square highlight outside our own rounded stroke.
            // This is a window attribute, never a change to the desktop theme.
            use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE};
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_BORDER_COLOR,
                    std::ptr::from_ref(&DWMWA_COLOR_NONE).cast(),
                    std::mem::size_of::<u32>() as u32,
                );
            }
        }
        let screen_w_px = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let mut f = Flyout {
            hwnd,
            kind,
            content,
            from_dock: bottom.is_some(),
            notice_area,
            origin,
            dpi: dpi as f32,
            anchor_px: right_px,
            top_px,
            screen_w_px,
            pos: (0, 0),
            mouse: None,
            hot: None,
            press: None,
            spots: Vec::new(),
            surface: None,
            stage_alpha: 255,
            opening_layer: None,
            glass: None,
            under: None,
            feed: Default::default(),
            glass_h: 0.0,
            tracking: false,
            stay_open: window,
            menu_escape: false,
            tray_menu: None,
            window,
            moved: None,
            full: false,
            view: (dpi as f32, 0.0, 0.0),
            stage: false,
            resume_ms,
            born: std::time::Instant::now(),
            anim_timer: false,
            tick_period: 0,
            last_anim: std::time::Instant::now(),
            scroll: 0.0,
            overflow: 0.0,
        };
        if matches!(kind, crate::menubar::Extra::Launchpad | crate::menubar::Extra::Spotlight) {
            ime::attach(hwnd);
        }
        f.content.opened(hwnd.0 as isize);
        // the animation starts once it can be seen: setting up the content can take a while (Control Center)
        f.born = std::time::Instant::now() - std::time::Duration::from_secs_f32(resume_ms / 1000.);
        f.render();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(hwnd);
            if !f.kind.centred() {
                crate::backdrop::PanelFeed::arm(hwnd);
            }
            // Window activation can block. Keep the first visible frame as
            // the start of the transition rather than skipping the zoom.
            if f.stage {
                f.born = std::time::Instant::now() - std::time::Duration::from_secs_f32(resume_ms / 1000.);
            }
        }
        Some(f)
    }

    pub fn close(&mut self) {
        self.close_panel(true);
    }

    /// 消息泵已经停止，退出动画不再有下一帧。先提交内容再同步销毁窗口。
    pub(crate) fn shutdown(mut self) {
        self.close_panel(false);
    }

    fn close_panel(&mut self, animate: bool) {
        crate::platform::capture::release_if_owned(self.hwnd);
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TRAY_MENU);
        }
        ime::detach(self.hwnd);
        self.content.closing();
        PANEL_CLOSED.with(|t| t.set(Some(std::time::Instant::now())));
        unsafe {
            let _ = KillTimer(self.hwnd, crate::backdrop::PANEL_TIMER);
        }
        self.feed = Default::default();
        self.anim_timer = false;
        unsafe {
            if !animate || !motion() || IsIconic(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
                return;
            }
            finish_exit(None);
            let _ = KillTimer(self.hwnd, TIMER_TICK);
            let ex = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_TRANSPARENT.0 as i32);
            let opacity = if self.stage {
                self.stage_alpha as f32 / 255.
            } else {
                gfx::reveal(self.born.elapsed().as_secs_f32() * 1000. / PANEL_IN_MS)
            };
            EXIT.set(Some(Exit {
                hwnd: self.hwnd,
                kind: self.kind,
                began: std::time::Instant::now(),
                opacity,
                stage: self.stage,
                shown: 1.,
            }));
        }
    }

    fn to_content(&self, x: i32, y: i32) -> (f32, f32) {
        let (s, ox, oy) = self.view;
        (x as f32 / s - ox, y as f32 / s - oy)
    }

    /// Bring a minimized window panel back and to the front.
    pub fn quick_editor(&mut self, editor: crate::dock::quick::editor::Editor) {
        self.content.quick_editor(editor);
        unsafe {
            windows::Win32::UI::Shell::DragAcceptFiles(self.hwnd, true);
        }
        self.render();
    }
    pub fn sync_settings(&mut self, c: &crate::config::Config) {
        self.content.sync_settings(c);
        self.render();
    }
    pub fn raise(&mut self) {
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.render();
    }

    fn set_full(&mut self, on: bool) {
        self.full = on;
        unsafe {
            // full screen covers the dock and menu bar like a macOS full-screen app; a window sits among apps
            let z = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(self.hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        }
    }

    /// Start a title-bar drag: Windows moves the window until the button comes up.
    fn drag_window(&mut self) {
        crate::platform::capture::release_if_owned(self.hwnd);
        unsafe {
            SendMessageW(self.hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
            let mut r = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(self.hwnd, &mut r).is_ok() {
                self.moved = Some((r.left, r.top));
            }
        }
    }

    #[cfg(test)]
    pub fn app_points(&self, classic: bool) -> Vec<(i32, i32)> {
        let (s, ox, oy) = self.view;
        self.spots
            .iter()
            .filter(|a| if classic { (1..=30).contains(&a.id) } else { (100..1000).contains(&a.id) })
            .map(|a| (((a.x + a.w / 2. + ox) * s) as i32, ((a.y + a.h / 2. + oy) * s) as i32))
            .collect()
    }

    fn spot_at(&self, p: (f32, f32)) -> Option<Spot> {
        // last drawn wins: rows first, buttons inside them after
        self.spots.iter().rev().find(|s| p.0 >= s.x && p.0 < s.x + s.w && p.1 >= s.y && p.1 < s.y + s.h).copied()
    }

    fn frac(s: &Spot, p: (f32, f32)) -> f32 {
        ((p.0 - s.x) / s.w.max(1.0)).clamp(0.0, 1.0)
    }

    /// Returns true when the flyout should close (and the Cmd to run after).
    pub fn handle(&mut self, e: FlyEv) -> Option<Cmd> {
        if matches!(e,FlyEv::Down(..)|FlyEv::RightUp(..)|FlyEv::Wheel(_)|FlyEv::Key(0..=26|28..)|FlyEv::Char(_)) {
            self.menu_escape = false;
        }
        let editing = self.content.editing_apps();
        let mut cmd = Cmd::None;
        match e {
            FlyEv::AppDrop(x, y, path) => {
                if let Some(s) = self.spot_at(self.to_content(x, y)) {
                    self.content.app_drop(s.id, path);
                }
            }
            FlyEv::Move(x, y) => {
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.tracking = true;
                }
                let p = self.to_content(x, y);
                self.mouse = Some(p);
                if let Some(id) = self.press {
                    if let Some(s) = self.spots.iter().find(|s| s.id == id).copied() {
                        self.content.drag(id, Self::frac(&s, p));
                    }
                }
                let hot = self.spot_at(p).map(|s| s.id);
                let changed = hot != self.hot;
                if changed {
                    self.hot = hot;
                    self.content.hover(hot);
                }
                // Coalesce high-rate pointer events at the existing display tick. Never
                // delay slider writes or schedule a radio/media poll for light movement.
                if self.pointer_light() {
                    self.opening_layer = None;
                    self.anim_timer = true;
                    return None;
                }
                if !changed && self.press.is_none() && !self.content.redraw_on_move() {
                    return None; // nothing under the mouse looks different
                }
            }
            FlyEv::Leave => {
                self.tracking = false;
                self.mouse = None;
                if self.hot.take().is_some() {
                    self.content.hover(None);
                }
            }
            FlyEv::Down(x, y) => {
                let p = self.to_content(x, y);
                if let Some(s) = self.spot_at(p) {
                    self.press = Some(s.id);
                    self.content.press(s.id, Self::frac(&s, p));
                } else if self.window && !self.full && self.content.drag_area(p.0, p.1) {
                    self.drag_window();
                }
            }
            FlyEv::Up(x, y) => {
                let p = self.to_content(x, y);
                if self.stage && self.press.is_none() && self.spot_at(p).is_none() {
                    cmd = Cmd::Close; // a click on the background, like macOS Launchpad
                }
                if let Some(id) = self.press.take() {
                    if let Some(s) = self.spots.iter().find(|s| s.id == id).copied() {
                        self.content.release(id, Self::frac(&s, p));
                    }
                    if let Some(target) = self.spot_at(p).map(|s| s.id).filter(|v| *v != id) {
                        self.content.drop_on(id, target);
                    }
                    if let Some(s) = self.spot_at(p).filter(|s| s.id == id) {
                        let (scale, ox, oy) = self.view;
                        let anchor = (
                            self.pos.0 + ((ox + s.x) * scale).round() as i32,
                            self.pos.1 + ((oy + s.y + s.h) * scale).round() as i32,
                        );
                        cmd = self.content.click_at(id, Self::frac(&s, p), self.hwnd, anchor);
                    }
                }
            }
            FlyEv::CancelPress(force) => {
                // 延迟到达的 WM_CAPTURECHANGED 仅在当前确实不持有捕获时清空按压，防止连击吞点击。
                if force || !crate::platform::capture::owns_capture(self.hwnd) {
                    self.press = None;
                }
                return None;
            }
            FlyEv::RightDown(x, y) => {
                let id = self.spot_at(self.to_content(x, y)).map(|s| s.id);
                self.content.right_press(id);
                return None;
            }
            FlyEv::RightUp(x, y) => {
                if self.content.editing_apps() && self.press.is_some() {
                    self.press = None;
                    self.render();
                    return None;
                }
                if let Some(s) = self.spot_at(self.to_content(x, y)) {
                    let screen = (self.pos.0.saturating_add(x), self.pos.1.saturating_add(y));
                    cmd = self.content.right_click_at(s.id, screen);
                }
            }
            FlyEv::Wheel(d) if self.overflow > 0.0 && !self.stage && self.content.glass().is_none() => {
                // a panel cut to the screen's height: the wheel (or two fingers) scrolls it
                let before = self.scroll;
                self.scroll = (self.scroll - d as f32 / 120.0 * 56.0).clamp(0.0, self.overflow);
                if let Some(m) = self.mouse.as_mut() {
                    m.1 += self.scroll - before;
                }
                self.hot = self.mouse.and_then(|p| self.spot_at(p)).map(|s| s.id);
            }
            FlyEv::Wheel(d) => self.content.wheel(d),
            FlyEv::HWheel(d) => self.content.hwheel(d),
            FlyEv::Char(c) => cmd = self.content.char(c),
            FlyEv::Ime(commit) => {
                // Only committed text changes the query. Never interpret IME
                // control characters as an instruction to open an application.
                if !commit.is_empty() {
                    self.menu_escape = false;
                    self.content.commit(&commit);
                }
            }
            FlyEv::MenuEscape => {
                self.menu_escape = true;
                return None;
            }
            FlyEv::MenuOutside => return Some(Cmd::Close),
            FlyEv::Key(0x1B) if self.menu_escape => {
                self.restore_focus();
                return Some(Cmd::Close);
            }
            FlyEv::Key(0x1B) if self.full => self.set_full(false),
            FlyEv::Key(0x1B) => {
                cmd = self.content.escape();
                if matches!(cmd, Cmd::Close) {
                    self.restore_focus();
                }
            }
            FlyEv::Key(vk) => cmd = self.content.key(vk),
            FlyEv::Deactivated => {
                self.content.right_press(None);
                // Menu focus changes are queued while its modal pump owns the thread.
                if self.kind == crate::menubar::Extra::Launchpad {
                    let fg = unsafe { GetForegroundWindow() };
                    if fg == self.hwnd || fg.0.is_null() {
                        return None;
                    }
                }
                if self.content.editing_apps() {
                    self.press = None;
                }
                if !self.stay_open && self.tray_menu.is_none() {
                    cmd = Cmd::Close;
                }
            }
            FlyEv::TrayCheck => {
                // No redraw or focus stealing while another process runs its menu loop.
                return self.tray_menu.as_mut().and_then(|m| m.dismiss(self.hwnd).then_some(Cmd::Close));
            }
            FlyEv::Glass => {
                let sf = self.surface.as_ref()?;
                let mut pm = self.feed.frame(self.hwnd, self.pos, sf.w, sf.h, self.under.as_ref())?;
                // Keep the last complete glass until its replacement succeeds.
                gfx::blur(&mut pm, gfx::frost(17.) * self.dpi);
                self.glass = Some(Self::glass_body(
                    &pm,
                    sf.w,
                    sf.h,
                    self.content.width() - 2. * MARGIN,
                    self.glass_h,
                    self.dpi,
                )?);
            }
            FlyEv::Tick => self.content.tick(),
            FlyEv::Data => self.content.data(),
        }
        if editing && !self.content.editing_apps() {
            unsafe {
                windows::Win32::UI::Shell::DragAcceptFiles(self.hwnd, false);
            }
        }
        match cmd {
            Cmd::None => {}
            Cmd::TrayMenu(owner) => unsafe {
                if SetTimer(self.hwnd, TIMER_TRAY_MENU, 16, None) != 0 {
                    self.tray_menu = Some(crate::fly_tray::MenuWatch::new(owner));
                }
            },
            Cmd::Minimize => unsafe {
                self.set_full(false);
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Cmd::Zoom => {
                let on = !self.full;
                self.set_full(on);
            }
            cmd => return Some(cmd),
        }
        self.render();
        None
    }

    pub fn render(&mut self) {
        // A minimized window panel is not drawn: UpdateLayeredWindow with a position puts it back on screen while
        // Windows still has it minimized, a picture that takes no clicks (Settings "froze" after the yellow
        // light, #33). Back from minimized, WM_SIZE (SIZE_RESTORED) draws it again.
        if unsafe { IsIconic(self.hwnd).as_bool() } {
            self.anim_timer = false; // and no frames for it meanwhile
            return;
        }
        let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        self.stage = self.content.stage(sw as f32 / self.dpi, sh as f32 / self.dpi);
        let frame_begin = self.born.elapsed().as_secs_f32() * 1000.;
        if self.stage {
            self.render_stage(sw, sh);
        } else {
            self.render_panel();
        }
        ime::placed(self.hwnd, self.view);
        self.keep_ticking(frame_begin);
        let period = self.content.period_ms();
        if self.tick_period != period {
            self.tick_period = unsafe {
                if period == 0 {
                    let _ = KillTimer(self.hwnd, TIMER_TICK);
                    0
                } else if SetTimer(self.hwnd, TIMER_TICK, period, None) != 0 {
                    period
                } else {
                    0
                }
            };
        }
    }

    /// Whether the open zoom or the content is moving: then the main loop ticks this flyout once per screen
    /// refresh (`animating`, `anim_tick`). A 15 ms timer used to: it runs at 64 Hz, which skips a few steps a
    /// second on a 60 Hz screen and is under half the frames at 144 Hz.
    fn pointer_light(&self) -> bool {
        use crate::menubar::Extra;
        matches!(
            self.kind,
            Extra::ControlCenter | Extra::Battery | Extra::Wifi | Extra::Calendar | Extra::Ai | Extra::Tray
        )
    }

    fn keep_ticking(&mut self, frame_begin: f32) {
        let dur = if self.stage {
            STAGE_IN_MS
        } else if self.content.glass().is_some() {
            GLASS_IN_MS
        } else {
            PANEL_IN_MS
        };
        // Include the frame which actually presents the fully revealed panel.
        let opening = motion() && self.content.motion() && !self.full && frame_begin < dur;
        self.anim_timer = opening || self.content.animating();
    }

    pub fn animating(&self) -> bool {
        self.anim_timer
    }

    /// Launchpad follows the compositor. Keep lower-frequency updates for small panels.
    pub fn anim_tick(&mut self) {
        if !self.stage && self.last_anim.elapsed() < std::time::Duration::from_millis(10) {
            return;
        }
        self.last_anim = std::time::Instant::now();
        // Animation frames must not launch radio, battery or media queries.
        // Their real WM_TIMER and data notifications still go through handle().
        if let (Some(layer), Some(glass), Some(sf)) = (&self.opening_layer, &self.glass, &mut self.surface) {
            let t = (self.born.elapsed().as_secs_f32() * 1000. / PANEL_IN_MS).min(1.);
            glass::compose_panel(sf, glass, layer, self.dpi, t);
            sf.present(self.hwnd, self.pos.0, self.pos.1);
            if t >= 1. {
                self.opening_layer = None;
                self.anim_timer = self.content.animating();
            }
            return;
        }
        if self.pointer_light() {
            self.render();
        } else {
            let _ = self.handle(FlyEv::Tick);
        }
    }
}
#[test]
fn smooth_labels_measure_the_text_that_is_drawn() {
    for s in [1.0, 1.25, 1.5, 2.0] {
        let mut pm = Pixmap::new(500, 80).unwrap();
        let mut spots = Vec::new();
        let mut ui = Ui {
            pm: pm.as_mut(),
            s,
            ox: 0.0,
            oy: 0.0,
            mouse: None,
            pressed: None,
            spots: &mut spots,
            w: 200.0,
            fs: s,
            still: true,
        };
        let chip = "开发工具";
        assert_eq!(ui.smooth_label_mid(8.0, 14.0, chip, 14.0, white(255), None), ui.smooth_label_width(chip, 14.0));
        let limit = ui.smooth_label_width("应用 A…", 17.0);
        assert_eq!(ui.smooth_label_mid(0.0, 14.0, "应用 ABCDEFG", 17.0, white(255), Some(limit)), limit);
    }
}

#[test]
fn cancel_press_clears_pending_drag_state() {
    struct Dummy;
    impl Content for Dummy {
        fn width(&self) -> f32 {
            100.
        }
        fn draw(&mut self, _ui: &mut Ui) -> f32 {
            50.
        }
    }
    let mut f = Flyout {
        hwnd: HWND::default(),
        kind: crate::menubar::Extra::Settings,
        content: Box::new(Dummy),
        from_dock: false,
        notice_area: None,
        origin: None,
        dpi: 1.0,
        anchor_px: 0,
        top_px: 0,
        screen_w_px: 1920,
        pos: (0, 0),
        mouse: None,
        hot: None,
        press: Some(7),
        spots: Vec::new(),
        surface: None,
        stage_alpha: 255,
        opening_layer: None,
        glass: None,
        under: None,
        feed: Default::default(),
        glass_h: 0.0,
        tracking: false,
        stay_open: false,
        menu_escape: false,
        tray_menu: None,
        window: false,
        moved: None,
        full: false,
        view: (1.0, 0.0, 0.0),
        stage: false,
        resume_ms: 0.0,
        born: std::time::Instant::now(),
        anim_timer: false,
        tick_period: 0,
        last_anim: std::time::Instant::now(),
        scroll: 0.0,
        overflow: 0.0,
    };
    assert!(f.handle(FlyEv::CancelPress(false)).is_none());
    assert!(f.press.is_none());
    f.press = Some(9);
    assert!(f.handle(FlyEv::CancelPress(true)).is_none());
    assert!(f.press.is_none());
}
