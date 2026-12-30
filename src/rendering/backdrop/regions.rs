//! 采集覆盖范围与脏区判定。屏幕边界使用物理像素，帧更新区域使用捕获源内的坐标。
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D11::D3D11_BOX;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::MAX_WINDOWS;
use crate::platform::window_class::ShellClass;

pub(super) fn source_strip(window: RECT, area: RECT) -> RECT {
    intersect(&window, &area).map_or_else(RECT::default, |r| RECT {
        left: r.left - window.left,
        right: r.right - window.left,
        top: r.top - window.top,
        bottom: r.bottom - window.top,
    })
}

// WGC's default ReportOnly mode still supplies a complete frame. Treat absent,
// oversized or inconsistent damage lists as a full update (including older OSes).
// Only a small bounded set of changes entirely outside our strip can skip a readback.
pub(super) const DAMAGE_LIMIT: usize = 16;
pub(super) fn outside_damage(
    view: RECT,
    width: u32,
    height: u32,
    count: u32,
    mut region: impl FnMut(u32) -> Option<windows::Graphics::RectInt32>,
    boxes: &mut [D3D11_BOX; DAMAGE_LIMIT],
) -> bool {
    if view.left >= view.right || view.top >= view.bottom || count == 0 || count as usize > boxes.len() {
        return false;
    }
    for i in 0..count {
        let Some(r) = region(i) else { return false };
        let (Some(right), Some(bottom)) = (r.X.checked_add(r.Width), r.Y.checked_add(r.Height)) else { return false };
        if r.X < 0
            || r.Y < 0
            || r.Width <= 0
            || r.Height <= 0
            || right as u32 > width
            || bottom as u32 > height
            || (r.X < view.right && right > view.left && r.Y < view.bottom && bottom > view.top)
        {
            return false;
        }
        boxes[i as usize] = D3D11_BOX {
            left: r.X as u32,
            top: r.Y as u32,
            front: 0,
            right: right as u32,
            bottom: bottom as u32,
            back: 1,
        };
    }
    true
}

fn rect_of(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .ok()?
    };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

pub(super) fn visible_region(r: RECT, panel: bool) -> RECT {
    if !panel {
        return r;
    }
    let m = 12.min((r.right - r.left - 1) / 2).min((r.bottom - r.top - 1) / 2).max(0);
    RECT { left: r.left + m, top: r.top + m, right: r.right - m, bottom: r.bottom - m }
}

#[test]
fn shadow_only_overlap_is_ignored_for_panels() {
    let r = RECT { left: -420, top: 23, right: -58, bottom: 437 };
    let edge = RECT { left: -420, top: 23, right: -58, bottom: 34 };
    assert!(intersect(&visible_region(r, true), &edge).is_none());
    assert_eq!(visible_region(r, false), r);
    assert!(intersect(&visible_region(r, true), &RECT { bottom: 36, ..edge }).is_some());
}

pub(super) fn intersect(a: &RECT, b: &RECT) -> Option<RECT> {
    let r = RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

/// Visible, uncloaked app windows overlapping `region`, top to bottom, down to the first opaque one covering it all.
pub(super) fn windows_under(region: &RECT) -> Vec<(isize, RECT)> {
    struct S {
        region: RECT,
        me: u32,
        out: Vec<(isize, RECT)>,
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let s = &mut *(l.0 as *mut S);
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return true.into();
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == s.me {
            return true.into();
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TRANSPARENT.0 != 0 {
            return true.into(); // click-through overlays
        }
        if ex & WS_EX_LAYERED.0 != 0 {
            // a layered window faded all the way out (overlays, hidden tool windows) shows nothing
            let (mut alpha, mut flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            if GetLayeredWindowAttributes(h, None, Some(&mut alpha), Some(&mut flags)).is_ok()
                && flags.0 & LWA_ALPHA.0 != 0
                && alpha == 0
            {
                return true.into();
            }
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return true.into();
        }
        if matches!(ShellClass::of(h), ShellClass::Desktop | ShellClass::Taskbar) {
            return true.into();
        }
        let Some(r) = rect_of(h) else { return true.into() };
        if intersect(&r, &s.region).is_none() {
            return true.into();
        }
        s.out.push((h.0 as isize, r));
        let covers = r.left <= s.region.left
            && r.top <= s.region.top
            && r.right >= s.region.right
            && r.bottom >= s.region.bottom;
        (!(covers && ex & WS_EX_LAYERED.0 == 0) && s.out.len() < MAX_WINDOWS).into()
    }
    let mut s = S { region: *region, me: unsafe { GetCurrentProcessId() }, out: Vec::new() };
    unsafe {
        // SAFETY: 同步回调独占借用 s，枚举结束后不会保留该指针。
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut S as isize));
    }
    s.out
}
