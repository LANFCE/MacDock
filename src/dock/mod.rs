//! The dock (port of DockWindow.cs): frosted plate, smooth magnification, launch and attention bounces,
//! running dots, unread badges, hover label, Trash, drag to reorder or remove, context menus, auto-hide and
//! an AppBar so maximized windows stop above it. One layered window that tiny-skia paints straight into.

mod activation;
mod applications;
mod attention;
mod batteries;
mod controls;
mod events;
mod frame;
mod glass;
mod groups;
mod layout;
mod menus;
mod paint;
mod pointer;
mod preferences;
pub(crate) mod quick;
mod recycle;
mod reservation;
mod visibility;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::display::Display;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LinearGradient, Paint, PathBuilder, Pattern, Pixmap, PixmapPaint,
    Point, Rect, SpreadMode, Stroke, Transform,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
#[cfg(test)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{
    SHEmptyRecycleBinW, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};

use crate::config::DockEdge;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::badges;
use crate::config::{Config, APPS_ITEM};
use crate::gfx::{self, Font, Surface};
use crate::menu::{self, Anchor, Entry};
use crate::shell::{self, eq_ic, AppWindow, Shell};
use crate::{push, taskbar, tile, Ev};

// Bottom plate at 38 DIP: 47 pitch, 61 high, 12 DIP end caps before
// the transparent pixels of each icon. Leave space below for running dots.
const PAD: f64 = 9.0;
const RADIUS: f64 = 26.0;
const PAD_X: f64 = 12.0;
fn slot_gap(edge: DockEdge) -> f64 {
    if edge.vertical() {
        0.175
    } else {
        0.24
    }
}
fn icon_pad(edge: DockEdge) -> f64 {
    if edge.vertical() {
        PAD
    } else {
        13.
    }
}
fn plate_radius(edge: DockEdge) -> f64 {
    if edge.vertical() {
        RADIUS
    } else {
        20.
    }
}
fn thickness(edge: DockEdge, size: f64) -> f64 {
    size + if edge.vertical() { PAD * 2. } else { 23. }
}

#[test]
fn bottom_geometry_at_reference_size() {
    let e = DockEdge::Bottom;
    let b = 38.;
    assert_eq!(b + (b * slot_gap(e)).floor(), 47.);
    assert_eq!(thickness(e, b), 61.);
    assert_eq!(crate::config::icon_cross(e, 61., icon_pad(e), b, 0.), 10.);
    assert_eq!(plate_radius(e), 20.);
}
const CB_APPBAR: u32 = WM_APP + 1;
const TIMER_REFRESH: usize = 1;
const TIMER_DISPLAY: usize = 2;
const TIMER_EDGE: usize = 3;
const TIMER_TOASTS: usize = 4;
const WM_TOASTS_READY: u32 = WM_APP + 815;
const WM_TRASH_READY: u32 = WM_APP + 816;
const TIMER_BACKDROP: usize = 5;
const TIMER_BACKDROP_RECHECK: usize = 6;
/// slideshows, Spotlight and live wallpapers change the desktop without telling anyone
const TIMER_WALLPAPER: usize = 7;
/// after a wallpaper change: look again while the new one fades in
const TIMER_WALLPAPER_SETTLE: usize = 8;
/// Christmas: a step of the brushed-off snow growing back
const TIMER_SNOW: usize = 9;
const TIMER_MUSIC: usize = 10;
const TIMER_WORKAREA: usize = 11;
const TIMER_REPAINT: usize = 12;
/// changes behind the plate (video, a window dragged) repaint at most this often; hover and magnify stay at full rate
const BACKDROP_FPS: f64 = 20.0;
const ABN_POSCHANGED: usize = 1;
const ABN_FULLSCREENAPP: usize = 2;
const HSHELL_FLASH: usize = 0x8006;
const SPI_SETDESKWALLPAPER: usize = 0x14;
const TRASH: &str = "shell:RecycleBinFolder";
const WM_MOUSELEAVE: u32 = 0x02A3;
const ATTENTION_HOP: f64 = 0.5;
const ATTENTION_CYCLE: f64 = 1.1;
const LAUNCH_PERIOD: f64 = 0.62;
/// seconds the pointer rests on an app with several windows before they fan out
const FAN_DWELL: f64 = 0.4;
/// Files held over a running app's icon this long bring its window up, to drop them into it (#34).
const SPRING_DWELL: f64 = 0.8;
/// how often the bottom edge is looked at while the dock is slid away, in ms
const EDGE_MS: u32 = 60;

/// the most running dots an app gets (one per window up to this)
const MAX_DOTS: usize = 3;
/// centre to centre of two running dots, DIPs
const DOT_STEP: f64 = 6.5;

// ------------------------------------------------------------------ window messages → events
// The window procedure only queues events; the main loop handles them. That keeps re-entrant calls
// (UpdateLayeredWindow, ShowWindow… send messages synchronously) away from the dock's state.

pub enum DockEv {
    Settings,
    Volume(i16),
    Wake,
    Down,
    CancelPress,
    Up,
    RightUp,
    /// the wheel button was let go: another window of the app under it
    MiddleUp,
    Refresh,
    DisplayChanged,
    DisplaySettled,
    Edge,
    Toasts,
    TrashReady,
    Wallpaper,
    WallpaperCheck,
    WallpaperSettle,
    WorkAreaChanged,
    WorkAreaSettled,
    Flash(isize),
    AppBar(usize),
    /// something behind the plate changed (true: windows moved; false: a window drew)
    Backdrop(bool),
    BackdropFirst,
    BackdropTick,
    BackdropReady, // the capture worker finished new strips
    /// look again shortly after windows changed: a window opening is still cloaked during its animation
    BackdropRecheck,
    /// files are being dragged over the dock (true) or left / were dropped (false)
    DragFiles(bool, bool),
    PinFiles(Vec<String>, i32, i32),
    /// files dropped at screen px (x, y)
    DropFiles(Vec<String>, i32, i32, bool),
    /// 预览点击携带展示时的进程身份，避免窗口句柄复用后激活错误进程。
    FanPick(isize, u32),
}

/// What the dock wants done by the app around it.
pub enum Act {
    Quit,
    Fullscreen,
    DockClick {
        front: HWND,
        wins: Vec<HWND>,
        active: bool,
    },
    /// minimize these windows (the genie animates `fg` into its icon first)
    Minimize {
        fg: HWND,
        wins: Vec<HWND>,
    },
    /// restore these minimized windows (back to front) and bring `front` forward
    Restore {
        front: HWND,
        minimized: Vec<HWND>,
    },
    OpenSettings,
    OpenLaunchpad,
    DockPanel {
        kind: crate::menubar::Extra,
        center_x: i32,
        top: i32,
    },
    RecallWeChat(crate::wechat::Session),
    RecallQQ(crate::qq::Session),
}

thread_local! {
    static TRACKING: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static PRIMARY_HWND: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static SHELLHOOK: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn fresh_used(layer: &Option<([u32; 6], Pixmap, i32, i32)>, key: &[u32; 6]) -> bool {
    layer.as_ref().is_some_and(|l| glass_matches(&l.0, key))
}

// The sum of overlapping lobes varies by about 0.09 logical px per slot.
// Compare both ends to the actual cached image, never the last request:
// small changes cannot accumulate and backdrop updates still invalidate it.
fn glass_matches(old: &[u32; 6], new: &[u32; 6]) -> bool {
    if old[4..] != new[4..] {
        return false;
    }
    (0..2).all(|axis| {
        let start = old[axis] as i32 as i64 - new[axis] as i32 as i64;
        let end = start + old[axis + 2] as i64 - new[axis + 2] as i64;
        start.abs() <= 3 && end.abs() <= 3
    })
}

#[test]
fn glass_reuses_only_subpixel_motion_against_the_original() {
    let key = [(-16i32) as u32, 80, 16000, 976, 99, 11];
    let mut next = key;
    next[0] += 2;
    next[2] -= 4;
    assert!(glass_matches(&key, &next));
    next[5] += 1;
    assert!(!glass_matches(&key, &next));
    next[5] = key[5];
    next[2] -= 2;
    assert!(!glass_matches(&key, &next));
    next[0] += 2;
    assert!(!glass_matches(&key, &next));
}

/// Quantize a glass-cache coordinate. `as u32` turns every negative into 0, so a left dock's slide
/// (the plate moves to negative x) reused one layer and the glass stayed while the icons left.
fn glass_key_px(v: f32) -> u32 {
    (v * 16.0).round() as i32 as u32
}

fn ev(h: HWND, e: DockEv) {
    push(Ev::Dock(h, e));
}

fn request_close(owner: HWND, wins: &[AppWindow]) {
    let mut rejected = false;
    for w in wins {
        if w.pid == 0 || shell::window_pid(w.hwnd) != w.pid {
            continue;
        }
        // Use the system menu close path. Never synthesize global Alt+F4
        // or terminate a process if the target refuses the request.
        if unsafe { PostMessageW(w.hwnd, WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) }.is_err() {
            rejected = true;
        }
    }
    if rejected {
        let msg =
            shell::wide(crate::i18n::t("Windows could not deliver the close request. Quit from the app instead."));
        unsafe {
            MessageBoxW(owner, PCWSTR(msg.as_ptr()), w!("Dock"), MB_OK | MB_ICONWARNING | MB_TOPMOST);
        }
    }
}

pub fn confirm_exit(owner: HWND) -> bool {
    let q = shell::wide(crate::i18n::t("Quit Dock and restore the Windows taskbar?"));
    unsafe {
        MessageBoxW(owner, PCWSTR(q.as_ptr()), w!("Dock"), MB_OKCANCEL | MB_ICONQUESTION | MB_TOPMOST | MB_DEFBUTTON2)
            == IDOK
    }
}

fn tab_app(exe: &str) -> bool {
    matches!(
        exe.rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase().as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "opera.exe"
            | "code.exe"
            | "code - insiders.exe"
            | "cursor.exe"
            | "trae.exe"
            | "trae cn.exe"
            | "windsurf.exe"
            | "notepad++.exe"
            | "sublime_text.exe"
            | "zed.exe"
    )
}

#[test]
fn tab_command_requires_known_executable() {
    assert!(tab_app(r"C:\Program Files\browser\CHROME.EXE"));
    assert!(tab_app("Code.exe"));
    assert!(!tab_app("fakechrome.exe"));
    assert!(!tab_app("explorer.exe"));
}

fn close_tab(h: HWND, pid: u32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    if pid == 0 || shell::window_pid(h) != pid || unsafe { IsHungAppWindow(h) }.as_bool() {
        return;
    }
    shell::activate(h);
    // Never send Ctrl+Shift+W (close the entire window) or type into
    // another application when foreground activation was refused.
    unsafe {
        if [VK_SHIFT, VK_MENU, VK_CONTROL, VK_LWIN, VK_RWIN].iter().any(|k| GetAsyncKeyState(k.0 as i32) < 0) {
            return;
        }
        if GetForegroundWindow() == h && shell::window_pid(h) == pid && !IsIconic(h).as_bool() {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
            };
            let stroke = |vk, up| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vk),
                        dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                        ..Default::default()
                    },
                },
            };
            let key = b'W' as u16;
            let sequence =
                [stroke(VK_CONTROL.0, false), stroke(key, false), stroke(key, true), stroke(VK_CONTROL.0, true)];
            SendInput(&sequence, std::mem::size_of::<INPUT>() as i32);
        }
    }
}

static CONFIRM_CLOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub fn set_close_confirmation(on: bool) {
    CONFIRM_CLOSE.store(on, std::sync::atomic::Ordering::Relaxed);
}
pub fn confirm_close_all(owner: HWND, app: &str, windows: usize) -> bool {
    if !CONFIRM_CLOSE.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    let q =
        crate::i18n::t("Close all {n} windows of {app}?").replace("{n}", &windows.to_string()).replace("{app}", app);
    let q = shell::wide(&q);
    unsafe {
        MessageBoxW(owner, PCWSTR(q.as_ptr()), w!("Dock"), MB_OKCANCEL | MB_ICONQUESTION | MB_TOPMOST | MB_DEFBUTTON2)
            == IDOK
    }
}

/// An app's windows are up above its icon: the picker's previews, or the fan of cards.
fn previews_open() -> bool {
    crate::picker::is_open() || crate::fan::is_open()
}

fn previews_hide() {
    crate::picker::hide();
    crate::fan::hide();
}

fn top_corner(r: windows::Win32::Foundation::RECT, p: POINT) -> Option<bool> {
    if !(r.top..r.top + 3).contains(&p.y) || !(r.left..r.right).contains(&p.x) {
        return None;
    }
    if p.x < r.left + 3 {
        Some(false)
    } else if p.x >= r.right - 3 {
        Some(true)
    } else {
        None
    }
}

#[test]
fn corners_respect_screen_boundaries() {
    let r = windows::Win32::Foundation::RECT { left: -1920, top: -200, right: 0, bottom: 880 };
    for (x, side) in [(-1921, None), (-1920, Some(false)), (-100, None), (-1, Some(true)), (0, None)] {
        assert_eq!(top_corner(r, POINT { x, y: -200 }), side);
        assert_eq!(top_corner(r, POINT { x, y: -197 }), None);
    }
}

fn shift_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        crate::widget_data::WM_WIDGET_DATA => ev(h, DockEv::Wake),
        WM_MOUSEMOVE => {
            if TRACKING.get() != h.0 as isize {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut t);
                TRACKING.set(h.0 as isize);
                crate::genie::dock_entered();
            }
            ev(h, DockEv::Wake);
        }
        WM_MOUSELEAVE => {
            if TRACKING.get() == h.0 as isize {
                TRACKING.set(0);
            }
            ev(h, DockEv::Wake);
        }
        m if m == WM_APP + 814 => ev(h, DockEv::Settings),
        WM_TOASTS_READY => ev(h, DockEv::Toasts),
        WM_TRASH_READY => ev(h, DockEv::TrashReady),
        WM_MOUSEWHEEL => ev(h, DockEv::Volume((w.0 >> 16) as i16)),
        WM_CAPTURECHANGED => ev(h, DockEv::CancelPress),
        WM_CANCELMODE => {
            ev(h, DockEv::CancelPress);
            return DefWindowProcW(h, msg, w, l);
        }
        WM_LBUTTONDOWN => ev(h, DockEv::Down),
        WM_LBUTTONUP => ev(h, DockEv::Up),
        WM_RBUTTONUP => ev(h, DockEv::RightUp),
        WM_MBUTTONUP => ev(h, DockEv::MiddleUp),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => match w.0 {
            TIMER_REFRESH => ev(h, DockEv::Refresh),
            TIMER_REPAINT => {
                let _ = KillTimer(h, TIMER_REPAINT);
                ev(h, DockEv::Wake);
            }
            TIMER_DISPLAY => ev(h, DockEv::DisplaySettled),
            TIMER_EDGE => ev(h, DockEv::Edge),
            TIMER_TOASTS => ev(h, DockEv::Toasts),
            TIMER_WALLPAPER => ev(h, DockEv::WallpaperCheck),
            TIMER_WORKAREA => {
                let _ = KillTimer(h, TIMER_WORKAREA);
                ev(h, DockEv::WorkAreaSettled);
            }
            TIMER_WALLPAPER_SETTLE => ev(h, DockEv::WallpaperSettle),
            TIMER_SNOW | TIMER_MUSIC => ev(h, DockEv::Wake),
            TIMER_BACKDROP_RECHECK => {
                let _ = KillTimer(h, TIMER_BACKDROP_RECHECK);
                ev(h, DockEv::BackdropRecheck);
            }
            TIMER_BACKDROP => {
                let _ = KillTimer(h, TIMER_BACKDROP);
                ev(h, DockEv::BackdropTick);
            }
            _ => {}
        },
        WM_DISPLAYCHANGE => ev(h, DockEv::DisplayChanged),
        WM_POWERBROADCAST if matches!(w.0, 7 | 18) => {
            ev(h, DockEv::DisplayChanged);
            return LRESULT(1);
        }
        // we size the window ourselves on every frame; don't let Windows apply its suggested rect
        WM_DPICHANGED => {
            ev(h, DockEv::DisplayChanged);
            return LRESULT(0);
        }
        WM_SETTINGCHANGE if w.0 == SPI_SETDESKWALLPAPER => ev(h, DockEv::Wallpaper),
        WM_SETTINGCHANGE if w.0 == SPI_SETWORKAREA.0 as usize => ev(h, DockEv::WorkAreaChanged),
        CB_APPBAR => ev(h, DockEv::AppBar(w.0)),
        crate::backdrop::WM_BACKDROP if w.0 == 3 => ev(h, DockEv::BackdropFirst),
        crate::backdrop::WM_BACKDROP if w.0 == 2 => ev(h, DockEv::BackdropReady),
        crate::backdrop::WM_BACKDROP => ev(h, DockEv::Backdrop(w.0 == 1)),
        crate::fan::WM_FAN_PICK => ev(h, DockEv::FanPick(w.0 as isize, l.0 as u32)),
        // the window picker closed a window: look at the windows again now, not at the next refresh
        crate::picker::WM_DOCK_REFRESH => ev(h, DockEv::Refresh),
        // the session is ending and we may not get another chance: put the taskbar back now
        WM_ENDSESSION if w.0 != 0 => {
            taskbar::restore(false);
            crate::genie::restore_system_animation();
        }
        WM_DESTROY => {
            crate::widget_data::dock_listen(h, false);
            crate::snow::dock_rim(h, None, None);
            if PRIMARY_HWND.get() == h.0 as isize {
                PostQuitMessage(0);
            }
        }
        // HSHELL_FLASH: an app flashes its taskbar button (FlashWindowEx) asking for attention. It is
        // HSHELL_REDRAW (6, the title changed) plus the high bit, so compare it whole: masked, every title change
        // of a window in the background bounced its icon (a terminal with a spinner in its title: forever).
        m if m != 0 && m == SHELLHOOK.get() => {
            if w.0 == HSHELL_FLASH {
                ev(h, DockEv::Flash(l.0));
            }
        }
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}

pub(crate) fn try_create_window() -> windows::core::Result<HWND> {
    use crate::platform::window::{layered, LayerKind};
    // SAFETY: 类名、标题和窗口过程均为静态，窗口过程在初始化期间只投递事件。
    unsafe { layered(w!("MacDockRs"), w!("Dock"), Some(wndproc), LayerKind::Pointer) }
}

#[cfg(test)]
pub(crate) fn create_window() -> HWND {
    try_create_window().expect("MacDockRs test host")
}

// ------------------------------------------------------------------ dock items

// One reusable sample per item. Keep the same area filter across the entire
// hover wave, including fractional translations when size returns to 1x.
struct IconSample {
    source: std::rc::Weak<Pixmap>,
    key: (i32, i32, i32),
    pixels: Pixmap,
}

impl IconSample {
    fn draw(
        cache: &mut Option<Self>,
        dst: &mut tiny_skia::PixmapMut,
        src: &Rc<Pixmap>,
        x: f32,
        y: f32,
        size: f32,
    ) -> bool {
        let n = src.width();
        if n != src.height() || n > 192 || size < 4. || size > n as f32 + 0.01 {
            return false;
        }
        // Quantize only the cache key; the sampled footprint is subpixel.
        let (qx, qy) = ((x * 64.).round() as i32, (y * 64.).round() as i32);
        let key = (qx.rem_euclid(64), qy.rem_euclid(64), (size.min(n as f32) * 64.).round() as i32);
        // Allocate for the actual output footprint, with spare room for fractional edges.
        // Grow in buckets during hover and keep the source image at its native resolution.
        let needed = (key.2 as u32).div_ceil(64) + 1;
        let side = needed.next_multiple_of(16).min(n + 1);
        if cache.as_ref().is_none_or(|c| c.pixels.width() < needed) {
            let Some(pixels) = Pixmap::new(side, side) else { return false };
            *cache = Some(Self { source: std::rc::Weak::new(), key, pixels });
        }
        let Some(c) = cache.as_mut() else { return false };
        if c.source.as_ptr() != Rc::as_ptr(src) || c.key != key {
            gfx::sample_icon(src, &mut c.pixels, key.0 as f32 / 64., key.1 as f32 / 64., key.2 as f32 / 64.);
            c.key = key;
            c.source = Rc::downgrade(src);
        }
        gfx::blit_over(dst, &c.pixels, qx.div_euclid(64), qy.div_euclid(64));
        true
    }
}

struct Item {
    key: String,
    name: String,
    launch: Option<String>,
    aumid: Option<String>,
    profile_directory: Option<String>,
    exe: Option<String>,
    trash: bool,
    stack: bool,     // the Downloads stack
    batteries: bool, // the wireless batteries tile (wireless.rs)
    /// a pinned folder (Documents): a click opens it in Explorer; it has no windows of its own
    folder: bool,
    /// width in icon widths: 1 for an icon, more for a dock widget (which does not magnify)
    wide: f64,
    sep_before: bool, // a divider goes before this item
    icon: Option<Rc<Pixmap>>,
    sample: Option<IconSample>,
    wins: Vec<AppWindow>,
    /// the app's windows in the order they turned up, which stays put (wins is by z-order and reshuffles with
    /// every focus change): what a click steps through and the order the picker shows them in
    ring: Vec<isize>,
    // animation state, DIPs
    scale: f64,
    scale_velocity: f64,
    presence_velocity: f64,
    shift_velocity: f64,
    displaced: bool,
    slot_x: f64,
    presence: f64,
    leaving: bool,
    x: f64,
    size: f64,
    bounce_t: f64,
    launching: bool,
    launch_started: Instant,
    wins_at_launch: usize,
    attention: bool,
    attention_bounce: bool,
    attention_started: Instant,
    /// the last flash of this app's request; a flash soon after its bounces ended is the same request
    attention_last: Option<Instant>,
    attention_pending: bool,
    last_badge: Option<(u32, i64)>,
    dot: f64,
    /// how many running dots are drawn, eased towards the window count (1.0 ..= MAX_DOTS)
    dots: f64,
    /// the running dot is drawn dark: the glass right under it is light
    dot_dark: bool,
    badge: u32,
    badge_text: Option<(u32, Pixmap)>,
}

impl Item {
    // Repeated FlashWindowEx timer pulses alone do not distinguish messages.
    // A rising unread count or a newer toast is a separate, stronger signal.
    fn alert(&mut self, now: Instant, new_message: bool, reduce: bool) -> bool {
        let previous = self.attention_last.replace(now);
        if !new_message
            && (self.attention
                || previous.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(1800)))
        {
            return false;
        }
        self.attention_pending = true;
        self.attention_started = now;
        self.attention = !reduce;
        true
    }

    fn new_unread(&mut self, title_count: u32, latest: i64) -> bool {
        // The first notification poll is asynchronous. Do not replay older
        // Action Center history, even if it arrives after the window list.
        let Some((count, at)) = self.last_badge else {
            self.last_badge = Some((title_count, latest.max(badges::now_filetime())));
            return false;
        };
        self.last_badge = Some((title_count, at.max(latest)));
        title_count > count || latest > at
    }

    fn acknowledge(&mut self) {
        self.attention = false;
        self.attention_pending = false;
        self.attention_last = None;
    }

    fn new(key: String, name: String, icon: Option<Rc<Pixmap>>, presence: f64) -> Item {
        Item {
            key,
            name,
            launch: None,
            aumid: None,
            profile_directory: None,
            exe: None,
            trash: false,
            stack: false,
            batteries: false,
            folder: false,
            wide: 1.0,
            sep_before: false,
            icon,
            sample: None,
            wins: Vec::new(),
            ring: Vec::new(),
            scale: 1.0,
            scale_velocity: 0.,
            presence_velocity: 0.,
            shift_velocity: 0.,
            displaced: false,
            slot_x: 0.,
            presence,
            leaving: false,
            x: 0.0,
            size: 0.0,
            bounce_t: 0.0,
            launching: false,
            launch_started: Instant::now(),
            wins_at_launch: 0,
            attention: false,
            attention_bounce: false,
            attention_started: Instant::now(),
            attention_last: None,
            attention_pending: false,
            last_badge: None,
            dot: 0.0,
            dots: 1.0,
            dot_dark: false,
            badge: 0,
            badge_text: None,
        }
    }

    /// A real app (not the Trash, a stack, the batteries tile or the Apps item).
    fn is_app(&self) -> bool {
        !self.trash && !self.stack && !self.batteries && self.launch.as_deref() != Some(APPS_ITEM)
    }

    fn running(&self) -> bool {
        !self.wins.is_empty()
    }

    fn reorderable(&self) -> bool {
        !self.leaving && (self.pinned() || (self.key.starts_with("run:") && self.running()))
    }

    fn pinned(&self) -> bool {
        self.key.starts_with("pin:")
    }

    fn match_score(&self, w: &AppWindow) -> Option<u8> {
        let same_exe = self.exe.as_deref().zip(w.exe.as_deref()).is_some_and(|(a, b)| eq_ic(a, b) || launcher_of(a, b));
        if let Some(profile) = &self.profile_directory {
            if !same_exe {
                return None;
            }
            if let Some(actual) = &w.profile_directory {
                return eq_ic(profile, actual).then_some(4);
            }
            // Chromium also uses normalized profile directory names in window AppIDs.
            if let Some((_, suffix)) = w.window_aumid.as_deref().and_then(|s| s.rsplit_once('.')) {
                if eq_ic(&profile.replace(' ', ""), suffix) {
                    return Some(4);
                }
            }
        }
        if let Some(pin) = &self.aumid {
            if w.window_aumid.as_deref().is_some_and(|id| eq_ic(pin, id)) {
                return Some(3);
            }
            if w.window_aumid.is_none() && w.aumid.as_deref().is_some_and(|id| eq_ic(pin, id)) {
                return Some(2);
            }
        }
        if self.profile_directory.is_some() && (w.window_aumid.is_some() || w.profile_directory.is_some()) {
            return None;
        }
        if same_exe {
            return Some(1);
        }
        None
    }
}

/// The Apps icon, drawn: nine coloured squares on a light tile, the way macOS 26 draws it. A full square at
/// 256 px, which `tile::make` shapes and shadows like every other icon.
fn apps_icon() -> Option<Pixmap> {
    let n = 256.0;
    let mut pm = Pixmap::new(256, 256)?;
    let mut bg = Paint::default();
    bg.shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, n),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(0xFD, 0xFD, 0xFE, 255)),
            GradientStop::new(1.0, Color::from_rgba8(0xD6, 0xDA, 0xE2, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    pm.fill_rect(Rect::from_xywh(0.0, 0.0, n, n)?, &bg, Transform::identity(), None);
    const COLOURS: [(u8, u8, u8); 9] = [
        (0xFF, 0x45, 0x3A),
        (0xFF, 0x9F, 0x0A),
        (0xFF, 0xD6, 0x0A),
        (0x30, 0xD1, 0x58),
        (0x40, 0xC8, 0xE0),
        (0x0A, 0x84, 0xFF),
        (0x5E, 0x5C, 0xE6),
        (0xBF, 0x5A, 0xF2),
        (0xFF, 0x37, 0x5F),
    ];
    let (size, gap) = (50.0, 17.0);
    let start = (n - (3.0 * size + 2.0 * gap)) / 2.0;
    for (k, &(r, g, b)) in COLOURS.iter().enumerate() {
        let (x, y) = (start + (k % 3) as f32 * (size + gap), start + (k / 3) as f32 * (size + gap));
        let Some(path) = gfx::rrect(x, y, size, size, 14.0) else { continue };
        let mut p = Paint::default();
        p.anti_alias = true;
        // a little lighter at the top, like a lit glass chip (pixels are BGRA here, as Windows hands icons over)
        let lift = |c: u8| c.saturating_add(((255 - c) as f32 * 0.22) as u8);
        p.shader = LinearGradient::new(
            Point::from_xy(0.0, y),
            Point::from_xy(0.0, y + size),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(lift(b), lift(g), lift(r), 255)),
                GradientStop::new(1.0, Color::from_rgba8(b, g, r, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )?;
        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
    Some(pm)
}

/// Squirrel apps are pinned through …\App\Update.exe while their windows belong to …\App\app-1.2.3\App.exe:
/// the launcher's folder owns everything below it (same rule as DockItem.LauncherOf).
fn best_pinned_match(items: &[Item], w: &AppWindow) -> Option<usize> {
    let (mut high, mut owner) = (0, None);
    for (i, it) in items.iter().enumerate().filter(|(_, it)| it.pinned()) {
        if let Some(score) = it.match_score(w) {
            if score > high {
                high = score;
                owner = Some(i);
            } else if score == high {
                owner = None;
            }
        }
    }
    owner
}

pub(crate) fn running_identity(w: &AppWindow) -> String {
    if let Some(profile) = &w.profile_directory {
        let app = w.aumid.as_deref().or(w.exe.as_deref()).unwrap_or("unknown");
        return format!("{}#profile:{}", app, profile).to_lowercase();
    }
    w.aumid.clone().or(w.exe.clone()).unwrap_or_else(|| w.pid.to_string()).to_lowercase()
}

fn launcher_of(pinned: &str, running: &str) -> bool {
    let p = std::path::Path::new(pinned);
    let (Some(dir), Some(file)) = (p.parent(), p.file_name()) else { return false };
    let prefix = format!("{}\\", dir.to_string_lossy());
    if running.len() <= prefix.len()
        || !running.is_char_boundary(prefix.len())
        || !eq_ic(&running[..prefix.len()], &prefix)
    {
        return false;
    }
    let file = file.to_string_lossy();
    let run_file =
        std::path::Path::new(running).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    eq_ic(&file, "Update.exe") || eq_ic(&file, &run_file)
}

mod window_cycle;
use window_cycle::{next_in_ring, update_ring};

mod motion;
use motion::{approach, focus_offset, follow_wave, launch_height, spring_slot, track_center, wave};

mod icon_cache;
pub(crate) use icon_cache::release_unused_icons;

use crate::gfx::glide;

/// Primary screen size in DIPs and its scale. Read fresh each time: monitors come and go.
pub fn primary_screen() -> (f64, f64, f64) {
    Display::primary().dimensions()
}

fn now_secs(t: Instant, base: Instant) -> f64 {
    t.saturating_duration_since(base).as_secs_f64()
}

// ------------------------------------------------------------------ the dock

type EdgeCapture = fn(i32, i32, u32, u32) -> Option<Pixmap>;

pub struct Dock {
    pub hwnd: HWND,
    #[cfg(test)]
    test_cursor: Option<POINT>,
    pub cfg: Config,
    pub display: Display,
    profile: Profile,
    library_launch: Option<(String, Instant)>,
    pub config_dirty: bool,
    shell: Shell,
    pub dpi: f64,
    screen_w: f64,
    screen_h: f64,
    fit_b: f64,
    win_w: f64,
    win_h: f64,
    items: Vec<Item>,
    icons: HashMap<String, (String, Option<Rc<Pixmap>>)>, // name + icon per item key, kept across app restarts
    surface: Option<Surface>,
    retry_paint: Option<Instant>,
    parked: bool,
    drawn: Vec<u64>, // everything the last rendered frame depended on; same again = skip the frame
    frost: Option<Pixmap>,
    glass: Option<Pixmap>, // just the wallpaper band behind this edge
    glass_map: (f32, f32, f32, f32),
    system_dark: bool,
    wall_settle: u8,                             // looks left while a new wallpaper fades in
    wall_sig: (u64, u8), // gfx::wallpaper_sig at the last desktop render, and quiet checks since then
    backdrop: Option<crate::backdrop::Backdrop>, // live captures of the windows behind the plate
    backdrop_gen: u64,
    bd_due: (bool, bool), // backdrop events waiting for the next allowed repaint: (frames, layout)
    bd_last: f64,
    bd_timer: bool,
    bd_seed_until: Option<Instant>, // one blurred edge sample until the first live crop
    wall_strip: Option<(windows::Win32::Foundation::RECT, usize, Pixmap)>, // the wallpaper under the plate, scaled once
    over: Option<Pixmap>,           // icons, rim, labels: everything drawn over the glass
    glass_layer: Option<([u32; 6], Pixmap, i32, i32)>, // the finished glass, kept while the plate and what is behind stay put
    behind: Option<(windows::Win32::Foundation::RECT, u64, usize, Pixmap)>, // the composed backdrop, kept while nothing behind changes
    label: Option<(String, Pixmap)>,
    label_alpha: f64,
    menu_up: bool, // a dock menu is open: no hover label over it
    pin_drag: bool,
    pin_space: f64,
    pin_velocity: f64,
    drag_files: bool, // files are dragged over the dock: publish drop zones
    label_at: (f64, f64, f64, f64),
    hovered: Option<usize>,
    plate_left: f64,
    focus_shift: f64,
    focus_velocity: f64,
    sweep_from: Option<f64>,
    tracking_time: f64,
    label_hold: f64,
    glint: Option<f64>,
    glint_velocity: f64,
    glint_power: f64,
    corner: Option<(bool, Instant, bool)>,
    plate_w: f64,
    seps: Vec<f64>,
    groups: groups::Groups,
    running_now: HashMap<String, serde_json::Value>, // unpinned apps running at the last refresh
    clock: Instant,
    last_t: f64,
    last_paint: Instant,
    pub awake: bool,
    /// the window is off screen and nothing is drawn: a full-screen app is in front and the dock is not peeking
    hidden: bool,

    maximized: bool,
    yielding: bool,
    fullscreen: bool,

    sig: String,
    refreshes: u32,
    appbar: bool,
    reserved: Option<windows::Win32::Foundation::RECT>,
    // auto-hide
    hide: f64,
    peek_until: Instant,
    last_near: Instant,
    last_cross: Option<f64>,
    // press / drag
    control_press: Option<controls::Button>,
    control_hover: Option<controls::Button>,
    panels: controls::Panels,
    pressed: Option<String>,
    drag_origin: Option<usize>,
    press_pt: (f64, f64),
    dragging: bool,
    drag_out: bool,
    drag_x: f64,
    // the last foreground window that isn't ours
    pub last_app: HWND,
    // badges
    seen: Option<Rc<std::cell::RefCell<badges::Seen>>>,
    /// icon size / magnification / tiles changed while a slider was dragged: cut the icons again on release
    look_pending: bool,
    toasts: Arc<Vec<(String, i64)>>,
    /// the item the pointer rests on, since when, and whether its window fan was opened this time
    fan_hover: Option<(String, Instant, bool)>,
    /// files dragged over a running app's icon: which app, since when, and whether its window came up already
    spring: Option<(String, Instant, bool)>,
    /// Christmas: the snow lying on the plate, brushed off by the pointer
    snow: crate::dock_snow::Pile,
    /// the device list generation, icon px, and whether the tile was the side-dock square
    batt_drawn: (u64, u32, bool),
    /// The Trash and Downloads tiles as the shell worker last resolved them (see shell_tiles), and its generation.
    tiles_seen: u64,
    dl_dir: Option<String>,
    dl_icon: Option<Rc<Pixmap>>,
    trash_icon: Option<Rc<Pixmap>>,
    trash_click: recycle::TrashClick,
}

mod profile;
use profile::Profile;
#[test]
#[ignore = "isolated native Dock without an app bar"]
fn side_dock_preview() {
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
    let h = create_window();
    let mut cfg = Config::default();
    cfg.auto_hide = true;
    cfg.live_glass = false;
    cfg.window_fan = false;
    cfg.precipitation = "off".into();
    cfg.dock_status = true;
    cfg.menu_bar = false;
    let mut d = Dock::new(h, cfg, Display::primary());
    for name in ["notepad", "mspaint", "cmd", "regedit", "taskmgr"] {
        let path = format!("{}\\System32\\{name}.exe", std::env::var("WINDIR").unwrap());
        if std::path::Path::new(&path).exists() {
            let item = d.pinned_item(&path);
            d.items.push(item);
        }
    }
    assert!(d.items.len() >= 3);
    for pos in ["left", "right", "bottom"] {
        let old = d.cfg.clone();
        d.cfg.dock_position = pos.into();
        d.settings_changed(&old, true);
        d.fit_window();
        d.hide = 0.;
        d.peek(2.);
        let p = match pos {
            "left" => (25., d.win_h / 2.),
            "right" => (d.win_w - 25., d.win_h / 2.),
            _ => (d.win_w / 2., d.win_h - 25.),
        };
        for _ in 0..24 {
            d.last_t = d.clock.elapsed().as_secs_f64() - 0.016;
            d.frame_at(p);
        }
        let (x, y, w, t) = d.plate_box();
        assert_eq!(t > w, pos != "bottom");
        assert_eq!(d.stage_inset().is_some(), pos == "left");
        assert!(x >= -1. && y >= -1. && x + w <= d.win_w + 1. && y + t <= d.win_h + 1.);
        use crate::genie::Pour;
        assert!(matches!((pos, d.pour()), ("left", Pour::Left) | ("right", Pour::Right) | ("bottom", Pour::Down)));
        let sf = d.surface.as_mut().unwrap();
        assert!(gfx::save_png(&format!("target/edge-{pos}.png"), sf.w, sf.h, sf.bytes()));
    }
    d.panels.sync(h, false);
    unsafe {
        let _ = DestroyWindow(h);
    }
}

#[test]
#[ignore = "render an isolated native Dock without registering an app bar"]
fn feedback_preview() {
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
    let mut cfg = Config::default();
    cfg.menu_bar = false;
    cfg.dock_status = true;
    cfg.live_glass = false;
    cfg.window_fan = false;
    cfg.auto_hide = false;
    cfg.precipitation = "off".into();
    let h = create_window();
    let mut d = Dock::new(h, cfg, Display::primary());
    d.screen_w = 1440.;
    d.dpi = 1.25;
    for name in ["explorer", "notepad", "mspaint", "cmd", "regedit", "taskmgr"] {
        let p = format!("{}\\System32\\{name}.exe", std::env::var("WINDIR").unwrap());
        let path = if name == "explorer" { format!("{}\\explorer.exe", std::env::var("WINDIR").unwrap()) } else { p };
        if !std::path::Path::new(&path).exists() {
            continue;
        }
        let item = d.pinned_item(&path);
        d.items.push(item);
    }
    assert!(d.items.len() >= 4);
    d.fit_window();
    d.panels.update_status();
    let p = (d.win_w / 2., d.win_h - 25.);
    let mut original = 0.;
    for (n, on) in [false, true, false].into_iter().enumerate() {
        d.handle(DockEv::DragFiles(on, on));
        for _ in 0..32 {
            d.last_t = d.clock.elapsed().as_secs_f64() - 0.016;
            d.frame_at(p);
        }
        if n == 0 {
            original = d.plate_w;
        }
        if n == 1 {
            assert!(d.plate_w > original + 10. && !d.seps.is_empty());
        }
        if n == 2 {
            assert!((d.plate_w - original).abs() < 1.0);
        }
        let sf = d.surface.as_mut().unwrap();
        assert!(gfx::save_png(&format!("target/drag-{n}.png"), sf.w, sf.h, sf.bytes()));
    }
    d.panels.sync(h, false);
    unsafe {
        let _ = DestroyWindow(h);
    }
}

#[test]
#[ignore]
fn profile_pair_live() {
    let a = Display::primary();
    let b = crate::display::secondary()[0];
    assert_ne!(Profile::key(a), Profile::key(b));
    let before = Profile::load(a);
    let saved = Profile::load(b);
    let p = Profile { local: true, ..Default::default() };
    assert!(p.save(b));
    assert_eq!(Profile::load(b), p);
    assert_eq!(Profile::load(a), before);
    assert!(saved.save(b));
}

impl Dock {
    pub fn new(hwnd: HWND, cfg: Config, display: Display) -> Dock {
        // 侧边 Dock 可能在物理副屏上。布局广播与退出消息始终由同一主窗口处理。
        let owns_layout = claim_layout(hwnd, display.primary);
        let (screen_w, screen_h, dpi) = display.dimensions();
        let now = Instant::now();
        Dock {
            #[cfg(test)]
            test_cursor: None,
            hwnd,
            cfg,
            display,
            profile: Profile::load(display),
            library_launch: None,
            config_dirty: false,
            shell: Shell::default(),
            dpi,
            screen_w,
            screen_h,
            fit_b: f64::MAX,
            win_w: 1.0,
            win_h: 1.0,
            items: Vec::new(),
            icons: HashMap::new(),
            surface: None,
            retry_paint: None,
            parked: false,
            drawn: Vec::new(),
            frost: None,
            glass: None,
            glass_map: (1., 1., 0., 0.),
            system_dark: crate::sysctl::system_dark(),
            wall_settle: 0,
            wall_sig: (0, 0),
            backdrop: crate::backdrop::Backdrop::new(hwnd, owns_layout),
            backdrop_gen: 0,
            bd_due: (false, false),
            bd_last: 0.0,
            bd_timer: false,
            bd_seed_until: None,
            behind: None,
            glass_layer: None,
            over: None,
            wall_strip: None,
            label: None,
            label_alpha: 0.0,
            menu_up: false,
            pin_drag: false,
            pin_space: 0.,
            pin_velocity: 0.,
            drag_files: false,
            label_at: (0.0, 0.0, 0.0, 0.0),
            hovered: None,
            plate_left: 0.0,
            focus_shift: 0.0,
            focus_velocity: 0.,
            sweep_from: None,
            tracking_time: 0.,
            label_hold: 0.,
            glint: None,
            glint_velocity: 0.,
            glint_power: 0.,
            corner: None,
            plate_w: 0.0,
            seps: Vec::new(),
            groups: Default::default(),
            running_now: HashMap::new(),
            clock: now,
            last_t: 0.0,
            last_paint: now,
            awake: false,
            hidden: false,
            maximized: false,
            yielding: false,
            fullscreen: false,
            sig: String::new(),
            refreshes: 0,
            appbar: false,
            reserved: None,
            hide: 0.0,
            peek_until: now,
            last_near: now,
            last_cross: None,
            control_press: None,
            control_hover: None,
            panels: Default::default(),
            pressed: None,
            drag_origin: None,
            press_pt: (0.0, 0.0),
            dragging: false,
            drag_out: false,
            drag_x: 0.0,
            last_app: unsafe { GetForegroundWindow() },
            seen: None,
            toasts: Arc::default(),
            look_pending: false,
            fan_hover: None,
            spring: None,
            snow: crate::dock_snow::Pile::new(),
            batt_drawn: (u64::MAX, 0, false),
            tiles_seen: 0,
            dl_dir: None,
            dl_icon: None,
            trash_icon: None,
            trash_click: Default::default(),
        }
    }

    pub fn start(&mut self) {
        self.load_frost();
        if self.show_status() {
            self.panels.update_status();
        }
        if self.cfg.badges {
            self.seen = Some(badges::Seen::load());
        }
        self.refresh(true);
        unsafe {
            SetTimer(self.hwnd, TIMER_REFRESH, 700, None);
            if self.main_dock() {
                SetTimer(self.hwnd, TIMER_WALLPAPER, 5_000, None);
            }
            self.sync_edge_timer();
            if self.cfg.badges && self.main_dock() {
                SetTimer(self.hwnd, TIMER_TOASTS, 3000, None);
            }
            let m = RegisterWindowMessageW(w!("SHELLHOOK"));
            SHELLHOOK.set(m);
            let _ = RegisterShellHookWindow(self.hwnd);
        }
        if self.cfg.dock_hidden {
            self.conceal();
            return;
        }
        self.wake();
        self.frame();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        if !self.cfg.auto_hide {
            self.reserve();
        }
    }

    pub fn shutdown(&mut self) {
        self.unreserve();
        unsafe {
            let _ = DeregisterShellHookWindow(self.hwnd);
        }
    }

    pub fn wake(&mut self) {
        if self.hidden || self.cfg.dock_hidden {
            return;
        }
        if !self.awake {
            self.awake = true;
            self.last_t = self.clock.elapsed().as_secs_f64();
        }
    }
}

mod shell_tiles;
use shell_tiles::{shell_tiles, shell_tiles_stale};

/// Whether the running dot centred at (cx, cy) should be dark, from the glass under it in a BGRA premultiplied
/// buffer w x h (a 3-row band 2r+1 wide). None where nothing opaque is under it. ~0.49 is where both dots stand
/// out equally; the gap around it (was_dark) keeps a dot from flickering over a moving backdrop.
fn dot_dark_on(px: &[u8], w: i32, h: i32, cx: i32, cy: i32, r: i32, was_dark: bool) -> Option<bool> {
    let (mut sum, mut n) = (0.0, 0);
    for y in (cy - 1).max(0)..=(cy + 1).min(h - 1) {
        for x in (cx - r).max(0)..=(cx + r).min(w - 1) {
            let i = (y * w + x) as usize * 4;
            let a = px[i + 3] as f64;
            if a >= 128.0 {
                sum += (0.0722 * px[i] as f64 + 0.7152 * px[i + 1] as f64 + 0.2126 * px[i + 2] as f64) / a;
                n += 1;
            }
        }
    }
    let l = (n > 0).then(|| sum / n as f64)?;
    Some(if was_dark { l > 0.45 } else { l > 0.53 })
}

#[cfg(test)]
mod glass_key_tests {
    use super::glass_key_px;

    #[test]
    fn a_left_slide_does_not_share_one_glass_key() {
        // past the left edge these used to all become 0, and the plate stopped
        assert_eq!((-12.0f32 * 16.0).round() as u32, 0);
        assert_ne!(glass_key_px(0.0), glass_key_px(-0.5));
        assert_ne!(glass_key_px(-0.5), glass_key_px(-12.0));
    }
}

#[cfg(test)]
#[test]
fn close_request_targets_only_selected_window() {
    unsafe {
        let make = || {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Dock close test"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                HWND::default(),
                HMENU::default(),
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap()
        };
        let h = make();
        let other = make();
        let mut win = AppWindow {
            hwnd: h,
            pid: 0,
            exe: None,
            aumid: None,
            window_aumid: None,
            profile_directory: None,
            relaunch: None,
            title: String::new(),
        };
        let mut msg = MSG::default();
        request_close(HWND::default(), std::slice::from_ref(&win));
        assert!(!PeekMessageW(&mut msg, h, WM_SYSCOMMAND, WM_SYSCOMMAND, PM_REMOVE).as_bool());
        win.pid = std::process::id();
        request_close(HWND::default(), &[win]);
        assert!(PeekMessageW(&mut msg, h, WM_SYSCOMMAND, WM_SYSCOMMAND, PM_REMOVE).as_bool());
        DispatchMessageW(&msg);
        assert!(!IsWindow(h).as_bool());
        assert!(IsWindow(other).as_bool());
        let _ = DestroyWindow(other);
    }
}

#[cfg(test)]
mod dot_tests {
    #[test]
    fn running_dot_follows_the_glass_under_it() {
        let (w, h) = (40, 10);
        let fill = |b: u8, g: u8, r: u8, a: u8| (0..w * h).flat_map(|_| [b, g, r, a]).collect::<Vec<u8>>();
        let dark = |px: &[u8], was| super::dot_dark_on(px, w, h, 20, 5, 3, was);
        // light glass (issue #8: a pale wallpaper) gets the dark dot, dark glass the light one
        assert_eq!(dark(&fill(235, 235, 235, 255), false), Some(true));
        assert_eq!(dark(&fill(30, 30, 30, 255), true), Some(false));
        // premultiplied: half-transparent white still reads as white
        assert_eq!(dark(&fill(128, 128, 128, 128), false), Some(true));
        // green weighs most (BGRA): bright green is light, bright blue is not
        assert_eq!(dark(&fill(0, 220, 0, 255), false), Some(true));
        assert_eq!(dark(&fill(220, 0, 0, 255), false), Some(false));
        // mid grey near the switch point keeps whatever it was
        assert_eq!(dark(&fill(126, 126, 126, 255), true), Some(true));
        assert_eq!(dark(&fill(126, 126, 126, 255), false), Some(false));
        // nothing opaque under it: no opinion
        assert_eq!(dark(&fill(0, 0, 0, 0), false), None);
    }
}

#[cfg(test)]
mod display_tests;

#[cfg(test)]
mod item_identity_tests;

/// Post the wallpaper-changed broadcast to MacDock's other windows (not `me`).
fn tell_wallpaper_changed(me: HWND) {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
        let me = HWND(l.0 as *mut _);
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if h != me && pid == windows::Win32::System::Threading::GetCurrentProcessId() {
            let _ = PostMessageW(h, WM_SETTINGCHANGE, WPARAM(SPI_SETDESKWALLPAPER), LPARAM(0));
        }
        true.into()
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(me.0 as isize));
    }
}

#[cfg(test)]
mod apps_icon_tests {
    /// The drawn Apps icon as the dock shows it: target/apps_icon.png
    #[test]
    #[ignore]
    fn apps_icon_snapshot() {
        let t = crate::tile::make(&super::apps_icon().unwrap(), 128).unwrap();
        let path = format!(r"{}\target\apps_icon.png", env!("CARGO_MANIFEST_DIR"));
        assert!(crate::gfx::save_png(&path, t.width(), t.height(), t.data()));
    }
}

#[test]
fn periodic_flash_is_not_a_new_message_but_a_new_unread_is() {
    let mut item = Item::new("sample".into(), "Sample".into(), None, 1.);
    let t = Instant::now();
    assert!(item.alert(t, false, false));
    for second in 1..=10 {
        if second == 6 {
            item.attention = false;
        }
        assert!(!item.alert(t + Duration::from_secs(second), false, false));
    }
    assert!(item.attention_pending);
    assert!(item.alert(t + Duration::from_millis(10100), true, false));
    assert!(item.attention);
    item.attention = false;
    assert!(item.alert(t + Duration::from_secs(13), false, false));
    item.acknowledge();
    assert!(!item.attention && !item.attention_pending);
    assert!(item.alert(t + Duration::from_secs(14), false, true));
    assert!(!item.attention && item.attention_pending);
}

fn claim_layout(hwnd: HWND, primary: bool) -> bool {
    let id = hwnd.0 as isize;
    if id == 0 {
        return false;
    }
    if primary || PRIMARY_HWND.get() == 0 {
        PRIMARY_HWND.set(id);
    }
    PRIMARY_HWND.get() == id
}

#[test]
fn layout_owner_follows_the_dock_even_on_a_secondary_edge() {
    let saved = PRIMARY_HWND.replace(0);
    let side = HWND(1 as _);
    assert!(!claim_layout(HWND::default(), true));
    assert!(claim_layout(side, false));
    assert!(!claim_layout(HWND(2 as _), false));
    assert_eq!(PRIMARY_HWND.get(), 1);
    PRIMARY_HWND.set(saved);
}

#[test]
fn newer_toast_counts_even_with_the_same_total() {
    let mut item = Item::new("sample".into(), "Sample".into(), None, 1.);
    assert!(!item.new_unread(2, 0));
    let baseline = item.last_badge.unwrap().1;
    assert!(!item.new_unread(2, baseline - 100));
    assert!(item.new_unread(2, baseline + 1));
    assert!(!item.new_unread(2, baseline + 1));
    assert!(item.new_unread(2, baseline + 2));
    // Clearing or a temporary loss of the notification feed must not cause replay.
    assert!(!item.new_unread(0, 0));
    assert!(!item.new_unread(0, baseline + 2));
    assert!(item.new_unread(1, 0));
    assert!(!item.new_unread(1, 0));
}
