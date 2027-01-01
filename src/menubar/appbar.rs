//! 菜单栏 AppBar 预留、自动隐藏边缘触发与最大化窗口遮挡检测。

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::Shell::{ABE_TOP, ABM_NEW, ABM_REMOVE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::status::clock_text;
use super::{MenuBar, CB_APPBAR, H, TIMER_IME, TIMER_TICK};

pub(super) const TIMER_EDGE: usize = 6;

fn bar_pointer(x: i32, y: i32, width: i32, height: i32, hidden: bool) -> bool {
    (0..width).contains(&x) && (0..if hidden { 2 } else { height + 4 }).contains(&y)
}

#[test]
fn edge_has_a_narrow_trigger_and_a_wider_hold_area() {
    assert!(bar_pointer(300, 1, 1920, 40, true));
    assert!(!bar_pointer(300, 2, 1920, 40, true));
    assert!(bar_pointer(300, 42, 1920, 40, false));
    assert!(!bar_pointer(300, 44, 1920, 40, false));
    for (x, y) in [(-1, 0), (1920, 0), (10, -1)] {
        assert!(!bar_pointer(x, y, 1920, 40, true));
    }
}

impl MenuBar {
    /// Stretch across the primary screen and reserve the strip.
    pub(super) fn place(&mut self) {
        let (sw, sh, dpi) = crate::dock::primary_screen();
        (self.screen_w, self.screen_h, self.dpi) = (sw, sh, dpi);
        unsafe {
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, self.px(sw), self.px(H), SWP_NOACTIVATE);
        }
        self.surface = None;
        self.dirty = true;
        self.reserve();
    }

    pub(super) fn appbar_data(&self) -> APPBARDATA {
        APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uCallbackMessage: CB_APPBAR,
            uEdge: ABE_TOP,
            ..Default::default()
        }
    }

    pub(super) fn reserve(&mut self) {
        if self.auto_hide {
            return;
        }
        let mut d = self.appbar_data();
        unsafe {
            if !self.appbar {
                if crate::taskbar::appbar_message(ABM_NEW, &mut d) == 0 {
                    return; // refused (e.g. we run at low integrity); maximized windows will slide under us
                }
                self.appbar = true;
            }
            d.rc = RECT { left: 0, top: 0, right: self.px(self.screen_w), bottom: self.px(H) };
            self.reserved = crate::taskbar::reserve_edge(&mut d, self.px(H), self.reserved);
        }
    }

    /// Explorer owns AppBar registrations; a new shell starts with an empty list.
    pub fn shell_restarted(&mut self) {
        self.appbar = false;
        self.reserved = None;
        self.reserve();
    }

    pub fn ensure_reservation(&mut self) {
        if self.reserved.is_none() && !self.auto_hide {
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

    /// Out of the way while a fullscreen app (a game, a video) is in front.
    pub fn appearance(&mut self, auto_hide: bool, seconds: bool, started: bool) {
        let changed = self.auto_hide != auto_hide;
        self.seconds = seconds;
        self.clock = clock_text(seconds);
        self.dirty = true;
        self.auto_hide = auto_hide;
        if !started {
            return;
        }
        if changed {
            if auto_hide {
                self.unreserve();
            } else {
                self.reserve();
            }
            self.sync_visibility();
        }
        self.render();
    }

    pub(super) fn sync_visibility(&mut self) {
        let watch = (self.auto_hide || self.yielding) && !self.suppressed;
        unsafe {
            if watch {
                if SetTimer(self.hwnd, TIMER_EDGE, 80, None) == 0 {
                    self.show_hidden(false);
                    return;
                }
            } else {
                let _ = KillTimer(self.hwnd, TIMER_EDGE);
            }
        }
        self.show_hidden(self.suppressed || watch);
    }

    pub(super) fn poll_edge(&mut self) {
        if !(self.auto_hide || self.yielding) || self.suppressed {
            return;
        }
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() {
            return;
        }
        self.pointer_at(p);
    }
    pub(super) fn pointer_at(&mut self, p: POINT) {
        if !(self.auto_hide || self.yielding) || self.suppressed {
            return;
        }
        if self.open.is_some() || bar_pointer(p.x, p.y, self.px(self.screen_w), self.px(H), self.hidden) {
            self.last_inside = std::time::Instant::now();
            if self.hidden {
                self.show_hidden(false);
                unsafe {
                    let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        } else if !self.hidden && self.last_inside.elapsed().as_millis() >= 320 {
            self.show_hidden(true);
        }
    }

    pub(crate) fn raise_on_desktop(&self) {
        if !self.hidden && !self.suppressed {
            crate::platform::window::raise_on_desktop(self.hwnd);
        }
    }

    pub fn set_hidden(&mut self, on: bool) {
        self.suppressed = on;
        self.sync_visibility();
    }
    pub(super) fn show_hidden(&mut self, on: bool) {
        if on == self.hidden {
            return;
        }
        self.hidden = on;
        unsafe {
            if on {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let _ = KillTimer(self.hwnd, TIMER_TICK);
                let _ = KillTimer(self.hwnd, TIMER_IME);
            } else {
                SetTimer(self.hwnd, TIMER_TICK, 1000, None);
                if self.ime_on {
                    SetTimer(self.hwnd, TIMER_IME, 250, None);
                }
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.tick();
                self.dirty = true;
                self.render();
            }
        }
    }
}
