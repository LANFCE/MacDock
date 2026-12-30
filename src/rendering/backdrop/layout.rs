//! 主 Dock 订阅系统窗口布局变化并合并重复通知。Hook 必须在注册线程释放。

use super::WM_BACKDROP;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static NOTIFY: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static LAYOUT_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const LAYOUT_EVENTS: [(u32, u32); 5] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

pub(super) struct LayoutHooks {
    notify: isize,
    _hooks: [windows::core::Owned<HWINEVENTHOOK>; LAYOUT_EVENTS.len()],
}

impl LayoutHooks {
    pub(super) fn install(notify: isize) -> Option<Self> {
        if notify == 0 {
            return None;
        }
        NOTIFY.set(notify);
        LAYOUT_PENDING.set(false);
        // SAFETY: 全局回调不借用窗口内存。Owned 独占注册返回的句柄，在同一 UI 线程
        // 随 Backdrop 释放，HWINEVENTHOOK::free 会跳过注册失败的无效项。
        let hooks = LAYOUT_EVENTS.map(|(first, last)| unsafe {
            windows::core::Owned::new(SetWinEventHook(
                first,
                last,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            ))
        });
        Some(Self { notify, _hooks: hooks })
    }
}

impl Drop for LayoutHooks {
    fn drop(&mut self) {
        if NOTIFY.get() == self.notify {
            NOTIFY.set(0);
            LAYOUT_PENDING.set(false);
        }
    }
}

#[test]
fn releasing_layout_hooks_does_not_clear_a_replacement_window() {
    assert!(LayoutHooks::install(0).is_none());
    let fake = |notify| LayoutHooks { notify, _hooks: Default::default() };
    NOTIFY.set(20);
    LAYOUT_PENDING.set(true);
    drop(fake(10));
    assert_eq!(NOTIFY.get(), 20);
    assert!(LAYOUT_PENDING.get());
    drop(fake(20));
    assert_eq!(NOTIFY.get(), 0);
    assert!(!LAYOUT_PENDING.get());
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if NOTIFY.get() == 0 || obj != 0 || h.0.is_null() || LAYOUT_PENDING.get() || GetAncestor(h, GA_ROOT) != h {
        return;
    }
    layout_changed();
}

pub(crate) fn layout_changed() {
    if NOTIFY.get() == 0 || LAYOUT_PENDING.replace(true) {
        return;
    }
    // SAFETY: 只向当前 UI 线程登记的宿主异步投递无指针消息。
    if unsafe { PostMessageW(HWND(NOTIFY.get() as *mut _), WM_BACKDROP, WPARAM(1), LPARAM(0)) }.is_err() {
        LAYOUT_PENDING.set(false);
    }
}

pub(super) fn handled() {
    LAYOUT_PENDING.set(false);
}
