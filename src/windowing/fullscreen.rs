//! UI 线程持有最大化样式切换证据，逐屏只读采样在 snapshot 中。
pub(crate) mod snapshot;
#[cfg(test)]
use crate::shell;
#[cfg(test)]
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::*;

#[cfg(test)]
fn screen_covered(rect: RECT, front: Option<RECT>, focused: bool, probe: impl FnOnce() -> Option<RECT>) -> bool {
    front == Some(rect) || (!focused && probe() == Some(rect))
}

#[test]
fn fullscreen_on_another_monitor_survives_focus_changes() {
    let main = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    let side = RECT { left: -1920, top: -160, right: 0, bottom: 920 };
    assert!(screen_covered(main, Some(main), true, || panic!()));
    assert!(!screen_covered(main, None, true, || panic!()));
    assert!(screen_covered(main, None, false, || Some(main)));
    assert!(screen_covered(main, Some(side), false, || Some(main)));
    assert!(!screen_covered(main, Some(side), false, || None));
    assert!(!screen_covered(side, Some(main), false, || Some(main)));
}

fn fills(rect: RECT, monitor: RECT) -> bool {
    // 两个物理像素涵盖分数缩放取整。不能只比较大小，否则偏移到其他屏的窗口会误命中。
    const TOLERANCE: u32 = 2;
    rect.left.abs_diff(monitor.left) <= TOLERANCE
        && rect.right.abs_diff(monitor.right) <= TOLERANCE
        && rect.top.abs_diff(monitor.top) <= TOLERANCE
        && rect.bottom.abs_diff(monitor.bottom) <= TOLERANCE
}

#[test]
fn fullscreen_edges_allow_rounding_but_not_appbar_reservations() {
    let r = RECT { left: -1920, top: -240, right: 0, bottom: 840 };
    assert!(fills(RECT { left: -1921, top: -238, ..r }, r));
    assert!(!fills(RECT { top: -210, ..r }, r));
    assert!(!fills(RECT { bottom: 830, ..r }, r));
    assert!(!fills(RECT { left: 0, right: 1920, ..r }, r));
}

// A borderless maximized window may be exactly monitor-sized. Some
// applications also keep WS_MAXIMIZE across F11. In that ambiguous case,
// require an observed transition from a framed maximized window.
#[derive(Default)]
pub(crate) struct FullscreenHistory {
    // Keep evidence across Alt+Tab, bounded even if windows are never revisited.
    framed: std::collections::VecDeque<(isize, u32)>,
}

impl FullscreenHistory {
    fn classify(&mut self, id: (isize, u32), style: u32, zoomed: bool, covers: bool, confirmed: bool) -> bool {
        let caption = style & WS_CAPTION.0 == WS_CAPTION.0;
        let resizable = style & WS_THICKFRAME.0 != 0;
        let was_framed = self.framed.contains(&id);
        if !zoomed || caption || resizable || !covers {
            self.framed.retain(|&v| v != id);
            if zoomed && (caption || resizable) {
                if self.framed.len() >= 32 {
                    self.framed.pop_front();
                }
                self.framed.push_back(id);
            }
        }
        covers && !caption && (!zoomed || confirmed || (!resizable && was_framed))
    }
}

#[test]
fn fullscreen_requires_more_than_a_monitor_sized_outer_rect() {
    let mut probe = FullscreenHistory::default();
    let id = (1, 7);
    for style in [WS_OVERLAPPEDWINDOW.0, WS_THICKFRAME.0, WS_POPUP.0, 0] {
        let mut fresh = FullscreenHistory::default();
        assert!(!fresh.classify(id, style, true, true, false));
        assert!(!fresh.classify(id, style, true, false, false));
    }
    assert!(!probe.classify(id, WS_POPUP.0, false, false, false));
    assert!(probe.classify(id, WS_POPUP.0, false, true, false));
    assert!(!probe.classify(id, WS_POPUP.0, true, true, false));
    assert!(probe.classify(id, WS_POPUP.0, true, true, true));
    assert!(!probe.classify(id, WS_CAPTION.0, false, true, false));
}

#[test]
fn fullscreen_tracks_frame_changes_per_window() {
    let mut probe = FullscreenHistory::default();
    let id = (12, 3);
    assert!(!probe.classify(id, WS_OVERLAPPEDWINDOW.0, true, false, false));
    assert!(!probe.classify((12, 4), WS_POPUP.0, true, true, false));
    assert!(!probe.classify((13, 3), WS_POPUP.0, true, true, false));
    assert!(probe.classify(id, WS_POPUP.0, true, true, false));
    assert!(probe.classify(id, WS_POPUP.0, true, true, false));
    assert!(!probe.classify(id, WS_OVERLAPPEDWINDOW.0, true, false, false));
    assert!(!probe.classify(id, WS_POPUP.0, false, false, false));
    assert!(!probe.classify(id, WS_POPUP.0, true, true, false));
    for i in 0..100 {
        probe.classify((i, 1), WS_CAPTION.0, true, false, false);
    }
    assert_eq!(probe.framed.len(), 32);
}

#[test]
#[ignore = "isolated Windows desktop, real window styles"]
fn fullscreen_geometry_live() {
    use windows::core::w;
    let screen = crate::display::Display::primary().rect;
    let mut history = FullscreenHistory::default();
    unsafe {
        let h = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("geometry"),
            WS_POPUP,
            10,
            10,
            320,
            240,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let place = |style: WINDOW_STYLE, inset: i32| {
            SetWindowLongW(h, GWL_STYLE, (style.0 | WS_VISIBLE.0) as i32);
            SetWindowPos(
                h,
                HWND_TOP,
                screen.left,
                screen.top,
                screen.right - screen.left,
                screen.bottom - screen.top - inset,
                SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .unwrap();
        };
        place(WS_POPUP, 40);
        assert!(fullscreen_rect(h, &mut history).is_none());
        place(WS_POPUP | WS_MAXIMIZE, 0);
        assert!(IsZoomed(h).as_bool());
        assert!(fullscreen_rect(h, &mut history).is_none());
        place(WS_POPUP, 0);
        assert_eq!(fullscreen_rect(h, &mut history), Some(screen));
        place(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE, 30);
        assert!(fullscreen_rect(h, &mut history).is_none());
        place(WS_POPUP | WS_MAXIMIZE, 0);
        assert_eq!(fullscreen_rect(h, &mut history), Some(screen));
        place(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE, 40);
        assert!(fullscreen_rect(h, &mut history).is_none());
        let _ = ShowWindow(h, SW_MINIMIZE);
        assert!(fullscreen_rect(h, &mut history).is_none());
        DestroyWindow(h).unwrap();
    }
}

#[cfg(test)]
fn fullscreen_rect(fg: HWND, history: &mut FullscreenHistory) -> Option<RECT> {
    // 私有桌面测试允许使用本进程窗口，几何判断与生产路径相同。
    unsafe {
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return None;
        }
        let d = crate::display::Display::primary();
        let r = snapshot::frame(fg)?;
        snapshot::qualifies(fg, shell::window_pid(fg), r, d.rect, d.rect, history).then_some(d.rect)
    }
}
