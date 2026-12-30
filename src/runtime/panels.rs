//! 统一打开、替换和收起面板，保持设置窗与临时面板的独立生命周期。
use super::*;

impl App {
    pub(super) fn close_flyout(&mut self) {
        if let Some(mut f) = self.fly.take() {
            f.close();
        }
        if let Some(b) = self.bar.as_mut() {
            b.set_open_extra(None);
        }
    }

    /// Open a menu bar extra under the item ending at `right_px`, or close it if it is the one open.
    pub(super) fn toggle_flyout(&mut self, kind: menubar::Extra, right_px: i32) {
        self.panel_at(kind, right_px, None);
    }
    pub(super) fn panel_at(&mut self, kind: menubar::Extra, anchor_x: i32, bottom: Option<i32>) {
        let same = self.fly.as_ref().is_some_and(|f| f.kind == kind);
        if same {
            if let Some(f) = &self.fly {
                f.restore_focus();
            }
            self.close_flyout();
            return;
        }
        let origin = self.fly.as_ref().and_then(|f| f.active_origin());
        if let Some(mut f) = self.fly.take() {
            f.close();
        }
        if kind == menubar::Extra::Settings {
            if let Some(b) = self.bar.as_mut() {
                b.set_open_extra(None);
            }
        }
        let content: Box<dyn flyout::Content> = match kind {
            menubar::Extra::Battery => Box::new(fly_battery::BatteryFly::new()),
            menubar::Extra::Wifi => Box::new(fly_wifi::WifiFly::new()),
            menubar::Extra::ControlCenter => Box::new(fly_cc::ControlCenter::new()),
            menubar::Extra::Tray => Box::new(fly_tray::TrayFly::new()),
            menubar::Extra::Ai => Box::new(fly_ai::AiFly::new()),
            menubar::Extra::Notifications => Box::new(badges::Center::new()),
            menubar::Extra::Calendar => Box::new(fly_cal::CalFly::new()),
            menubar::Extra::Settings => return self.open_settings(),
            menubar::Extra::Launchpad => self.all_apps(),
            menubar::Extra::Spotlight => Box::new(spotlight::Spotlight::new(!self.dock.config().reduce_motion)),
        };
        if let Some(y) = bottom {
            if let Some(mut f) = flyout::Flyout::above_dock(kind, content, anchor_x, y) {
                f.inherit_origin(origin);
                self.fly = Some(f);
            }
            return;
        }
        let Some(b) = self.bar.as_mut() else { return };
        b.set_open_extra(Some(kind));
        let top = b.bottom_px() + if kind.centred() { (40.0 * b.dpi()) as i32 } else { 0 };
        if let Some(mut f) = flyout::Flyout::open(kind, content, anchor_x, top, b.dpi()) {
            f.inherit_origin(origin);
            self.fly = Some(f);
        } else {
            b.set_open_extra(None);
        }
    }

    /// The Settings panel, centred near the top of the screen. It stays up until closed with Esc or a click
    /// outside, so the dock can be watched while sliders move.
    pub(super) fn open_settings(&mut self) {
        if let Some(w) = self.win.as_mut().filter(|_| !self.win_widgets) {
            return w.raise();
        }
        if let Some(mut w) = self.win.take() {
            w.close();
        }
        self.win_widgets = false;
        self.close_flyout();
        let mut s = fly_settings::Settings::new(self.dock.config());
        s.set_started(self.started);
        let (top, dpi) = match self.bar.as_ref() {
            Some(b) => (b.bottom_px() + (40.0 * b.dpi()) as i32, b.dpi()),
            None => ((80.0 * self.dock.dpi) as i32, self.dock.dpi),
        };
        self.win = flyout::Flyout::open(menubar::Extra::Settings, Box::new(s), 0, top, dpi);
    }

    /// Edit Widgets, in the window slot Settings uses (one of the two at a time).
    pub(super) fn open_widget_editor(&mut self, sel: usize) {
        if let Some(w) = self.win.as_mut().filter(|_| self.win_widgets) {
            return w.raise();
        }
        if let Some(mut w) = self.win.take() {
            w.close();
        }
        self.close_flyout();
        let (top, dpi) = match self.bar.as_ref() {
            Some(b) => (b.bottom_px() + (40.0 * b.dpi()) as i32, b.dpi()),
            None => ((80.0 * self.dock.dpi) as i32, self.dock.dpi),
        };
        let content = Box::new(fly_widgets::EditWidgets::new(sel));
        if let Some(win) = flyout::Flyout::open(menubar::Extra::Settings, content, 0, top, dpi) {
            self.win = Some(win);
            self.win_widgets = true;
            widgets::editing(true);
        }
    }

    /// Spotlight from Alt+Space or the menu bar's magnifier (works without the menu bar too).
    pub(super) fn open_spotlight(&mut self) {
        if self.bar.is_some() {
            return self.toggle_flyout(menubar::Extra::Spotlight, 0);
        }
        // the same key again closes it, as with the menu bar (a Windows key pressed by mistake is one more tap)
        let open = self.fly.as_ref().is_some_and(|f| f.kind == menubar::Extra::Spotlight);
        self.close_flyout();
        if open {
            return;
        }
        let content = Box::new(spotlight::Spotlight::new(!self.dock.config().reduce_motion));
        self.fly =
            flyout::Flyout::open(menubar::Extra::Spotlight, content, 0, (80.0 * self.dock.dpi) as i32, self.dock.dpi);
    }

    /// Launchpad from the dock's menu (works without the menu bar too).
    pub(super) fn open_launchpad(&mut self) {
        if self.bar.is_some() {
            return self.toggle_flyout(menubar::Extra::Launchpad, 0);
        }
        self.close_flyout();
        let dpi = self.dock.dpi;
        let content = self.all_apps();
        self.fly = flyout::Flyout::open(menubar::Extra::Launchpad, content, 0, (80.0 * dpi) as i32, dpi);
    }

    /// Every app, in the style picked in Settings: the Apps window (macOS 26) or the full-screen Launchpad.
    pub(super) fn all_apps(&self) -> Box<dyn flyout::Content> {
        self.apps_style(self.dock.config().launchpad_style == "classic")
    }
    pub(super) fn apps_style(&self, fullscreen: bool) -> Box<dyn flyout::Content> {
        let c = self.dock.config();
        if fullscreen {
            Box::new(launchpad::Launchpad::new(!c.reduce_motion))
        } else {
            Box::new(apps::Apps::new(!c.reduce_motion))
        }
    }
}
