//! Click-through precipitation in the menu strip. No fullscreen surface or per-particle windows.

mod paint;
mod physics;

use paint::draw_strips;
pub(crate) use paint::{particle, snow_crystal};
pub(crate) use physics::{ambient, bead_travel, density, lightning, snow_density};
use physics::{effect, interval, rain_spacing};

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::Instant;

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::Surface;

/// DIPs: the menu bar's height, and how far under it the flakes fade out
const BAR: f32 = 30.0;
const FADE: f32 = 16.0;
const FRAME_MS: u32 = 16;
const TIMER: usize = 1;

thread_local! {
    static CLOCK: std::cell::Cell<Option<HANDLE>> = const { std::cell::Cell::new(None) };
    static PERIOD: std::cell::Cell<u32> = const { std::cell::Cell::new(FRAME_MS) };
}
#[cfg(test)]
static FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn stop_clock(hwnd: HWND) {
    unsafe {
        if let Some(h) = CLOCK.with(|c| c.take()) {
            let _ = CloseHandle(h);
        }
        let _ = KillTimer(hwnd, TIMER);
    }
}

fn start_clock(hwnd: HWND, ms: u32) {
    PERIOD.with(|p| p.set(ms));
    unsafe {
        if let Ok(h) = CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0) {
            if SetWaitableTimer(h, &(-10_000 * ms as i64), ms as i32, None, None, false).is_ok() {
                CLOCK.with(|c| c.set(Some(h)));
                return;
            }
            let _ = CloseHandle(h);
        }
        SetTimer(hwnd, TIMER, ms, None);
    }
}

const WM_SNOW_RUN: u32 = WM_APP + 1; // wparam 1 = run, 0 = pause
const WM_SNOW_QUIT: u32 = WM_APP + 2;
/// re-read the screen once the current borrow is done (a display change can arrive mid-frame)
const WM_SNOW_LAYOUT: u32 = WM_APP + 3;

static HWND_SNOW: AtomicIsize = AtomicIsize::new(0);
/// the thread is up (or on its way): a second set(true) before its window exists must not start another
static ALIVE: AtomicBool = AtomicBool::new(false);
/// what the last set() asked for, so calling it on every dock refresh costs nothing
static WANT: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

static WIND: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-32);
fn wind() -> f32 {
    WIND.load(Ordering::Relaxed) as f32 / 100.
}

static PITCH: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(24);
static DENSITY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(100);
static LIGHT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(100);
static STORM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static THAW_END: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn clock_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

pub fn snowing() -> bool {
    MODE.load(Ordering::Relaxed) == 2
}

/// 结合用户“减弱动态效果”偏好判断当前是否应绘制降雪。
pub fn active(cfg: &crate::config::Config) -> bool {
    !cfg.reduce_motion && snowing()
}

pub fn sync(cfg: &crate::config::Config) -> bool {
    thread_local! {
        static CITY: std::cell::RefCell<(u32, String)> = std::cell::RefCell::new((u32::MAX, String::new()));
    }
    let reading = if cfg.precipitation == "weather" && !cfg.reduce_motion {
        CITY.with(|cache| {
            let mut slot = cache.borrow_mut();
            let generation = crate::widget_cfg::saves();
            if slot.0 != generation {
                let city = crate::widget_cfg::WidgetCfg::load()
                    .tiles
                    .into_iter()
                    .find(|t| t.kind == "weather" && !t.text.trim().is_empty())
                    .map(|t| t.text)
                    .unwrap_or_default();
                *slot = (generation, city);
            }
            crate::widget_data::weather(&slot.1)
                .0
                .and_then(Result::ok)
                .map(|w| (w.code, w.precip, w.wind_x, w.day, w.dusk))
        })
    } else {
        None
    };
    let code = reading.map(|r| r.0);
    WIND.store(reading.map_or(-32, |r| (r.2 * 100.) as i32), Ordering::Relaxed);
    PITCH.store(reading.map_or(24, |r| rain_spacing(r.1)), Ordering::Relaxed);
    let mode = if cfg.reduce_motion { 0 } else { effect(&cfg.precipitation, code) };
    DENSITY.store(reading.map_or(100, |r| (100. * snow_density(r.0, r.1)) as u8), Ordering::Relaxed);
    LIGHT.store(reading.map_or(100, |r| (100. * ambient(r.3, r.4)) as u8), Ordering::Relaxed);
    STORM.store(matches!(code, Some(95..=99)), Ordering::Relaxed);
    let previous = MODE.swap(mode, Ordering::SeqCst);
    let changed = previous != mode;
    if changed {
        let end = if previous == 2 && mode == 1 && reading.is_some() { clock_ms() + 9000 } else { 0 };
        THAW_END.store(end, Ordering::Relaxed);
    }
    set(mode != 0);
    changed
}

// Share just the dock rectangle for water refraction. No desktop capture.
#[derive(Clone, Copy)]
pub struct Rim {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pub alpha: u8,
}

type Layer = (isize, Rim, std::sync::Arc<Vec<u8>>);
static RIMS: std::sync::Mutex<Vec<Layer>> = std::sync::Mutex::new(Vec::new());

pub fn dock_rim(hwnd: HWND, rim: Option<Rim>, source: Option<(&mut Surface, i32, i32)>) {
    let id = hwnd.0 as isize;
    let mut list = RIMS.lock().unwrap_or_else(|e| e.into_inner());
    match rim.filter(|r| r.alpha > 0 && r.width > 0) {
        None => list.retain(|(key, _, _)| *key != id),
        Some(r) => {
            let i = list.iter().position(|v| v.0 == id).unwrap_or_else(|| {
                list.push((id, r, Default::default()));
                list.len() - 1
            });
            let (_, geometry, shared) = &mut list[i];
            *geometry = r;
            if MODE.load(Ordering::Relaxed) != 1 {
                if !shared.is_empty() {
                    *shared = Default::default();
                }
                return;
            }
            let Some((sf, x, y)) = source else { return };
            let (left, top) = (r.left - x, r.top - y);
            if left < 0
                || top < 0
                || left + r.width > sf.w as i32
                || top + r.height > sf.h as i32
                || r.height <= 0
                || r.width as i64 * r.height as i64 > 524288
            {
                *shared = Default::default();
                return;
            }
            let stride = sf.w as usize * 4;
            let span = r.width as usize * 4;
            let src = sf.bytes();
            // Never clone an old image just to overwrite it if a frame is still being read.
            if std::sync::Arc::strong_count(shared) > 1 {
                *shared = Default::default();
            }
            let dst = std::sync::Arc::make_mut(shared);
            dst.resize(span * r.height as usize, 0);
            for (row, out) in dst.chunks_exact_mut(span).enumerate() {
                let at = (top as usize + row) * stride + left as usize * 4;
                out.copy_from_slice(&src[at..at + span]);
            }
        }
    }
}

struct RainStrip {
    dock: isize,
    hwnd: HWND,
}

impl Drop for RainStrip {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

thread_local! {
    static SNAPSHOT: std::cell::RefCell<Vec<Layer>> = const { std::cell::RefCell::new(Vec::new()) };
    static RAIN_BUFFER: std::cell::RefCell<Option<Surface>> = const { std::cell::RefCell::new(None) };
    static STRIPS: std::cell::RefCell<Vec<RainStrip>> = const { std::cell::RefCell::new(Vec::new()) };
    static SNOW: std::cell::RefCell<Option<Snow>> = const { std::cell::RefCell::new(None) };
}

struct Flake {
    x: f32,
    y: f32,
    r: f32,
    speed: f32,
    sway: f32,
    phase: f32,
    alpha: f32,
}

struct Snow {
    hwnd: HWND,
    surface: Option<Surface>,
    /// screen size in px, DIP scale
    w: i32,
    s: f32,
    flakes: Vec<Flake>,
    rng: u64,
    last: Instant,
    born: Instant,
    running: bool,
}

impl Snow {
    fn layout(&mut self) {
        let (w, _, s) = screen();
        self.w = w;
        self.s = s;
        let h = ((BAR + FADE) * s).ceil() as u32;
        self.surface = Surface::new(w.max(1) as u32, h.max(1));
        let n = ((w as f32 / s) / 45.0).round() as usize;
        self.flakes.clear();
        for _ in 0..n {
            let f = self.new_flake(true);
            self.flakes.push(f);
        }
    }

    fn frame(&mut self) {
        if !self.running {
            return;
        }
        if self.born.elapsed().as_secs() > 5 {
            use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
            let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
            unsafe {
                if GetLastInputInfo(&mut info).as_bool() {
                    let ms =
                        interval(windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(info.dwTime));
                    if PERIOD.with(|p| p.get()) != ms {
                        stop_clock(self.hwnd);
                        start_clock(self.hwnd, ms);
                    }
                }
            }
        }
        let dt = self.last.elapsed().as_secs_f32().min(0.085);
        let rain = MODE.load(Ordering::Relaxed) == 1;
        self.last = Instant::now();
        let t = self.born.elapsed().as_secs_f32();
        let bottom = BAR + FADE;
        let breeze = wind();
        let gust = (t * 0.68).sin() * 3.;
        let intensity = if rain { 1. } else { density() };
        let count = (self.w as f32 / self.s / 45. * intensity).round() as usize;
        self.flakes.truncate(count);
        while self.flakes.len() < count {
            let f = self.new_flake(false);
            self.flakes.push(f);
        }
        let span = (self.w as f32 / self.s).max(1.);
        for i in 0..self.flakes.len() {
            let f = &mut self.flakes[i];
            if rain {
                f.y += (125.0 + f.r * 48.0) * dt;
                f.x += breeze * 0.32 * (125. + f.r * 48.) * dt;
            } else {
                f.y += f.speed * dt;
                f.x += (breeze * (11. + 5. * f.r) + gust) * dt;
            }
            if f.x < 0. || f.x >= span {
                f.x = f.x.rem_euclid(span);
            }
            if f.y - f.r > bottom {
                self.flakes[i] = self.new_flake(false);
            }
        }
        let Some(mut surf) = self.surface.take() else { return };
        surf.bytes().fill(0);
        self.draw(&mut surf.pixmap(), t);
        surf.present(self.hwnd, 0, 0);
        draw_strips(rain, self.born.elapsed().as_secs_f64());
        #[cfg(test)]
        FRAMES.fetch_add(1, Ordering::Relaxed);
        self.surface = Some(surf);
    }

    fn set_running(&mut self, on: bool) {
        if on == self.running {
            return;
        }
        self.running = on;
        unsafe {
            if on {
                if self.surface.is_none() {
                    self.layout();
                }
                self.last = Instant::now();
                start_clock(self.hwnd, FRAME_MS);
                self.frame();
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                // above the menu bar, which is topmost too
                let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            } else {
                STRIPS.with(|state| state.borrow_mut().clear());
                RAIN_BUFFER.set(None);
                self.surface = None;
                stop_clock(self.hwnd);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
}

fn screen() -> (i32, i32, f32) {
    let (w, h, dpi) = crate::dock::primary_screen();
    ((w * dpi).round() as i32, (h * dpi).round() as i32, dpi as f32)
}

/// Run f on the snow state. Win32 calls made while it is borrowed (ShowWindow, SetWindowPos,
/// UpdateLayeredWindow) can deliver sent messages such as WM_DISPLAYCHANGE straight back into wndproc;
/// a second borrow_mut there panicked and, inside an extern "system" callback, aborted the whole app.
/// So a re-entrant call returns false instead of borrowing.
fn with_snow(f: impl FnOnce(&mut Snow)) -> bool {
    SNOW.with(|s| match s.try_borrow_mut() {
        Ok(mut g) => {
            if let Some(s) = g.as_mut() {
                f(s);
            }
            true
        }
        Err(_) => false,
    })
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            with_snow(|s| s.frame());
        }
        WM_SNOW_RUN => {
            if !with_snow(|s| s.set_running(WANT.load(Ordering::SeqCst) && !PAUSED.load(Ordering::SeqCst))) {
                let _ = PostMessageW(h, WM_SNOW_RUN, wp, lp);
            }
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SNOW_LAYOUT => {
            if !with_snow(|s| s.layout()) {
                let _ = PostMessageW(h, WM_SNOW_LAYOUT, WPARAM(0), LPARAM(0));
            }
        }
        WM_SNOW_QUIT => {
            if !WANT.load(Ordering::SeqCst) {
                let _ = DestroyWindow(h);
            }
        }
        WM_DESTROY => {
            HWND_SNOW.store(0, Ordering::SeqCst);
            ALIVE.store(false, Ordering::SeqCst);
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

/// Start or stop the snow. Cheap to call again with the same value.
pub fn set(on: bool) {
    if WANT.swap(on, Ordering::SeqCst) == on && (!on || ALIVE.load(Ordering::SeqCst)) {
        return;
    }
    let h = HWND_SNOW.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), if on { WM_SNOW_RUN } else { WM_SNOW_QUIT }, WPARAM(1), LPARAM(0));
        }
        return;
    }
    if !on || ALIVE.swap(true, Ordering::SeqCst) {
        return;
    }
    if std::thread::Builder::new()
        .name("snow".into())
        .spawn(|| unsafe {
            let hinst = GetModuleHandleW(None).unwrap();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: w!("MacDockSnow"),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let Ok(hwnd) = CreateWindowExW(
                ex,
                w!("MacDockSnow"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                HWND::default(),
                HMENU::default(),
                hinst,
                None,
            ) else {
                ALIVE.store(false, Ordering::SeqCst);
                return;
            };
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9E37)
                | 1;
            SNOW.with(|s| {
                *s.borrow_mut() = Some(Snow {
                    hwnd,
                    surface: None,
                    w: 0,
                    s: 1.0,
                    flakes: Vec::new(),
                    rng: seed,
                    last: Instant::now(),
                    born: Instant::now(),
                    running: false,
                })
            });
            HWND_SNOW.store(hwnd.0 as isize, Ordering::SeqCst);
            SNOW.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    if !WANT.load(Ordering::SeqCst) {
                        let _ = PostMessageW(hwnd, WM_SNOW_QUIT, WPARAM(0), LPARAM(0));
                    } else {
                        s.set_running(!PAUSED.load(Ordering::SeqCst));
                    }
                }
            });
            let mut m = MSG::default();
            'pump: loop {
                while PeekMessageW(&mut m, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_QUIT {
                        break 'pump;
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                if let Some(timer) = CLOCK.with(|c| c.get()) {
                    let signal =
                        MsgWaitForMultipleObjectsEx(Some(&[timer]), u32::MAX, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                    if signal == WAIT_OBJECT_0 {
                        with_snow(|s| s.frame());
                    } else if signal.0 == u32::MAX {
                        stop_clock(hwnd);
                        SetTimer(hwnd, TIMER, FRAME_MS, None);
                    }
                } else {
                    let _ = WaitMessage();
                }
            }
            STRIPS.with(|state| state.borrow_mut().clear());
            stop_clock(hwnd);
            SNOW.with(|s| *s.borrow_mut() = None);
        })
        .is_err()
    {
        ALIVE.store(false, Ordering::SeqCst);
    }
}

/// Hold the snow while a fullscreen app is in front (the window and its timer go away; set(true) resumes).
pub fn pause(on: bool) {
    PAUSED.store(on, Ordering::SeqCst);
    let h = HWND_SNOW.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_SNOW_RUN, WPARAM(!on as usize), LPARAM(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "isolated layered window and compositor"]
    fn layer_refresh_live() {
        use windows::Win32::Graphics::Dwm::DwmFlush;
        use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
        unsafe {
            let h = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Layer test"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                HWND::default(),
                HMENU::default(),
                None,
                None,
            )
            .unwrap();
            let mut sf = Surface::new(160, 100).unwrap();
            sf.pixmap().fill(tiny_skia::Color::from_rgba8(70, 100, 140, 255));
            sf.present_part_alpha(h, (280, 210), (0, 0), 100, 80, 255);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            DwmFlush().unwrap();
            for red in [64, 180, 90] {
                sf.pixmap().fill(tiny_skia::Color::from_rgba8(70, 100, red, 255));
                sf.present_part_alpha(h, (280, 210), (0, 0), 100, 80, 255);
                DwmFlush().unwrap();
                DwmFlush().unwrap();
                let mut r = windows::Win32::Foundation::RECT::default();
                GetWindowRect(h, &mut r).unwrap();
                assert_eq!((r.left, r.top, r.right, r.bottom), (280, 210, 380, 290));
                let screen = GetDC(HWND::default());
                let p = GetPixel(screen, 300, 240).0;
                ReleaseDC(HWND::default(), screen);
                assert!((p as u8).abs_diff(red) < 10, "pixel {p:x}");
            }
            let _ = DestroyWindow(h);
        }
    }

    #[test]
    #[ignore = "brief visible rain and snow on the desktop"]
    fn live_precipitation() {
        use std::time::Duration;
        for mode in [1, 2] {
            MODE.store(mode, Ordering::SeqCst);
            set(true);
            std::thread::sleep(Duration::from_millis(300));
            dock_rim(
                HWND(12345 as *mut _),
                Some(Rim { left: 220, top: 640, width: 980, height: 54, scale: 1., alpha: 255 }),
                None,
            );
            let start = Instant::now();
            FRAMES.store(0, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(2));
            let fps = FRAMES.load(Ordering::Relaxed) as f64 / start.elapsed().as_secs_f64();
            println!("mode={mode} submitted {fps:.1} frames/s");
            assert!(fps > 20.0 && fps < 85.);
        }
        pause(true);
        std::thread::sleep(Duration::from_millis(120));
        let stopped = FRAMES.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(stopped, FRAMES.load(Ordering::Relaxed));
        pause(false);
        std::thread::sleep(Duration::from_millis(240));
        assert!(FRAMES.load(Ordering::Relaxed) > stopped);
        set(false);
        std::thread::sleep(Duration::from_millis(200));
        dock_rim(HWND(12345 as *mut _), None, None);
        assert!(!ALIVE.load(Ordering::SeqCst));
        pause(false);
        MODE.store(0, Ordering::SeqCst);
    }
}
