//! 快捷应用轮盘的几何布局、显示器/DPI 适配、方向滞回与滚轮步进。

use std::f32::consts::{FRAC_PI_4, TAU};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

#[derive(Clone, Copy, Debug)]
pub(super) struct Layout {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) size: u32,
    pub(super) s: f32,
}
impl Layout {
    pub(super) fn fit(p: POINT, r: RECT, dpi: u32) -> Option<Self> {
        let n = ((308. * dpi.max(72) as f32 / 96.).round() as i32).min(r.right - r.left).min(r.bottom - r.top);
        if n < 96 {
            return None;
        }
        Some(Self {
            x: (p.x - n / 2).clamp(r.left, r.right - n),
            y: (p.y - n / 2).clamp(r.top, r.bottom - n),
            size: n as u32,
            s: n as f32 / 308.,
        })
    }
    pub(super) fn at(p: POINT) -> Option<Self> {
        unsafe {
            let mon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return None;
            }
            let (mut dpi, mut y) = (96, 96);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
            Self::fit(p, mi.rcMonitor, dpi)
        }
    }
    pub(super) fn center(self) -> POINT {
        POINT { x: self.x + self.size as i32 / 2, y: self.y + self.size as i32 / 2 }
    }
}

pub(super) fn direction(dx: f32, dy: f32, last: Option<usize>) -> Option<usize> {
    if dx.hypot(dy) < if last.is_some() { 19. } else { 26. } {
        return None;
    }
    let a = dx.atan2(-dy);
    if let Some(i) = last {
        let diff = (a - i as f32 * FRAC_PI_4 + TAU / 2.).rem_euclid(TAU) - TAU / 2.;
        if diff.abs() < FRAC_PI_4 * 0.5 + (4.2 / dx.hypot(dy)).clamp(0.055, 0.11) {
            return last;
        }
    }
    Some(((a / FRAC_PI_4).round() as i32).rem_euclid(8) as usize)
}

pub(super) fn step(index: usize, rem: &mut i32, delta: i16, count: usize) -> usize {
    if count < 2 {
        return 0;
    }
    *rem += delta as i32;
    let steps = *rem / 120;
    *rem %= 120;
    (index as i32 - steps).rem_euclid(count as i32) as usize
}
