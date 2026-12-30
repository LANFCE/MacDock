//! 直接比较 Win32 UTF-16 窗口类名。分类结果不决定是否显示或激活窗口。
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum ShellClass {
    Desktop,
    Taskbar,
    CoreWindow,
    ApplicationFrame,
    FileExplorer,
    Other,
}

impl ShellClass {
    pub(crate) fn of(hwnd: HWND) -> Self {
        let mut class = [0u16; 64];
        // SAFETY: 仅在调用期间借用固定缓冲区。窗口已经关闭时长度为零。
        let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
        Self::from_name(class.get(..n).unwrap_or_default())
    }

    fn from_name(name: &[u16]) -> Self {
        // 这些系统类名只含 ASCII。逐个比较 UTF-16 码元，避免为枚举到的每个窗口分配 String。
        let is = |expected: &[u8]| {
            name.len() == expected.len() && name.iter().copied().eq(expected.iter().copied().map(u16::from))
        };
        if is(b"Progman") || is(b"WorkerW") {
            Self::Desktop
        } else if is(b"Shell_TrayWnd") || is(b"Shell_SecondaryTrayWnd") {
            Self::Taskbar
        } else if is(b"Windows.UI.Core.CoreWindow") {
            Self::CoreWindow
        } else if is(b"ApplicationFrameWindow") {
            Self::ApplicationFrame
        } else if is(b"CabinetWClass") || is(b"ExploreWClass") {
            Self::FileExplorer
        } else {
            Self::Other
        }
    }
}

#[test]
fn shell_class_keeps_desktop_and_taskbars_distinct() {
    for (name, expected) in [
        ("Progman", ShellClass::Desktop),
        ("WorkerW", ShellClass::Desktop),
        ("Shell_TrayWnd", ShellClass::Taskbar),
        ("Shell_SecondaryTrayWnd", ShellClass::Taskbar),
        ("Windows.UI.Core.CoreWindow", ShellClass::CoreWindow),
        ("ApplicationFrameWindow", ShellClass::ApplicationFrame),
        ("CabinetWClass", ShellClass::FileExplorer),
        ("ExploreWClass", ShellClass::FileExplorer),
        ("", ShellClass::Other),
        ("progman", ShellClass::Other),
        ("WorkerW_x", ShellClass::Other),
        ("桌面", ShellClass::Other),
        ("Shell_TrayWnd\0", ShellClass::Other),
    ] {
        let mut wide: Vec<_> = name.encode_utf16().collect();
        assert_eq!(ShellClass::from_name(&wide), expected);
        if let Some(first) = wide.first_mut() {
            *first |= 0x100;
            assert_eq!(ShellClass::from_name(&wide), ShellClass::Other, "truncated wide character");
            wide[0] = 0xd800;
            assert_eq!(ShellClass::from_name(&wide), ShellClass::Other, "isolated surrogate");
        }
    }
}
