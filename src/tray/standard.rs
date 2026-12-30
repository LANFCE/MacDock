//! 只请求 Explorer 打开当前程序的普通权限托盘。参数不可指定程序、文件、动作或命令。
use std::os::windows::ffi::OsStrExt;
use windows::{
    core::{Interface, BSTR, VARIANT},
    Win32::{
        Foundation::{E_ACCESSDENIED, HWND, RECT},
        System::Com::{CoCreateInstance, IDispatch, IServiceProvider, CLSCTX_LOCAL_SERVER},
        UI::{Shell::*, WindowsAndMessaging::GetWindowRect},
    },
};

// SAFETY: 调用线程必须持有 STA，释放接口后才能退出 COM。
unsafe fn desktop_dispatch() -> windows::core::Result<IShellDispatch2> {
    let list: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
    let mut desktop = 0;
    let empty = VARIANT::default();
    let service: IServiceProvider =
        list.FindWindowSW(&VARIANT::from(0i32), &empty, SWC_DESKTOP, &mut desktop, SWFO_NEEDDISPATCH)?.cast()?;
    let browser: IShellBrowser = service.QueryService(&SID_STopLevelBrowser)?;
    let view: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
    let app: IShellDispatch2 = view.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
    Ok(app)
}

#[test]
#[ignore = "requires the interactive Explorer desktop; lookup only"]
fn desktop_dispatch_live() {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let result = desktop_dispatch().map(drop);
        CoUninitialize();
        result.unwrap();
    }
}
pub(super) fn open(panel: HWND) -> windows::core::Result<()> {
    if !crate::diagnostics::integrity().is_ok_and(|v| v >= 0x3000) {
        return Err(E_ACCESSDENIED.into());
    }
    let path = std::env::current_exe().map_err(|_| windows::core::Error::from(E_ACCESSDENIED))?;
    let exe = BSTR::from_wide(&path.as_os_str().encode_wide().collect::<Vec<_>>())?;
    // SAFETY: UI 线程已初始化 STA，此处不借用 HOST。由桌面 Explorer 执行固定路径，
    // 不放开高权限窗口的消息过滤，不继承父进程句柄；子进程还会检查自己的实际完整性。
    unsafe {
        let mut rect = RECT::default();
        GetWindowRect(panel, &mut rect)?;
        let args = format!("--standard-tray {} {} {} {}", std::process::id(), panel.0 as isize, rect.right, rect.top);
        let empty = VARIANT::default();
        let app = desktop_dispatch()?;
        app.ShellExecute(&exe, &VARIANT::from(args.as_str()), &empty, &empty, &VARIANT::from(1i32))
    }
}
