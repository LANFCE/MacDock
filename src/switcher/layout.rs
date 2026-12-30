//! 切换器显示器筛选、面板布局、名称裁剪与单元格几何计算。

use super::*;

/// Whether a window is listed: on the current virtual desktop, and on the switcher's monitor when only
/// this screen is wanted. Windows on other screens are left where they are; they are just not listed.
pub(super) fn listed(on_desktop: bool, mon: isize, this_screen: bool, want: isize) -> bool {
    on_desktop && (!this_screen || mon == want)
}

/// The monitor the switcher opens on: the foreground window's, else the cursor's. The desktop and the taskbars
/// count as no window: the desktop spans every screen, so it would always pick the primary one even after a
/// click on the second screen's empty desktop.
pub(super) fn target_monitor() -> isize {
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.0.is_null() && !is_shell(fg) {
            return MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST).0 as isize;
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY).0 as isize
    }
}

pub(super) fn is_shell_class(cls: &[u16]) -> bool {
    let matches_ascii = |expected: &[u8]| {
        cls.len() == expected.len() && cls.iter().copied().eq(expected.iter().copied().map(u16::from))
    };
    matches_ascii(b"Progman")
        || matches_ascii(b"WorkerW")
        || matches_ascii(b"Shell_TrayWnd")
        || matches_ascii(b"Shell_SecondaryTrayWnd")
}

fn is_shell(h: HWND) -> bool {
    let mut cls = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut cls) }.max(0) as usize;
    is_shell_class(&cls[..n])
}

pub(super) fn monitor_of(h: HWND) -> isize {
    unsafe {
        if IsIconic(h).as_bool() {
            // a minimized window's own rect sits at -32000: use the place it restores to
            let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(h, &mut wp).is_ok() {
                return MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST).0 as isize;
            }
        }
        MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST).0 as isize
    }
}

/// The selected app's name for a panel this wide: at most 39 characters, then cut with an ellipsis
/// until it fits `room` px. A name wider than the panel has nowhere to go, so it is shortened instead.
pub(crate) fn fit_name(name: &str, font: Font, room: f32) -> (String, Option<Pixmap>) {
    let mut keep: Vec<char> = name.chars().take(39).collect();
    let mut text: String =
        if name.chars().count() > 39 { keep.iter().chain(Some(&'…')).collect() } else { keep.iter().collect() };
    let mut t = gfx::text_ex(&text, font, (255, 255, 255));
    while keep.len() > 1 && t.as_ref().is_some_and(|p| p.width() as f32 > room) {
        keep.pop();
        text = keep.iter().chain(Some(&'…')).collect();
        t = gfx::text_ex(&text, font, (255, 255, 255));
    }
    (text, t)
}

/// The x of the selected app's name: centred under its icon, kept `12 * s` inside the panel edges.
/// `.max(left)` on the right edge keeps a name as wide as the panel from clamping with min > max.
pub(super) fn name_x(centre: f32, tw: f32, px: f32, pw: f32, s: f32) -> f32 {
    let left = px + 12.0 * s;
    (centre - tw / 2.0).clamp(left, (px + pw - 12.0 * s - tw).max(left))
}

pub(super) fn app_key(w: &AppWindow) -> String {
    match (&w.aumid, &w.exe) {
        (Some(a), _) => format!("aumid:{}", a.to_lowercase()),
        (None, Some(e)) => format!("exe:{}", e.to_lowercase()),
        _ => format!("hwnd:{}", w.hwnd.0 as isize),
    }
}

impl Switcher {
    /// Size and centre the panel on the switcher's monitor.
    pub(super) fn place(&mut self) {
        unsafe {
            let mon = HMONITOR(self.mon as *mut _);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let s = dx as f32 / 96.0;
            let r = mi.rcMonitor;
            let (mw, mh) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
            let max_w = mw - 2.0 * (MARGIN + 40.0) * s;
            // a long list does not run off the screen: as many cells as fit are shown, the rest scroll into view
            let fit = ((max_w - 2.0 * PAD * s) / (40.0 * s)).floor().max(1.0);
            let n = (self.apps.len().max(1) as f32).min(fit);
            self.vis = n as usize;
            let mut cell = (ICON + 2.0 * CELL_PAD) * s;
            if 2.0 * PAD * s + n * cell > max_w {
                cell = ((max_w - 2.0 * PAD * s) / n).max(40.0 * s); // many apps: smaller icons, like macOS
            }
            let icon_px = (cell - 2.0 * CELL_PAD * s * (cell / ((ICON + 2.0 * CELL_PAD) * s))).round().max(24.0) as u32;
            self.icon_px = icon_px; // icons of the old size are drawn scaled until the new ones come
            self.s = s;
            self.cell = cell;
            let pw = 2.0 * PAD * s + n * cell;
            let ph = PAD * s + cell + NAME_H * s + PAD * s * 0.5;
            self.size = ((pw + 2.0 * MARGIN * s).ceil() as u32, (ph + 2.0 * MARGIN * s).ceil() as u32);
            self.pos = (
                r.left + ((mw - self.size.0 as f32) / 2.0).round() as i32,
                r.top + ((mh - self.size.1 as f32) / 2.0).round() as i32,
            );
        }
    }

    pub(super) fn panel(&self) -> (f32, f32, f32, f32) {
        let m = MARGIN * self.s;
        (m, m, self.size.0 as f32 - 2.0 * m, self.size.1 as f32 - 2.0 * m)
    }

    pub(super) fn cell_origin(&self, i: usize) -> (f32, f32) {
        let (px, py, _, _) = self.panel();
        (px + PAD * self.s + (i as f32 - self.first as f32) * self.cell, py + PAD * self.s)
    }

    pub(super) fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        (self.first..(self.first + self.vis).min(self.apps.len())).find(|&i| {
            let (cx, cy) = self.cell_origin(i);
            x >= cx && x < cx + self.cell && y >= cy && y < cy + self.cell
        })
    }

    /// The selection square's x: gliding from where it was towards the selected cell.
    pub(super) fn highlight_x(&self, now: Instant) -> f32 {
        let to = self.cell_origin(self.sel).0;
        match self.slide {
            Some((from, at)) => {
                let t = (now - at).as_secs_f32() * 1000.0 / SLIDE_MS;
                if t >= 1.0 {
                    to
                } else {
                    from + (to - from) * gfx::reveal(t)
                }
            }
            None => to,
        }
    }

    pub(super) fn alpha(&self, now: Instant) -> u8 {
        match self.shown_at {
            Some(at) => {
                let t = (now - at).as_secs_f32() * 1000.0 / FADE_MS;
                if t >= 1.0 {
                    255
                } else {
                    (255.0 * (0.25 + 0.75 * gfx::reveal(t))).round() as u8
                }
            }
            None => 255,
        }
    }

    pub(super) fn animating(&self, now: Instant) -> bool {
        let busy = |at: Instant, ms: f32| (now - at).as_secs_f32() * 1000.0 < ms;
        self.shown_at.is_some_and(|at| busy(at, FADE_MS)) || self.slide.is_some_and(|(_, at)| busy(at, SLIDE_MS))
    }

    /// Scroll the panel so the selected cell is on it: the first cell moves only as far as it has to.
    pub(super) fn reveal(&mut self) {
        let n = self.apps.len();
        let vis = self.vis.min(n);
        if vis == 0 {
            self.first = 0;
            return;
        }
        self.first = self.first.min(n - vis);
        if self.sel < self.first {
            self.first = self.sel;
        } else if self.sel >= self.first + vis {
            self.first = self.sel + 1 - vis;
        }
    }
}
