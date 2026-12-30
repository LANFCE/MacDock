//! Fan 和 Picker 的跨线程请求。一种预览只有一个收件箱，窗口、当前键和待处理请求一起交接。
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, MutexGuard,
};
use tiny_skia::Pixmap;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// What the dock asks either preview to show.
pub(crate) struct Request {
    /// the dock item it is for
    pub(crate) key: String,
    /// (HWND, PID, title), front first. PID comes from Dock enumeration.
    pub(crate) wins: Vec<(isize, u32, String)>,
    pub(crate) icon: Option<Pixmap>,
    /// the icon on screen, px
    pub(crate) anchor: RECT,
    /// its monitor, px
    pub(crate) monitor: RECT,
    pub(crate) scale: f32,
    pub(crate) motion: bool,
    /// the dock window to tell which window was picked
    pub(crate) dock: isize,
    /// 0 above the icon, 1 to its right (a left dock), -1 to its left (a right dock)
    pub(crate) side: i8,
}

/// Posted to the dock when a card is clicked. WPARAM is the window, LPARAM is its original PID.
pub(crate) const WM_FAN_PICK: u32 = WM_APP + 40;
pub(super) const WM_PREVIEW_SHOW: u32 = WM_APP + 1;
pub(super) const WM_PREVIEW_HIDE: u32 = WM_APP + 2;

fn same_owner(expected: u32, actual: u32) -> bool {
    expected != 0 && expected == actual
}

pub(super) fn valid_source(hwnd: isize, pid: u32) -> bool {
    hwnd != 0 && same_owner(pid, crate::shell::window_pid(HWND(hwnd as *mut _)))
}

fn pick_params(hwnd: isize, pid: u32) -> (WPARAM, LPARAM) {
    (WPARAM(hwnd as usize), LPARAM(pid as isize))
}

/// 保留枚举时的窗口身份。异步投递前和 Dock 收到消息后各检查一次，不能把旧卡片绑定到复用的句柄。
pub(super) fn post_pick(dock: isize, hwnd: isize, pid: u32) -> bool {
    if !valid_source(dock, std::process::id()) || !valid_source(hwnd, pid) {
        return false;
    }
    let (w, l) = pick_params(hwnd, pid);
    // SAFETY: 只向本进程的 Dock 发送数值，不跨线程借用任何对象。
    unsafe { PostMessageW(HWND(dock as *mut _), WM_FAN_PICK, w, l).is_ok() }
}

pub(super) enum Command {
    Show(Request),
    Hide,
}

struct Slot {
    hwnd: isize,
    generation: u64,
    key: Option<String>,
    pending: Option<Command>,
}

pub(super) struct Mailbox {
    slot: Mutex<Slot>,
    // Dock 自动隐藏和预览消息泵的逐帧检查不占锁。只有持锁的写入路径能发布这两个标志。
    open: AtomicBool,
    ready: AtomicBool,
}

#[must_use]
pub(super) struct Running<'a> {
    mailbox: &'a Mailbox,
    hwnd: HWND,
    generation: u64,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut slot = self.mailbox.lock();
        if slot.generation == self.generation && slot.hwnd == self.hwnd.0 as isize {
            self.mailbox.reset(&mut slot, HWND::default());
        }
    }
}

impl Mailbox {
    pub(super) const fn new() -> Self {
        Self {
            slot: Mutex::new(Slot { hwnd: 0, generation: 0, key: None, pending: None }),
            open: AtomicBool::new(false),
            ready: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reset(&self, slot: &mut Slot, hwnd: HWND) {
        slot.generation = slot.generation.wrapping_add(1);
        slot.hwnd = hwnd.0 as isize;
        slot.key = None;
        slot.pending = None;
        self.ready.store(false, Ordering::Release);
        self.open.store(false, Ordering::Release);
    }

    pub(super) fn attach(&self, hwnd: HWND) -> Running<'_> {
        let mut slot = self.lock();
        self.reset(&mut slot, hwnd);
        Running { mailbox: self, hwnd, generation: slot.generation }
    }

    pub(super) fn destroyed(&self, hwnd: HWND) {
        let mut slot = self.lock();
        if slot.hwnd == hwnd.0 as isize {
            self.reset(&mut slot, HWND::default());
        }
    }

    pub(super) fn running(&self) -> bool {
        self.lock().hwnd != 0
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    pub(super) fn open_for(&self, key: &str) -> bool {
        self.lock().key.as_deref() == Some(key)
    }

    pub(super) fn show(&self, r: Request) {
        self.enqueue(Command::Show(r), post);
    }

    pub(super) fn hide(&self) {
        if self.is_open() {
            self.enqueue(Command::Hide, post);
        }
    }

    // PostMessage 是异步通知，不持锁等待窗口过程。已有通知时只换请求，旧的隐藏不能盖掉新展开。
    fn enqueue(&self, command: Command, wake: impl FnOnce(HWND, u32) -> bool) {
        let mut slot = self.lock();
        if slot.hwnd == 0 || matches!(command, Command::Hide) && !self.is_open() {
            return;
        }
        let show = matches!(command, Command::Show(_));
        let msg = if show { WM_PREVIEW_SHOW } else { WM_PREVIEW_HIDE };
        if slot.pending.is_none() && !wake(HWND(slot.hwnd as *mut _), msg) && show {
            // 打开通知失败时保留原有预览，不能发布一个无法显示的新键。
            return;
        }
        // 隐藏通知投递失败时，已打开的窗口仍会在下一轮消息泵主动收取。
        slot.key = match &command {
            Command::Show(r) => Some(r.key.clone()),
            Command::Hide => None,
        };
        slot.pending = Some(command);
        self.open.store(true, Ordering::Release);
        self.ready.store(true, Ordering::Release);
    }

    pub(super) fn take(&self, hwnd: HWND) -> Option<Command> {
        if !self.ready.load(Ordering::Acquire) {
            return None;
        }
        let mut slot = self.lock();
        if slot.hwnd != hwnd.0 as isize {
            return None;
        }
        self.ready.store(false, Ordering::Release);
        slot.pending.take()
    }

    pub(super) fn finished(&self, hwnd: HWND) {
        let mut slot = self.lock();
        if slot.hwnd == hwnd.0 as isize && !matches!(slot.pending, Some(Command::Show(_))) {
            slot.key = None;
            self.open.store(false, Ordering::Release);
        }
    }

    #[cfg(test)]
    pub(super) fn simulate_show(&self, key: &str) {
        self.enqueue(Command::Show(request(key)), |_, _| true);
    }
}

fn post(hwnd: HWND, msg: u32) -> bool {
    // SAFETY: 在收件箱锁内投递，不传递指针。销毁通知和退出守卫都在同一把锁内撤销宿主。
    unsafe { PostMessageW(hwnd, msg, WPARAM(0), LPARAM(0)).is_ok() }
}

#[cfg(test)]
fn request(key: &str) -> Request {
    Request {
        key: key.into(),
        wins: Vec::new(),
        icon: None,
        anchor: RECT::default(),
        monitor: RECT::default(),
        scale: 1.0,
        motion: false,
        dock: 0,
        side: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_pick_carries_the_original_owner_and_rejects_reused_or_missing_handles() {
        assert!(same_owner(19, 19));
        assert!(!same_owner(19, 20));
        assert!(!same_owner(0, 0));
        assert!(!valid_source(0, 19));
        assert!(!post_pick(0, 0, 0));
        let (w, l) = pick_params(0x1234, u32::MAX);
        assert_eq!((w.0 as isize, l.0 as u32), (0x1234, u32::MAX));
    }

    #[test]
    fn one_wake_delivers_the_latest_intent_and_old_finish_cannot_clear_it() {
        let mailbox = Mailbox::new();
        let host = HWND(std::ptr::dangling_mut());
        let _owner = mailbox.attach(host);
        mailbox.simulate_show("A");
        mailbox.enqueue(Command::Hide, |_, _| panic!("duplicate wake"));
        mailbox.enqueue(Command::Show(request("B")), |_, _| panic!("duplicate wake"));
        mailbox.finished(host);
        assert!(mailbox.is_open() && mailbox.open_for("B"));
        assert!(matches!(mailbox.take(host), Some(Command::Show(r)) if r.key == "B"));
        assert!(mailbox.take(host).is_none());
        mailbox.finished(host);
        assert!(!mailbox.is_open() && !mailbox.open_for("B"));
    }

    #[test]
    fn failed_show_keeps_existing_owner_and_failed_hide_is_drained_by_the_loop() {
        let mailbox = Mailbox::new();
        let host = HWND(std::ptr::dangling_mut());
        mailbox.enqueue(Command::Show(request("A")), |_, _| panic!("no host"));
        let _owner = mailbox.attach(host);
        mailbox.enqueue(Command::Show(request("A")), |_, _| false);
        assert!(!mailbox.is_open() && mailbox.take(host).is_none());
        mailbox.simulate_show("B");
        assert!(mailbox.take(host).is_some());
        mailbox.enqueue(Command::Show(request("C")), |_, _| false);
        assert!(mailbox.open_for("B") && !mailbox.open_for("C"));
        mailbox.enqueue(Command::Hide, |_, _| false);
        assert!(!mailbox.open_for("B"));
        assert!(matches!(mailbox.take(host), Some(Command::Hide)));
        mailbox.finished(host);
        assert!(!mailbox.is_open());
    }

    #[test]
    fn destruction_drops_pending_work_even_if_the_handle_is_reused() {
        let mailbox = Mailbox::new();
        let host = HWND(std::ptr::dangling_mut());
        let old = mailbox.attach(host);
        mailbox.simulate_show("old");
        mailbox.destroyed(host);
        assert!(!mailbox.running() && !mailbox.is_open() && mailbox.take(host).is_none());
        let _new = mailbox.attach(host);
        mailbox.simulate_show("new");
        drop(old);
        assert!(mailbox.running() && mailbox.open_for("new"));
        assert!(mailbox.take(HWND(2 as *mut _)).is_none());
        assert!(matches!(mailbox.take(host), Some(Command::Show(r)) if r.key == "new"));
    }
}
