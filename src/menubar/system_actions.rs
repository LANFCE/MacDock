//! 会话、电源操作和开机启动。所有有副作用的操作保留确认及错误提示。
use super::*;

/// Press the keys in order, release them in reverse.
pub(crate) fn key(vks: &[u8]) {
    unsafe {
        for &vk in vks {
            keybd_event(vk, 0, KEYBD_EVENT_FLAGS(0), 0);
        }
        for &vk in vks.iter().rev() {
            keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
        }
    }
}

// Enable only the privilege already assigned to this user, for a single power request.
pub(super) fn with_power_privilege(request: impl FnOnce() -> windows::core::Result<()>) -> windows::core::Result<()> {
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_SUCCESS, HANDLE};
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    struct Guard(HANDLE, TOKEN_PRIVILEGES);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                if self.1.PrivilegeCount != 0 {
                    let _ = AdjustTokenPrivileges(self.0, false, Some(&self.1), 0, None, None);
                }
                let _ = CloseHandle(self.0);
            }
        }
    }
    unsafe {
        let mut desired = TOKEN_PRIVILEGES::default();
        desired.PrivilegeCount = 1;
        LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut desired.Privileges[0].Luid)?;
        desired.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
        let mut guard = Guard(token, TOKEN_PRIVILEGES::default());
        let mut returned = 0;
        AdjustTokenPrivileges(
            token,
            false,
            Some(&desired),
            std::mem::size_of_val(&guard.1) as u32,
            Some(&mut guard.1),
            Some(&mut returned),
        )?;
        let status = GetLastError();
        if status != ERROR_SUCCESS {
            return Err(status.into());
        }
        request()
    }
}

#[test]
#[ignore = "checks the local token without suspending the machine"]
fn sleep_privilege_live() {
    use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE};
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let enabled = || unsafe {
        let mut set = PRIVILEGE_SET::default();
        set.PrivilegeCount = 1;
        LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut set.Privilege[0].Luid).unwrap();
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).unwrap();
        let mut result = BOOL::default();
        PrivilegeCheck(token, &mut set, &mut result).unwrap();
        CloseHandle(token).unwrap();
        result.as_bool()
    };
    let before = enabled();
    with_power_privilege(|| {
        assert!(enabled());
        Ok(())
    })
    .unwrap();
    assert_eq!(enabled(), before);
    assert!(with_power_privilege(|| {
        assert!(enabled());
        Err(windows::core::Error::from(windows::core::HRESULT(0x80004005u32 as i32)))
    })
    .is_err());
    assert_eq!(enabled(), before);
}

#[derive(Clone, Copy)]
pub(super) enum PowerAction {
    ShutDown,
    Restart,
}

impl PowerAction {
    fn request(
        self,
        confirmed: bool,
        submit: impl FnOnce(windows::Win32::System::Shutdown::EXIT_WINDOWS_FLAGS) -> windows::core::Result<()>,
    ) -> windows::core::Result<()> {
        use windows::Win32::System::Shutdown::{EWX_POWEROFF, EWX_REBOOT};
        if !confirmed {
            return Ok(());
        }
        // Do not force apps closed. Windows can still ask users to save work.
        submit(match self {
            Self::ShutDown => EWX_POWEROFF,
            Self::Restart => EWX_REBOOT,
        })
    }

    pub(super) fn run(self, owner: HWND) {
        use windows::Win32::System::Shutdown::{ExitWindowsEx, SHTDN_REASON_MAJOR_OTHER};
        let (question, failure) = match self {
            Self::ShutDown => ("Shut down now?", "Windows could not start shutdown."),
            Self::Restart => ("Restart now?", "Windows could not start the restart."),
        };
        let accepted = confirm(owner, crate::i18n::t(question));
        let result = self.request(accepted, |flags| {
            with_power_privilege(|| unsafe { ExitWindowsEx(flags, SHTDN_REASON_MAJOR_OTHER) })
        });
        if let Err(err) = result {
            let msg =
                shell::wide(&format!("{}\n{} (0x{:08X})", crate::i18n::t(failure), err.message(), err.code().0 as u32));
            unsafe {
                MessageBoxW(
                    owner,
                    windows::core::PCWSTR(msg.as_ptr()),
                    w!("Dock"),
                    MB_OK | MB_ICONWARNING | MB_TOPMOST,
                );
            }
        }
    }
}

#[test]
fn power_requests_require_confirmation_and_propagate_errors() {
    use windows::Win32::System::Shutdown::{EWX_POWEROFF, EWX_REBOOT};
    for (action, expected) in [(PowerAction::ShutDown, EWX_POWEROFF), (PowerAction::Restart, EWX_REBOOT)] {
        action.request(false, |_| panic!("cancel must never submit")).unwrap();
        let denied = windows::core::HRESULT(0x80070005u32 as i32);
        let err = action
            .request(true, |flags| {
                assert_eq!(flags.0, expected.0);
                Err(windows::core::Error::from(denied))
            })
            .unwrap_err();
        assert_eq!(err.code(), denied);
        let mut calls = 0;
        action
            .request(true, |_| {
                calls += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(calls, 1);
    }
}

pub(super) fn confirm(owner: HWND, q: &str) -> bool {
    let t = shell::wide(q);
    unsafe {
        MessageBoxW(
            owner,
            windows::core::PCWSTR(t.as_ptr()),
            w!("Dock"),
            MB_OKCANCEL | MB_ICONQUESTION | MB_TOPMOST | MB_DEFBUTTON2,
        ) == IDOK
    }
}

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

/// Where Task Manager's Startup apps page (and Settings > Apps > Startup) records an entry it turned off.
const STARTUP_APPROVED: windows::core::PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");

// Query errors must never be mistaken for a missing entry. In particular,
// don't replace a customized login command when a removable drive is offline.
pub(crate) fn login_command() -> Result<Option<String>, u32> {
    let mut buf = [0u16; 1024];
    let mut len = size_of_val(&buf) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            w!("MacDock"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if result.0 == 2 {
        return Ok(None);
    }
    if result.is_err() {
        return Err(result.0);
    }
    Ok(Some(String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1).min(buf.len())])))
}

// StartupApproved is a Windows shell hint, not a public policy API. Do not
// infer "disabled" from arbitrary bytes or claim that startup is guaranteed.
pub(crate) fn startup_flag() -> Result<Option<u8>, u32> {
    let mut buf = [0u8; 32];
    let mut len = buf.len() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            STARTUP_APPROVED,
            w!("MacDock"),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if result.0 == 2 {
        return Ok(None);
    }
    if result.is_err() {
        return Err(result.0);
    }
    if len < 4 || buf[1..4] != [0, 0, 0] {
        return Err(13);
    }
    Ok(Some(buf[0]))
}

pub(crate) fn matches_login(cmd: &str, exe: &str) -> bool {
    let cmd = cmd.trim();
    let path = if let Some(q) = cmd.strip_prefix('"') {
        let Some((path, args)) = q.split_once('"') else { return false };
        if !args.is_empty() && !args.starts_with(char::is_whitespace) {
            return false;
        }
        path
    } else {
        cmd
    };
    !path.is_empty() && path.eq_ignore_ascii_case(exe)
}

pub(super) fn at_login() -> bool {
    let (Ok(Some(cmd)), Ok(exe)) = (login_command(), std::env::current_exe()) else {
        return false;
    };
    matches_login(&cmd, &exe.to_string_lossy()) && matches!(startup_flag(), Ok(None | Some(2 | 6)))
}

pub(super) fn update_login(owner: HWND) -> Result<(), u32> {
    let cmd = login_command()?;
    let flag = startup_flag()?;
    let disabled = matches!(flag, Some(3 | 7));
    let exe = std::env::current_exe().map_err(|_| 2u32)?;
    if !matches!(flag, None | Some(2 | 3 | 6 | 7)) {
        return Err(13);
    }
    let enable = disabled || cmd.as_ref().is_none_or(|s| !matches_login(s, &exe.to_string_lossy()));
    if enable && (disabled || cmd.is_some()) && !confirm(owner,crate::i18n::t("Restore MacDock startup for this copy? This replaces the previous startup command and enables it in Windows.")){
        return Ok(());
    }
    unsafe {
        let mut k = HKEY::default();
        let opened = RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_SET_VALUE, &mut k);
        if opened.is_err() {
            return Err(opened.0);
        }
        let changed = if enable {
            let v = shell::wide(&format!("\"{}\"", exe.display()));
            let bytes = std::slice::from_raw_parts(v.as_ptr().cast(), v.len() * 2);
            RegSetValueExW(k, w!("MacDock"), 0, REG_SZ, Some(bytes))
        } else {
            RegDeleteValueW(k, w!("MacDock"))
        };
        let _ = RegCloseKey(k);
        if changed.is_err() {
            return Err(changed.0);
        }
        if enable && disabled {
            let opened = RegOpenKeyExW(HKEY_CURRENT_USER, STARTUP_APPROVED, 0, KEY_SET_VALUE, &mut k);
            if opened.is_err() {
                return Err(opened.0);
            }
            let cleared = RegDeleteValueW(k, w!("MacDock"));
            let _ = RegCloseKey(k);
            if cleared.is_err() && cleared.0 != 2 {
                return Err(cleared.0);
            }
        }
        Ok(())
    }
}
