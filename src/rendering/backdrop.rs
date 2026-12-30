//! 实时背景采集的 UI 入口。Dock 和面板只发送区域及代次，读取已完成的窗口条带。
//! 设备、窗口会话和 GPU 读回留在采集线程，关闭与批量释放交给独立回收线程。
//! 驱动卡住时换代并退回壁纸。不能在 UI 上同步等待工作线程或复用已退役的结果。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use tiny_skia::{Pixmap, PixmapPaint, Transform};
use windows::Graphics::Capture::GraphicsCaptureSession;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, KillTimer, SetTimer, WM_APP};

/// Posted to the dock window: wParam 0 = a captured window drew a new frame, 1 = windows moved, opened or closed,
/// 2 = the capture worker finished new strips (Backdrop::take).
pub(crate) const WM_BACKDROP: u32 = WM_APP + 20;

const MAX_WINDOWS: usize = 8;
/// A worker busy this long is stuck in the capture API or the driver, not slow: a job takes a few ms.
const STUCK_MS: u64 = 3000;
/// Workers replaced per dock before live glass gives up for the run (a stuck one keeps its thread and device).
const MAX_RESTARTS: u32 = 3;
/// borderless window capture is missing (Windows 10): live backdrop off for the rest of the run
static NO_BORDERLESS: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Latest {
    tex: Option<ID3D11Texture2D>,
    w: u32,
    h: u32,
    fresh: bool,
    view: RECT, // portion currently sampled, in capture-source pixels
}

mod cleanup;
mod device;
mod layout;
mod readback;
mod regions;
mod retirement;
mod session;
mod worker;

#[cfg(test)]
use cleanup::Teardown;
use device::RuntimeDevice;
pub(crate) use layout::layout_changed;
use layout::LayoutHooks;
use session::{Cap, Closer};
use worker::spawn_worker;

type Strip = (RECT, Arc<Pixmap>); // screen rect and pixels of the part of a window under the dock

/// Between a dock and its worker.
#[derive(Default)]
struct Shared {
    busy_since: AtomicU64, // ms (now_ms) when the running job began, 0 = idle
    worker: AtomicU32,     // thread ids, for hang.log
    closer: AtomicU32,
    out: Mutex<Option<(u64, Vec<Strip>)>>, // strips the dock has not taken yet, bottom to top
}

fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

enum Job {
    Update(RECT, u64),
    Clear,
}

/// The worker's side: the captures and the device they live on.
struct Captures {
    panel: bool,
    last_rebind: u64,
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    rt: RuntimeDevice,
    caps: HashMap<isize, Cap>,
    order: Vec<isize>, // top to bottom
    notify: isize,
    pending: Arc<AtomicBool>,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    staging_resized: cleanup::ResizeSignal,
    region: RECT,
    closer: Closer,
}

/// The dock's side. Nothing here waits on the worker: jobs go out on a channel, strips come back through
/// `Shared::out` (WM_BACKDROP 2 says when).
pub(crate) struct Backdrop {
    _layout: Option<LayoutHooks>,
    panel: bool,
    notify: isize,
    pending: Arc<AtomicBool>,
    shared: Arc<Shared>,
    jobs: Option<Sender<Job>>, // None: live glass is off (no worker would start, or too many got stuck)
    restarts: u32,
    epoch: u64,
    strips: Vec<Strip>,
    region: RECT,
}

pub(crate) static PANEL_LIVE: AtomicBool = AtomicBool::new(false);
pub(crate) const PANEL_TIMER: usize = 0x55af;
const PANEL_START_DELAY_MS: u32 = 155;
const PANEL_FRAME_MS: u32 = 64;
const PANEL_LAYOUT_RECHECK_MS: u64 = 320;

#[derive(Default)]
pub(crate) struct PanelFeed {
    source: Option<Backdrop>,
    checked: u64,
}

impl PanelFeed {
    pub(crate) fn arm(hwnd: HWND) {
        if PANEL_LIVE.load(Ordering::Relaxed) && !NO_BORDERLESS.load(Ordering::Relaxed) {
            // SAFETY: 定时器归窗口所有，通过 WM_TIMER 通知，不持有跨线程回调指针。
            unsafe {
                SetTimer(hwnd, PANEL_TIMER, PANEL_START_DELAY_MS, None);
            }
        }
    }

    // Coalesce frame notifications. A static scene only needs a layout check.
    pub(crate) fn frame(
        &mut self,
        hwnd: HWND,
        (x, y): (i32, i32),
        w: u32,
        h: u32,
        seed: Option<&Pixmap>,
    ) -> Option<Pixmap> {
        if !PANEL_LIVE.load(Ordering::Relaxed) || NO_BORDERLESS.load(Ordering::Relaxed) {
            unsafe {
                let _ = KillTimer(hwnd, PANEL_TIMER);
            }
            self.source = None;
            self.checked = 0;
            return None;
        }
        if unsafe { IsIconic(hwnd).as_bool() } {
            unsafe {
                let _ = KillTimer(hwnd, PANEL_TIMER);
            }
            self.source = None;
            self.checked = 0;
            return None;
        }
        if self.source.is_none() {
            unsafe {
                let _ = KillTimer(hwnd, PANEL_TIMER);
            }
            self.source = Some(Backdrop::create(hwnd, false, true)?);
            unsafe {
                SetTimer(hwnd, PANEL_TIMER, PANEL_FRAME_MS, None);
            }
        }
        let src = self.source.as_mut()?;
        let r = RECT { left: x, top: y, right: x + w as i32, bottom: y + h as i32 };
        let now = now_ms();
        let changed = if src.region != r
            || src.pending.load(Ordering::Acquire)
            || now.saturating_sub(self.checked) >= PANEL_LAYOUT_RECHECK_MS
        {
            self.checked = now;
            src.handled(false);
            src.update(r)
        } else {
            src.take()
        };
        if !changed {
            return None;
        }
        if src.strips.len() == 1 && src.strips[0].0 == r && src.strips[0].1.data().chunks_exact(4).all(|p| p[3] == 255)
        {
            return Some((*src.strips[0].1).clone());
        }
        let mut pm = Pixmap::new(w, h)?;
        // Opaque even if a late tray icon adds a row beyond the opening seed.
        pm.fill(tiny_skia::Color::from_rgba8(48, 48, 52, 255));
        if let Some(bg) = seed {
            crate::gfx::blit_over(&mut pm.as_mut(), bg, 0, 0);
        }
        src.draw(r, &mut pm);
        Some(pm)
    }
}

impl Backdrop {
    pub(crate) fn new(notify: HWND, primary: bool) -> Option<Backdrop> {
        Self::create(notify, primary, false)
    }

    fn create(notify: HWND, primary: bool, panel: bool) -> Option<Backdrop> {
        if !crate::compat::desktop().borderless
            || NO_BORDERLESS.load(Ordering::Relaxed)
            || !GraphicsCaptureSession::IsSupported().ok()?
        {
            return None;
        }
        let notify = notify.0 as isize;
        let pending = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared::default());
        let jobs = Some(spawn_worker(panel, notify, pending.clone(), shared.clone())?);
        // 只有逻辑主 Dock 负责广播布局变化。各显示器仍各自接收自己的帧消息。
        Some(Backdrop {
            _layout: if primary { LayoutHooks::install(notify) } else { None },
            panel,
            notify,
            pending,
            shared,
            jobs,
            restarts: 0,
            epoch: 0,
            strips: Vec::new(),
            region: RECT::default(),
        })
    }

    /// The dock handled a WM_BACKDROP: let the next one through.
    pub(crate) fn handled(&self, layout: bool) {
        if layout {
            layout::handled();
        } else {
            self.pending.store(false, Ordering::Release);
        }
    }

    /// Stop every capture (dock hidden, or no glass wanted).
    pub(crate) fn clear(&mut self) {
        if self.region == RECT::default() {
            return;
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.pending.store(false, Ordering::Release);
        self.strips.clear();
        self.region = RECT::default(); // start again on the next render
        if let Ok(mut out) = self.shared.out.try_lock() {
            *out = None;
        }
        self.send(Job::Clear);
    }

    /// Ask the worker to bring the captures in line with the windows behind `region` (screen pixels). True when
    /// what the dock shows changed since the last call: strips arrived, or a stuck worker was dropped.
    pub(crate) fn update(&mut self, region: RECT) -> bool {
        // Layout events must still update maximization while the Dock is offscreen.
        // Only the next visible render can supply a nonempty capture region.
        if region.left >= region.right || region.top >= region.bottom {
            return false;
        }
        self.region = region;
        self.send(Job::Update(region, self.epoch));
        self.take()
    }

    /// Take the strips the worker finished. True when there were any, or the glass fell back to the wallpaper.
    pub(crate) fn take(&mut self) -> bool {
        // 断开后若未能创建替代线程，已显示的旧窗口像素也必须撤下，只重绘一次。
        if self.jobs.is_none() {
            let had_pixels = self.has_pixels();
            self.strips.clear();
            return had_pixels;
        }
        let mut changed = self.check_stuck();
        if let Ok(mut o) = self.shared.out.try_lock() {
            if let Some((_, v)) = o.take().filter(|(epoch, _)| *epoch == self.epoch) {
                self.strips = v;
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn has_pixels(&self) -> bool {
        !self.strips.is_empty()
    }

    fn send(&mut self, job: Job) {
        let Some(tx) = &self.jobs else { return };
        if let Err(e) = tx.send(job) {
            // the worker ended (its device was lost): start another
            self.replace_worker("capture worker ended");
            if let Some(tx) = &self.jobs {
                let _ = tx.send(e.0);
            }
        }
    }

    /// A job running for STUCK_MS: leave that worker (and its device) behind and start a fresh one.
    fn check_stuck(&mut self) -> bool {
        let since = self.shared.busy_since.load(Ordering::Relaxed);
        if self.jobs.is_none() || since == 0 || now_ms().saturating_sub(since) < STUCK_MS {
            return false;
        }
        let threads = [
            ("glass-capture", self.shared.worker.load(Ordering::Relaxed)),
            ("capture-close", self.shared.closer.load(Ordering::Relaxed)),
        ];
        crate::hang::report_threads("live glass capture stuck for 3 s, worker replaced", &threads);
        self.replace_worker("stuck");
        if let Some(tx) = &self.jobs {
            let _ = tx.send(Job::Update(self.region, self.epoch));
        }
        let had = !self.strips.is_empty();
        self.strips.clear();
        had
    }

    fn replace_worker(&mut self, _why: &str) {
        self.jobs = None;
        // 即使重启额度耗尽，也必须断开最后一个 worker 的迟到输出。
        self.shared = Arc::new(Shared::default());
        self.pending = Arc::new(AtomicBool::new(false));
        self.restarts += 1;
        if self.restarts > MAX_RESTARTS {
            return; // wallpaper glass for the rest of the run
        }
        device::reset_cache();
        self.jobs = spawn_worker(self.panel, self.notify, self.pending.clone(), self.shared.clone());
    }

    pub(crate) fn region(&self) -> RECT {
        self.region
    }

    /// Draw the captured windows, bottom to top, over `out` (the wallpaper under `region` already in it).
    pub(crate) fn draw(&self, region: RECT, out: &mut Pixmap) {
        for (r, pm) in &self.strips {
            out.draw_pixmap(
                r.left - region.left,
                r.top - region.top,
                pm.as_ref().as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
    }
}

#[cfg(test)]
mod idle_tests;
