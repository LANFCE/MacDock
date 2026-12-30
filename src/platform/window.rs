//! Dock、菜单栏、桌面组件和动画覆层的宿主。只注册类、创建隐藏窗口，不改变任务栏或获取焦点。
use windows::{
    core::{Error, Result, PCWSTR},
    Win32::{
        Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy)]
pub(crate) enum LayerKind {
    Pointer,
    Transparent,
    Desktop,
}

/// # Safety
/// 两个字符串必须在调用期间可读且以 NUL 结尾。窗口过程必须在窗口类存活期间
/// 有效，能处理构造阶段的同步回调，且不能将 panic 展开到 Win32。
pub(crate) unsafe fn layered(class: PCWSTR, title: PCWSTR, proc: WNDPROC, kind: LayerKind) -> Result<HWND> {
    let hinst = GetModuleHandleW(None)?;
    let wc = WNDCLASSW {
        lpfnWndProc: proc,
        hInstance: hinst.into(),
        lpszClassName: class,
        hCursor: match kind {
            LayerKind::Pointer | LayerKind::Desktop => LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            LayerKind::Transparent => Default::default(),
        },
        ..Default::default()
    };
    // 副屏和重启动画可重复注册同一类，其他错误交由调用方处理。
    if RegisterClassW(&wc) == 0 {
        let error = GetLastError();
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::from_hresult(error.to_hresult()));
        }
    }
    let mut style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    if !matches!(kind, LayerKind::Desktop) {
        style |= WS_EX_TOPMOST;
    }
    if matches!(kind, LayerKind::Transparent) {
        style |= WS_EX_TRANSPARENT;
    }
    CreateWindowExW(style, class, title, WS_POPUP, 0, 0, 1, 1, None, None, hinst, None)
}

/// 只用于 UI 线程拥有且逻辑上应显示的分层窗口。Explorer 可能隐藏、最小化或仅改变了 Z 序。
pub(crate) fn raise_on_desktop(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        if !IsWindowVisible(h).as_bool() {
            flags |= SWP_SHOWWINDOW;
        }
        if let Err(error) = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, flags) {
            crate::platform::report_error("raise desktop layer", error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        core::w,
        Win32::Foundation::{LPARAM, LRESULT, WPARAM},
    };

    unsafe extern "system" fn reject(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_NCCREATE {
            return LRESULT(0);
        }
        DefWindowProcW(h, msg, wp, lp)
    }

    unsafe extern "system" fn accept(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        DefWindowProcW(h, msg, wp, lp)
    }

    #[test]
    fn failed_window_creation_is_recoverable_and_class_is_reusable() {
        // 使用专用类和隐藏窗口，不注册 AppBar 或系统钩子。
        unsafe {
            for kind in [LayerKind::Pointer, LayerKind::Transparent, LayerKind::Desktop] {
                assert!(layered(w!("MacDockTest.Reject"), w!(""), Some(reject), kind).is_err());
                let h = layered(w!("MacDockTest.Accept"), w!(""), Some(accept), kind).unwrap();
                assert!(!IsWindowVisible(h).as_bool());
                let style = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
                assert!(style.contains(WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW));
                assert_eq!(style.contains(WS_EX_TOPMOST), !matches!(kind, LayerKind::Desktop));
                assert_eq!(style.contains(WS_EX_TRANSPARENT), matches!(kind, LayerKind::Transparent));
                DestroyWindow(h).unwrap();
            }
        }
    }
}
