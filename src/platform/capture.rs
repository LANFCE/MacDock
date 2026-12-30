//! UI 线程鼠标捕获。当前窗口只可续用自己的捕获，不能抢走同队列另一控件的拖动。
use windows::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
};

pub(crate) fn owns_capture(hwnd: HWND) -> bool {
    // SAFETY: 只查询当前线程的捕获，空句柄不能代表持有。
    !hwnd.is_invalid() && unsafe { GetCapture() } == hwnd
}

pub(crate) fn try_capture(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    // SAFETY: 在拥有者线程调用。SetCapture 返回先前持有者，成功须复查当前归属。
    unsafe {
        if GetCapture().is_invalid() {
            SetCapture(hwnd);
        }
    }
    owns_capture(hwnd)
}

pub(crate) fn release_if_owned(hwnd: HWND) -> bool {
    // SAFETY: ReleaseCapture 对当前线程生效，归属检查与释放之间不能派发其他消息。
    owns_capture(hwnd) && unsafe { ReleaseCapture() }.is_ok()
}

#[test]
fn no_window_never_owns_or_changes_capture() {
    for hwnd in [HWND::default(), HWND(-1isize as *mut _)] {
        assert!(!owns_capture(hwnd));
        assert!(!try_capture(hwnd));
        assert!(!release_if_owned(hwnd));
    }
}
