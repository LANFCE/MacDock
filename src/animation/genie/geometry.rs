//! 计算窗口外观、时序、网格和 CPU 光栅化。此处不管理真实窗口的显示状态。
use super::*;

#[derive(Clone, Copy, Debug)]
pub(crate) struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl R {
    pub(super) fn right(&self) -> f64 {
        self.x + self.w
    }
    pub(super) fn bottom(&self) -> f64 {
        self.y + self.h
    }
    pub(super) fn grow(&self, m: f64) -> R {
        R { x: self.x - m, y: self.y - m, w: self.w + 2.0 * m, h: self.h + 2.0 * m }
    }
    pub(super) fn union(&self, o: &R) -> R {
        let (l, t) = (self.x.min(o.x), self.y.min(o.y));
        R { x: l, y: t, w: self.right().max(o.right()) - l, h: self.bottom().max(o.bottom()) - t }
    }
}

pub(super) fn frame_bounds(area: R, win: R, margin: f64) -> R {
    area.union(&win.grow(margin))
}

/// The look of a window at `win` (screen pixels) the way DWM draws it: rounded corners on Windows 11 and a
/// soft shadow, scaled to its monitor's DPI. A maximized window (it fills the work area) has neither.
pub(super) fn look_of(win: R) -> Look {
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let rc = RECT { left: win.x as i32, top: win.y as i32, right: win.right() as i32, bottom: win.bottom() as i32 };
    let (mut s, mut maxed) = (1.0f32, false);
    unsafe {
        let mon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (0u32, 0u32);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
            s = dx as f32 / 96.0;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            let w = mi.rcWork;
            maxed =
                rc.left <= w.left + 1 && rc.top <= w.top + 1 && rc.right >= w.right - 1 && rc.bottom >= w.bottom - 1;
        }
    }
    if maxed {
        return Look::flat(win.w, win.h);
    }
    let (sigma, drop) = (SHADOW_SIGMA * s, SHADOW_DROP * s);
    Look {
        w: win.w as f32,
        h: win.h as f32,
        margin: (drop + 3.0 * sigma).ceil(),
        radius: if crate::compat::desktop().rounded { CORNER * s } else { 0.0 },
        sigma,
        shadow: SHADOW_ALPHA,
        drop,
    }
}

/// Windows 11's window corner radius and (roughly) its active-window shadow, at 100% scale.
const CORNER: f32 = 8.0;
const SHADOW_SIGMA: f32 = 10.0;
const SHADOW_DROP: f32 = 4.0;
const SHADOW_ALPHA: f32 = 0.32;
/// The most any look grows a window by (at 300% scale), so the overlay always has room for the shadow.
#[cfg(test)]
pub(super) const MARGIN_MAX: f64 = 3.0 * (SHADOW_DROP as f64 + 3.0 * SHADOW_SIGMA as f64) + 1.0;

pub(super) fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn half_cosine(t: f64) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    0.5 - 0.5 * (std::f64::consts::PI * t).cos()
}

// Match the leading edge's arrival to the end of the bend. Geometry and timing
// reference: https://www.raphaelsalaja.com/work/genie
fn phases(win: R, icon: R, p: f64, travel: f64) -> (f64, f64) {
    let gap = icon.y - win.bottom();
    let sides = (win.x - icon.x).abs() + (win.right() - icon.right()).abs();
    let weight = |d: f64| (0.5 * d).ln_1p().max(1.0);
    let bend = weight((sides / 8.0).max(-2.0 * gap));
    let slide = weight(travel);
    let reach = slide * (1.0 - 2.0 * (gap / travel).clamp(0.0, 1.0)).acos() / std::f64::consts::PI;
    // Let the upper edge start moving while the neck forms, even on maximized windows.
    let delay = (bend - reach).max(0.0).min(slide * 0.46);
    let t = p.clamp(0.0, 1.0) * (slide + delay);
    (half_cosine(t / (delay + reach).max(0.001)), half_cosine((t - delay) / slide))
}

/// The display refresh a frame presented now will show at, and the refresh period, both in seconds on the QPC
/// clock. Animation time taken from it advances in exact refresh steps, so the motion stays even however late
/// in the loop the frame is drawn (Instant::now() there jitters by a millisecond or two, which at genie speed
/// is several pixels of stutter). None when DWM gives no timing.
pub(super) fn next_vblank() -> Option<(f64, f64)> {
    unsafe {
        let mut ti = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        DwmGetCompositionTimingInfo(HWND::default(), &mut ti).ok()?;
        let (mut now, mut freq) = (0i64, 0i64);
        QueryPerformanceCounter(&mut now).ok()?;
        QueryPerformanceFrequency(&mut freq).ok()?;
        let (vb, per) = (ti.qpcVBlank as f64, ti.qpcRefreshPeriod as f64);
        if per <= 0.0 || freq <= 0 || vb <= 0.0 {
            return None;
        }
        // floor, not round: a stale qpcVBlank (DWM not updated it yet) then still lands on the right refresh
        let k = ((now as f64 - vb) / per).floor().max(0.0);
        let f = freq as f64;
        Some(((vb + (k + 1.0) * per) / f, per / f))
    }
}

/// Which way a window pours into its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pour {
    /// a bottom dock: down onto the icon's top
    Down,
    /// a left dock: toward decreasing X, into the icon's right edge
    Left,
    /// a right dock: toward increasing X, into the icon's left edge
    Right,
}

/// Window and icon in the space `shape` already knows. Y runs toward the icon's inward edge and
/// increases along the way; X is the screen's other axis. The icon is a one-pixel lip on that edge.
pub(super) fn shaped_pair(win: R, icon: R, pour: Pour) -> (R, R) {
    match pour {
        Pour::Down => (win, icon),
        Pour::Left => (
            R { x: win.y, y: -(win.x + win.w), w: win.h, h: win.w },
            R { x: icon.y, y: -(icon.x + icon.w), w: icon.h, h: 1.0 },
        ),
        Pour::Right => {
            (R { x: win.y, y: win.x, w: win.h, h: win.w }, R { x: icon.y, y: icon.x - 1.0, w: icon.h, h: 1.0 })
        }
    }
}

/// Genie rows in screen pixels. A bottom dock is `(left, right, y)`. A side dock is `(top, bottom, x)`:
/// the funnel runs sideways and finishes on the icon's inward edge.
pub(crate) fn shape_toward(win: R, icon: R, p: f64, pour: Pour) -> [(f64, f64, f64); ROWS + 1] {
    if pour == Pour::Down {
        return shape(win, icon, p);
    }
    let (win_s, icon_s) = shaped_pair(win, icon, pour);
    shape(win_s, icon_s, p).map(|(l, r, y)| {
        let x = if pour == Pour::Left { -y } else { y };
        (l, r, x)
    })
}

/// Genie: first the sides bend into a funnel towards the icon (squeeze), then every row slides down and piles
/// up at the icon's inward edge (slide). p = 0 is the window, p = 1 is fully inside the icon.
/// Returns (left, right, y) per row edge, screen pixels.
pub(super) fn shape(win: R, icon: R, p: f64) -> [(f64, f64, f64); ROWS + 1] {
    let travel = (icon.y - win.y).max(1.0);
    let (squeeze, slide) = phases(win, icon, p, travel);
    // Preserve the original bottom row on the first frame of an overlapping window.
    let lip = win.y + travel + (win.h - travel).max(0.0) * (1.0 - squeeze);
    // Peak stretch is reached just before mid-travel; the last rows then
    // settle gradually. Keep the row derivative positive in either direction.
    let stretch = 0.325 * 4.0 * slide * (1. - slide) * (1.14 - 0.28 * slide);
    // Phase-locked to the playhead, so reversing retraces the same mesh.
    // Accelerate the neck first, then let the shoulder relax as the tail drains.
    let pulse = 4. * slide * (1. - slide);
    let recoil = 0.089 * (std::f64::consts::TAU * slide).sin();
    let waist = (0.415 + 0.055 * (win.w / travel - 1.).clamp(0., 1.) + 0.025 * pulse).min(0.49);
    let taper = waist * (win.w - icon.w).max(0.);
    std::array::from_fn(|i| {
        let v = i as f64 / ROWS as f64;
        // Stretch the leading rows slightly as they drain into the icon. The derivative
        // with respect to v remains positive, so scanlines cannot fold on reversal.
        // The shoulder follows the leading edge, then relaxes into the mouth.
        // Motion within the stream vanishes at both ends of the texture.
        let flow = (stretch + recoil * (2. * v - 1.)) * v * (1.0 - v);
        let y = (win.y + win.h * (v + flow) + travel * slide).min(lip);
        // Pull the waist in sooner without changing the centre trajectory.
        let f = half_cosine((y - win.y) / travel);
        let bend = (f + (0.18 + 0.075 * pulse) * f * (1. - f) * squeeze) * squeeze;
        // A wider shoulder taper with a narrow, fixed mouth. Bound the inset
        // by the remaining width so short and very wide windows stay ordered.
        // Bound the taper by the unconsumed width, even for ultrawide
        // windows. A slight release follows peak compression.
        let inset = 0.26 * icon.w * bend + taper * bend * (1. - bend) * squeeze;
        let l = win.x + (icon.x - win.x) * bend + inset;
        let r = win.right() + (icon.right() - win.right()) * bend - inset;
        (l, r, y)
    })
}

/// Rasterize the strip mesh into `dst` (premultiplied BGRA, `stride` px per row), whose top-left pixel sits at
/// screen (`ox`, `oy`). Scanline by scanline: find the strip, interpolate its edges, sample bilinearly in
/// fixed point (two channels per u32 lane pair). Lines go out in small blocks that threads pull from a shared
/// counter, so fast and slow cores (P/E, or parked cores on battery) finish together.
pub(super) fn raster(
    dst: &mut [u8],
    stride: usize,
    ox: f64,
    oy: f64,
    w: usize,
    h: usize,
    rows: &[(f64, f64, f64)],
    tex: &Pixmap,
) -> bool {
    const BLOCK: usize = 24;
    if w == 0 || h == 0 || w > stride || rows.len() <= ROWS {
        return false;
    }
    // dst 可能从画布中途开始。最后一行只需包含实际绘制宽度，不要求尾部补齐步长。
    let pixels = dst.as_chunks_mut::<4>().0;
    let end = (h - 1).checked_mul(stride).and_then(|at| at.checked_add(w));
    if end.is_none_or(|end| end > pixels.len()) {
        return false;
    }
    let blocks = h.div_ceil(BLOCK);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16).min(blocks).max(1);
    let (tw, th) = (tex.width() as usize, tex.height() as usize);
    let td = tex.data().as_chunks::<4>().0;
    let base = pixels.as_mut_ptr().expose_provenance();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || loop {
        let b = next.fetch_add(1, Ordering::Relaxed);
        if b >= blocks {
            return;
        }
        let mut seg = 0usize;
        for ly in b * BLOCK..((b + 1) * BLOCK).min(h) {
            // SAFETY: 末行范围已验证，w <= stride，原子计数器给每个块唯一所有者。
            // 工作线程均在 scope 内结束，期间主线程不再访问 pixels。四字节数组只需字节对齐。
            let line = unsafe {
                let ptr = std::ptr::with_exposed_provenance_mut::<[u8; 4]>(base);
                std::slice::from_raw_parts_mut(ptr.add(ly * stride), w)
            };
            line.fill([0; 4]);
            let yc = oy + ly as f64 + 0.5;
            let (top, bot) = (rows[0].2, rows[ROWS].2);
            let vc = ((yc - top + 0.5).clamp(0.0, 1.0)) * ((bot - yc + 0.5).clamp(0.0, 1.0));
            if vc <= 0.0 || bot - top < 1e-3 {
                continue; // also: fully collapsed into the icon's edge, nothing left to draw
            }
            let yy = yc.clamp(top, bot - 1e-6);
            while seg + 1 < ROWS && rows[seg + 1].2 <= yy {
                seg += 1;
            }
            while seg > 0 && rows[seg].2 > yy {
                seg -= 1;
            }
            let (a, b2) = (rows[seg], rows[seg + 1]);
            let span = b2.2 - a.2;
            if span <= 1e-6 {
                continue;
            }
            let t = ((yy - a.2) / span).clamp(0.0, 1.0);
            let l = a.0 + (b2.0 - a.0) * t;
            let r = a.1 + (b2.1 - a.1) * t;
            if r - l < 0.01 {
                continue;
            }
            let v = (seg as f64 + t) / ROWS as f64;
            let sy = (v * th as f64 - 0.5).clamp(0.0, (th - 1) as f64);
            let y0t = sy as usize;
            let fy = (sy.fract() * 256.0) as u32;
            let y1t = (y0t + 1).min(th - 1);
            let (row0, row1) = (&td[y0t * tw..y0t * tw + tw], &td[y1t * tw..y1t * tw + tw]);
            let x_from = ((l - ox - 1.0).floor().max(0.0)) as usize;
            let x_to = ((r - ox + 1.0).ceil().max(0.0) as usize).min(w);
            // texture x as a linear function of the output x, 16.16 fixed point
            let ds = tw as f64 / (r - l);
            let s0 = ((ox + x_from as f64 + 0.5 - l) * ds - 0.5) * 65536.0;
            let (s0, ds) = (s0 as i64, (ds * 65536.0) as i64);
            let smax = ((tw - 1) as i64) << 16;
            let vc8 = (vc * 256.0 + 0.5) as u32;
            // interior pixels are fully covered horizontally; only the edge pixels need the slow path
            let in_from = (l - ox + 0.5).ceil().max(0.0) as usize;
            let in_to = ((r - ox - 0.5).floor().max(0.0) as usize).min(w);
            for x in x_from..x_to {
                let cov8 = if x >= in_from && x < in_to {
                    vc8
                } else {
                    let xc = ox + x as f64 + 0.5;
                    let c = (xc - l + 0.5).clamp(0.0, 1.0) * (r - xc + 0.5).clamp(0.0, 1.0) * vc;
                    (c * 256.0 + 0.5) as u32
                };
                if cov8 == 0 {
                    continue;
                }
                let sx = (s0 + (x - x_from) as i64 * ds).clamp(0, smax);
                let x0t = (sx >> 16) as usize;
                let fx = ((sx >> 8) & 0xFF) as u32;
                let x1t = (x0t + 1).min(tw - 1);
                let top = lerp2(u32::from_le_bytes(row0[x0t]), u32::from_le_bytes(row0[x1t]), fx);
                let btm = lerp2(u32::from_le_bytes(row1[x0t]), u32::from_le_bytes(row1[x1t]), fx);
                let mut c = lerp2(top, btm, fy) & 0x00FF_FFFF;
                if cov8 < 256 {
                    let rb = (((c & 0x00FF_00FF) * cov8) >> 8) & 0x00FF_00FF;
                    let g = (((c & 0x0000_FF00) * cov8) >> 8) & 0x0000_FF00;
                    c = rb | g;
                }
                line[x] = (c | (cov8.min(255) << 24)).to_le_bytes();
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 1..threads {
            s.spawn(&work);
        }
        work();
    });
    true
}

/// Blend two BGRA pixels, f in 0..=256 towards `b`, two channels per masked lane.
#[inline(always)]
fn lerp2(a: u32, b: u32, f: u32) -> u32 {
    let g = 256 - f;
    let rb = (((a & 0x00FF_00FF) * g + (b & 0x00FF_00FF) * f) >> 8) & 0x00FF_00FF;
    let ag = (((a >> 8) & 0x00FF_00FF) * g + ((b >> 8) & 0x00FF_00FF) * f) & 0xFF00_FF00;
    rb | ag
}

pub(super) fn raster_scratch(width: f64, height: f64) -> Option<(usize, usize, Vec<u8>)> {
    if !width.is_finite() || !height.is_finite() || width < 0. || height < 0. {
        return None;
    }
    let w = (width.ceil() as usize).max(1).checked_add(2)?;
    let h = (height.ceil() as usize).max(1).checked_add(2)?;
    let len = w.checked_mul(h)?.checked_mul(4)?;
    let mut data = Vec::new();
    data.try_reserve_exact(len).ok()?;
    data.resize(len, 0);
    Some((w, h, data))
}
