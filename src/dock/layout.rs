//! 坐标变换、边缘布局与图标尺寸计算。屏幕坐标和窗口内坐标只在明确边界转换。
use super::*;

impl Dock {
    pub(super) fn b(&self) -> f64 {
        self.profile.size.unwrap_or(self.cfg.icon_size).min(self.fit_b)
    }
    /// Distance from the plate to the bottom of the screen (Settings: Distance from the screen edge). The window,
    /// the AppBar strip and everything drawn on the plate are placed from it, so they all move together.
    pub(super) fn bottom_gap(&self) -> f64 {
        self.profile.inset.unwrap_or(if self.edge().vertical() { 5.0 } else { self.cfg.dock_gap })
    }

    /// The batteries tile follows the edge: a wide chip on the bottom, one square on the sides.
    pub(super) fn repaint_batteries(&mut self) {
        let Some(i) = self.items.iter().position(|it| it.batteries) else { return };
        let (devs, gen) = crate::wireless::devices();
        if devs.is_empty() {
            return;
        }
        let px = self.icon_px();
        let square = self.edge().vertical();
        self.items[i].wide = if square { 1.0 } else { batteries::card_wide(&devs) };
        self.items[i].icon =
            if square { batteries::square(px, &devs) } else { batteries::card(px, &devs) }.map(Rc::new);
        self.items[i].name = batteries::label(&devs);
        self.batt_drawn = (gen, px, square);
    }

    /// The dock created for the primary monitor. It keeps the taskbar hidden and records recent apps
    /// even after a side position moves its window onto another screen.
    pub(super) fn main_dock(&self) -> bool {
        PRIMARY_HWND.get() == self.hwnd.0 as isize
    }

    pub(super) fn edge(&self) -> DockEdge {
        DockEdge::parse(&self.cfg.dock_position)
    }

    pub(crate) fn pour(&self) -> crate::genie::Pour {
        match self.edge() {
            DockEdge::Left => crate::genie::Pour::Left,
            DockEdge::Right => crate::genie::Pour::Right,
            DockEdge::Bottom => crate::genie::Pour::Down,
        }
    }

    /// Screen length the icons are stacked along, in DIPs. A side dock on the primary monitor
    /// leaves the menu bar's strip clear.
    fn along_limit(&self) -> f64 {
        if self.edge().vertical() {
            let inset = if self.display.primary && self.cfg.menu_bar { 30.0 } else { 0.0 };
            (self.screen_h - inset).max(1.0)
        } else {
            self.screen_w
        }
    }

    pub(super) fn along(&self, mx: f64, my: f64) -> f64 {
        if self.edge().vertical() {
            my
        } else {
            mx
        }
    }

    /// How far the plate has slid off its edge, in window DIPs (x, y).
    pub(super) fn slide_offset(&self) -> (f64, f64) {
        let s = self.slide();
        match self.edge() {
            DockEdge::Bottom => (0.0, s),
            DockEdge::Left => (-s, 0.0),
            DockEdge::Right => (s, 0.0),
        }
    }

    /// The plate in window DIPs: x, y, width, height. `plate_left` / `plate_w` run along the edge.
    pub(super) fn plate_box(&self) -> (f64, f64, f64, f64) {
        let g = self.bottom_gap();
        let thick = self.plate_h();
        match self.edge() {
            DockEdge::Bottom => (self.plate_left, self.win_h - g - thick, self.plate_w, thick),
            DockEdge::Left => (g, self.plate_left, thick, self.plate_w),
            DockEdge::Right => (self.win_w - g - thick, self.plate_left, thick, self.plate_w),
        }
    }

    /// Icon top-left in window DIPs. `along` is the icon's position along the edge.
    pub(super) fn icon_xy(&self, along: f64, size: f64, bounce: f64) -> (f64, f64) {
        let (px, py, pw, ph) = self.plate_box();
        let cross = crate::config::icon_cross(
            self.edge(),
            match self.edge() {
                DockEdge::Bottom => py + ph,
                DockEdge::Left => px,
                DockEdge::Right => px + pw,
            },
            icon_pad(self.edge()),
            size,
            bounce,
        );
        match self.edge() {
            DockEdge::Bottom => (along, cross),
            DockEdge::Left | DockEdge::Right => (cross, along),
        }
    }

    /// Context menu opens inward from this icon.
    pub(super) fn menu_anchor(&self, i: usize) -> Anchor {
        let it = &self.items[i];
        let (sx, sy, _, h) = self.icon_screen(it.x, it.size);
        let (ox, oy) = self.slide_offset();
        let dpi = self.dpi;
        match self.edge() {
            DockEdge::Bottom => {
                let cx = sx + it.size * it.wide / 2.0 + ox;
                Anchor::Above((cx * dpi).round() as i32, ((sy + oy - 6.0) * dpi).round() as i32)
            }
            DockEdge::Left => Anchor::Beside {
                x: ((sx + it.size + ox + 6.0) * dpi).round() as i32,
                y: ((sy + h / 2.0 + oy) * dpi).round() as i32,
                rightward: true,
            },
            DockEdge::Right => Anchor::Beside {
                x: ((sx + ox - 6.0) * dpi).round() as i32,
                y: ((sy + h / 2.0 + oy) * dpi).round() as i32,
                rightward: false,
            },
        }
    }

    /// Icon box in screen DIPs (x, y, w, h), unslid.
    pub(super) fn icon_screen(&self, along: f64, size: f64) -> (f64, f64, f64, f64) {
        let (x, y) = self.icon_xy(along, size, 0.0);
        (self.win_x() + x, self.win_y() + y, size, size)
    }
    pub(super) fn gap(&self) -> f64 {
        (self.b() * slot_gap(self.edge())).floor()
    }

    /// Space before the first icon and after the last. A side plate's end caps are round, so the inset
    /// is the corner radius; otherwise an icon near the end draws past the glass.
    pub(super) fn along_pad(&self) -> f64 {
        if self.edge().vertical() {
            RADIUS
        } else {
            PAD_X
        }
    }
    pub(crate) fn stage_inset(&self) -> Option<(windows::Win32::Foundation::RECT, i32)> {
        (self.edge() == DockEdge::Left && !self.cfg.dock_hidden).then(|| {
            let span = self.bottom_gap() * 2. + self.plate_h();
            (self.display.rect, (span * self.dpi).ceil() as i32)
        })
    }
    pub(super) fn plate_h(&self) -> f64 {
        thickness(self.edge(), self.b())
    }
    pub(super) fn win_x(&self) -> f64 {
        let left = self.display.rect.left as f64 / self.dpi;
        match self.edge() {
            DockEdge::Bottom => left + (self.screen_w - self.win_w) / 2.0,
            DockEdge::Left => left,
            DockEdge::Right => left + self.screen_w - self.win_w,
        }
    }
    pub(super) fn win_y(&self) -> f64 {
        match self.edge() {
            DockEdge::Bottom => {
                self.reserved.map_or(self.display.rect, |r| r.granted).bottom as f64 / self.dpi - self.win_h
            }
            DockEdge::Left | DockEdge::Right => {
                let top = self.display.rect.top as f64 / self.dpi;
                let inset = if self.display.primary && self.cfg.menu_bar { 30.0 } else { 0.0 };
                let span = (self.screen_h - inset).max(self.win_h);
                top + inset + (span - self.win_h) / 2.0
            }
        }
    }
    pub(super) fn icon_px(&self) -> u32 {
        (self.profile.size.unwrap_or(self.cfg.icon_size) * self.profile.zoom.unwrap_or(self.cfg.magnify) * self.dpi)
            .ceil() as u32
    }

    /// Like macOS: the dock grows to the screen edges, then its icons shrink so everything still fits.
    pub(super) fn fit_icons(&mut self) {
        let n: f64 = self.items.iter().filter(|i| !i.leaving).map(|i| i.wide).sum();
        if n == 0.0 {
            return;
        }
        let slots = self.items.iter().filter(|i| !i.leaving).count() as f64;
        let status_space = if self.show_status() { 216. } else { 0. };
        let b = ((self.along_limit() - status_space - 32. - self.along_pad() * 2. - 1.)
            / (n + slots * slot_gap(self.edge())))
        .max(1.);
        let next = if b >= self.profile.size.unwrap_or(self.cfg.icon_size) { f64::MAX } else { b.floor() };
        if next != self.fit_b {
            self.fit_b = next;
            if !self.cfg.auto_hide {
                self.reserve(); // the plate got shorter or taller
            }
            for it in &mut self.items {
                it.badge_text = None;
            }
        }
    }

    /// The window only needs to cover a fully magnified dock plus room for the label.
    pub(super) fn fit_window(&mut self) {
        let (b, gap) = (self.b(), self.gap());
        let side = self.edge().vertical();
        let along = self.along_limit().min(
            self.items.iter().map(|i| i.wide).sum::<f64>() * (b * self.profile.zoom.unwrap_or(self.cfg.magnify) + gap)
                + self.along_pad() * 2.0
                + 2.0 * gap
                + if side {
                    0.0
                } else if self.show_status() {
                    800.
                } else {
                    320.0
                },
        );
        let across = self.bottom_gap()
            + self.plate_h()
            + b * (self.profile.zoom.unwrap_or(self.cfg.magnify) - 1.0)
            + if side { 180.0 } else { 64.0 };
        // Snap extents before subtracting them from an edge. Independently rounding
        // the origin and height adds one pixel at half-pixel DPI boundaries.
        let along = (along * self.dpi).round() / self.dpi;
        let across = (across * self.dpi).round() / self.dpi;
        if side {
            self.win_h = along;
            self.win_w = across;
        } else {
            self.win_w = along;
            self.win_h = across;
        }
    }
}
