//! 同一 UI 线程上的系统窗口事件与显示桌面动作。保留事件时间戳，延迟分发时也能识别 Win+D。
use super::*;

pub(super) const EVENT_SYSTEM_FOREGROUND: u32 = 3;
pub(super) const EVENT_SYSTEM_MOVESIZEEND: u32 = 0xB;
pub(super) const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x16;
pub(super) const WINEVENT_SKIPOWNPROCESS: u32 = 2;

// The Dock and its out-of-context WinEvent hook share the UI thread.
// Win+D raises a burst of MINIMIZESTART events, one for every visible window.
// Timestamp at the hook boundary so a queued event cannot start a late genie.
thread_local! {
    pub(super) static SHOW_DESKTOP: std::cell::Cell<Option<(u32,std::time::Instant)>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn toggle_desktop() {
    desktop_slide::toggle();
}

pub(crate) fn system_desktop() {
    unsafe {
        let restore = is_desktop(GetForegroundWindow()) && (desktop_raised() || SHOW_DESKTOP.get().is_some());
        let tick = windows::Win32::System::SystemInformation::GetTickCount();
        SHOW_DESKTOP.set((!restore).then(|| (tick, std::time::Instant::now())));
    }
    menubar::key(&[0x5b, b'D']);
}

fn desktop_event(start: u32, event: u32, desktop: bool) -> bool {
    let elapsed = event.wrapping_sub(start);
    elapsed <= 120 || (elapsed <= 750 && desktop)
}

#[test]
fn desktop_minimizes_have_a_bounded_window() {
    assert!(desktop_event(u32::MAX - 20, 12, false));
    assert!(desktop_event(100, 490, true));
    assert!(!desktop_event(100, 490, false));
    assert!(!desktop_event(100, 99, true));
    assert!(!desktop_event(100, 870, true));
}

pub(super) unsafe extern "system" fn on_win_event(
    _: HWINEVENTHOOK,
    ev: u32,
    h: HWND,
    obj: i32,
    child: i32,
    _: u32,
    event_time: u32,
) {
    if obj != 0 || h.0.is_null() {
        return;
    }
    match ev {
        EVENT_OBJECT_LOCATIONCHANGE if child == 0 => geometry::changed(h),
        EVENT_SYSTEM_FOREGROUND => push(Ev::Foreground(h.0 as isize)),
        EVENT_SYSTEM_MINIMIZESTART => {
            // The stage may have released its marker before the queued event is drained.
            if stage::parked(h) {
                return;
            }
            if let Some((tick, at)) = SHOW_DESKTOP.get() {
                if at.elapsed().as_secs() >= 3 {
                    SHOW_DESKTOP.set(None);
                } else if desktop_event(tick, event_time, is_desktop(GetForegroundWindow()))
                    || (at.elapsed().as_millis() < 1100 && desktop_slide::participant(h))
                {
                    return;
                }
            }
            push(Ev::MinimizeStart(h.0 as isize, event_time));
        }
        EVENT_SYSTEM_MOVESIZEEND => push(Ev::MoveSizeEnd(h.0 as isize)),
        _ => {}
    }
}
