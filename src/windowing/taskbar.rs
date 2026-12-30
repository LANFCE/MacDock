//! Hides the Windows taskbar while the dock runs and puts it back exactly as it was (port of Taskbar.cs).

use std::cell::Cell;

mod recovery;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetShellWindow, GetWindowThreadProcessId, IsWindowVisible, ShowWindowAsync, SW_HIDE,
    SW_SHOW,
};

const ABS_AUTOHIDE: isize = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Visibility {
    Visible,
    Hidden(isize),
    Restoring(isize),
}

impl Visibility {
    fn original(self) -> Option<isize> {
        match self {
            Self::Visible => None,
            Self::Hidden(bits) | Self::Restoring(bits) => Some(bits),
        }
    }

    fn hidden(self) -> bool {
        matches!(self, Self::Hidden(_))
    }

    fn after_restore(self, state_sent: bool, all_shown: bool) -> Self {
        if matches!(self, Self::Restoring(_)) && state_sent && all_shown {
            Self::Visible
        } else {
            self
        }
    }
}

thread_local! {
    static STATE: Cell<Visibility> = const { Cell::new(Visibility::Visible) };
    static RETRY_AFTER: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    /// the show-event hook on Explorer's process and that process id (Explorer restarts get a new one)
    static WATCH: Cell<(isize, u32)> = const { Cell::new((0, 0)) };
}

const EVENT_OBJECT_SHOW: u32 = 0x8002;
const WINEVENT_OUTOFCONTEXT: u32 = 0;

fn is_bar(h: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    let c = String::from_utf16_lossy(&buf[..n]);
    c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd"
}

/// Explorer shows the taskbar again on its own (leaving a fullscreen app, minimizing one, display changes):
/// hide it the moment that happens instead of waiting for the next refresh tick, so it never flashes.
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj == 0 && !h.0.is_null() && STATE.get().hidden() && is_bar(h) {
        let _ = ShowWindowAsync(h, SW_HIDE);
    }
}

fn watch(main: HWND) {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(main, Some(&mut pid)) };
    let (hook, cur) = WATCH.get();
    if pid == 0 || (pid == cur && hook != 0) {
        return;
    }
    unwatch();
    let h = unsafe {
        SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), pid, 0, WINEVENT_OUTOFCONTEXT)
    };
    WATCH.set((h.0 as isize, pid));
}

fn unwatch() {
    let (hook, _) = WATCH.get();
    if hook != 0 {
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(hook as *mut _));
        }
    }
    WATCH.set((0, 0));
}

/// Explorer's taskbar must be owned by the process owning the OS shell window; class names alone are spoofable.
fn shell_identity() -> Option<(HWND, u32)> {
    unsafe {
        let shell = GetShellWindow();
        if shell.0.is_null() {
            return None;
        }
        let mut shell_pid = 0u32;
        if GetWindowThreadProcessId(shell, Some(&mut shell_pid)) == 0 || shell_pid == 0 {
            return None;
        }
        Some((shell, shell_pid))
    }
}

fn main_bar() -> Option<(HWND, u32)> {
    let (_, shell_pid) = shell_identity()?;
    unsafe {
        let mut h = HWND::default();
        loop {
            h = FindWindowExW(HWND::default(), h, w!("Shell_TrayWnd"), None).ok()?;
            if h.0.is_null() {
                return None;
            }
            let mut pid = 0u32;
            if GetWindowThreadProcessId(h, Some(&mut pid)) != 0 && pid == shell_pid {
                return Some((h, shell_pid));
            }
        }
    }
}

/// The validated Explorer taskbar and its shell-owner PID.
pub fn explorer_taskbar() -> Option<(HWND, u32)> {
    main_bar()
}

/// The real Explorer taskbar owner, excluding our temporary notification-area host.
pub fn explorer_pid() -> Option<u32> {
    explorer_taskbar().map(|(_, pid)| pid)
}

/// SHAppBarMessage discovers its own receiver, independently of APPBARDATA.hWnd.
/// Only call it if the first tray window is Explorer's or our validated forwarding host.
pub unsafe fn appbar_message(msg: u32, data: &mut APPBARDATA) -> usize {
    checked_message(msg, data).unwrap_or(0)
}

// ABM_GETSTATE 的 0 是有效设置，不能与接收窗口不可用混淆。
unsafe fn checked_message(msg: u32, data: &mut APPBARDATA) -> Option<usize> {
    let receiver = FindWindowExW(HWND::default(), HWND::default(), w!("Shell_TrayWnd"), None).ok()?;
    let (_, pid) = shell_identity()?;
    let mut owner = 0;
    if GetWindowThreadProcessId(receiver, Some(&mut owner)) == 0 {
        return None;
    }
    if owner != pid && !(owner == std::process::id() && crate::tray::owns_window(receiver)) {
        return None;
    }
    Some(SHAppBarMessage(msg, data))
}

fn bars(main: HWND, shell_pid: u32) -> Vec<HWND> {
    let mut v = vec![main];
    let mut h = HWND::default();
    while let Ok(n) = unsafe { FindWindowExW(HWND::default(), h, w!("Shell_SecondaryTrayWnd"), None) } {
        if n.0.is_null() {
            break;
        }
        let mut pid = 0u32;
        let tid = unsafe { GetWindowThreadProcessId(n, Some(&mut pid)) };
        if tid != 0 && pid == shell_pid {
            v.push(n);
        }
        h = n;
    }
    v
}

fn data(h: HWND, state: isize) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: h,
        lParam: LPARAM(state),
        ..Default::default()
    }
}

// Keep the original bitmask across an abnormal exit, including worker panics
// (the visibility state belongs to the UI thread).
fn marker() -> std::path::PathBuf {
    std::path::PathBuf::from(crate::config::dir()).join("taskbar.state")
}
fn saved() -> Option<isize> {
    recovery::read(&marker()).ok().flatten()
}
pub fn recover() {
    // 崩溃回调可能来自工作线程。无恢复凭据时，不得覆盖用户自行开启的自动隐藏。
    if let Some(bits) = STATE.get().original().or_else(saved) {
        restore_bits(bits);
    }
}
pub fn hide() {
    if RETRY_AFTER.get().is_some_and(|t| t > std::time::Instant::now()) {
        return;
    }
    let Some((main, pid)) = main_bar() else { return };
    unsafe {
        let mut d = data(main, 0);
        let Some(state) = checked_message(ABM_GETSTATE, &mut d) else { return };
        let state = state as isize;
        if !STATE.get().hidden() {
            match recovery::prepare(&marker(), state) {
                Ok(original) => {
                    STATE.set(Visibility::Hidden(original));
                    RETRY_AFTER.set(None);
                }
                Err(_) => {
                    // 无法保存时保持任务栏可用。沿用现有刷新事件重试，避免磁盘不可用时高频写入。
                    RETRY_AFTER.set(Some(std::time::Instant::now() + std::time::Duration::from_secs(30)));
                    windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(w!(
                        "MacDock: cannot save taskbar.state, leaving Explorer visible.\n"
                    ));
                    return;
                }
            }
        }
        // autohide so the taskbar stops reserving space, then hide it outright. Only send the state when it
        // differs: every ABM_SETSTATE makes Explorer re-show the bar a moment later.
        if state & ABS_AUTOHIDE == 0 {
            let mut d = data(main, state | ABS_AUTOHIDE);
            appbar_message(ABM_SETSTATE, &mut d);
        }
        // async: a busy Explorer must not stall the dock's refresh, which calls this through keep_hidden
        for b in bars(main, pid) {
            let _ = ShowWindowAsync(b, SW_HIDE);
        }
    }
    watch(main);
}

/// Explorer re-shows the taskbar after restarts or display changes.
pub fn keep_hidden() {
    if STATE.get().hidden() {
        ensure_hidden();
    }
}
pub fn ensure_hidden() {
    if !STATE.get().hidden() {
        hide();
        return;
    }
    if let Some((main, pid)) = main_bar() {
        if WATCH.get().1 != pid || bars(main, pid).into_iter().any(|b| unsafe { IsWindowVisible(b) }.as_bool()) {
            hide();
        } else if WATCH.get().0 == 0 {
            watch(main);
        }
    }
}

/// 仅显式 --restore 可在无恢复记录时强制显示。
pub(crate) fn restore(force: bool) {
    if let Some(bits) = STATE.get().original().or_else(|| force.then(|| saved().unwrap_or(0))) {
        restore_bits(bits);
    }
}

/// 由主窗口已有的刷新事件驱动。Explorer 尚未重启完时，原设置仍留在磁盘。
pub(crate) fn retry_restore() {
    if let Visibility::Restoring(bits) = STATE.get() {
        restore_bits(bits);
    }
}

fn restore_bits(bits: isize) {
    // 先停止事件回调的隐藏操作，避免 Explorer 显示任务栏时被重入的 on_show 立即撤销。
    STATE.set(Visibility::Restoring(bits));
    RETRY_AFTER.set(None);
    unwatch();
    let Some((main, pid)) = main_bar() else { return };
    // SAFETY: 仅向匹配 Explorer PID 的窗口投递显示命令，状态参数仅在同步调用期间借用。
    let mut d = data(main, bits);
    let posted = unsafe { appbar_message(ABM_SETSTATE, &mut d) != 0 };
    let mut shown = true;
    for bar in bars(main, pid) {
        shown &= unsafe { ShowWindowAsync(bar, SW_SHOW) }.as_bool();
    }
    let next = STATE.get().after_restore(posted, shown);
    STATE.set(next);
    if next == Visibility::Visible {
        if let Err(error) = std::fs::remove_file(marker()) {
            if error.kind() != std::io::ErrorKind::NotFound {
                // SAFETY: 常量为静态、以空字符结尾的 UTF-16 串。
                unsafe {
                    windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(w!(
                        "MacDock: taskbar restored, could not remove taskbar.state.\n"
                    ));
                }
            }
        }
    }
}

#[test]
fn explorer_restart_cannot_rehide_a_pending_restore() {
    for original in 0..=3 {
        let held = Visibility::Hidden(original);
        assert!(held.hidden());
        assert_eq!(held.original(), Some(original));
        let pending = Visibility::Restoring(original);
        assert!(!pending.hidden());
        for (sent, shown) in [(false, false), (false, true), (true, false)] {
            assert_eq!(pending.after_restore(sent, shown), pending);
        }
        let done = pending.after_restore(true, true);
        assert!(!done.hidden());
        assert_eq!(done.original(), None);
    }
}

#[test]
fn recovery_only_accepts_known_states() {
    std::fs::create_dir_all(crate::config::dir()).unwrap();
    for (data, want) in [(&[0][..], Some(0)), (&[1], Some(1)), (&[3], Some(3)), (&[4], None), (&[0, 1], None)] {
        std::fs::write(marker(), data).unwrap();
        assert_eq!(saved(), want);
    }
    std::fs::remove_file(marker()).unwrap();
}
