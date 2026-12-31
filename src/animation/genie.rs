//! Genie minimize/restore (port of Genie.cs). Keeps recent snapshots of app windows and, when one minimizes
//! or comes back from the dock, bends the snapshot into the dock icon: a 128-row strip mesh rasterized on the
//! CPU (bilinear, all cores) into a click-through layered overlay. Only the mesh's bounding box is drawn and
//! pushed each frame (UpdateLayeredWindow with a source point), so the cost follows what is on screen.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tiny_skia::{IntSize, Pixmap};
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetCompositionTimingInfo, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS, DWM_TIMING_INFO,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::genie_gpu::{Gpu, Look};
use crate::gfx::Surface;
use crate::{push, shell, Ev};

#[cfg(test)]
mod safety_tests;

// Rows of the strip mesh. The GPU draws each strip as two affine triangles, so few rows show as kinks in the
// curved sides and a diagonal shear in the content; 128 keeps both under a pixel and still costs nothing.
pub(crate) const ROWS: usize = 128;
const MAX_SNAPS: usize = 12; // windows still on screen
const MAX_MINIMIZED: usize = 10; // in memory (and SNAP_BYTES_MINIMIZED); older ones are read back from disk
const TIMER_CAPTURE: usize = 1;
const TIMER_PENDING: usize = 2;
const TIMER_DISARM: usize = 3;
const TIMER_COOL: usize = 4;
const WM_CAPTURED: u32 = WM_APP + 5;
pub(crate) const WM_HOOK_DOWN: u32 = WM_APP + 6;
const WM_HOOK_UP: u32 = WM_APP + 7;
const WM_DESKTOP_MENU: u32 = WM_APP + 8;
const WM_CAPTION_NEAR: u32 = WM_APP + 9;
pub(crate) const WM_STAGE_UP: u32 = WM_APP + 11;
const WM_CAPTION_READY: u32 = WM_APP + 10;
const TIMER_PRIME: usize = 5;
const WM_DEVICE_WAKE: u32 = WM_APP + 12;
const DEVICE_IDLE_MS: u32 = 45_000;
const DEVICE_KEEP: Duration = Duration::from_secs(120);

fn device_expired(idle_ms: u32, since_hint: Duration, since_overlay: Duration) -> bool {
    idle_ms >= DEVICE_IDLE_MS || (since_hint >= DEVICE_KEEP && since_overlay >= DEVICE_KEEP)
}

/// 窗口过程只在指针刚进入 Dock 时提交提示，不在每次移动时发事件。
pub(crate) fn dock_entered() {
    if OVERLAY.load(Ordering::Relaxed) != 0 {
        push(Ev::Genie(GenieEv::DeviceWake));
    }
}

static DEVICE_ASLEEP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
mod input;
pub(crate) use input::stage_edge;
use input::{
    caption_interior, caption_zone, create_overlay, minimize_hit, start_mouse_hook, stop_mouse_hook, visual_caption,
    ARMED_FOR, ARM_X, ARM_Y, OVERLAY,
};

struct CaptionFrame {
    hwnd: HWND,
    pid: u32,
    bounds: RECT,
    at: Instant,
    button: Arc<Mutex<Option<RECT>>>,
    staged: bool,
    pixels: Arc<Mutex<Option<Pixmap>>>,
}

pub enum GenieEv {
    Timer(usize),
    Captured(usize),
    Near(i32, i32),
    CaptionReady,
    DeviceWake,
    Down(i32, i32),
    Up(isize, bool),
    Display,
}

mod actions;
pub(crate) use actions::{minimize_all, remember_hidden, restore_all, restore_async, take_hidden};
use actions::{owners, restore_later, Then};

/// After a restore: the snapshot stays up until the real window is out of the dock and has had a moment to
/// paint, then dissolves into it instead of vanishing, which hides whatever changed since the snapshot.
const RESTORE_WAIT_MAX: f64 = 0.6; // give up waiting for the window after this long
const RESTORE_PAINT: f64 = 0.05; // frames for the window to paint once it is shown
const RESTORE_FADE: f64 = 0.12;

mod system;
pub(crate) use system::{recover_saved_animation, restore_system_animation, saved_animation, system_animation};

mod geometry;
#[cfg(test)]
use geometry::MARGIN_MAX;
use geometry::{frame_bounds, look_of, next_vblank, raster, raster_scratch, shape, shaped_pair, smooth};
pub(crate) use geometry::{shape_toward, Pour, R};

// ------------------------------------------------------------------ snapshots

// HWND 可复用。图像及对应的窗口动作必须持续属于最初捕获时的进程。
fn same_owner(h: isize, pid: u32) -> bool {
    pid != 0 && shell::window_pid(hwnd_of(h)) == pid
}

struct Snap {
    pid: u32,
    cold: bool,
    img: Arc<Pixmap>,
    rect: R, // screen pixels
    at: Instant,
}

/// Snapshot width limit. The restore ends on the snapshot laid exactly over the real window, so it has to be
/// full resolution: the old 1024 px ones showed as a blurry window that turned sharp when the real one took
/// over (and the other way round as a minimize began). Unscaled is no slower to grab than shrunk (~21 ms for
/// 1920x1040, HALFTONE scaling costs as much as it saves).
const SNAP_W: i32 = 2560;
/// Memory for snapshots of minimized windows (newest first; older ones come back from disk) and for windows
/// still on screen; the newest of each kind is always kept. About what 14 shrunk snapshots used to take.
const SNAP_BYTES_MINIMIZED: usize = 56 << 20;
const SNAP_BYTES_ON_SCREEN: usize = 40 << 20;
/// Snapshots of windows still on screen other than the newest are halved down to under 2x this width
/// (2560 -> 1280, 1920 -> 960): a quarter of the memory, so several fit the budget. They are the fallback when
/// a window can't be read at minimize time (Chrome stops drawing a window that is covered, and PrintWindow
/// then returns black), which is softer at the very end of a restore but beats no genie at all.
const OLD_SNAP_W: u32 = 800;

mod capture;
use capture::{
    cold_frame, front_first, is_contour, periodic_image, screen_frame, start_grabs, window_contour, window_rect,
};
pub(crate) use capture::{grab, overview_picture, release_free_heap, window_picture};
#[cfg(test)]
use capture::{grab_window, grab_windows, print_scaled, PrintCrop, PrintSize, FAN_MAX_W};

#[test]
fn pending_batch_cancels_on_second_click() {
    let mut g = Genie::new();
    let (tx, rx) = std::sync::mpsc::channel();
    let h = g.hwnd;
    let pid = shell::window_pid(h);
    assert_ne!(pid, 0);
    g.group = Some(PendingGroup {
        front: h,
        pid,
        windows: vec![(h, pid)],
        icon: R { x: 1., y: 1., w: 20., h: 20. },
        pour: Pour::Down,
        started: Instant::now(),
        rx,
        images: Vec::new(),
    });
    assert!(g.busy());
    assert!(g.reverse_click(&[h]));
    assert!(!g.busy());
    assert!(tx.send(None).is_err());
    unsafe {
        let _ = DestroyWindow(g.hwnd);
    }
}

type GrabResult = (isize, Pixmap, R);
type GrabReceiver = std::sync::mpsc::Receiver<Option<GrabResult>>;
struct PendingGroup {
    front: HWND,
    pid: u32,
    windows: Vec<(HWND, u32)>,
    icon: R,
    pour: Pour,
    started: Instant,
    rx: GrabReceiver,
    images: Vec<GrabResult>,
}

mod persistence;
use persistence::{forget, queue_write, snap_dir, snap_files, WriteJob};

/// Small diagnostic log of animations that could not play, kept under ~100 KB.
fn log(s: &str) {
    let path = format!("{}\\genie.log", crate::config::dir());
    if std::fs::metadata(&path).map(|m| m.len() > 100_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{t} {s}");
    }
}

thread_local! {
    static LOOP: std::cell::Cell<(f64, f64, u32)> = const { std::cell::Cell::new((0.0, 0.0, 0)) };
}

/// Main loop timings (dock frame ms, DwmFlush ms), summed while an animation runs.
pub fn loop_times(dock: f64, flush: f64) {
    LOOP.with(|c| {
        let (d, f, n) = c.get();
        c.set((d + dock, f + flush, n + 1));
    });
}

fn on_battery() -> bool {
    let mut ps = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut ps).is_ok() && ps.ACLineStatus == 0 }
}

fn describe(h: HWND) -> String {
    let pid = shell::window_pid(h);
    format!("pid {pid} ({:?})", h.0)
}

fn hwnd_of(v: isize) -> HWND {
    HWND(v as *mut _)
}

// ------------------------------------------------------------------ the genie

// Reuse the original strip mesh and stacking order. Only the playhead changes direction.
struct Playhead {
    time: f64,
    last: f64,
    speed: f64,
    frame: f64,
    backwards: bool,
}

impl Playhead {
    fn new() -> Self {
        Self { time: 0.0, last: 0.0, speed: 1.0, frame: 1.0 / 60.0, backwards: false }
    }

    fn present(&mut self, elapsed: f64, end: f64) -> bool {
        // Drop only the excess of a late refresh, never repay it as a second jump.
        let observed = elapsed.max(self.last);
        let interval = observed - self.last;
        // A single stalled frame must not raise its own travel limit.
        if (0.002..=0.035).contains(&interval) && interval <= self.frame * 2.5 {
            self.frame += (interval - self.frame) * 0.18;
        }
        let cap = (self.frame * 2.5).clamp(0.009, 0.040);
        let arrived = self.advance(observed.min(self.last + cap), end);
        self.last = observed;
        arrived
    }

    fn advance(&mut self, elapsed: f64, end: f64) -> bool {
        let dt = (elapsed - self.last).max(0.0);
        self.last = self.last.max(elapsed);
        let dir = if self.backwards { -1.0 } else { 1.0 };
        // Integrate a short exponential velocity transition exactly, independent of frame rate.
        let tau = 0.020;
        let change = (self.speed - dir) * (1.0 - (-dt / tau).exp());
        self.time = (self.time + dir * dt + tau * change).clamp(0.0, end);
        self.speed -= change;
        if self.backwards {
            self.time <= 0.0
        } else {
            self.time >= end
        }
    }
}

struct Anim {
    head: Playhead,
    waiting_surface: Option<R>,
    dock_cover: bool,
    initial_restore: bool,
    /// the windows animating together, back to front (the last one is the window in front)
    items: Vec<Item>,
    looks: Vec<Look>,
    icon: R,
    pour: Pour,
    restore: bool,
    duration: f64, // shared across the batch
    frame: u32,
    start: Instant,
    /// (first, last) refresh time of the motion on the DWM clock; None falls back to `start`
    vsync: Option<(f64, f64)>,
    started: Then,
    // A covered window may have missed the capture deadline. Reverse the
    // complete minimize operation, including windows without a mesh.
    reverse_windows: Vec<(HWND, u32)>,
    done: Then,
    finished: Option<Instant>,
    /// restore: when the windows were first seen out of the dock
    shown: Option<Instant>,
    stats: Stats,
}

/// One window in an animation: its snapshot, where it sits, and how long after the start it begins to move.
struct Item {
    h: isize,
    pid: u32,
    img: Arc<Pixmap>,
    win: R,
}

// One gesture owns one playhead, including during a reversal.
fn group_progress(head: &mut Playhead, elapsed: f64, duration: f64, restore: bool) -> (bool, f64) {
    let arrived = head.present(elapsed, duration);
    let p = (head.time / duration).clamp(0., 1.);
    (arrived, if restore { 1. - p } else { p })
}

#[test]
fn group_latency_is_bounded() {
    for hz in [60, 120, 144, 165, 240] {
        for n in 1..100 {
            let mut head = Playhead::new();
            for frame in 0..=hz {
                let (done, p) = group_progress(&mut head, frame as f64 / hz as f64, 0.5, false);
                assert!((0..n).all(|_| (0.0..=1.0).contains(&p)));
                if done {
                    assert!(frame <= hz / 2 + 1);
                    break;
                }
                assert!(frame < hz);
            }
        }
    }
}

pub(crate) fn diagnostics() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MACDOCK_GENIE_STATS").is_some_and(|v| v == "1"))
}

/// Frame timing of one animation, written to genie.log when it ends.
#[derive(Default)]
struct Stats {
    last: Option<Instant>,
    frames: u32,
    gaps: Vec<f64>,
    cpu_ms: f64,
    present_wait: f64,
    upload: f64,
    gap_sum: f64,
    gap_max: f64,
    raster: f64,
    present: f64,
}

// Queue identities only. A waiting restore must not consume its snapshot until
// it owns the overlay. Revalidate HWND and process after the wait.
struct WaitingRestore {
    focus: shell::FocusRequest,
    wins: Vec<(HWND, u32)>,
    icon: R,
    pour: Pour,
}

impl WaitingRestore {
    fn live(self) -> Vec<HWND> {
        self.wins
            .into_iter()
            .filter_map(|(h, pid)| {
                (pid != 0 && shell::window_pid(h) == pid && unsafe { IsIconic(h) }.as_bool()).then_some(h)
            })
            .collect()
    }
}

// Store identities only. Native requests have already been handled by Windows,
// whereas a Dock click must still minimize its foreground window under the overlay.
struct WaitingMinimize {
    h: HWND,
    pid: u32,
    icon: R,
    pour: Pour,
    dock: bool,
    at: Instant,
    group: Vec<(HWND, u32)>,
}

pub struct Genie {
    group: Option<PendingGroup>,
    minimizes: std::collections::VecDeque<WaitingMinimize>,
    restores: std::collections::VecDeque<WaitingRestore>,
    last_overlay: Instant,
    warmed_at: Option<Instant>,
    heap_cooled: bool,
    heap_pass: Option<Instant>,
    hwnd: HWND,
    snaps: HashMap<isize, Snap>,
    capture: Option<(isize, R, Arc<Mutex<Option<Pixmap>>>)>,
    capture_id: usize,
    capture_pid: u32,
    capture_window_only: bool,
    capture_at: Instant,
    pending: Vec<(Instant, isize)>,
    anim: Option<Anim>,
    prime: Option<CaptionFrame>,
    armed: Option<(isize, Arc<Pixmap>, R)>,
    disarm_at: Option<Instant>,
    surface: Option<(Surface, R)>, // CPU path: pixels and where they map on screen
    gpu: Option<Gpu>,
    gpu_area: Option<R>, // GPU path: where the overlay sits on screen
    gpu_tried: bool,
    retry_gpu_at: Option<Instant>,
    paused: bool,
    stores: u32,
    /// (minimize, restore) length in seconds, from the settings
    pub secs: (f64, f64),
    /// Stacking of minimized windows, from when they went into the dock: higher was further in front. A
    /// restore brings them back in this order, so the overlay and the real windows agree on what is on top.
    stack: HashMap<isize, (u32, u64)>,
    stack_seq: u64,
    /// the windows of the last dock minimize, already placed in `stack` (their own minimize events follow)
    stack_batch: Vec<(isize, u32)>,
    batch_sent: Option<Instant>,
}

mod cache;
mod overlay;
mod playback;
mod priming;
mod transitions;

impl Genie {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::try_new().expect("Genie test overlay")
    }

    pub(crate) fn try_new() -> windows::core::Result<Self> {
        let hwnd = create_overlay()?;
        OVERLAY.store(hwnd.0 as isize, Ordering::Relaxed);
        Ok(Genie {
            minimizes: Default::default(),
            restores: Default::default(),
            last_overlay: Instant::now(),
            warmed_at: None,
            heap_cooled: false,
            heap_pass: None,
            group: None,
            hwnd,
            snaps: HashMap::new(),
            capture: None,
            capture_id: 0,
            capture_pid: 0,
            capture_window_only: false,
            capture_at: Instant::now(),
            pending: Vec::new(),
            anim: None,
            prime: None,
            armed: None,
            disarm_at: None,
            surface: None,
            gpu: None,
            gpu_area: None,
            gpu_tried: false,
            retry_gpu_at: None,
            paused: false,
            stores: 0,
            secs: (0.56, 0.5),
            stack: HashMap::new(),
            stack_seq: 0,
            stack_batch: Vec::new(),
            batch_sent: None,
        })
    }

    pub fn start(&mut self) {
        system::suppress();
        self.warm_device();
        self.clean_persisted();
        caption_zone(unsafe { GetForegroundWindow() });
        start_mouse_hook();
        unsafe {
            SetTimer(self.hwnd, TIMER_CAPTURE, 6000, None);
        }
    }

    fn warm_device(&mut self) {
        if !self.paused && !self.gpu_tried && self.retry_gpu_at.is_none() {
            DEVICE_ASLEEP.store(false, Ordering::Release);
            self.warmed_at = Some(Instant::now());
            crate::gfx::prepare_d3d();
        }
    }

    pub fn stop(&mut self) {
        DEVICE_ASLEEP.store(false, Ordering::Release);
        // The animation setting can change while a restore is in flight.
        // Commit the accepted action exactly once, just as on game-mode entry.
        self.reset_overlay();
        OVERLAY.store(0, Ordering::Relaxed);
        stop_mouse_hook();
        restore_system_animation();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    pub fn cover_armed(&self) -> bool {
        self.armed.is_some()
    }

    pub fn busy(&self) -> bool {
        self.group.is_some() || !self.minimizes.is_empty() || !self.restores.is_empty() || self.anim.is_some()
    }

    /// Game mode: no mouse hook in the input path, no screen captures, drop what can be captured again.
    pub fn pause(&mut self, on: bool) {
        if on == self.paused {
            return;
        }
        self.paused = on;
        if on {
            self.group = None;
        }
        unsafe {
            if on {
                let _ = KillTimer(self.hwnd, TIMER_CAPTURE);
                stop_mouse_hook();
                self.reset_overlay();
                self.snaps.retain(|&k, s| same_owner(k, s.pid) && IsIconic(hwnd_of(k)).as_bool());
                // The overlay and driver resources were released together above.
            } else {
                self.warm_device();
                start_mouse_hook();
                SetTimer(self.hwnd, TIMER_CAPTURE, 6000, None);
            }
        }
    }

    pub fn on_foreground_or_moved(&mut self, h: HWND) {
        let fg = unsafe { GetForegroundWindow() };
        if self.prime.as_ref().is_some_and(|p| p.hwnd != fg) {
            self.clear_prime();
        }
        caption_zone(fg);
        if self.paused || h.0.is_null() || crate::is_desktop(h) {
            return;
        }
        // A restore doesn't move the window. Reuse its existing snapshot until
        // the regular refresh, but do capture new clients once motion settles.
        // Explorer may foreground several clients before returning to the
        // original one. Their existing previews stay valid during this switch.
        if crate::desktop_slide::active() && crate::desktop_slide::participant(h) {
            return;
        }
        // let the window finish painting after it comes to front or stops moving
        self.accept_external_restore(h);
        self.pending.retain(|p| p.1 != h.0 as isize);
        self.pending.push((Instant::now() + Duration::from_millis(100), h.0 as isize));
        unsafe {
            SetTimer(self.hwnd, TIMER_PENDING, 100, None);
        }
    }

    pub fn handle(&mut self, e: GenieEv) {
        match e {
            GenieEv::Timer(TIMER_CAPTURE) => {
                if self.paused {
                    return;
                }
                // A lost completion message must not block all future captures.
                if self.capture.is_some() && self.capture_at.elapsed().as_secs() >= 6 {
                    self.capture = None;
                }
                use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
                let mut input =
                    LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
                let h = unsafe { GetForegroundWindow() };
                let idle_ms = unsafe {
                    if GetLastInputInfo(&mut input).as_bool() {
                        windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(input.dwTime)
                    } else {
                        0
                    }
                };
                let idle = idle_ms > 8_000;
                if !idle && DEVICE_ASLEEP.load(Ordering::Acquire) {
                    self.warm_device();
                }
                if !idle {
                    self.heap_cooled = false;
                }
                if !self.busy()
                    && self.armed.is_none()
                    && self.last_overlay.elapsed() > Duration::from_secs(if idle { 4 } else { 12 })
                {
                    if self.gpu.take().is_some() {
                        self.gpu_tried = false;
                        self.gpu_area = None;
                    }
                    // 打字或浏览网页不应让预热设备常驻。持续操作时仅由 Dock、
                    // 标题栏或动画本身重新预热，真实闲置后也响应首次鼠标移动。
                    if idle_ms >= DEVICE_IDLE_MS {
                        DEVICE_ASLEEP.store(true, Ordering::Release);
                    }
                    if self
                        .warmed_at
                        .is_some_and(|at| device_expired(idle_ms, at.elapsed(), self.last_overlay.elapsed()))
                    {
                        self.warmed_at = None;
                        crate::gfx::release_idle_device();
                    }
                    // Keep the current foreground and recent full-resolution frames. Cold
                    // minimized frames retain a smaller in-memory copy even on disk failure.
                    self.snaps.retain(|&k, s| {
                        let win = hwnd_of(k);
                        unsafe {
                            same_owner(k, s.pid)
                                && (win == h
                                    || IsIconic(win).as_bool()
                                    || s.at.elapsed() < Duration::from_secs(if idle { 4 } else { 10 }))
                        }
                    });
                    // Only reduce a frame whose exact full-size PNG was published.
                    // Retain a fallback for external deletion or read failure.
                    for (&key, snap) in self.snaps.iter_mut() {
                        if hwnd_of(key) == h
                            || snap.cold
                            || snap.at.elapsed().as_secs() < (if idle { 8 } else { 18 })
                            || snap.img.data().len() < 640 * 1024
                            || Arc::strong_count(&snap.img) != 1
                        {
                            continue;
                        }
                        match persistence::take_published(key, &snap.img) {
                            None => break,
                            Some(false) => continue,
                            Some(true) => {}
                        }
                        if let Some(img) = cold_frame(&snap.img) {
                            snap.img = Arc::new(img);
                            snap.cold = true;
                        }
                        break;
                    }
                    // Reclaim unused heap spans once after interaction, after
                    // the Dock and animation scratch buffers have gone away.
                    // Never evict live pages or set a working set limit.
                    if idle
                        && !self.heap_cooled
                        && self.capture.is_none()
                        && self.heap_pass.is_none_or(|t| t.elapsed().as_secs() >= 30)
                    {
                        self.heap_cooled = true;
                        self.heap_pass = Some(Instant::now());
                        crate::dock::release_unused_icons();
                        crate::gfx::release_idle_caches();
                        // Let COM retire servers reporting no live objects. Preserve its
                        // delay for multi-threaded servers and never unload DLLs by hand.
                        unsafe {
                            windows::Win32::System::Com::CoFreeUnusedLibrariesEx(30_000, 0);
                        }
                        let _ = release_free_heap();
                    }
                }
                // Keep a slow refresh for video. Foreground, move and minimize
                // requests still take fresh captures independently of this timer.
                // A periodic full-window PrintWindow scratch bitmap can otherwise
                // coincide with every Nth desktop reversal. Keep all direct grabs.
                if !crate::desktop_slide::recent()
                    && (!idle || self.snapshot(h.0 as isize).is_none_or(|s| s.at.elapsed() >= Duration::from_secs(60)))
                {
                    self.capture(h, false);
                }
            }
            GenieEv::Timer(TIMER_PENDING) => {
                let now = Instant::now();
                let fg = unsafe { GetForegroundWindow() }.0 as isize;
                let due: Vec<isize> = self.pending.iter().filter(|p| p.0 <= now).map(|p| p.1).collect();
                self.pending.retain(|p| p.0 > now);
                // The foreground event often lands mid-pour. Keep the capture
                // request alive until a clean frame is possible.
                if due.contains(&fg) && !self.paused && crate::desktop_slide::active() {
                    if !crate::desktop_slide::participant(hwnd_of(fg)) {
                        self.pending.push((now + Duration::from_millis(240), fg));
                    }
                    if self.pending.is_empty() {
                        unsafe {
                            let _ = KillTimer(self.hwnd, TIMER_PENDING);
                        }
                    }
                    return;
                }
                if due.contains(&fg) && !self.paused && (self.busy() || self.armed.is_some() || self.capture.is_some())
                {
                    if self.capture.is_none()
                        && (self.anim.is_some() || self.armed.is_some())
                        && self.snapshot(fg).is_none()
                    {
                        self.capture(hwnd_of(fg), false);
                    }
                    self.pending.push((now + Duration::from_millis(180), fg));
                    return;
                }
                for h in due {
                    if h == fg {
                        self.capture(hwnd_of(h), false);
                    }
                }
                if self.pending.is_empty() {
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_PENDING);
                    }
                }
            }
            GenieEv::Timer(TIMER_DISARM) => {
                // WM_TIMER can already be queued when a later press resets the timer.
                if let Some(left) = self.disarm_at.and_then(|t| t.checked_duration_since(Instant::now())) {
                    if self.armed.is_some()
                        && unsafe { SetTimer(self.hwnd, TIMER_DISARM, left.as_millis() as u32 + 1, None) } != 0
                    {
                        return;
                    }
                }
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_DISARM);
                }
                // no minimize after the release: take the cover away again
                if self.anim.is_none() {
                    self.disarm();
                }
            }
            GenieEv::Timer(TIMER_COOL) => {
                if self.last_overlay.elapsed() < Duration::from_millis(1600) {
                    return;
                }
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_COOL);
                }
                if !self.busy() && self.armed.is_none() && self.gpu.take().is_some() {
                    self.gpu_tried = false;
                    self.gpu_area = None;
                }
            }
            GenieEv::DeviceWake => self.warm_device(),
            GenieEv::Timer(TIMER_PRIME) => self.clear_prime(),
            GenieEv::Near(x, y) => {
                self.warm_device();
                self.prime_caption(x, y);
            }
            GenieEv::CaptionReady => self.stage_caption(),
            GenieEv::Timer(_) => {}
            GenieEv::Captured(id) => self.captured(id),
            GenieEv::Down(x, y) => {
                if DEVICE_ASLEEP.load(Ordering::Acquire) {
                    self.warm_device();
                }
                self.maybe_arm(x, y);
            }
            GenieEv::Up(key, near) => {
                if self.armed.as_ref().is_some_and(|a| a.0 == key) {
                    if near {
                        self.disarm_at = Some(Instant::now() + Duration::from_millis(160));
                        unsafe {
                            SetTimer(self.hwnd, TIMER_DISARM, 160, None);
                        }
                    } else {
                        self.disarm();
                    }
                }
            }
            GenieEv::Display => {
                self.reset_overlay();
                if !self.paused {
                    DEVICE_ASLEEP.store(true, Ordering::Release);
                }
            }
        }
    }
}

#[cfg(test)]
mod shape_tests;

#[cfg(test)]
mod bench;

#[cfg(test)]
mod restore_guard;
