//! 桌面层级与非激活窗口的样式。这里只读外部窗口，样式调整仅针对 MacDock 自有窗口。
use crate::shell;
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

/// Our windows must never take focus from the user's app; a menu may have lifted the flag.
pub(crate) fn ensure_no_activate(h: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        if ex & WS_EX_NOACTIVATE.0 as isize == 0 {
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as isize);
        }
    }
}

pub(crate) fn class_of(h: HWND) -> String {
    let mut cls = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut cls) } as usize;
    String::from_utf16_lossy(&cls[..n])
}

pub(crate) fn is_desktop(h: HWND) -> bool {
    matches!(class_of(h).as_str(), "Progman" | "WorkerW")
}

/// The desktop sits above every app window (show desktop is on), not at the bottom as usual. The first
/// visible, uncloaked, non-topmost window from the top tells: the desktop itself, or an app.
pub(crate) fn desktop_raised() -> bool {
    use windows::Win32::{
        Foundation::{BOOL, LPARAM},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
    };
    // WorkerW 在桌面普通点击时也能获得前台。只有置顶的可见桌面才是“显示桌面”。
    unsafe extern "system" fn visit(h: HWND, data: LPARAM) -> BOOL {
        if GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize == 0
            || !IsWindowVisible(h).as_bool()
            || IsIconic(h).as_bool()
            || !is_desktop(h)
            || shell::window_pid(h) == std::process::id()
        {
            return true.into();
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
        if cloaked == 0 {
            *(data.0 as *mut bool) = true;
            return false.into();
        }
        true.into()
    }
    let mut raised = false;
    // EnumWindows 同步回调，不保留栈指针。窗口重排时也不会循环追踪 GW_HWNDNEXT。
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut raised as *mut bool as isize));
    }
    raised
}

const SETTLE: usize = 0x464E;
pub(super) fn settle_after_focus(host: HWND, desktop: bool) {
    // Explorer 可能先切前台、后置顶。仅在进入桌面时再核对一次，快速切回应用时取消。
    unsafe {
        if desktop {
            if SetTimer(host, SETTLE, 320, None) == 0 {
                crate::platform::report_error("desktop settle timer", windows::core::Error::from_win32());
            }
        } else {
            let _ = KillTimer(host, SETTLE);
        }
    }
}

pub(super) fn settled(msg: &MSG) -> bool {
    if msg.message != WM_TIMER || msg.wParam.0 != SETTLE || msg.hwnd.is_invalid() {
        return false;
    }
    // KillTimer 不能移除已经入队的消息，恢复时仍按实时前台做决定。
    unsafe { KillTimer(msg.hwnd, SETTLE).is_ok() && is_desktop(GetForegroundWindow()) }
}
