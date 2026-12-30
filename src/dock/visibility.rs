//! 处理自动隐藏、最大化避让、全屏边缘唤出与显示状态。
use super::*;

impl Dock {
    pub(crate) fn raise_on_desktop(&self) {
        if !self.hidden && !self.parked && !self.cfg.dock_hidden {
            crate::platform::window::raise_on_desktop(self.hwnd);
        }
    }

    // The persisted auto-hide preference is independent of transient window state.
    pub(super) fn slides_away(&self) -> bool {
        self.yielding || self.auto_hide_requested()
    }

    pub(crate) fn yield_edges(&mut self, crowded: bool) {
        if self.yielding != crowded {
            // 仅改变触边与动画，不撤销 AppBar。否则工作区反复变化会使窗口抖动。
            self.yielding = crowded;
            self.sync_edge_timer();
            self.wake();
        }
    }

    pub(super) fn auto_hide_requested(&self) -> bool {
        self.cfg.auto_hide || (self.cfg.hide_maximized && self.maximized)
    }

    pub(super) fn tracks_maximized(&self) -> bool {
        self.cfg.hide_maximized && !self.cfg.auto_hide && !self.cfg.dock_hidden
    }

    pub(super) fn maximized_here(&self, h: HWND) -> bool {
        use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
        unsafe {
            IsZoomed(h).as_bool()
                && !IsIconic(h).as_bool()
                && IsWindowVisible(h).as_bool()
                && MonitorFromWindow(h, MONITOR_DEFAULTTONULL) == self.display.id
        }
    }

    pub(super) fn cached_maximized(&self) -> bool {
        self.tracks_maximized()
            && self
                .items
                .iter()
                .flat_map(|i| &i.wins)
                .any(|w| self.maximized_here(w.hwnd) && shell::window_pid(w.hwnd) == w.pid)
    }

    pub(super) fn update_maximized(&mut self, active: bool) {
        if self.maximized != active {
            self.maximized = active;
            self.apply_auto_hide();
        }
    }

    pub(super) fn apply_auto_hide(&mut self) {
        if self.auto_hide_requested() {
            self.unreserve();
        } else {
            self.reserve();
        }
        self.sync_edge_timer();
        self.wake();
    }

    /// The bottom edge is watched for as long as the dock can be slid away: with auto-hide, and while a
    /// full-screen app is in front that the dock comes up over.
    pub(super) fn sync_edge_timer(&self) {
        let watch =
            !self.cfg.dock_hidden && if self.fullscreen { self.cfg.dock_over_fullscreen } else { self.slides_away() };
        unsafe {
            if watch {
                SetTimer(self.hwnd, TIMER_EDGE, EDGE_MS, None);
            } else if self.display.primary {
                SetTimer(self.hwnd, TIMER_EDGE, 160, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_EDGE);
            }
        }
    }

    /// The pointer is on this dock's screen edge (where the hidden dock waits).
    pub(super) fn at_bottom_edge(&self) -> bool {
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() {
            return false;
        }
        match self.edge() {
            DockEdge::Left => self.display.at_left(p),
            DockEdge::Right => self.display.at_right(p),
            DockEdge::Bottom => self.display.at_bottom(p),
        }
    }

    /// Show the dock for a moment even when hidden: a genie aiming at it, an app asking for attention.
    pub(crate) fn peek(&mut self, seconds: f64) {
        // not over a full-screen app: there only the pointer on the bottom edge brings the dock up
        if self.cfg.dock_hidden || !self.auto_hide_requested() || self.fullscreen || self.yielding {
            return;
        }
        let until = Instant::now() + Duration::from_secs_f64(seconds);
        if until > self.peek_until {
            self.peek_until = until;
        }
        self.wake();
    }

    pub(super) fn slide(&self) -> f64 {
        self.hide * (self.plate_h() + self.bottom_gap() + 3.0)
    }

    /// A full-screen app came to the front on this screen, or left.
    pub(crate) fn set_fullscreen(&mut self, on: bool) {
        if self.fullscreen == on {
            if on && !self.hidden && (!self.cfg.dock_over_fullscreen || shell::exclusive_fullscreen()) {
                self.conceal();
            }
            return;
        }
        self.fullscreen = on;

        if on {
            self.conceal();
        } else if self.hidden {
            if !self.slides_away() {
                self.hide = 0.0; // back where it rests, at once, as it left
            }
            self.reveal();
        } else {
            // it was up over the app: carry on from there (an auto-hiding dock slides away by itself)
            self.drawn.clear();
            self.wake();
        }
        self.sync_edge_timer();
    }

    pub(super) fn fullscreen_edge(&mut self, at_edge: bool, exclusive: bool) {
        if self.fullscreen
            && self.hidden
            && self.cfg.dock_over_fullscreen
            && !self.cfg.dock_hidden
            && at_edge
            && !exclusive
        {
            self.last_near = Instant::now();
            self.reveal();
        }
    }

    /// Take the dock off the screen under a full-screen app.
    pub(super) fn conceal(&mut self) {
        previews_hide();
        self.cancel_press();
        self.hovered = None;
        if let Some(layer) = self.backdrop.as_mut() {
            layer.clear();
        }
        self.bd_seed_until = None;
        self.music_clock(false);
        self.panels.sync(self.hwnd, false);
        self.control_hover = None;
        self.control_press = None;
        self.sweep_from = None;
        self.fan_hover = None;
        self.label_alpha = 0.0;
        self.hidden = true;
        crate::snow::dock_rim(self.hwnd, None, None);
        self.hide = 1.0; // it comes back sliding up from below the edge
        self.drawn.clear();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            // game mode: poll slowly until the fullscreen app goes away
            SetTimer(self.hwnd, TIMER_REFRESH, 3000, None);
        }
        self.awake = false;
        self.surface = None; // its pixels are big; it comes back on the next frame
    }

    /// Put the dock's window back on screen (slid as far as `hide` says), above everything.
    pub(super) fn reveal(&mut self) {
        if self.cfg.dock_hidden || (self.fullscreen && !self.cfg.dock_over_fullscreen) {
            return;
        }
        self.hidden = false;
        self.drawn.clear();
        unsafe {
            SetTimer(self.hwnd, TIMER_REFRESH, 700, None);
        }
        // refreshes were skipped while it was away: its windows and running dots may be seconds old
        self.refresh(false);
        self.wake();
        // draw it where it is now before showing it: the window still holds the picture it was hidden with
        self.frame();
        if self.hidden || self.parked {
            return; // the frame put it away again (nothing kept it up)
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            // a full-screen window may be topmost itself (a video player kept on top): go above it
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        crate::ensure_no_activate(self.hwnd);
    }
}
