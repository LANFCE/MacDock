//! Avoid launching a second QQ login when an existing client owns a hidden window.
use crate::shell;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

fn client(path: &str) -> bool {
    path.rsplit(['\\', '/']).next().is_some_and(|s| s.eq_ignore_ascii_case("qq.exe"))
}

pub fn native_transition(h: HWND) -> bool {
    shell::exe_name(shell::window_pid(h)).as_deref().is_some_and(client)
}

fn main_window(class: &str, title: &str) -> bool {
    matches!(class, "Chrome_WidgetWin_1" | "TXGuiFoundation") && matches!(title.trim(), "QQ" | "腾讯QQ")
}

fn is_main(h: HWND) -> bool {
    // SAFETY: 本地 UTF-16 缓冲区按 API 实际写入长度读取，不发送跨进程同步窗口消息。
    unsafe {
        let mut class = [0u16; 64];
        let len = GetClassNameW(h, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if !matches!(class.as_ref(), "Chrome_WidgetWin_1" | "TXGuiFoundation")
            || GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
            || GetWindow(h, GW_OWNER).is_ok_and(|owner| !owner.is_invalid())
        {
            return false;
        }
        let mut title = [0u16; 32];
        let n = GetWindowTextW(h, &mut title).max(0) as usize;
        main_window(&class, &String::from_utf16_lossy(&title[..n]))
    }
}

fn target(spec: &str, exe: Option<&str>) -> Option<String> {
    let path = if let Some(path) = exe.filter(|p| p.to_ascii_lowercase().ends_with(".exe")) {
        path.to_owned()
    } else if client(spec) {
        spec.to_owned()
    } else if spec.rsplit(['\\', '/']).next().is_some_and(|s| s.eq_ignore_ascii_case("QQ.lnk") || s == "腾讯QQ.lnk") {
        shell::link_target(spec)?
    } else {
        return None;
    };
    (client(&path) && std::path::Path::new(&path).is_absolute()).then_some(path)
}

#[derive(Default)]
pub struct Session {
    pid: u32,
    main: Option<HWND>,
    ambiguous: bool,
}
impl Session {
    fn record(&mut self, h: HWND, pid: u32) {
        if self.main.is_some() {
            self.ambiguous = true;
            return;
        }
        self.main = Some(h);
        self.pid = pid;
    }

    pub fn restore(&self) -> bool {
        self.restore_checked(native_transition)
    }

    fn restore_checked(&self, is_client: impl FnOnce(HWND) -> bool) -> bool {
        if self.ambiguous {
            return false;
        }
        let Some(h) = self.main else { return false };
        if shell::window_pid(h) != self.pid || !is_client(h) || !is_main(h) {
            return false;
        }
        if unsafe { IsWindowVisible(h).as_bool() } {
            shell::activate(h);
            return true;
        }
        // 只在用户打开托盘浮窗时才有临时回调。普通点击通常没有注册记录，
        // 可以复用已核实且唯一的 QQ 主窗，不能因此重开登录页。
        if self.invoke_tray() {
            return true;
        }
        // SAFETY: 不修改样式，不激活登录对话框或卡死的主窗。
        if unsafe {
            IsHungAppWindow(h).as_bool() || !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h).as_bool()
        } || shell::window_pid(h) != self.pid
            || !is_main(h)
        {
            return false;
        }
        if unsafe { ShowWindowAsync(h, SW_SHOW) }.as_bool() && shell::window_pid(h) == self.pid {
            shell::activate(h);
            return true;
        }
        false
    }

    pub fn invoke_tray(&self) -> bool {
        if self.ambiguous || !self.main.is_some_and(|h| shell::window_pid(h) == self.pid && native_transition(h)) {
            return false;
        }
        let receiver = crate::tray::with_icons(|icons| {
            let mut candidates = icons?
                .iter()
                .filter(|ic| ic.belongs_to(self.pid) && ic.active() && (WM_USER..=0xffff).contains(&ic.callback));
            let first = candidates.next()?.hwnd;
            candidates.next().is_none().then_some(HWND(first as usize as *mut _))
        });
        receiver.is_some_and(|h| crate::tray::invoke_registered(h, self.pid))
    }
}

pub fn find(spec: &str, exe: Option<&str>) -> Option<Session> {
    let path = target(spec, exe)?;
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: EnumWindows 同步借用本函数栈上的列表，回调不保留指针。
        if is_main(h) {
            (*(lp.0 as *mut Vec<HWND>)).push(h);
        }
        true.into()
    }
    let mut windows = Vec::<HWND>::new();
    unsafe {
        EnumWindows(Some(collect), LPARAM(&mut windows as *mut _ as isize)).ok()?;
    }
    let mut shell = shell::Shell::default();
    let mut session = Session::default();
    for h in windows {
        let pid = shell::window_pid(h);
        if pid != 0 && shell.process_info(pid).0.is_some_and(|s| shell::eq_ic(&s, &path)) {
            session.record(h, pid);
        }
    }
    session.main.map(|_| session)
}

#[test]
#[ignore = "private desktop only, synthetic hidden QQ-style window"]
fn hidden_chat_identity_live() {
    use windows::{core::w, Win32::System::LibraryLoader::GetModuleHandleW};
    // SAFETY: 仅在本测试进程注册窗口类和创建无数据的隐藏窗口。
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let name = w!("Chrome_WidgetWin_1");
        use windows::Win32::Foundation::{LRESULT, WPARAM};
        unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            DefWindowProcW(h, m, w, l)
        }
        let wc =
            WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hinst.into(), lpszClassName: name, ..Default::default() };
        assert_ne!(RegisterClassW(&wc), 0);
        let h = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            name,
            w!("QQ"),
            WS_OVERLAPPEDWINDOW,
            26,
            26,
            420,
            360,
            None,
            None,
            hinst,
            None,
        )
        .unwrap();
        assert!(!IsWindowVisible(h).as_bool() && is_main(h));
        let mut s = Session::default();
        s.record(h, std::process::id());
        // 非 QQ 进程即使伪装成同类同名窗口，也不应触发唤起。
        assert!(!s.restore() && !IsWindowVisible(h).as_bool());
        assert!(s.restore_checked(|x| x == h));
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, h, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
        assert!(IsWindowVisible(h).as_bool());
        let _ = ShowWindow(h, SW_HIDE);
        SetWindowTextW(h, w!("QQ 登录")).unwrap();
        assert!(!s.restore_checked(|_| true));
        assert!(!is_main(h));
        DestroyWindow(h).unwrap();
        assert!(!is_main(h));
    }
}

#[test]
fn qq_requires_exact_client_and_unambiguous_main() {
    assert!(target(r"C:\Apps\QQ.EXE", None).is_some());
    assert!(target("QQ.exe", None).is_none());
    assert!(target("QQ.lnk", Some(r"C:\Apps\QQMusic.exe")).is_none());
    assert!(main_window("Chrome_WidgetWin_1", "QQ"));
    assert!(!main_window("Chrome_WidgetWin_1", "QQ 登录"));
    assert!(!main_window("other", "QQ"));
    let mut session = Session::default();
    session.record(HWND(1 as _), 7);
    session.record(HWND(2 as _), 8);
    assert!(session.ambiguous && !session.restore() && !session.invoke_tray());
}
