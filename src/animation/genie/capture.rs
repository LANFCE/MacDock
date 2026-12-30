//! 限制截图范围和并发，按屏幕与窗口来源选择捕获路径。分组读回由调用方核验窗口身份。
use super::*;

/// Copies a window's pixels straight off the screen (the window in front is what's visible there), shrunk to
/// at most `max_w` px wide by GDI (HALFTONE) so no bigger bitmap is ever allocated.
pub(crate) fn grab(r: RECT, max_w: i32) -> Option<Pixmap> {
    screen_frame(r, max_w, None).map(|(img, _)| img)
}

// The captured DIB doubles as the first cover. Keep only the owned snapshot
// after UpdateLayeredWindow copies it, including on the failure paths.
pub(super) fn screen_frame(r: RECT, max_w: i32, arm: Option<(HWND, HWND)>) -> Option<(Pixmap, bool)> {
    let (w, h) = (r.right.checked_sub(r.left)?, r.bottom.checked_sub(r.top)?);
    let dw = w.min(max_w);
    if dw <= 0 || h <= 0 {
        return None;
    }
    let dh = ((h as f64 * dw as f64 / w as f64).round() as i32).max(1);
    let size = IntSize::from_wh(dw as u32, dh as u32)?;
    let mut sf = Surface::new(size.width(), size.height())?;
    unsafe {
        let screen = GetDC(HWND::default());
        if screen.0.is_null() {
            return None;
        }
        let dc = sf.dc();
        let copied = if w == dw {
            BitBlt(dc, 0, 0, w, h, screen, r.left, r.top, SRCCOPY)
        } else {
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            StretchBlt(dc, 0, 0, dw, dh, screen, r.left, r.top, w, h, SRCCOPY).ok()
        };
        let flushed = GdiFlush();
        ReleaseDC(HWND::default(), screen);
        copied.ok()?;
        if !flushed.as_bool() {
            return None;
        }
        for px in sf.bytes().chunks_exact_mut(4) {
            px[3] = 255;
        }
        let mut shown = false;
        if let Some((target, overlay)) = arm {
            if IsIconic(target).as_bool() {
                return None;
            }
            if dw == w && w as i64 * h as i64 <= 9_000_000 {
                sf.present(overlay, r.left, r.top);
                let _ = ShowWindow(overlay, SW_SHOWNOACTIVATE);
                shown = true;
            }
        }
        Some((Pixmap::from_vec(sf.bytes().to_vec(), size)?, shown))
    }
}

// Only used after the exact PNG is durable. Box average directly into the
// fallback so a 4K image needs no half-size or floating-point scratch frame.
pub(super) fn cold_frame(src: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let scale = (384. / w as f64).min((110000. / (w * h) as f64).sqrt()).min(1.);
    let dw = ((w as f64 * scale).floor() as usize).max(1);
    let dh = ((h as f64 * scale).floor() as usize).max(1);
    let mut out = Pixmap::new(dw as u32, dh as u32)?;
    for (y, row) in out.data_mut().chunks_exact_mut(dw * 4).enumerate() {
        let (top, bottom) = (y * h / dh, (y + 1) * h / dh);
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let (l, r) = (x * w / dw, (x + 1) * w / dw);
            let n = ((bottom - top) * (r - l)) as u32;
            let mut sum = [n / 2; 4];
            for j in top..bottom {
                for p in src.data()[(j * w + l) * 4..(j * w + r) * 4].chunks_exact(4) {
                    for c in 0..4 {
                        sum[c] += p[c] as u32;
                    }
                }
            }
            for c in 0..4 {
                px[c] = (sum[c] / n) as u8;
            }
        }
    }
    Some(out)
}

#[test]
fn cold_fallback_bounds_landscape_and_portrait() {
    for (w, h) in [(1921, 1081), (703, 1601), (770, 443)] {
        let mut frame = Pixmap::new(w, h).unwrap();
        frame.fill(tiny_skia::Color::WHITE);
        let small = cold_frame(&frame).unwrap();
        assert!(small.width() <= 384 && small.data().len() <= 440000);
        assert!(small.data().iter().all(|&v| v == 255));
    }
}

pub(crate) fn release_free_heap() -> windows::core::Result<()> {
    use windows::Win32::System::Memory::{GetProcessHeap, HeapOptimizeResources, HeapSetInformation};
    use windows::Win32::System::SystemServices::{
        HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION,
    };
    let info = HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, Flags: 0 };
    unsafe {
        HeapSetInformation(
            GetProcessHeap()?,
            HeapOptimizeResources,
            Some(std::ptr::addr_of!(info).cast()),
            std::mem::size_of_val(&info),
        )
    }
}

#[test]
fn heap_cooling_preserves_live_pixels() {
    let pixels = vec![72u8; 1024 * 1024];
    release_free_heap().unwrap();
    assert!(pixels.iter().all(|&p| p == 72));
}

fn virtual_screen() -> R {
    unsafe {
        R {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN) as f64,
            y: GetSystemMetrics(SM_YVIRTUALSCREEN) as f64,
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN) as f64,
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN) as f64,
        }
    }
}

// A screen StretchBlt can keep the virtual desktop mapped for minutes.
// For periodic reads ask just the foreground window for its pixels. One
// outstanding print at most, with a timed fallback for stuck or black clients.
pub(super) fn periodic_image(key: isize, rect: RECT, limit: i32, window_only: bool) -> Option<Pixmap> {
    use std::sync::atomic::AtomicBool;
    static PRINTING: AtomicBool = AtomicBool::new(false);
    struct Permit;
    impl Drop for Permit {
        fn drop(&mut self) {
            PRINTING.store(false, Ordering::Release);
        }
    }
    let h = hwnd_of(key);
    if unsafe { GetForegroundWindow() } != h {
        return None;
    }
    if !unsafe { IsHungAppWindow(h) }.as_bool()
        && PRINTING.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok()
    {
        let permit = Permit;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let _ = std::thread::Builder::new().name("snapshot-print".into()).spawn(move || {
            let _permit = permit;
            let _ = tx.send(print_scaled(hwnd_of(key), rect, limit));
        });
        if let Ok(Some(image)) = rx.recv_timeout(Duration::from_millis(150)) {
            return Some(image);
        }
    }
    if window_only || unsafe { GetForegroundWindow() } != h || unsafe { IsIconic(h) }.as_bool() {
        return None;
    }
    grab(rect, limit)
}

pub(super) enum PrintSize {
    // 周期截图限制原窗口面积，允许按宽度缩小；窗口扇和分组动画保留原分辨率。
    Scaled(i32),
    Original(i32),
}

pub(super) struct PrintCrop {
    outer_w: i32,
    outer_h: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    pub(super) output_w: i32,
}

impl PrintCrop {
    pub(super) fn new(outer: RECT, frame: RECT, mode: PrintSize) -> Option<Self> {
        if frame.left < outer.left
            || frame.top < outer.top
            || frame.right > outer.right
            || frame.bottom > outer.bottom
            || frame.right <= frame.left
            || frame.bottom <= frame.top
        {
            return None;
        }
        let outer_w = outer.right.checked_sub(outer.left)?;
        let outer_h = outer.bottom.checked_sub(outer.top)?;
        // 与 Surface 的 32 位 DIB 字节上限一致。先检查乘积，再计算任何行偏移。
        let pixels = outer_w.checked_mul(outer_h)?;
        pixels.checked_mul(4)?;
        let w = frame.right.checked_sub(frame.left)?;
        let h = frame.bottom.checked_sub(frame.top)?;
        let output_w = match mode {
            PrintSize::Scaled(limit) if limit > 0 && pixels <= 4_300_000 => w.min(limit),
            PrintSize::Original(limit) if w <= limit => w,
            _ => return None,
        };
        Some(Self { outer_w, outer_h, x: frame.left - outer.left, y: frame.top - outer.top, w, h, output_w })
    }

    pub(super) fn copy_from(&self, data: &[u8]) -> Option<Pixmap> {
        let stride = self.outer_w as usize * 4;
        let source = data.get(..stride * self.outer_h as usize)?;
        let start = self.x as usize * 4;
        let width = self.w as usize * 4;
        let size = IntSize::from_wh(self.w as u32, self.h as u32)?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(width * self.h as usize).ok()?;
        let mut lit = 0;
        for row in source.chunks_exact(stride).skip(self.y as usize).take(self.h as usize) {
            let at = pixels.len();
            pixels.extend_from_slice(row.get(start..start + width)?);
            lit += opaque_print_pixels(&mut pixels[at..]);
        }
        if lit * 100 <= self.w as u64 * self.h as u64 {
            return None;
        }
        Pixmap::from_vec(pixels, size)
    }
}

// 保留原有黑帧判定。合成窗口返回的 alpha 不可靠，截图使用不透明像素。
fn opaque_print_pixels(bytes: &mut [u8]) -> u64 {
    let mut lit = 0;
    for pixel in bytes.chunks_exact_mut(4) {
        lit += u64::from((pixel[0] | pixel[1] | pixel[2]) >= 16);
        pixel[3] = 255;
    }
    lit
}

fn print_frame(h: HWND, frame: RECT, mode: PrintSize) -> Option<Pixmap> {
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    let mut outer = RECT::default();
    // SAFETY: 所有 DC 和位图都由当前线程的 Surface 持有，退出时自动恢复选择并释放。
    // 调用失败或 GDI 尚未完成时不读取 DIB，也不构造指向其内存的切片。
    unsafe {
        GetWindowRect(h, &mut outer).ok()?;
        let crop = PrintCrop::new(outer, frame, mode)?;
        let mut src = Surface::new(crop.outer_w as u32, crop.outer_h as u32)?;
        // Surface 在选入 DC 前已清零。部分窗口只绘制客户区，未写区域仍为黑色。
        let printed = PrintWindow(h, src.dc(), PRINT_WINDOW_FLAGS(2)).as_bool();
        if !GdiFlush().as_bool() || !printed {
            return None;
        }
        let dw = crop.output_w;
        if dw == crop.w {
            return crop.copy_from(src.bytes());
        }
        let dh = ((crop.h as f64 * dw as f64 / crop.w as f64).round() as i32).max(1);
        let mut dst = Surface::new(dw as u32, dh as u32)?;
        SetStretchBltMode(dst.dc(), HALFTONE);
        let _ = SetBrushOrgEx(dst.dc(), 0, 0, None);
        let copied = StretchBlt(dst.dc(), 0, 0, dw, dh, src.dc(), crop.x, crop.y, crop.w, crop.h, SRCCOPY);
        if !GdiFlush().as_bool() || !copied.as_bool() {
            return None;
        }
        drop(src);
        if opaque_print_pixels(dst.bytes()) * 100 <= dw as u64 * dh as u64 {
            return None;
        }
        Some(dst.pixmap().to_owned())
    }
}

pub(super) fn print_scaled(h: HWND, r: RECT, limit: i32) -> Option<Pixmap> {
    print_frame(h, r, PrintSize::Scaled(limit))
}

/// 多窗口动画和窗口扇读取原始分辨率的可见区域。超宽、读取失败或黑帧时沿用上层回退。
pub(super) fn grab_window(h: HWND, r: RECT, max_w: i32) -> Option<Pixmap> {
    print_frame(h, r, PrintSize::Original(max_w))
}

pub(crate) fn overview_picture(h: HWND) -> Option<Pixmap> {
    let pid = shell::window_pid(h).to_string();
    let f = snap_files(h.0 as isize)
        .into_iter()
        .find(|f| f.file_stem().is_some_and(|s| s.to_string_lossy().split('_').nth(1) == Some(pid.as_str())))?;
    crate::gfx::image_file(&f.to_string_lossy(), 480)
}

/// A picture of a window for the dock's window fan: from DWM while it is on screen (even covered), else the
/// snapshot saved when it was minimized (the pid must still match: hwnds get reused). Full size; None if
/// neither is there.
pub(crate) fn window_picture(h: HWND) -> Option<Pixmap> {
    if unsafe { IsIconic(h) }.as_bool() {
        let owner = shell::window_pid(h);
        if owner == 0 {
            return None;
        }
        let pid = owner.to_string();
        let f = snap_files(h.0 as isize)
            .into_iter()
            .find(|f| f.file_stem().is_some_and(|s| s.to_string_lossy().split('_').nth(1) == Some(pid.as_str())))?;
        let image = crate::gfx::image_file(&f.to_string_lossy(), 4096)?;
        return same_owner(h.0 as isize, owner).then_some(image);
    }
    if unsafe { IsHungAppWindow(h) }.as_bool() {
        return None; // PrintWindow would wait for it to paint, holding up the whole fan
    }
    // not held to SNAP_W, a genie snapshot's limit: the fan shrinks the picture to a card anyway, and a window
    // wider than that (maximized on a 4K screen, or across two) came out as a grey card with only the icon (#36)
    grab_window(h, window_rect(h)?, FAN_MAX_W)
}

/// The widest window the fan reads: two 4K screens side by side. Its bitmap is 4 bytes a pixel for a moment.
pub(super) const FAN_MAX_W: i32 = 2 * 3840;

/// 每个窗口在独立工作线程读取。调用方有等待上限，挂起的第三方窗口不会阻塞界面。
pub(super) fn start_grabs(hs: &[isize]) -> GrabReceiver {
    // PrintWindow can outlive the receiver's timeout. Bound outstanding
    // work across consecutive requests, not just within a single group.
    static IN_FLIGHT: AtomicU32 = AtomicU32::new(0);
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
        }
    }
    // Threads take another small window only if the original batch still
    // has time and memory. The number of workers is not the batch size.
    let (tx, rx) = std::sync::mpsc::channel();
    let started = Instant::now();
    let work =
        Arc::new(Mutex::new((hs.iter().copied().collect::<std::collections::VecDeque<_>>(), SNAP_BYTES_ON_SCREEN)));
    for _ in 0..hs.len().min(4) {
        if IN_FLIGHT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 4).then_some(n + 1)).is_err() {
            break;
        }
        let permit = Slot;
        let tx = tx.clone();
        let work = work.clone();
        let _ = std::thread::Builder::new().name("window-grab".into()).spawn(move || {
            let _permit = permit;
            while started.elapsed() < Duration::from_millis(24) {
                let k = {
                    let Ok(mut q) = work.lock() else { break };
                    let Some(k) = q.0.pop_front() else { break };
                    k
                };
                let h = hwnd_of(k);
                if unsafe { IsHungAppWindow(h).as_bool() } {
                    continue;
                }
                let Some(r) = window_rect(h) else {
                    continue;
                };
                let (w, height) = (r.right - r.left, r.bottom - r.top);
                if w <= 0 || height <= 0 || w > SNAP_W {
                    continue;
                }
                let bytes = (w as usize).saturating_mul(height as usize).saturating_mul(4);
                {
                    let Ok(mut q) = work.lock() else { break };
                    if bytes > q.1 {
                        continue;
                    }
                    q.1 -= bytes;
                }
                let got = grab_window(h, r, SNAP_W)
                    .map(|img| (k, img, R { x: r.left as f64, y: r.top as f64, w: w as f64, h: height as f64 }));
                if tx.send(got).is_err() {
                    break;
                }
            }
        });
    }
    rx
}

#[cfg(test)]
pub(super) fn grab_windows(hs: &[isize]) -> Vec<GrabResult> {
    let rx = start_grabs(hs);
    let end = Instant::now() + Duration::from_millis(24);
    let mut out = Vec::new();
    loop {
        match rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            Ok(Some(g)) => out.push(g),
            Ok(None) => {}
            Err(_) => break,
        }
    }
    out.sort_by_key(|g| hs.iter().position(|&k| k == g.0));
    out
}

/// `wins` sorted by z-order, front first; any not found among the top-level windows go last.
pub(super) fn front_first(wins: &[HWND]) -> Vec<HWND> {
    let mut order = Vec::with_capacity(wins.len());
    unsafe {
        let mut h = GetTopWindow(HWND::default()).unwrap_or_default();
        while !h.0.is_null() && order.len() < wins.len() {
            if wins.contains(&h) {
                order.push(h);
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    for &w in wins {
        if !order.contains(&w) {
            order.push(w);
        }
    }
    order
}

/// The window's visible frame on screen, clipped to all monitors; None if too small to bother.
// A background-only window can minimize before ever exposing a frame. Never
// substitute a screenshot of whatever is behind it. Use a translucent contour
// at its restore bounds, sharing a single small texture across all such windows.
static CONTOUR: std::sync::OnceLock<Arc<Pixmap>> = std::sync::OnceLock::new();

pub(super) fn is_contour(img: &Arc<Pixmap>) -> bool {
    CONTOUR.get().is_some_and(|p| Arc::ptr_eq(p, img))
}

pub(super) fn window_contour(h: HWND) -> Option<Snap> {
    let pid = shell::window_pid(h);
    if pid == 0 {
        return None;
    }
    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe {
        if !IsWindowVisible(h).as_bool()
            || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
            || shell::window_pid(h) == std::process::id()
        {
            return None;
        }
        GetWindowPlacement(h, &mut wp).ok()?;
    }
    let mut rc = wp.rcNormalPosition;
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        if !GetMonitorInfoW(MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return None;
        }
        if wp.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 {
            rc = mi.rcWork;
        } else {
            let _ = OffsetRect(&mut rc, mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top);
        }
    }
    let v = virtual_screen();
    let x = (rc.left as f64).max(v.x);
    let y = (rc.top as f64).max(v.y);
    let w = (rc.right as f64).min(v.right()) - x;
    let height = (rc.bottom as f64).min(v.bottom()) - y;
    if w < 80. || height < 60. || w * height > 16_000_000. {
        return None;
    }
    let img = CONTOUR
        .get_or_init(|| {
            let mut image = Pixmap::new(192, 128).unwrap();
            for (i, px) in image.data_mut().chunks_exact_mut(4).enumerate() {
                let (x, y) = (i % 192, i / 192);
                let light = if x == 0 || x == 191 || y == 0 || y == 127 {
                    217
                } else {
                    63 + ((191 - x) * 38 / 191 + (127 - y) * 48 / 127) as u8
                };
                px.copy_from_slice(&[light + 32, light + 13, light, 255]);
            }
            Arc::new(image)
        })
        .clone();
    Some(Snap { pid, img, rect: R { x, y, w, h: height }, cold: false, at: Instant::now() })
}

pub(super) fn window_rect(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(h, &mut r).ok()?;
        }
    }
    let v = virtual_screen();
    r.left = r.left.max(v.x as i32);
    r.top = r.top.max(v.y as i32);
    r.right = r.right.min(v.right() as i32);
    r.bottom = r.bottom.min(v.bottom() as i32);
    (r.right.checked_sub(r.left)? >= 80 && r.bottom.checked_sub(r.top)? >= 60).then_some(r)
}
