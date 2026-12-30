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
        if self.ambiguous {
            return false;
        }
        let Some(h) = self.main else { return false };
        if shell::window_pid(h) != self.pid || !native_transition(h) {
            return false;
        }
        if unsafe { IsWindowVisible(h).as_bool() } {
            shell::activate(h);
            return true;
        }
        self.invoke_tray()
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
        let mut class = [0u16; 64];
        let len = GetClassNameW(h, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if matches!(class.as_str(), "Chrome_WidgetWin_1" | "TXGuiFoundation")
            && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && !GetWindow(h, GW_OWNER).is_ok_and(|owner| !owner.is_invalid())
        {
            let mut title = [0u16; 32];
            let n = GetWindowTextW(h, &mut title).max(0) as usize;
            if main_window(&class, &String::from_utf16_lossy(&title[..n])) {
                (*(lp.0 as *mut Vec<HWND>)).push(h);
            }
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
