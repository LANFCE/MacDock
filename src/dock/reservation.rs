//! Shell AppBar 工作区注册、恢复以及显示器配置变化。
use super::*;

impl Dock {
    // -------------------------------------------------------------- AppBar

    fn appbar_data(&self) -> APPBARDATA {
        let edge = match self.edge() {
            DockEdge::Left => ABE_LEFT,
            DockEdge::Right => ABE_RIGHT,
            DockEdge::Bottom => ABE_BOTTOM,
        };
        APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uCallbackMessage: CB_APPBAR,
            uEdge: edge,
            ..Default::default()
        }
    }

    /// Reserve the strip on the dock's edge so maximized windows stop short of it.
    pub(super) fn reserve(&mut self) {
        if self.cfg.dock_hidden || self.auto_hide_requested() {
            return;
        }
        let t = ((self.plate_h() + self.bottom_gap() * 2.0) * self.dpi).round() as i32;
        let mut d = self.appbar_data();
        unsafe {
            if !self.appbar {
                if crate::taskbar::appbar_message(ABM_NEW, &mut d) == 0 {
                    return;
                }
                self.appbar = true;
            }
            d.rc = match self.edge() {
                DockEdge::Left => self.display.left_strip(t),
                DockEdge::Right => self.display.right_strip(t),
                DockEdge::Bottom => self.display.bottom_strip(t),
            };
            crate::taskbar::appbar_message(ABM_QUERYPOS, &mut d);
            // keep the long span QUERYPOS returned (the menu bar already owns the top) and pin the thickness
            match self.edge() {
                DockEdge::Left => d.rc.right = d.rc.left + t,
                DockEdge::Right => d.rc.left = d.rc.right - t,
                DockEdge::Bottom => d.rc.top = d.rc.bottom - t,
            }
            let requested = d.rc;
            if self.reserved != Some(requested) && crate::taskbar::appbar_message(ABM_SETPOS, &mut d) != 0 {
                self.reserved = Some(d.rc);
                if self.edge().vertical() {
                    SetTimer(self.hwnd, TIMER_WORKAREA, 420, None);
                }
                self.wake();
            }
        }
    }

    /// Explorer owns AppBar registrations; a new shell starts with an empty list.
    pub(crate) fn shell_restarted(&mut self) {
        self.appbar = false;
        self.reserved = None;
        if !self.cfg.auto_hide {
            self.reserve();
        }
    }

    pub(crate) fn ensure_reservation(&mut self) {
        if self.reserved.is_none() && !self.cfg.auto_hide {
            self.reserve();
        }
    }

    pub(super) fn unreserve(&mut self) {
        if self.appbar {
            let mut d = self.appbar_data();
            unsafe {
                crate::taskbar::appbar_message(ABM_REMOVE, &mut d);
            }
            self.appbar = false;
            self.reserved = None;
        }
    }

    // -------------------------------------------------------------- display changes

    /// Move this dock onto another monitor. The AppBar reservation follows.
    pub(crate) fn place_on(&mut self, display: Display) {
        if self.display == display {
            return;
        }
        self.unreserve();
        self.display = display;
        self.apply_display();
    }

    pub(crate) fn apply_display(&mut self) {
        // 屏幕缩放和位置都可能变化，旧锚点上的停留计时不能延续。
        self.fan_hover = None;
        self.spring = None;
        self.profile = Profile::load(self.display);
        self.drawn.clear();
        (self.screen_w, self.screen_h, self.dpi) = self.display.dimensions();
        self.fit_b = f64::MAX;
        self.fit_icons();
        if !self.cfg.auto_hide {
            self.reserve();
        }
        self.fit_window();
        self.load_frost();
        // icons were cut for the old scale
        self.icons.clear();
        let px = self.icon_px();
        for i in 0..self.items.len() {
            let it = &self.items[i];
            // Trash and Downloads keep their old icons until the shell worker sends ones at the new size
            let (icon, wide) = if it.trash || it.stack {
                (it.icon.clone(), None)
            } else if it.batteries {
                let (devs, gen) = crate::wireless::devices();
                let square = self.edge().vertical();
                self.batt_drawn = (gen, px, square);
                let wide = if square { 1.0 } else { batteries::card_wide(&devs) };
                let icon = if square { batteries::square(px, &devs) } else { batteries::card(px, &devs) }.map(Rc::new);
                (icon, Some(wide))
            } else {
                (it.launch.clone().and_then(|src| self.app_icon(&it.key, &src, it.exe.clone().as_deref())), None)
            };
            self.items[i].icon = icon;
            if let Some(w) = wide {
                self.items[i].wide = w;
            }
            self.items[i].badge_text = None;
        }
        self.label = None;
        self.wake();
    }
}
