//! 采集线程独占会话清单、暂存纹理和窗口次序。通过 Shared 交还已完成的图层。
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

use tiny_skia::Pixmap;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::cleanup::ResizeSignal;
use super::device::{capture_device, SharedDevice};
use super::regions::{intersect, source_strip, visible_region, windows_under};
use super::session::spawn_closer;
use super::{now_ms, readback, Captures, Job, Shared, Strip, WM_BACKDROP};

const IDLE_DEVICE_MS: u64 = 1250;
const FIRST_FRAME_WAIT_MS: u64 = 185;
const PANEL_REBIND_MS: u64 = 155;

fn staging_fits(existing: Option<(u32, u32)>, w: u32, h: u32) -> bool {
    existing.is_some_and(|(sw, sh)| sw >= w && sh >= h)
}

fn active_order<T>(list: &[(isize, RECT)], caps: &HashMap<isize, T>) -> Vec<isize> {
    list.iter().map(|(h, _)| *h).filter(|h| caps.contains_key(h)).collect()
}

fn front_ready(first: Option<Option<bool>>, panel: bool) -> bool {
    match first {
        None => true,
        Some(Some(has_crop)) => has_crop,
        Some(None) => !panel,
    }
}

fn release_idle(active: &mut Option<(SharedDevice, Captures)>, shared: &Shared) {
    // 最后一个 GPU 引用的 Release 也可能进入驱动。不能在这段时间把 worker 标为空闲。
    shared.busy_since.store(now_ms(), Ordering::Relaxed);
    drop(active.take());
    shared.busy_since.store(0, Ordering::Relaxed);
}

pub(super) fn spawn_worker(
    panel: bool,
    notify: isize,
    pending: Arc<AtomicBool>,
    shared: Arc<Shared>,
) -> Option<Sender<Job>> {
    let (tx, rx) = channel::<Job>();
    std::thread::Builder::new()
        .name("glass-capture".into())
        .spawn(move || {
            shared.worker.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
            crate::hang::register("glass-capture");
            let _com = crate::platform::com::mta();
            // A clear desktop needs neither a capture session nor a graphics device.
            let mut active: Option<(SharedDevice, Captures)> = None;
            let Some(closer) = spawn_closer(shared.clone(), notify, &pending) else { return };
            let mut first_deadline: Option<u64> = None;
            let mut epoch = 0;
            let mut empty_since = std::time::Instant::now();
            loop {
                use std::sync::mpsc::RecvTimeoutError;
                let mut job = if let Some(deadline) = first_deadline {
                    match rx.recv_timeout(std::time::Duration::from_millis(deadline.saturating_sub(now_ms()))) {
                        Ok(j) => j,
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {
                            // No texture from an inaccessible window. Drop stale pixels once,
                            // without polling, and accept a late frame normally.
                            if let Some((_, c)) = &active {
                                if let Ok(mut o) = shared.out.lock() {
                                    *o = Some((epoch, c.strips()));
                                }
                                unsafe {
                                    let _ = PostMessageW(HWND(notify as *mut _), WM_BACKDROP, WPARAM(2), LPARAM(0));
                                }
                            }
                            first_deadline = None;
                            continue;
                        }
                    }
                } else if active.as_ref().is_some_and(|(_, c)| c.caps.is_empty()) {
                    let wait = std::time::Duration::from_millis(IDLE_DEVICE_MS).saturating_sub(empty_since.elapsed());
                    if wait.is_zero() {
                        release_idle(&mut active, &shared);
                        continue;
                    }
                    match rx.recv_timeout(wait) {
                        Ok(j) => j,
                        Err(RecvTimeoutError::Timeout) => {
                            release_idle(&mut active, &shared);
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                } else {
                    let Ok(j) = rx.recv() else { break };
                    j
                };
                while let Ok(j) = rx.try_recv() {
                    job = j; // only the latest region matters
                }
                shared.busy_since.store(now_ms(), Ordering::Relaxed);
                if active.is_none() {
                    let needed = match &job {
                        Job::Update(r, _) => !windows_under(&visible_region(*r, panel)).is_empty(),
                        Job::Clear => false,
                    };
                    if !needed {
                        shared.busy_since.store(0, Ordering::Relaxed);
                        continue;
                    }
                    let Some(device) = capture_device() else {
                        shared.busy_since.store(0, Ordering::Relaxed);
                        return;
                    };
                    let (dev, ctx, rt) = device.as_ref().clone();
                    let staging_resized = ResizeSignal::new(closer.tx.clone());
                    active = Some((
                        device,
                        Captures {
                            panel,
                            last_rebind: 0,
                            dev,
                            ctx,
                            rt,
                            caps: HashMap::new(),
                            order: Vec::new(),
                            notify,
                            pending: pending.clone(),
                            staging: None,
                            staging_resized,
                            region: RECT::default(),
                            closer: closer.clone(),
                        },
                    ));
                    empty_since = std::time::Instant::now();
                }
                let (_, c) = active.as_mut().unwrap();
                let had_windows = !c.caps.is_empty();
                let changed = match job {
                    Job::Update(r, next) => {
                        // A fast reveal may have coalesced the Clear message.
                        // Do not reuse a crop or a first-frame deadline across that boundary.
                        if epoch != next {
                            c.clear();
                            first_deadline = None;
                            epoch = next;
                        }
                        c.update(r)
                    }
                    Job::Clear => {
                        c.clear();
                        first_deadline = None;
                        false
                    }
                };
                if had_windows && c.caps.is_empty() {
                    empty_since = std::time::Instant::now();
                    c.staging = None;
                }
                shared.busy_since.store(0, Ordering::Relaxed);
                // Until the frontmost source is ready, keep the pre-open image.
                let ready = front_ready(c.order.first().map(|h| c.caps.get(h).map(|cap| cap.crop.is_some())), panel);
                if ready {
                    first_deadline = None;
                } else if changed && !panel {
                    first_deadline.get_or_insert(now_ms() + FIRST_FRAME_WAIT_MS);
                }
                if changed && ready {
                    if let Ok(mut o) = shared.out.lock() {
                        *o = Some((epoch, c.strips()));
                    }
                    unsafe {
                        let _ = PostMessageW(HWND(notify as *mut _), WM_BACKDROP, WPARAM(2), LPARAM(0));
                    }
                }
            }
        })
        .ok()?;
    Some(tx)
}

impl Captures {
    fn clear(&mut self) {
        self.caps.clear();
        self.order.clear();
        self.region = RECT::default();
    }

    /// Copy `r` (texture pixels) of `tex` to the CPU.
    fn read(&mut self, tex: &ID3D11Texture2D, r: RECT) -> Option<Pixmap> {
        let (w, h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
        let mut pm = Pixmap::new(w, h)?;
        unsafe {
            // SAFETY: r 已在 update_list 中裁切到源纹理边界，暂存纹理宽高不小于 (w, h)。
            // 按容量复用可避免多窗口尺寸交替时每帧重建 D3D11 暂存纹理。
            if !staging_fits(self.staging.as_ref().map(|s| (s.1, s.2)), w, h) {
                let d = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                };
                let mut t = None;
                self.dev.CreateTexture2D(&d, None, Some(&mut t)).ok()?;
                let replaced = self.staging.is_some();
                self.staging = Some((t?, w, h));
                if replaced {
                    self.staging_resized.notify(&self.ctx);
                }
            }
            let st = &self.staging.as_ref()?.0;
            let bx = D3D11_BOX {
                left: r.left as u32,
                top: r.top as u32,
                front: 0,
                right: r.right as u32,
                bottom: r.bottom as u32,
                back: 1,
            };
            self.ctx.CopySubresourceRegion(st, 0, 0, 0, 0, tex, 0, Some(&bx));
            // SAFETY: 上方保证暂存纹理为 BGRA8 且宽高不小于 target。此 worker 独占它的映射。
            readback::read_staging(&self.ctx, st, &mut pm)?;
        }
        Some(pm)
    }

    /// Bring the captures in line with the windows behind `region` (screen pixels) and re-read the strips
    /// that changed. True when what the dock shows would look different.
    fn update(&mut self, region: RECT) -> bool {
        // The transparent margin carries only a painted shadow. A sliver of
        // uncovered margin must not start a second full window capture.
        // Keep the original region for sampling the blur beyond the lens.
        let list = windows_under(&visible_region(region, self.panel));
        self.update_list(region, list)
    }

    fn update_list(&mut self, region: RECT, list: Vec<(isize, RECT)>) -> bool {
        let region_moved = region != self.region;
        if self.panel && (region_moved || list.iter().any(|(h, r)| self.caps.get(h).is_some_and(|cap| cap.rect != *r)))
        {
            // Don't churn capture sessions during a continuous drag.
            let now = now_ms();
            if self.last_rebind != 0 && now.saturating_sub(self.last_rebind) < PANEL_REBIND_MS {
                return false;
            }
            self.last_rebind = now;
        }
        self.region = region;
        let before = self.caps.len();
        let panel = self.panel;
        self.caps.retain(|h, cap| list.iter().any(|(w, r)| w == h && (!panel || (!region_moved && cap.rect == *r))));
        let mut changed = self.caps.len() != before;
        for (h, bounds) in &list {
            if !self.caps.contains_key(h) {
                if let Some(c) = self.start(*h, *bounds) {
                    self.caps.insert(*h, c);
                }
            }
        }
        let order = active_order(&list, &self.caps);
        changed |= order != self.order;
        self.order = order;
        for (h, rect) in &list {
            let Some(cap) = self.caps.get(h) else { continue };
            let latest = cap.latest.clone();
            let mut l = latest.lock().unwrap();
            l.view = source_strip(*rect, region);
            let Some(tex) = l.tex.clone() else { continue };
            if !(l.fresh || region_moved || cap.rect != *rect || cap.crop.is_none()) {
                continue;
            }
            l.fresh = false;
            let (tw, th) = (l.w as i32, l.h as i32);
            drop(l);
            let cr = if panel { intersect(rect, &region).unwrap_or_default() } else { *rect };
            // the frame covers the window's visible frame bounds
            let crop = intersect(&cr, &region).and_then(|vis| {
                let t = RECT {
                    left: (vis.left - cr.left).clamp(0, tw),
                    top: (vis.top - cr.top).clamp(0, th),
                    right: (vis.right - cr.left).clamp(0, tw),
                    bottom: (vis.bottom - cr.top).clamp(0, th),
                };
                (t.right > t.left && t.bottom > t.top).then_some(())?;
                let pm = self.read(&tex, t)?;
                Some((
                    RECT {
                        left: cr.left + t.left,
                        top: cr.top + t.top,
                        right: cr.left + t.right,
                        bottom: cr.top + t.bottom,
                    },
                    Arc::new(pm),
                ))
            });
            let cap = self.caps.get_mut(h).unwrap();
            let same = match (&cap.crop, &crop) {
                (Some((ra, a)), Some((rb, b))) => ra == rb && a.data() == b.data(),
                (None, None) => true,
                _ => false,
            };
            changed |= !same;
            // Start()/retain() compare the complete window bounds. The cropped
            // screen rectangle belongs exclusively to cap.crop.
            cap.rect = *rect;
            cap.crop = crop;
        }
        changed
    }

    /// The crops to draw, bottom to top.
    fn strips(&self) -> Vec<Strip> {
        self.order.iter().rev().filter_map(|h| self.caps.get(h)?.crop.clone()).collect()
    }
}

#[test]
#[ignore]
fn capture_switch_live() {
    let _com = crate::platform::com::mta();
    let region = RECT { left: -32000, top: -32000, right: 32000, bottom: 32000 };
    let list: Vec<_> = windows_under(&region)
        .into_iter()
        .filter(|(_, r)| r.right - r.left > 460 && r.bottom - r.top > 360)
        .take(2)
        .collect();
    assert_eq!(list.len(), 2, "need two visible application windows");
    let device = capture_device().unwrap();
    let (dev, ctx, rt) = device.as_ref().clone();
    let pending = Arc::new(AtomicBool::new(false));
    let closer = spawn_closer(Arc::new(Shared::default()), 0, &pending).unwrap();
    let staging_resized = ResizeSignal::new(closer.tx.clone());
    let mut c = Captures {
        panel: true,
        last_rebind: 0,
        dev,
        ctx,
        rt,
        caps: HashMap::new(),
        order: Vec::new(),
        notify: 0,
        pending,
        staging: None,
        staging_resized,
        region: RECT::default(),
        closer,
    };
    for i in 0..5 {
        let (h, r) = list[i % 2];
        let roi = RECT {
            left: r.left + 48,
            top: r.top + 80,
            right: r.left + 400,
            bottom: r.top + if c.panel { 304 } else { 142 },
        };
        let t = now_ms();
        loop {
            c.update_list(roi, vec![(h, r)]);
            if c.caps.get(&h).is_some_and(|cap| cap.crop.is_some()) {
                break;
            }
            assert!(now_ms() - t < 1600, "source unavailable");
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        println!("panel={} first crop={}ms", c.panel, now_ms() - t);
        let same = c.caps[&h].latest.clone();
        for _ in 0..4 {
            std::thread::sleep(std::time::Duration::from_millis(55));
            c.update_list(roi, vec![(h, r)]);
            assert_eq!(c.caps[&h].rect, r);
            assert!(Arc::ptr_eq(&same, &c.caps[&h].latest));
            assert_eq!(c.strips()[0].0, roi);
        }
        if i == 0 {
            c.clear();
            c.panel = false;
        }
    }
}

#[cfg(test)]
mod worker_tests {
    use super::*;

    #[test]
    fn staging_fits_reuses_larger_buffers_without_churn() {
        assert!(!staging_fits(None, 320, 120));
        assert!(staging_fits(Some((320, 120)), 320, 120));
        assert!(staging_fits(Some((640, 240)), 320, 120));
        assert!(staging_fits(Some((640, 240)), 1, 240));
        assert!(!staging_fits(Some((319, 240)), 320, 120));
        assert!(!staging_fits(Some((640, 119)), 320, 120));
    }

    #[test]
    fn active_order_excludes_failed_starts_so_panels_cannot_stall() {
        let r = RECT::default();
        let list = vec![(10, r), (20, r), (30, r)];
        let mut caps = HashMap::new();
        caps.insert(20, true);
        caps.insert(30, false);
        let order = active_order(&list, &caps);
        assert_eq!(order, vec![20, 30]);
        assert!(front_ready(order.first().map(|h| caps.get(h).copied()), true));
        assert!(!front_ready(Some(None), true));
        assert!(front_ready(Some(None), false));
        assert!(front_ready(None, true));
    }
}
