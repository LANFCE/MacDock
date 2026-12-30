//! The notification area host (port of Tray.cs, which used ManagedShell). With the taskbar hidden the tray icons
//! (Discord, Steam, OneDrive…) would be unreachable, so while the ^ flyout is open we register our own
//! Shell_TrayWnd on top of Explorer's and broadcast TaskbarCreated: every app re-adds its icon to us through
//! Shell_NotifyIcon (WM_COPYDATA). AppBar messages that land on our window are passed on to Explorer.
//!
//! Only while the flyout is open: a foreign Shell_TrayWnd makes Windows App SDK report the shell as unsupported
//! (AppWindow.IsShownInSwitchers throws E_NOTIMPL) and WinUI apps that set it at startup crash. Stopping destroys
//! the window and broadcasts TaskbarCreated again, so every icon goes back to Explorer.

pub(crate) mod fly_tray;
mod standard;

use std::cell::RefCell;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use windows::core::{w, GUID};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Keep two icons with equal HWND/uID but different GUIDs independently clickable.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Key(u32, u32, Option<GUID>, u32);

pub struct Icon {
    pub hwnd: u32,
    pub uid: u32,
    pid: u32,
    wallpaper: bool,
    pub guid: Option<GUID>,
    pub callback: u32,
    pub version: u32,
    pub hicon: u32,
    pub tip: String,
    /// the owning app's friendly name, for icons without a tooltip
    pub name: String,
    hidden: bool,
    deleted: bool,
    withdrawn_at: Option<Instant>,
    pub image: Option<Pixmap>,
    /// screen rect of its cell, for apps that anchor popups to the icon
    pub place: RECT,
}

// Keep the old cell during short hide/show and delete/add bursts.
const WITHDRAW_GRACE: Duration = Duration::from_secs(1);

impl Icon {
    pub fn key(&self) -> Key {
        Key(self.hwnd, self.uid, self.guid, self.pid)
    }
    pub(crate) fn belongs_to(&self, pid: u32) -> bool {
        self.pid == pid && self.alive()
    }
    fn alive(&self) -> bool {
        self.pid != 0 && self.pid == crate::shell::window_pid(HWND(self.hwnd as usize as *mut _))
    }
    pub fn visible(&self, now: Instant) -> bool {
        (self.image.is_some() || ((WM_USER..=0xffff).contains(&self.callback) && self.alive()))
            && (self.active() || self.withdrawn_at.is_some_and(|at| now.duration_since(at) < WITHDRAW_GRACE))
    }

    pub fn active(&self) -> bool {
        !self.hidden && !self.deleted
    }

    fn update_withdrawal(&mut self, was_visible: bool, now: Instant) {
        if self.active() {
            self.withdrawn_at = None;
        } else if was_visible && self.withdrawn_at.is_none() {
            self.withdrawn_at = Some(now);
        }
    }
}

struct Host {
    hwnd: HWND,
    icons: Vec<Icon>,
    posted: bool,
    notify: isize, // the flyout to wake on changes
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

const TIMER_TOP: usize = 1;

fn taskbar_created() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Apps that read TaskbarCreated as "Explorer restarted" and act on it. Lively Wallpaper counts them and quits
/// with "Windows Explorer restarted twice in the last 30 seconds" once the flyout has opened and closed
/// (issue #11). They never hear our TaskbarCreated, so their icons stay with Explorer.
const DONT_TELL: &[&str] = &["lively.exe", "livelywpf.exe"];

fn told(exe: Option<&str>) -> bool {
    let Some(exe) = exe else { return true };
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_ascii_lowercase();
    !DONT_TELL.contains(&name.as_str())
}

/// Ask every app to (re-)add its icons to whichever Shell_TrayWnd is on top now. The same top-level windows
/// HWND_BROADCAST reaches, minus DONT_TELL's.
fn broadcast() {
    struct S {
        shell: crate::shell::Shell,
        msg: u32,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> windows::Win32::Foundation::BOOL {
        let s = &mut *(lp.0 as *mut S);
        let pid = crate::shell::window_pid(h);
        if pid != 0 && told(s.shell.process_info(pid).0.as_deref()) {
            let _ = SendNotifyMessageW(h, s.msg, WPARAM(0), LPARAM(0));
        }
        true.into()
    }
    let mut s = S { shell: crate::shell::Shell::default(), msg: taskbar_created() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut S as isize));
    }
}

pub fn running() -> bool {
    HOST.with(|h| h.try_borrow().map(|h| h.is_some()).unwrap_or(true))
}

/// Start hosting; `notify` gets WM_FLY_DATA whenever the icons change.
pub fn owns_window(hwnd: HWND) -> bool {
    HOST.with(|cell| cell.try_borrow().ok().is_some_and(|h| h.as_ref().is_some_and(|h| h.hwnd == hwnd)))
}

pub fn start(notify: isize) -> bool {
    if running() {
        HOST.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                if let Some(h) = h.as_mut() {
                    h.notify = notify;
                    h.posted = false;
                }
            }
        });
        return true;
    }
    unsafe {
        if crate::taskbar::explorer_taskbar().is_none() {
            return false;
        }
        let Ok(hinst) = GetModuleHandleW(None) else { return false };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("Shell_TrayWnd"),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("Shell_TrayWnd"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) else {
            return false;
        };
        LAST_RESTORE.with(|slot| slot.set(None));
        HOST.with(|h| *h.borrow_mut() = Some(Host { hwnd, icons: Vec::new(), posted: false, notify }));
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        if SetTimer(hwnd, TIMER_TOP, 500, None) == 0 {
            HOST.with(|slot| slot.borrow_mut().take());
            let _ = DestroyWindow(hwnd);
            return false;
        }
        broadcast();
    }
    true
}

pub fn stop() {
    let host = HOST.with(|h| h.borrow_mut().take());
    if let Some(h) = host {
        unsafe {
            let _ = DestroyWindow(h.hwnd);
        }
        broadcast(); // everything goes back to Explorer
    }
}

/// Access the current registrations. The flyout filters for visible cells.
pub fn with_icons<R>(f: impl FnOnce(Option<&mut Vec<Icon>>) -> R) -> R {
    HOST.with(|h| match h.try_borrow_mut() {
        Ok(mut h) => f(h.as_mut().map(|h| &mut h.icons)),
        Err(_) => f(None),
    })
}

fn wstr(b: &[u8], off: usize, chars: usize) -> String {
    let end = (off + chars * 2).min(b.len());
    let v: Vec<u16> = b[off.min(end)..end]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    String::from_utf16_lossy(&v)
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).unwrap_or(0)
}

fn guid_at(b: &[u8], o: usize) -> Option<GUID> {
    let s = b.get(o..o + 16)?;
    let g = GUID::from_values(
        u32::from_le_bytes(s[0..4].try_into().unwrap()),
        u16::from_le_bytes(s[4..6].try_into().unwrap()),
        u16::from_le_bytes(s[6..8].try_into().unwrap()),
        s[8..16].try_into().unwrap(),
    );
    (g != GUID::zeroed()).then_some(g)
}

fn is_wallpaper(exe: &str) -> bool {
    let file = exe.rsplit(['\\', '/']).next().unwrap_or_default();
    file.eq_ignore_ascii_case("wallpaper32.exe") || file.eq_ignore_ascii_case("wallpaper64.exe")
}

fn owner(pid: u32) -> (String, bool) {
    if pid == 0 {
        return (String::new(), false);
    }
    let Some(exe) = crate::shell::Shell::default().process_info(pid).0 else { return (String::new(), false) };
    // The tooltip is used preferentially. Do not ask Explorer for display
    // names (a synchronous shell extension call) during each WM_COPYDATA.
    let name = std::path::Path::new(&exe).file_stem().and_then(|v| v.to_str()).unwrap_or("").to_owned();
    (name, is_wallpaper(&exe))
}

/// Only coalesce duplicate reports from one Wallpaper Engine process, not
/// arbitrary same-process tray icons (multiple drives, profiles, etc.).
/// Keep all original registrations and their callbacks until withdrawal.
pub fn visible(icons: &[Icon], now: Instant) -> Vec<&Icon> {
    let mut rows: Vec<&Icon> = Vec::with_capacity(icons.len());
    for ic in icons.iter().filter(|v| v.visible(now)) {
        if ic.wallpaper && ic.pid != 0 {
            if let Some(row) = rows.iter_mut().find(|x| x.wallpaper && x.pid == ic.pid) {
                let rank =
                    |i: &Icon| (i.active(), i.alive(), (WM_USER..=0xffff).contains(&i.callback), i.image.is_some());
                if rank(ic) > rank(row) {
                    *row = ic;
                }
                continue;
            }
        }
        rows.push(ic);
    }
    rows
}

pub fn received() {
    HOST.with(|cell| {
        if let Ok(mut host) = cell.try_borrow_mut() {
            if let Some(h) = host.as_mut() {
                h.posted = false;
            }
        }
    });
}

// NOTIFYICONDATAW in the Shell_NotifyIcon wire format, with 32-bit handles.
#[cfg(test)]
fn on_notify(host: &mut Host, b: &[u8]) -> bool {
    apply_notify(host, b, read_image(b))
}

// 在借用 HOST 前复制发送方的临时图标，避免重入时漏掉其他通知。
fn read_image(b: &[u8]) -> Option<Pixmap> {
    if b.len() < 32 || u32_at(b, 4) > 1 || u32_at(b, 20) & 2 == 0 {
        return None;
    }
    let icon = u32_at(b, 28);
    if icon == 0 {
        return None;
    }
    crate::gfx::tray_icon(HICON(icon as usize as *mut _))
}
fn apply_notify(host: &mut Host, b: &[u8], image: Option<Pixmap>) -> bool {
    if b.len() < 8 + 24 {
        return false;
    }
    let msg = u32_at(b, 4);
    let n = &b[8..];
    let (hwnd, uid, flags) = (u32_at(n, 4), u32_at(n, 8), u32_at(n, 12));
    let guid = if flags & 0x20 != 0 { guid_at(n, 936) } else { None };
    let pos = host.icons.iter().position(|i| match (guid, i.guid) {
        (Some(g), Some(ig)) => g == ig,
        _ => i.hwnd == hwnd && i.uid == uid,
    });
    let now = Instant::now();
    match msg {
        0 | 1 => {
            // NIM_ADD / NIM_MODIFY
            let i = match pos {
                Some(p) => p,
                None => {
                    let pid = crate::shell::window_pid(HWND(hwnd as usize as *mut _));
                    let (name, wallpaper) = owner(pid);
                    host.icons.push(Icon {
                        hwnd,
                        uid,
                        pid,
                        wallpaper,
                        guid,
                        callback: 0,
                        version: 0,
                        hicon: 0,
                        tip: String::new(),
                        name,
                        hidden: false,
                        deleted: false,
                        withdrawn_at: None,
                        image: None,
                        place: RECT::default(),
                    });
                    host.icons.len() - 1
                }
            };
            let ic = &mut host.icons[i];
            let was_visible = ic.visible(now);
            if ic.deleted {
                if msg != 0 {
                    return false;
                }
                ic.deleted = false;
                ic.hidden = false;
                ic.callback = 0;
                ic.version = 0;
                ic.tip.clear();
            }
            if msg == 0 {
                let pid = crate::shell::window_pid(HWND(hwnd as usize as *mut _));
                if pid != ic.pid || ic.hwnd != hwnd || ic.uid != uid {
                    ic.withdrawn_at = None;
                    (ic.name, ic.wallpaper) = owner(pid);
                    ic.pid = pid;
                    ic.callback = 0;
                    ic.version = 0;
                    ic.hidden = false;
                    ic.tip.clear();
                    ic.hicon = 0;
                    ic.image = None;
                }
                ic.hwnd = hwnd;
                ic.uid = uid;
                ic.guid = guid;
            }
            if flags & 1 != 0 {
                ic.callback = u32_at(n, 16);
            }
            if flags & 2 != 0 {
                let hicon = u32_at(n, 20);
                if let Some(image) = image {
                    ic.hicon = hicon;
                    if ic.image.as_ref().is_none_or(|old| old.data() != image.data()) {
                        ic.image = Some(image);
                    }
                }
            }
            if flags & 4 != 0 {
                ic.tip = wstr(n, 24, 128);
            }
            if flags & 8 != 0 {
                let (state, mask) = (u32_at(n, 280), u32_at(n, 284));
                if mask & 1 != 0 {
                    ic.hidden = state & 1 != 0;
                }
            }
            ic.update_withdrawal(was_visible, now);
            true
        }
        2 => {
            // NIM_DELETE
            if let Some(p) = pos {
                let ic = &mut host.icons[p];
                let was_visible = ic.visible(now);
                ic.deleted = true;
                ic.hicon = 0;
                ic.update_withdrawal(was_visible, now);
                true
            } else {
                false
            }
        }
        4 => {
            // NIM_SETVERSION
            if let Some(p) = pos {
                host.icons[p].version = u32_at(n, 800);
                true
            } else {
                false
            }
        }
        _ => pos.is_some(),
    }
}

/// Shell_NotifyIconGetRect (dwData 3): WINNOTIFYICONIDENTIFIER { magic, message, cbSize, pad, hWnd, uID, guid }.
fn on_identify(host: &Host, b: &[u8]) -> isize {
    let (msg, hwnd, uid, guid) = (u32_at(b, 4), u32_at(b, 16), u32_at(b, 20), guid_at(b, 24));
    let Some(ic) = host.icons.iter().find(|i| match (guid, i.guid) {
        (Some(g), Some(ig)) => g == ig,
        _ => i.hwnd == hwnd && i.uid == uid,
    }) else {
        return 0;
    };
    let r = ic.place;
    let mk = |x: i32, y: i32| ((x & 0xFFFF) | ((y & 0xFFFF) << 16)) as isize;
    match msg {
        1 => mk(r.left, r.top),
        2 => mk(r.right, r.bottom),
        _ => 0,
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            if lp.0 == 0 {
                return LRESULT(0);
            }
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            if matches!(cds.dwData, 1 | 3) && cds.cbData > 4096 {
                return LRESULT(0);
            }
            let bytes = if cds.lpData.is_null() || !matches!(cds.dwData, 1 | 3) {
                &[][..]
            } else {
                std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize)
            };
            let image = if cds.dwData == 1 { read_image(bytes) } else { None };
            let r = HOST.with(|host| {
                let Ok(mut g) = host.try_borrow_mut() else { return None };
                let host = g.as_mut()?;
                if host.hwnd != h {
                    return Some(LRESULT(0));
                }
                match cds.dwData {
                    1 => {
                        let ok = apply_notify(host, bytes, image);
                        if ok && host.notify != 0 && !host.posted {
                            host.posted = PostMessageW(
                                HWND(host.notify as *mut _),
                                crate::flyout::WM_FLY_DATA,
                                WPARAM(0),
                                LPARAM(0),
                            )
                            .is_ok();
                        }
                        Some(LRESULT(ok as isize))
                    }
                    3 => Some(LRESULT(on_identify(host, bytes))),
                    _ => {
                        // AppBar and anything else: Explorer's business
                        drop(g);
                        let Some((ex, _)) = crate::taskbar::explorer_taskbar() else {
                            return Some(LRESULT(0));
                        };
                        let mut result = 0usize;
                        if SendMessageTimeoutW(ex, WM_COPYDATA, wp, lp, SMTO_ABORTIFHUNG, 200, Some(&mut result)).0 == 0
                        {
                            Some(LRESULT(0))
                        } else {
                            Some(LRESULT(result as isize))
                        }
                    }
                }
            });
            return r.unwrap_or(LRESULT(0));
        }
        WM_TIMER => {
            let now = Instant::now();
            HOST.with(|cell| {
                if let Ok(mut host) = cell.try_borrow_mut() {
                    if let Some(host) = host.as_mut() {
                        host.icons.retain(|ic| (!ic.deleted || ic.visible(now)) && (ic.pid == 0 || ic.alive()));
                    }
                }
            });
            // stay above Explorer's Shell_TrayWnd so Shell_NotifyIcon keeps finding us first
            let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

#[derive(Clone, Copy)]
struct Registration {
    pid: u32,
    hwnd: u32,
    uid: u32,
    callback: u32,
    version: u32,
}

thread_local! {
    // A previous explicit restore can be reused without opening the panel again.
    // No tooltip, image or message content is cached.
    static LAST_RESTORE: std::cell::Cell<Option<Registration>> = const { std::cell::Cell::new(None) };
}

/// Invoke only the WeChat tray receiver revalidated by the caller. Use the application's
/// own notification message, ID and version rather than guessing any Qt constants.
pub fn invoke_registered(receiver: HWND, pid: u32) -> bool {
    let hwnd = receiver.0 as usize as u32;
    if pid == 0 || crate::shell::window_pid(receiver) != pid {
        return false;
    }
    let registration = with_icons(|icons| {
        if let Some(icons) = icons {
            let mut candidates =
                icons.iter().filter(|ic| ic.hwnd == hwnd && ic.pid == pid && ic.active() && ic.callback >= WM_USER);
            let icon = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            Some(Registration { pid, hwnd, uid: icon.uid, callback: icon.callback, version: icon.version })
        } else {
            LAST_RESTORE.with(|slot| slot.take()).filter(|r| r.pid == pid && r.hwnd == hwnd)
        }
    });
    let Some(r) = registration else { return false };
    let ok = notify_mouse(r.hwnd, r.uid, r.callback, r.version, WM_LBUTTONDBLCLK);
    if ok {
        let _ = notify_mouse(r.hwnd, r.uid, r.callback, r.version, WM_LBUTTONUP);
        LAST_RESTORE.with(|slot| slot.set(Some(r)));
    }
    ok
}

/// Mouse input for an icon, the way Explorer delivers it (NOTIFYICON_VERSION_4 packs the cursor into wParam).
pub fn send_mouse(ic: &Icon, mouse_msg: u32) -> bool {
    ic.active() && ic.alive() && notify_mouse(ic.hwnd, ic.uid, ic.callback, ic.version, mouse_msg)
}

fn notify_mouse(hwnd: u32, uid: u32, callback: u32, version: u32, mouse_msg: u32) -> bool {
    if !(WM_USER..=0xffff).contains(&callback) || hwnd == 0 {
        return false;
    }
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        let target = HWND(hwnd as usize as *mut _);
        let mut pid = 0u32;
        GetWindowThreadProcessId(target, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        if matches!(
            mouse_msg,
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_CONTEXTMENU
        ) {
            let _ = AllowSetForegroundWindow(pid);
        }
        let (wp, lp) = if version >= 4 {
            (
                ((p.x & 0xFFFF) | ((p.y & 0xFFFF) << 16)) as usize,
                ((mouse_msg & 0xFFFF) | ((uid & 0xFFFF) << 16)) as isize,
            )
        } else {
            (uid as usize, mouse_msg as isize)
        };
        SendNotifyMessageW(target, callback, WPARAM(wp), LPARAM(lp)).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "isolated Win32 tray fixture with two message receivers, no Explorer registration"]
    fn tray_right_release_live() {
        // An in-process message-only window. No real tray host or external application is started.
        const CALLBACK: u32 = WM_APP + 150;
        thread_local! { static CALLS: RefCell<Vec<(usize, u32)>> = const { RefCell::new(Vec::new()) }; }
        unsafe extern "system" fn receive(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            if msg == CALLBACK {
                CALLS.with(|events| events.borrow_mut().push((wp.0, lp.0 as u32)));
                return LRESULT(1);
            }
            DefWindowProcW(h, msg, wp, lp)
        }
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None).unwrap();
            let name = w!("MacDockTestTrayReceiver");
            let class = WNDCLASSW {
                lpfnWndProc: Some(receive),
                hInstance: instance.into(),
                lpszClassName: name,
                ..Default::default()
            };
            RegisterClassW(&class);
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                name,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                HMENU::default(),
                instance,
                None,
            )
            .unwrap()
        };
        let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), posted: false, notify: 0 };
        let mut packet = [0u8; 816];
        packet[12..16].copy_from_slice(&(hwnd.0 as usize as u32).to_le_bytes());
        packet[16] = 7;
        packet[20] = 1;
        packet[24..28].copy_from_slice(&CALLBACK.to_le_bytes());
        assert!(on_notify(&mut host, &packet));
        packet[16] = 9;
        assert!(on_notify(&mut host, &packet));
        for ic in &mut host.icons {
            ic.image = Pixmap::new(16, 16);
        }
        // Preload a test host so neither opening nor closing touches Explorer.
        HOST.with(|s| *s.borrow_mut() = Some(host));
        let mut panel = crate::flyout::Flyout::open(
            crate::menubar::Extra::Tray,
            Box::new(crate::fly_tray::TrayFly::new()),
            800,
            100,
            1.25,
        )
        .unwrap();
        let (x, y) = panel.app_points(false)[0];
        let send = |panel: &mut crate::flyout::Flyout, msg| {
            unsafe {
                SendMessageW(panel.hwnd, msg, WPARAM(0), LPARAM((x | y << 16) as isize));
            }
            let events = crate::EVENTS.with(|v| std::mem::take(&mut *v.borrow_mut()));
            for event in events {
                if let crate::Ev::Fly(h, e) = event {
                    if h == panel.hwnd.0 as isize {
                        panel.handle(e);
                    }
                }
            }
        };
        send(&mut panel, WM_RBUTTONDOWN);
        with_icons(|v| v.unwrap().swap(0, 1));
        panel.handle(crate::flyout::FlyEv::Data);
        send(&mut panel, WM_RBUTTONUP);
        assert!(CALLS.with(|v| v.take()).is_empty(), "adjacent icon received a right click during reorder");
        for version in [0, 3, 4] {
            with_icons(|v| v.unwrap()[0].version = version);
            send(&mut panel, WM_RBUTTONDOWN);
            send(&mut panel, WM_RBUTTONUP);
            let mut records = CALLS.with(|v| v.take());
            if version >= 4 {
                for r in &mut records {
                    *r = ((r.1 >> 16) as usize, r.1 & 0xffff);
                }
            }
            let mut expected = vec![(9, WM_RBUTTONDOWN), (9, WM_RBUTTONUP)];
            if version >= 3 {
                expected.push((9, WM_CONTEXTMENU));
            }
            assert_eq!(records, expected);
            println!("tray v{version} right-click sequence: {records:?}");
        }
        unsafe {
            DestroyWindow(hwnd).unwrap();
        }
        send(&mut panel, WM_RBUTTONDOWN);
        send(&mut panel, WM_RBUTTONUP);
        assert!(CALLS.with(|v| v.take()).is_empty());
        HOST.with(|s| s.take());
        panel.close();
        assert!(!running());
    }

    #[test]
    fn recall_only_dispatches_to_the_matched_tray_receiver() {
        // An in-process message-only window. No real tray host or external application is started.
        const CALLBACK: u32 = WM_APP + 150;
        thread_local! { static EVENTS: RefCell<Vec<(usize, u32)>> = const { RefCell::new(Vec::new()) }; }
        unsafe extern "system" fn receive(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            if msg == CALLBACK {
                EVENTS.with(|events| events.borrow_mut().push((wp.0, lp.0 as u32)));
                return LRESULT(1);
            }
            DefWindowProcW(h, msg, wp, lp)
        }
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None).unwrap();
            let name = w!("MacDockTestTrayReceiver");
            let class = WNDCLASSW {
                lpfnWndProc: Some(receive),
                hInstance: instance.into(),
                lpszClassName: name,
                ..Default::default()
            };
            RegisterClassW(&class);
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                name,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                HMENU::default(),
                instance,
                None,
            )
            .unwrap()
        };
        let pid = std::process::id();
        let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), posted: false, notify: 0 };
        let mut packet = [0u8; 816];
        packet[12..16].copy_from_slice(&(hwnd.0 as usize as u32).to_le_bytes());
        packet[16] = 7;
        packet[20] = 1;
        packet[24..28].copy_from_slice(&CALLBACK.to_le_bytes());
        assert!(on_notify(&mut host, &packet));
        // Registration supplied a callback before the bitmap. It must be possible to open
        // the app from the flyout even if there is no later NIF_ICON message.
        assert!(host.icons[0].visible(Instant::now()));
        assert!(host.icons[0].image.is_none());
        HOST.with(|s| *s.borrow_mut() = Some(host));
        // A test executable named QQ.exe on a private desktop exercises
        // discovery and callback routing without starting a real client.
        if std::env::var_os("MACDOCK_QQ_FIXTURE").is_some() {
            let path = std::env::current_exe().unwrap();
            let path = path.to_str().unwrap();
            assert!(path.ends_with("QQ.exe"));
            let main = unsafe {
                let instance = GetModuleHandleW(None).unwrap();
                let name = w!("TXGuiFoundation");
                let class = WNDCLASSW {
                    lpfnWndProc: Some(receive),
                    hInstance: instance.into(),
                    lpszClassName: name,
                    ..Default::default()
                };
                assert_ne!(RegisterClassW(&class), 0);
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    name,
                    w!("QQ"),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    300,
                    240,
                    None,
                    None,
                    instance,
                    None,
                )
                .unwrap()
            };
            assert!(crate::qq::native_transition(main));
            let session = crate::qq::find(path, None).expect("hidden QQ");
            assert!(session.restore());
            assert_eq!(EVENTS.with(|v| v.take()), [(7, WM_LBUTTONDBLCLK), (7, WM_LBUTTONUP)]);
            unsafe {
                DestroyWindow(main).unwrap();
            }
            assert!(!session.invoke_tray());
            assert!(crate::qq::find(path, None).is_none());
        }
        assert!(!invoke_registered(hwnd, pid + 1));
        assert!(invoke_registered(hwnd, pid));
        assert_eq!(EVENTS.with(|v| v.take()), [(7, WM_LBUTTONDBLCLK), (7, WM_LBUTTONUP)]);
        with_icons(|v| v.unwrap()[0].version = 4);
        assert!(invoke_registered(hwnd, pid));
        let packed = EVENTS.with(|v| v.take());
        assert_eq!(packed[0].1, (7 << 16) | WM_LBUTTONDBLCLK);
        assert_eq!(packed[1].1, (7 << 16) | WM_LBUTTONUP);
        HOST.with(|s| s.take());
        assert!(invoke_registered(hwnd, pid));
        unsafe {
            DestroyWindow(hwnd).unwrap();
        }
        assert!(!invoke_registered(hwnd, pid));
        LAST_RESTORE.with(|slot| slot.set(None));
    }

    #[test]
    fn transient_updates_keep_the_icon_cell() {
        let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), posted: false, notify: 0 };
        let mut packet = [0u8; 296];
        assert!(on_notify(&mut host, &packet)); // add
        host.icons[0].image = Pixmap::new(1, 1);
        packet[4] = 1; // modify with an unusable HICON
        packet[20] = 2;
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].visible(Instant::now()));

        packet[20] = 8; // NIF_STATE
        packet[288] = 1; // NIS_HIDDEN
        packet[292] = 1; // state mask
        assert!(on_notify(&mut host, &packet));
        let hidden = host.icons[0].withdrawn_at.unwrap();
        assert!(host.icons[0].visible(hidden));
        assert!(!host.icons[0].active());
        assert!(!host.icons[0].visible(hidden + WITHDRAW_GRACE));
        packet[288] = 0;
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].active());

        packet[4] = 2; // delete then re-add the same cell
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].visible(Instant::now()));
        packet[4] = 0;
        assert!(on_notify(&mut host, &packet));
        assert_eq!(host.icons.len(), 1);
        assert!(host.icons[0].visible(Instant::now() + WITHDRAW_GRACE));
    }

    #[test]
    fn fallback_requires_a_live_receiver_and_yields_to_a_real_icon() {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), posted: false, notify: 0 };
        let mut packet = [0u8; 296];
        packet[12..16].copy_from_slice(&(hwnd.0 as usize as u32).to_le_bytes());
        packet[20] = 3; // message + NULL icon
        assert!(on_notify(&mut host, &packet));
        assert!(!host.icons[0].visible(Instant::now()));

        packet[4] = 1;
        packet[24..28].copy_from_slice(&(WM_APP + 42).to_le_bytes());
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].visible(Instant::now()));
        packet[20] = 8;
        packet[288] = 1;
        packet[292] = 1;
        assert!(on_notify(&mut host, &packet));
        assert!(!host.icons[0].active());
        assert!(!host.icons[0].visible(Instant::now() + WITHDRAW_GRACE));
        packet[288] = 0;
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].visible(Instant::now()));

        let icon = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap() };
        packet[20] = 2;
        packet[28..32].copy_from_slice(&(icon.0 as usize as u32).to_le_bytes());
        assert!(on_notify(&mut host, &packet));
        assert_eq!(host.icons.len(), 1);
        assert!(host.icons[0].image.is_some());
        // Re-register the same uID before sending a recycled HICON.
        packet[4] = 0;
        packet[20] = 1;
        assert!(on_notify(&mut host, &packet));
        host.icons[0].image = Pixmap::new(1, 1);
        packet[4] = 1;
        packet[20] = 2;
        assert!(on_notify(&mut host, &packet));
        assert!(host.icons[0].image.as_ref().unwrap().width() > 1);
        unsafe {
            DestroyWindow(hwnd).unwrap();
        }
        host.icons[0].image = None;
        assert!(!host.icons[0].visible(Instant::now()));
    }

    #[test]
    fn reusing_a_guid_does_not_reuse_a_stale_action_or_picture() {
        let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), posted: false, notify: 0 };
        let mut packet = [0u8; 960];
        packet[20] = 0x21; // NIF_GUID | NIF_MESSAGE
        packet[944] = 7;
        packet[24..28].copy_from_slice(&(WM_APP + 12).to_le_bytes());
        assert!(on_notify(&mut host, &packet));
        host.icons[0].image = Pixmap::new(1, 1);
        packet[16] = 2; // same GUID, new uID, no callback yet
        packet[20] = 0x20;
        assert!(on_notify(&mut host, &packet));
        assert_eq!(host.icons.len(), 1);
        assert_eq!(host.icons[0].callback, 0);
        assert!(!host.icons[0].visible(Instant::now()));
    }

    #[test]
    fn tray_keeps_the_native_size_and_pixels() {
        struct OwnedIcon(HICON);
        impl Drop for OwnedIcon {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyIcon(self.0);
                }
            }
        }
        let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), posted: false, notify: 0 };
        let mut packet = [0u8; 296];
        packet[20] = 2; // NIF_ICON
        for size in [16, 24, 32, 48, 64] {
            let mask = vec![0u8; ((size + 15) / 16 * 2 * size) as usize];
            let color = [0x11u8, 0xb7, 0x48, 0xff].repeat((size * size) as usize);
            let mono = vec![0x5Au8; mask.len()];
            for (depth, pixels) in [(32, &color), (1, &mono)] {
                let icon = OwnedIcon(unsafe {
                    CreateIcon(None, size, size, 1, depth, mask.as_ptr(), pixels.as_ptr()).unwrap()
                });
                packet[28..32].copy_from_slice(&(icon.0 .0 as usize as u32).to_le_bytes());
                assert!(on_notify(&mut host, &packet));
                packet[4] = 1; // modify the same notification cell
                assert_eq!(host.icons.len(), 1);
                let image = host.icons[0].image.as_ref().unwrap();
                assert_eq!((image.width(), image.height()), (size as u32, size as u32));
                let expected = crate::gfx::icon_pixmap(icon.0, size as u32).unwrap();
                assert!(image.data() == expected.data());
            }
        }
    }

    #[test]
    fn wallpaper_aliases_do_not_merge_other_tray_actions() {
        assert!(is_wallpaper(r"C:\demo\WALLPAPER64.exe"));
        assert!(is_wallpaper("wallpaper32.exe"));
        assert!(!is_wallpaper("my-wallpaper64.exe"));
        let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), posted: false, notify: 0 };
        let mut b = [0u8; 960];
        b[20] = 0x20;
        for n in 1..=5 {
            b[944] = n;
            assert!(on_notify(&mut host, &b));
            let ic = host.icons.last_mut().unwrap();
            ic.pid = 42;
            ic.image = Pixmap::new(16, 16);
            ic.tip = "Wallpaper Engine".into();
        }
        // Same HWND and UID, five independent GUIDs.
        assert_eq!(host.icons.len(), 5);
        assert_ne!(host.icons[0].key(), host.icons[1].key());
        let now = Instant::now();
        assert_eq!(visible(&host.icons, now).len(), 5);
        for ic in &mut host.icons {
            ic.wallpaper = true;
        }
        assert_eq!(visible(&host.icons, now).len(), 1);
        host.icons[1].tip = "Settings".into();
        host.icons[2].callback = WM_APP + 1;
        host.icons[3].pid = 43;
        host.icons[0].deleted = true;
        host.icons[0].withdrawn_at = Some(now);
        let rows = visible(&host.icons, now);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key(), host.icons[2].key());
        assert_eq!(host.icons.len(), 5);
        assert!(rows.iter().all(|ic| ic.active()));
    }

    #[test]
    #[ignore = "live Win32 GDI accounting in a dedicated process"]
    fn native_tray_pixels_live() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetGuiResources(h: isize, kind: u32) -> u32;
        }
        unsafe {
            let source = LoadIconW(None, IDI_INFORMATION).unwrap();
            // Separate Windows' one-time DC/bitmap cache from per-request growth.
            let gdi = || GetGuiResources(-1, 0);
            let cold = gdi();
            let warm =
                CopyImage(windows::Win32::Foundation::HANDLE(source.0), IMAGE_ICON, 16, 16, IMAGE_FLAGS(0)).unwrap();
            let copied = gdi();
            let _ = crate::gfx::icon_pixmap(HICON(warm.0), 16).unwrap();
            let raster = gdi();
            DestroyIcon(HICON(warm.0)).unwrap();
            println!("test process init cold={cold}, CopyImage={copied}, raster={raster}, ready={}", gdi());
            let before = GetGuiResources(-1, 0);
            for side in [16i32, 20, 24, 32, 48, 64] {
                let copy =
                    CopyImage(windows::Win32::Foundation::HANDLE(source.0), IMAGE_ICON, side, side, IMAGE_FLAGS(0))
                        .unwrap();
                let h = HICON(copy.0);
                let ready = gdi();
                for _ in 0..256 {
                    assert_eq!(crate::gfx::tray_icon(h).unwrap().width(), side as u32);
                }
                println!("{side}px GDI {ready} -> {} after GetIconInfo", gdi());
                assert_eq!(ready, gdi());
                let mut host = Host { hwnd: HWND::default(), icons: Vec::new(), posted: false, notify: 0 };
                let mut b = [0u8; 296];
                b[20] = 2;
                b[28..32].copy_from_slice(&(h.0 as usize as u32).to_le_bytes());
                assert!(on_notify(&mut host, &b));
                assert_eq!(host.icons[0].image.as_ref().unwrap().width(), side as u32);
                DestroyIcon(h).unwrap();
            }
            let after = GetGuiResources(-1, 0);
            println!("1536 native size lookups; GDI before={before} after={after}");
            assert!(after <= before + 1);
        }
    }

    #[test]
    fn lively_is_not_told() {
        assert!(!super::told(Some(r"C:\Program Files\Lively Wallpaper\Lively.exe")));
        assert!(!super::told(Some("livelywpf.exe")));
        assert!(super::told(Some(r"C:\Program Files\Steam\steam.exe")));
        assert!(super::told(None));
    }
}
