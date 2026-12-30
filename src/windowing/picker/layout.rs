//! 面板、单格和缩略图共用的几何信息。指针命中与绘制取自同一个 Layout。
use super::{Hit, Layout, Picker, CELL_PAD, CLOSE_R, HEAD_H, MARGIN};
use windows::Win32::Foundation::{POINT, RECT};

pub(super) const CELL_W: f32 = 208.0;
pub(super) const THUMB_H: f32 = 118.0; // the box the window's picture is fitted into
const PANEL_PAD: f32 = 6.0; // inside the panel, around the cells
pub(super) const GAP: f32 = 10.0; // panel to the top of the icon
pub(super) const EDGE: f32 = 8.0; // panel to the sides of the screen
pub(super) const MIN_SHRINK: f32 = 0.5; // cells shrink this far to fit a screen before windows are left out

/// How many windows fit, and the row laid out for them: the window (screen px, with room for the shadow) and
/// the panel, cells and picture boxes inside it. The panel sits above the icon, centred on it, kept on the
/// screen; cells shrink (to MIN_SHRINK) before windows are left out.
pub(super) fn layout(
    n: usize,
    s: f32,
    anchor: RECT,
    monitor: RECT,
    side: i8,
) -> (usize, (i32, i32), (u32, u32), Layout) {
    let room = (monitor.right - monitor.left) as f32 - 2.0 * (EDGE + PANEL_PAD) * s;
    let full = CELL_W * s;
    let n = n.clamp(1, ((room / (full * MIN_SHRINK)).floor() as usize).max(1));
    let k = (room / (n as f32 * full)).clamp(MIN_SHRINK, 1.0);
    let (cell_w, thumb_h) = ((full * k).floor(), (THUMB_H * s * k).round());
    let cell_h = (2.0 * CELL_PAD + HEAD_H) * s + thumb_h;
    let (pw, ph) = (n as f32 * cell_w + 2.0 * PANEL_PAD * s, cell_h + 2.0 * PANEL_PAD * s);
    let m = (MARGIN * s).ceil();
    let (pos, panel) = place(pw, ph, m, s, anchor, monitor, side);
    let size = ((pw + 2.0 * m).ceil() as u32, (ph + 2.0 * m).ceil() as u32);
    let thumb = (CELL_PAD * s, (CELL_PAD + HEAD_H) * s, cell_w - 2.0 * CELL_PAD * s, thumb_h);
    (n, pos, size, Layout { panel: (panel.0, panel.1, pw, ph), cell_w, cell_h, thumb })
}

/// A panel of this size above the icon: the window's place on screen with `m` px around the panel, and the
/// panel's corner inside it.
pub(super) fn place(
    pw: f32,
    ph: f32,
    m: f32,
    s: f32,
    anchor: RECT,
    monitor: RECT,
    side: i8,
) -> ((i32, i32), (f32, f32)) {
    if side == 0 {
        let centre = (anchor.left + anchor.right) as f32 / 2.0;
        let (lo, hi) = (monitor.left as f32 + EDGE * s, monitor.right as f32 - EDGE * s - pw);
        let left = (centre - pw / 2.0).min(hi).max(lo).round();
        let top = (anchor.top as f32 - GAP * s - ph).max(monitor.top as f32 + EDGE * s).round();
        return (((left - m) as i32, (top - m) as i32), (m, m));
    }
    let cy = (anchor.top + anchor.bottom) as f32 / 2.0;
    let (lo, hi) = (monitor.top as f32 + EDGE * s, monitor.bottom as f32 - EDGE * s - ph);
    let top = (cy - ph / 2.0).min(hi).max(lo).round();
    let left = if side > 0 {
        (anchor.right as f32 + GAP * s).min(monitor.right as f32 - EDGE * s - pw).max(monitor.left as f32 + EDGE * s)
    } else {
        (anchor.left as f32 - GAP * s - pw)
            .max(monitor.left as f32 + EDGE * s)
            .min(monitor.right as f32 - EDGE * s - pw)
    };
    (((left - m).round() as i32, (top - m) as i32), (m, m))
}

/// A box of `bw` x `bh` at (`bx`, `by`) with a `sw` x `sh` picture fitted into it: centred, shrunk to fit, never
/// enlarged (a small window stays sharp at its own size).
pub(super) fn fit_box(bx: f32, by: f32, bw: f32, bh: f32, sw: f32, sh: f32) -> (f32, f32, f32, f32) {
    if sw <= 0.0 || sh <= 0.0 {
        return (bx, by, bw, bh);
    }
    let k = (bw / sw).min(bh / sh).min(1.0);
    let (w, h) = ((sw * k).round().max(1.0), (sh * k).round().max(1.0));
    (bx + ((bw - w) / 2.0).round(), by + ((bh - h) / 2.0).round(), w, h)
}

impl Picker {
    pub(super) fn cell_origin(&self, i: usize) -> (f32, f32) {
        let (px, py, _, _) = self.lay.panel;
        (px + PANEL_PAD * self.s + i as f32 * self.lay.cell_w, py + PANEL_PAD * self.s)
    }

    /// The centre of cell i's close button, window px.
    pub(super) fn close_centre(&self, i: usize) -> (f32, f32) {
        let (cx, cy) = self.cell_origin(i);
        (cx + self.lay.cell_w - (CELL_PAD + CLOSE_R) * self.s, cy + (CELL_PAD + HEAD_H / 2.0) * self.s)
    }

    /// What is under a window point: a cell, or its close button.
    pub(super) fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        (0..self.cells.len()).find_map(|i| {
            let (cx, cy) = self.cell_origin(i);
            if x < cx || x >= cx + self.lay.cell_w || y < cy || y >= cy + self.lay.cell_h {
                return None;
            }
            let (bx, by) = self.close_centre(i);
            let r = (CLOSE_R + 2.0) * self.s;
            Some(if (x - bx).powi(2) + (y - by).powi(2) <= r * r { Hit::Close(i) } else { Hit::Cell(i) })
        })
    }

    /// Where DWM draws cell i's window, window px.
    pub(super) fn thumb_rect(&self, i: usize, (sw, sh): (i32, i32)) -> (f32, f32, f32, f32) {
        let (cx, cy) = self.cell_origin(i);
        let (tx, ty, tw, th) = self.lay.thumb;
        fit_box(cx + tx, cy + ty, tw, th, sw as f32, sh as f32)
    }

    /// The pointer is on the panel, on the icon, or on the way from one to the other. The icon shrinks back to
    /// its resting size once the pointer has left it for the panel, so the way reaches down to the dock itself.
    pub(super) fn pointer_near(&self, p: POINT) -> bool {
        let s = self.s;
        let a = &self.anchor;
        let (x, y) = (p.x as f32, p.y as f32);
        let (px, py, pw, ph) = self.lay.panel;
        let (px, py) = (px + self.pos.0 as f32, py + self.pos.1 as f32);
        let slack = 14.0 * s;
        if x >= px - slack && x <= px + pw + slack && y >= py - slack && y <= py + ph + slack {
            return true;
        }
        if self.keep.is_some_and(|(kx, ky, kw, kh)| x >= kx && x <= kx + kw && y >= ky && y <= ky + kh) {
            return true;
        }
        // the way from the icon to the panel: up from a bottom dock, sideways from a left or right one
        let lane = 28.0 * s;
        let (top, bottom) = ((a.top as f32 - lane).min(py), (a.bottom as f32 + lane).max(py + ph));
        match self.side {
            1 => x >= a.left as f32 - 12.0 * s && x <= px && y >= top && y <= bottom,
            -1 => x >= px + pw && x <= a.right as f32 + 12.0 * s && y >= top && y <= bottom,
            _ => {
                x >= a.left as f32 - lane
                    && x <= a.right as f32 + lane
                    && y >= py + ph
                    && y <= a.bottom as f32 + 12.0 * s
            }
        }
    }
}
