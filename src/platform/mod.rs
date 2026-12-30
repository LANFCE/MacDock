//! Win32 与系统能力。这里提供显示器、主题、网络和电源状态，不作 Dock 决策。
pub(crate) mod capture;
pub(crate) mod com;
pub(crate) mod compat;
pub(crate) mod display;
pub(crate) mod messages;
pub(crate) mod power;
pub(crate) mod sysctl;
mod text;
pub(crate) mod window;
pub(crate) mod window_class;
pub(crate) mod wireless;

pub(crate) use text::{eq_ic, from_wide, wide};

// Native cases must never create windows on an everyday desktop.
#[cfg(test)]
pub(crate) fn require_fixture_desktop() {
    #[link(name = "user32")]
    extern "system" {
        fn GetThreadDesktop(tid: u32) -> isize;
        fn GetUserObjectInformationW(h: isize, index: i32, buf: *mut u16, bytes: u32, needed: *mut u32) -> i32;
    }
    let expected = std::env::var("OD_TEST_DESKTOP").expect("use tools/overdrive/isolate.py");
    assert!(expected.starts_with("ODStage_") && expected.len() == 40);
    let mut name = [0u16; 96];
    let mut len = 0;
    // SAFETY: 只借用当前线程的桌面句柄。传入的是 UTF-16 数组的实际字节数，桌面归系统所有。
    let capacity = std::mem::size_of_val(&name) as u32;
    unsafe {
        let h = GetThreadDesktop(windows::Win32::System::Threading::GetCurrentThreadId());
        assert_ne!(h, 0);
        assert_ne!(GetUserObjectInformationW(h, 2, name.as_mut_ptr(), capacity, &mut len), 0);
    }
    assert!((2..=capacity).contains(&len) && len % 2 == 0);
    assert_eq!(name[len as usize / 2 - 1], 0);
    assert_eq!(String::from_utf16_lossy(&name[..len as usize / 2 - 1]), expected);
}

/// 仅报告操作名和系统错误，不输出文本内容、窗口标题或路径。
pub(crate) fn report_error(operation: &'static str, error: impl std::fmt::Display) {
    let line: Vec<_> = format!("MacDock {operation} failed: {error}\n\0").encode_utf16().collect();
    // SAFETY: 字符串以 NUL 终止，调试器调用返回前持续有效。
    unsafe { windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(windows::core::PCWSTR(line.as_ptr())) };
}
