//! 组件和 Dock 的异步消息接收者。销毁 HWND 前撤销订阅，退出后拒绝迟到的注册。
use std::sync::{Mutex, MutexGuard};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::WM_WIDGET_DATA;

#[derive(Default)]
struct Targets {
    tile: isize,
    docks: Vec<isize>,
    closed: bool,
}

impl Targets {
    fn set_tile(&mut self, id: isize) {
        if !self.closed {
            self.tile = id;
        }
    }

    fn listen(&mut self, id: isize, on: bool) -> (bool, bool) {
        if self.closed || id == 0 {
            return (false, false);
        }
        let before = self.docks.len();
        self.docks.retain(|&old| old != id);
        if on {
            self.docks.push(id);
        }
        (on, before != 0 && self.docks.is_empty())
    }

    fn close(&mut self) {
        self.closed = true;
        self.tile = 0;
        self.docks.clear();
    }
}

fn targets() -> MutexGuard<'static, Targets> {
    static TARGETS: Mutex<Targets> = Mutex::new(Targets { tile: 0, docks: Vec::new(), closed: false });
    TARGETS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(in crate::widgets) fn forget_notify(hwnd: HWND) {
    let mut state = targets();
    if state.tile == hwnd.0 as isize {
        state.tile = 0;
    }
}

pub(in crate::widgets) fn set_notify(hwnd: HWND) {
    targets().set_tile(hwnd.0 as isize);
}

pub(super) fn listen(hwnd: HWND, on: bool) -> (bool, bool) {
    targets().listen(hwnd.0 as isize, on)
}

pub(super) fn has_docks() -> bool {
    !targets().docks.is_empty()
}

pub(super) fn close() {
    targets().close();
}

// 同一把锁串行化撤销与投递。锁内只允许 PostMessageW，不能同步发消息、等待工作线程或调用 COM。
fn post(id: isize) {
    // SAFETY: 注册来自 UI 线程，异步消息不携带指针，撤销注册后才销毁窗口。
    unsafe {
        let _ = PostMessageW(HWND(id as *mut _), WM_WIDGET_DATA, WPARAM(0), LPARAM(0));
    }
}

pub(in crate::widgets) fn notify() {
    let receivers = targets();
    if receivers.tile != 0 {
        post(receivers.tile);
    }
}

pub(super) fn notify_docks() {
    let receivers = targets();
    for &id in &receivers.docks {
        post(id);
    }
}

#[test]
fn last_subscriber_and_shutdown_revoke_targets_without_reactivation() {
    let mut state = Targets::default();
    state.set_tile(10);
    assert_eq!(state.listen(11, true), (true, false));
    state.listen(11, true);
    assert_eq!(state.docks, [11]);
    state.listen(12, true);
    assert_eq!(state.listen(11, false), (false, false));
    assert_eq!(state.listen(12, false), (false, true));
    assert_eq!(state.listen(12, false), (false, false));
    state.listen(11, true);
    state.close();
    state.set_tile(15);
    assert_eq!(state.listen(16, true), (false, false));
    assert_eq!(state.tile, 0);
    assert!(state.docks.is_empty());
}
