//! 阻塞式消息泵。取消息会同步进入窗口回调，调用前必须释放所有 UI 借用。
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, PostQuitMessage, MSG};

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Ready,
    Quit,
    Failed,
}

fn classify(result: i32) -> State {
    match result {
        1.. => State::Ready,
        0 => State::Quit,
        _ => State::Failed,
    }
}

/// 消息线程只有取得有效消息后才能翻译或派发。错误时 MSG 可能仍是上一条消息。
pub(crate) fn next(msg: &mut MSG) -> bool {
    read(msg, false)
}

/// 模态窗口借用调用方的队列。仅当确实取出 WM_QUIT 时才向外层归还退出码。
pub(crate) fn next_nested(msg: &mut MSG) -> bool {
    read(msg, true)
}

fn read(msg: &mut MSG, nested: bool) -> bool {
    // SAFETY: MSG 属于调用线程，整个调用期间可写。空窗口过滤器覆盖当前线程队列。
    match classify(unsafe { GetMessageW(msg, None, 0, 0) }.0) {
        State::Ready => return true,
        State::Quit if nested => unsafe { PostQuitMessage(msg.wParam.0 as i32) },
        State::Quit => {}
        State::Failed => {
            super::report_error("GetMessageW", std::io::Error::last_os_error());
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_positive_results_dispatch() {
        assert_eq!(classify(-1), State::Failed);
        assert_eq!(classify(0), State::Quit);
        assert_eq!(classify(1), State::Ready);
        assert_eq!(classify(i32::MAX), State::Ready);
    }

    #[test]
    fn nested_quit_preserves_exit_code_once() {
        use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, PM_REMOVE, WM_QUIT};
        // 单独线程避免污染测试执行器及同线程的后续用例。
        std::thread::spawn(|| unsafe {
            let mut msg = MSG::default();
            PostQuitMessage(37);
            assert!(!next_nested(&mut msg));
            assert_eq!(msg.message, WM_QUIT);
            // 先查看队列，避免回归时无限等待。
            assert!(PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_REMOVE).as_bool());
            assert_eq!(msg.wParam.0, 37);
            assert!(!PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_REMOVE).as_bool());
        })
        .join()
        .unwrap();
    }
}
