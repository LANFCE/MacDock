//! 组件的物理像素布局、屏幕工作区、避让和磁吸。保存位置仍由配置层处理。
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{WidgetCfg, Widgets, GAP, MARGIN, RAISED, TILE};

// A small magnetic well, with no sudden jump at its outer edge.
pub(super) fn magnet(offset: i32, radius: i32, dropping: bool) -> i32 {
    if dropping || radius <= 0 {
        return offset;
    }
    let t = (2. - 2. * offset.abs() as f32 / radius as f32).clamp(0., 1.);
    (offset as f32 * t * t * (3. - 2. * t)).round() as i32
}

#[test]
fn magnet_has_soft_entry_and_exact_drop() {
    for d in -12..=12 {
        assert_eq!(magnet(d, 12, true), d);
        assert_eq!(magnet(-d, 12, false), -magnet(d, 12, false));
    }
    assert_eq!(magnet(12, 12, false), 0);
    assert_eq!(magnet(5, 12, false), 5);
}

// Only when reflowing, place the visible card, not its transparent margins.
// Keep the user's saved origin so freeing the strip restores their layout.
fn avoid_overlap(card: RECT, area: RECT, occupied: &[RECT], gap: i32) -> (i32, i32) {
    let w = card.right - card.left;
    let h = card.bottom - card.top;
    let free =
        |x: i32, y: i32| occupied.iter().all(|r| x + w <= r.left || x >= r.right || y + h <= r.top || y >= r.bottom);
    if free(card.left, card.top) || w > area.right - area.left || h > area.bottom - area.top {
        return (0, 0);
    }
    let mut xs = vec![card.left, area.left, area.right - w];
    let mut ys = vec![card.top, area.top, area.bottom - h];
    for pad in [gap, 0] {
        xs.truncate(3);
        ys.truncate(3);
        for r in occupied {
            xs.extend([r.left - w - pad, r.right + pad]);
            ys.extend([r.top - h - pad, r.bottom + pad]);
        }
        let mut best = None;
        for &x in &xs {
            if x < area.left || x + w > area.right {
                continue;
            }
            for &y in &ys {
                if y < area.top || y + h > area.bottom || !free(x, y) {
                    continue;
                }
                let dx = x - card.left;
                let dy = y - card.top;
                let score = i64::from(dx).pow(2) + i64::from(dy).pow(2);
                if best.is_none_or(|(s, _, _)| score < s) {
                    best = Some((score, dx, dy));
                }
            }
        }
        if let Some((_, dx, dy)) = best {
            return (dx, dy);
        }
    }
    (0, 0)
}

#[test]
fn side_strip_reflows_without_moving_an_unaffected_card() {
    for scale in [1, 2, 3] {
        let rect =
            |x, y, w, h| RECT { left: x * scale, top: y * scale, right: (x + w) * scale, bottom: (y + h) * scale };
        let area = rect(-960, 30, 900, 640);
        let a = rect(-960, 50, 164, 164);
        let b = rect(-824, 50, 164, 164);
        assert_eq!(avoid_overlap(b, area, &[a], 14 * scale), (42 * scale, 0));
        assert_eq!(avoid_overlap(b, area, &[rect(-1002, 50, 164, 164)], 14 * scale), (0, 0));
        assert_eq!(
            avoid_overlap(rect(-350, 50, 164, 164), area, &[rect(-224, 50, 164, 164)], 14 * scale),
            (-52 * scale, 0)
        );
        assert_eq!(avoid_overlap(a, rect(-960, 50, 164, 328), &[a], 14 * scale), (0, 164 * scale));
    }
}

pub(super) fn snap_rect(r: RECT, neighbours: &[RECT], unit: f32) -> (i32, i32) {
    let threshold = (9. * unit).round() as i32;
    let gap = (GAP * unit).round() as i32;
    let nearest = |a: i32, b: i32| if b.abs() < a.abs() { b } else { a };
    let (mut dx, mut dy) = (threshold + 1, threshold + 1);
    for n in neighbours {
        let reach = gap + threshold;
        if r.bottom + reach < n.top || r.top > n.bottom + reach || r.right + reach < n.left || r.left > n.right + reach
        {
            continue;
        }
        for d in [n.left - r.left, n.right - r.right, n.right + gap - r.left, n.left - gap - r.right] {
            dx = nearest(dx, d);
        }
        for d in [n.top - r.top, n.bottom - r.bottom, n.bottom + gap - r.top, n.top - gap - r.bottom] {
            dy = nearest(dy, d);
        }
    }
    (if dx.abs() <= threshold { dx } else { 0 }, if dy.abs() <= threshold { dy } else { 0 })
}

#[test]
fn magnetic_edges_release_outside_threshold() {
    let a = RECT { left: -400, right: -236, top: 100, bottom: 264 };
    let b = RECT { left: -218, right: -54, top: 105, bottom: 269 };
    assert_eq!(snap_rect(b, &[a], 1.), (-4, -5));
    assert_eq!(snap_rect(RECT { left: -150, right: 14, ..b }, &[a], 1.), (0, 0));
}

/// 按预设角落名称计算包含透明阴影边距的窗口左上角坐标。
pub(super) fn preset_origin(position: &str, wa: RECT, s: f32, u: f32, w: i32, h: i32) -> (i32, i32) {
    let m = MARGIN * u;
    let side = ((20.0 - MARGIN) * s) as i32 - (m - MARGIN * s) as i32;
    let top = ((16.0 - MARGIN) * s) as i32 - (m - MARGIN * s) as i32;
    match position {
        "top-left" => (wa.left + side, wa.top + top),
        "bottom-right" => (wa.right - side - w, wa.bottom - side - h),
        "bottom-left" => (wa.left + side, wa.bottom - side - h),
        _ => (wa.right - side - w, wa.top + top),
    }
}

/// Work area (screen px): the menu bar and dock reserve their strips.
fn work_area() -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut r as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    r
}

impl Widgets {
    pub(super) fn configure(&mut self, cfg: &WidgetCfg, occupied: &[RECT]) {
        self.cfg = cfg.clone();
        // Use the old grid as the default placement, but allocate only this card's surface.
        self.layout(true, &[]);
        let Some(&(x, y, _, _)) = self.rects.get(self.index) else { return };
        let m = MARGIN * self.u();
        let fallback = (self.pos.0 + (x - m).round() as i32, self.pos.1 + (y - m).round() as i32);
        let tile = cfg.tiles[self.index].clone();
        self.cfg.position = "custom".into();
        self.cfg.offset = Some(tile.origin.unwrap_or(fallback));
        self.cfg.tiles = vec![tile];
        self.layout(false, occupied);
    }

    pub(super) fn place(&mut self) {
        self.layout(false, &[]);
    }

    /// 纯计算预设角落对应的窗口左上角物理坐标，不修改状态也不触发 SetWindowPos。
    pub(super) fn corner_origin(&self, position: &str) -> (i32, i32) {
        let (wa, scale) = (work_area(), unsafe { GetDpiForSystem() } as f64 / 96.);
        let s = scale as f32;
        let u = s * self.cfg.scale;
        let (_, cols, rows) = self.cfg.pack();
        let (tl, g, m) = (TILE * u, GAP * u, MARGIN * u);
        let span = |n: usize| (2.0 * m + n as f32 * tl + (n.max(1) - 1) as f32 * g).ceil() as u32;
        let size = if self.cfg.tiles.is_empty() { (1, 1) } else { (span(cols), span(rows)) };
        preset_origin(position, wa, s, u, size.0 as i32, size.1 as i32)
    }

    fn layout(&mut self, grid: bool, occupied: &[RECT]) {
        self.stop_light();
        let origin = self.cfg.offset.filter(|_| self.cfg.position == "custom");
        let (wa, scale) = origin
            .map(|(x, y)| crate::display::work_at(POINT { x: x.saturating_add(48), y: y.saturating_add(48) }))
            .unwrap_or_else(|| (work_area(), unsafe { GetDpiForSystem() } as f64 / 96.));
        self.s = scale as f32;
        let u = self.u();
        let (cells, cols, rows) = self.cfg.pack();
        let (tl, g, m) = (TILE * u, GAP * u, MARGIN * u);
        self.rects = cells
            .iter()
            .map(|&(c, r, w, h)| {
                (
                    m + c as f32 * (tl + g),
                    m + r as f32 * (tl + g),
                    w as f32 * tl + (w - 1) as f32 * g,
                    h as f32 * tl + (h - 1) as f32 * g,
                )
            })
            .collect();
        let span = |n: usize| (2.0 * m + n as f32 * tl + (n.max(1) - 1) as f32 * g).ceil() as u32;
        self.size = if self.cfg.tiles.is_empty() { (1, 1) } else { (span(cols), span(rows)) };
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        self.pos = match (self.cfg.position.as_str(), self.cfg.offset) {
            ("custom", Some(off)) => {
                // clamped so the widgets come back after a monitor or DPI change
                let max_x = (wa.right - w).max(wa.left);
                let max_y = (wa.bottom - h).max(wa.top);
                (off.0.clamp(wa.left, max_x), off.1.clamp(wa.top, max_y))
            }
            (p, _) => preset_origin(p, wa, self.s, u, w, h),
        };
        if grid {
            return;
        }
        if !occupied.is_empty() && !self.rects.is_empty() {
            let (dx, dy) = avoid_overlap(self.card(), wa, occupied, g.round() as i32);
            self.pos.0 += dx;
            self.pos.1 += dy;
        }
        unsafe {
            let after = if RAISED.with(|r| r.get()) { HWND_TOPMOST } else { HWND_BOTTOM };
            let _ = SetWindowPos(self.hwnd, after, self.pos.0, self.pos.1, w, h, SWP_NOACTIVATE);
        }
        self.festive = crate::config::Config::load().festive();
        self.glass = None;
        self.faces.clear(); // the dial is drawn at the scale of the moment
        self.shown.clear();
    }

    /// 当前可见卡片的屏幕坐标，不含透明阴影边距。
    pub(super) fn card(&self) -> RECT {
        let (x, y, w, h) = self.rects[0];
        let left = self.pos.0 + x.round() as i32;
        let top = self.pos.1 + y.round() as i32;
        RECT { left, top, right: left + w.round() as i32, bottom: top + h.round() as i32 }
    }
}
