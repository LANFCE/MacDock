//! 识别标题栏按钮并投递鼠标提示。钩子不阻塞等待截图，也不阻止系统输入。
use super::*;

static CAP_RIGHT: AtomicI32 = AtomicI32::new(i32::MIN);
static CAP_TOP: AtomicI32 = AtomicI32::new(0);
static CAP_DPI: AtomicI32 = AtomicI32::new(96);
static IN_CAPTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn caption_zone(h: HWND) {
    let mut r = RECT::default();
    unsafe {
        if !h.0.is_null()
            && GetWindowRect(h, &mut r).is_ok()
            && GetWindowLongPtrW(h, GWL_STYLE) & WS_MINIMIZEBOX.0 as isize != 0
        {
            CAP_TOP.store(r.top, Ordering::Relaxed);
            CAP_DPI.store(windows::Win32::UI::HiDpi::GetDpiForWindow(h).max(96) as i32, Ordering::Relaxed);
            CAP_RIGHT.store(r.right, Ordering::Relaxed);
        } else {
            CAP_RIGHT.store(i32::MIN, Ordering::Relaxed);
        }
    }
    IN_CAPTION.store(false, Ordering::Relaxed);
}

static DESKTOP_CLICK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const HTMINBUTTON: isize = 8;

// Some Chromium frames expose the maximize button for Snap Layouts, but
// report the adjacent minimize and close controls as ordinary client pixels.
// Require a matching maximize slot to the right and a draggable strip on
// the left. This is only a hint to prepare pixels, never a command to click.
fn custom_min_slot(from_right: i32, from_top: i32, dpi: u32, hit: impl Fn(i32) -> Option<isize>) -> bool {
    let dip = |v: i32| (v * dpi.clamp(96, 768) as i32 + 48) / 96;
    if !(0..dip(56)).contains(&from_top) || !(dip(72)..=dip(156)).contains(&from_right) {
        return false;
    }
    for width in [46, 40, 48, 36] {
        let w = dip(width);
        if !(2 * w..=3 * w).contains(&from_right) {
            continue;
        }
        let Some(right) = hit(w) else { return false };
        if right == HTMAXBUTTON as isize && hit(-w) == Some(HTCAPTION as isize) {
            return true;
        }
    }
    false
}

// Restored Win32 frames can have narrower caption buttons than Chromium.
// Resolve the safe interior before mouse-down, while the target can still
// answer WM_NCHITTEST. Never infer a button from its position alone.
pub(super) fn caption_interior(outer: RECT, dpi: i32, hit: impl Fn(i32, i32) -> bool) -> Option<RECT> {
    let dip = |v: i32| v * dpi.clamp(96, 768) / 96;
    let cy = outer.top + dip(20);
    let start = Instant::now();
    let check = |x, y| x >= outer.left && y < outer.bottom && start.elapsed() < Duration::from_millis(24) && hit(x, y);
    for offset in [115, 95] {
        let cx = outer.right - dip(offset);
        if !check(cx, cy) {
            continue;
        }
        let (dx, dy) = (dip(13), dip(9));
        let mut r = RECT { left: cx, right: cx + 1, top: cy, bottom: cy + 1 };
        if check(cx - dx, cy) {
            r.left = cx - dx;
        }
        if check(cx + dx, cy) {
            r.right = cx + dx + 1;
        }
        if check(cx, cy - dy) {
            r.top = cy - dy;
        }
        if check(cx, cy + dy) {
            r.bottom = cy + dy + 1;
        }
        return Some(r);
    }
    None
}

#[test]
fn restored_caption_slot_is_verified_before_press() {
    for scale in [1, 2, 3] {
        let outer = RECT { left: -800 * scale, top: 0, right: -100 * scale, bottom: 480 * scale };
        for (lo, hi, center) in [(78, 111, 95), (93, 138, 115)] {
            let hit = |x: i32, y: i32| {
                (lo * scale..=hi * scale).contains(&(outer.right - x)) && (9 * scale..=29 * scale).contains(&y)
            };
            let r = caption_interior(outer, 96 * scale, hit).unwrap();
            assert!((r.left..r.right).contains(&(outer.right - center * scale)));
            assert!(hit(r.left, r.top) && hit(r.right - 1, r.bottom - 1));
        }
        assert!(caption_interior(outer, 96 * scale, |_, _| false).is_none());
    }
}

// Some custom frames report every button as HTCLIENT. Look for a thin dash,
// a hollow square and an X on the same baseline, with equal spacing. Only
// scan the existing hover capture, never capture or wait in the input hook.
pub(super) fn visual_caption(img: &Pixmap, r: RECT, dpi: i32) -> Option<RECT> {
    let (w, h) = (img.width() as i32, img.height() as i32);
    if w != r.right - r.left || h != r.bottom - r.top {
        return None;
    }
    let d = |v: i32| (v * dpi.clamp(96, 768) + 48) / 96;
    let lum = |x: i32, y: i32| {
        let i = (y as usize * w as usize + x as usize) * 4;
        let p = &img.data()[i..i + 3];
        (p[0] as i32 + 2 * p[1] as i32 + p[2] as i32) / 4
    };
    for y in d(9)..d(34).min(h - d(9)) {
        for a in (w - d(160)).max(d(4))..w - d(68) {
            let bg = lum(a - 1, y);
            if (lum(a, y) - bg).abs() < 55 {
                continue;
            }
            let mut n = 1;
            while n <= d(15) && (lum(a + n, y) - bg).abs() >= 45 {
                n += 1;
            }
            if n < d(7)
                || n > d(15)
                || (a..a + n).any(|x| (lum(x, y - d(3)) - bg).abs() > 30 || (lum(x, y + d(3)) - bg).abs() > 30)
            {
                continue;
            }
            let cx = a + n / 2;
            for step in d(29)..=d(56) {
                let close = cx + 2 * step;
                if !(d(10)..=d(38)).contains(&(w - close)) {
                    continue;
                }
                // Each control may have its own hover background.
                let matches = |x: i32, cross: bool| {
                    let base = lum(x - d(9), y);
                    let ink = |xx, yy| (lum(xx, yy) - base).abs() >= 45;
                    let mut score = 0;
                    for i in 0..n {
                        let k = i - n / 2;
                        let opp = n - 1 - i - n / 2;
                        if cross {
                            if (-1..=1).any(|j| ink(x + k, y + k + j)) {
                                score += 1;
                            }
                            if (-1..=1).any(|j| ink(x + k, y + opp + j)) {
                                score += 1;
                            }
                        } else {
                            if ink(x, y) {
                                return false;
                            }
                            for side in [-n / 2, n - 1 - n / 2] {
                                if (-1..=1).any(|j| ink(x + k, y + side + j)) {
                                    score += 1;
                                }
                                if (-1..=1).any(|j| ink(x + side + j, y + k)) {
                                    score += 1;
                                }
                            }
                        }
                    }
                    score * 10 >= n * if cross { 16 } else { 32 }
                };
                if matches(cx + step, false) && matches(close, true) {
                    let dx = step / 2 - d(3);
                    let (x, y) = (r.left + cx, r.top + y);
                    return Some(RECT { left: x - dx, right: x + dx, top: y - d(12), bottom: y + d(12) });
                }
            }
        }
    }
    None
}

#[test]
fn custom_caption_follows_glyphs() {
    for (scale, step, edge) in [(1, 44, 23), (2, 36, 18), (3, 48, 28)] {
        let mut img = Pixmap::new(200 * scale, 44 * scale).unwrap();
        let r = RECT { left: -200 * scale as i32, top: 0, right: 0, bottom: 44 * scale as i32 };
        let x = 200 - edge - 2 * step;
        for part in 0..3 {
            for u in 0..10 {
                for v in 0..10 {
                    if match part {
                        0 => v == 4,
                        1 => u == 0 || u == 9 || v == 0 || v == 9,
                        _ => u == v || u + v == 9,
                    } {
                        for j in 0..scale {
                            for k in 0..scale {
                                let i = (((11 + v) * scale + j) * 200 * scale + (x + part * step + u - 5) * scale + k)
                                    as usize;
                                img.data_mut()[i * 4..i * 4 + 4].fill(255);
                            }
                        }
                    }
                }
            }
            let area = visual_caption(&img, r, 96 * scale as i32);
            assert_eq!(area.is_some(), part == 2);
            if let Some(b) = area {
                let center = r.left + (x * scale) as i32;
                assert!(b.left < center && b.right > center && b.right < center + (step * scale) as i32);
            }
        }
    }
}

#[test]
#[ignore]
fn weixin_caption_live() {
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    let h = hwnd_of(std::env::var("DOCK_TEST_WEIXIN_HWND").unwrap().parse().unwrap());
    let mut r = RECT::default();
    unsafe {
        GetWindowRect(h, &mut r).unwrap();
    }
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(h) }.max(96) as i32;
    let px = |v: i32| v * dpi / 96;
    r.bottom = r.top + px(44);
    let mut strip = Surface::new((r.right - r.left) as u32, px(44) as u32).unwrap();
    unsafe {
        assert!(PrintWindow(h, strip.dc(), PRINT_WINDOW_FLAGS(2)).as_bool());
        let _ = GdiFlush();
    }
    let mut img = Pixmap::new((r.right - r.left) as u32, px(44) as u32).unwrap();
    img.data_mut().copy_from_slice(strip.bytes());
    let m = visual_caption(&img, r, dpi).unwrap();
    for dx in [30, 74, 102, 118, 134, 162] {
        assert_eq!((m.left..m.right).contains(&(r.right - px(dx))), (102..=134).contains(&dx));
    }
    assert!((m.top..m.bottom).contains(&(r.top + px(15))));
}

pub(super) fn minimize_hit(h: HWND, x: i32, y: i32) -> bool {
    let start = Instant::now();
    let hit = |dx: i32| {
        let left = 24u128.saturating_sub(start.elapsed().as_millis());
        if left == 0 {
            return None;
        }
        let lp = LPARAM((((y & 0xffff) << 16) | ((x + dx) & 0xffff)) as isize);
        let mut result = 0usize;
        unsafe {
            (SendMessageTimeoutW(h, WM_NCHITTEST, WPARAM(0), lp, SMTO_ABORTIFHUNG, left as u32, Some(&mut result)).0
                != 0)
                .then_some(result as isize)
        }
    };
    match hit(0) {
        Some(HTMINBUTTON) => true,
        Some(v) if v == HTCLIENT as isize => unsafe {
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_err()
                || x < r.left
                || x >= r.right
                || y < r.top
                || y >= r.bottom
                || GetWindowLongPtrW(h, GWL_STYLE) & WS_MINIMIZEBOX.0 as isize == 0
            {
                return false;
            }
            let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(h).max(96);
            custom_min_slot(r.right - x, y - r.top, dpi, hit)
        },
        _ => false,
    }
}

#[test]
fn custom_caption_requires_neighbors_and_dpi() {
    for scale in [1, 2, 3] {
        for x in 1..200 {
            let hit = |dx| {
                Some(match x * scale - dx {
                    n if n > 46 * scale && n <= 92 * scale => HTMAXBUTTON as isize,
                    n if n > 138 * scale => HTCAPTION as isize,
                    _ => HTCLIENT as isize,
                })
            };
            assert_eq!(
                hit(0) == Some(HTCLIENT as isize) && custom_min_slot(x * scale, 20 * scale, 96 * scale as u32, hit),
                x > 92 && x <= 138
            );
        }
    }
    assert!(!custom_min_slot(115, 18, 96, |_| None));
    assert!(!custom_min_slot(115, 18, 96, |_| Some(HTCLIENT as isize)));
    assert!(!custom_min_slot(115, 80, 96, |_| panic!("outside caption")));
    assert!(custom_min_slot(144, 24, 120, |dx| Some(if dx > 0 { 9 } else { 2 })));
}

// ------------------------------------------------------------------ the low-level mouse hook
// Only post hints. No input is held while the overlay prepares its first frame.

pub(super) static OVERLAY: AtomicIsize = AtomicIsize::new(0);

pub(super) static ARMED_FOR: AtomicIsize = AtomicIsize::new(0);
pub(super) static ARM_X: AtomicI32 = AtomicI32::new(0);
pub(super) static ARM_Y: AtomicI32 = AtomicI32::new(0);
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let ms = &*(l.0 as *const MSLLHOOKSTRUCT);
        let ov = hwnd_of(OVERLAY.load(Ordering::Relaxed));
        if ov.is_invalid() {
            let edge = hwnd_of(STAGE_EDGE.load(Ordering::Relaxed));
            if !edge.is_invalid() && matches!(w.0 as u32, WM_LBUTTONDOWN | WM_LBUTTONUP) {
                let msg = if w.0 as u32 == WM_LBUTTONDOWN { WM_HOOK_DOWN } else { WM_STAGE_UP };
                let _ = PostMessageW(edge, msg, WPARAM(ms.pt.x as usize), LPARAM(ms.pt.y as isize));
            }
            return CallNextHookEx(None, code, w, l);
        }
        // Leave normal Explorer context menus alone. Resolve only deliberate
        // Ctrl+right clicks on the desktop, never on other applications.
        if w.0 == WM_RBUTTONDOWN as usize {
            DESKTOP_CLICK.store(false, Ordering::Relaxed);
            if !ov.0.is_null() && windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(17) < 0 {
                let root = GetAncestor(WindowFromPoint(ms.pt), GA_ROOT);
                if crate::is_desktop(root) {
                    DESKTOP_CLICK.store(true, Ordering::Relaxed);
                    return LRESULT(1);
                }
            }
        } else if w.0 == WM_RBUTTONUP as usize && DESKTOP_CLICK.swap(false, Ordering::Relaxed) {
            if crate::is_desktop(GetAncestor(WindowFromPoint(ms.pt), GA_ROOT)) {
                let _ = PostMessageW(ov, WM_DESKTOP_MENU, WPARAM(ms.pt.x as usize), LPARAM(ms.pt.y as isize));
            }
            return LRESULT(1);
        }
        if w.0 == WM_MOUSEMOVE as usize {
            // 钩子只发一次唤醒通知。设备初始化和窗口操作均不在此执行。
            if DEVICE_ASLEEP.load(Ordering::Relaxed)
                && DEVICE_ASLEEP.swap(false, Ordering::AcqRel)
                && PostMessageW(ov, WM_DEVICE_WAKE, WPARAM(0), LPARAM(0)).is_err()
            {
                DEVICE_ASLEEP.store(true, Ordering::Release);
            }
            // No window queries, capture or waiting in the input hook.
            let d = CAP_DPI.load(Ordering::Relaxed);
            let x = CAP_RIGHT.load(Ordering::Relaxed).saturating_sub(ms.pt.x);
            let y = ms.pt.y.saturating_sub(CAP_TOP.load(Ordering::Relaxed));
            let near = (60 * d / 96..=180 * d / 96).contains(&x) && (0..=64 * d / 96).contains(&y);
            if near != IN_CAPTION.load(Ordering::Relaxed) {
                IN_CAPTION.store(near, Ordering::Relaxed);
                if near {
                    let _ =
                        PostMessageW(ov, WM_CAPTION_NEAR, WPARAM(ms.pt.x as u32 as usize), LPARAM(ms.pt.y as isize));
                }
            }
        }
        if w.0 == WM_LBUTTONDOWN as usize {
            let _ = PostMessageW(ov, WM_HOOK_DOWN, WPARAM(ms.pt.x as u32 as usize), LPARAM(ms.pt.y as isize));
        } else if w.0 == WM_LBUTTONUP as usize {
            if crate::stage::TRACK_TAP.load(Ordering::Relaxed) {
                let _ = PostMessageW(ov, WM_STAGE_UP, WPARAM(ms.pt.x as usize), LPARAM(ms.pt.y as isize));
            }
            let armed = ARMED_FOR.load(Ordering::Acquire);
            if armed != 0 {
                let near = (ms.pt.x - ARM_X.load(Ordering::Relaxed)).abs() < 12
                    && (ms.pt.y - ARM_Y.load(Ordering::Relaxed)).abs() < 12;
                let _ = PostMessageW(ov, WM_HOOK_UP, WPARAM(near as usize), LPARAM(armed));
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}

static STAGE_EDGE: AtomicIsize = AtomicIsize::new(0);
pub(crate) fn stage_edge(edge: HWND) {
    STAGE_EDGE.store(edge.0 as isize, Ordering::Relaxed);
    if OVERLAY.load(Ordering::Relaxed) == 0 {
        if edge.is_invalid() {
            stop_mouse_hook();
        } else {
            start_mouse_hook();
        }
    }
}
pub(super) fn start_mouse_hook() {
    if HOOK_THREAD.compare_exchange(0, u32::MAX, Ordering::AcqRel, Ordering::Relaxed).is_err() {
        return;
    }
    if std::thread::Builder::new()
        .name("mouse-hook".into())
        .spawn(|| unsafe {
            struct HookTidGuard(u32);
            impl Drop for HookTidGuard {
                fn drop(&mut self) {
                    let _ = HOOK_THREAD.compare_exchange(self.0, 0, Ordering::AcqRel, Ordering::Relaxed);
                }
            }
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            let tid = GetCurrentThreadId();
            if HOOK_THREAD.compare_exchange(u32::MAX, tid, Ordering::AcqRel, Ordering::Relaxed).is_err() {
                return;
            }
            let _guard = HookTidGuard(tid);
            let hinst = match GetModuleHandleW(None) {
                Ok(h) => HINSTANCE::from(h),
                Err(err) => {
                    crate::platform::report_error("genie mouse hook module handle", err);
                    return;
                }
            };
            let hook = match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hinst, 0) {
                Ok(h) => h,
                Err(err) => {
                    crate::platform::report_error("install genie mouse hook", err);
                    return;
                }
            };
            let mut msg = MSG::default();
            while crate::platform::messages::next(&mut msg) {
                DispatchMessageW(&msg);
            }
            let _ = UnhookWindowsHookEx(hook);
        })
        .is_err()
    {
        HOOK_THREAD.store(0, Ordering::Release);
    }
}

pub(super) fn stop_mouse_hook() {
    if STAGE_EDGE.load(Ordering::Relaxed) != 0 {
        return;
    }
    let tid = HOOK_THREAD.swap(0, Ordering::Relaxed);
    if tid != 0 && tid != u32::MAX {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn overlay_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => push(Ev::Genie(GenieEv::Timer(w.0))),
        WM_CAPTURED => push(Ev::Genie(GenieEv::Captured(w.0))),
        WM_STAGE_UP => push(Ev::StageTap(w.0 as i32, l.0 as i32, false)),
        WM_DESKTOP_MENU => push(Ev::DesktopMenu(w.0 as i32, l.0 as i32)),
        WM_CAPTION_NEAR => push(Ev::Genie(GenieEv::Near(w.0 as u32 as i32, l.0 as i32))),
        WM_DEVICE_WAKE => push(Ev::Genie(GenieEv::DeviceWake)),
        WM_CAPTION_READY => push(Ev::Genie(GenieEv::CaptionReady)),
        WM_HOOK_DOWN => push(Ev::Genie(GenieEv::Down(w.0 as u32 as i32, l.0 as i32))),
        WM_HOOK_UP => push(Ev::Genie(GenieEv::Up(l.0, w.0 != 0))),
        WM_DISPLAYCHANGE => push(Ev::Genie(GenieEv::Display)),
        WM_POWERBROADCAST if matches!(w.0, 7 | 18) => {
            push(Ev::Genie(GenieEv::Display));
            return LRESULT(1);
        }
        WM_DPICHANGED => return LRESULT(0), // we place ourselves in pixels
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}

pub(super) fn create_overlay() -> windows::core::Result<HWND> {
    use crate::platform::window::{layered, LayerKind};
    // SAFETY: 名称与过程有效至进程退出。覆层不接管输入，消息仅投递到主循环。
    unsafe { layered(w!("MacDockGenie"), w!("MacDock Genie"), Some(overlay_proc), LayerKind::Transparent) }
}
