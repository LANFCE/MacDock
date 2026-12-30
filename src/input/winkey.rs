//! 仅独立轻按 Win 时请求启动器或 Spotlight。系统快捷键、注入按键及不可达目标交给 Windows。
//! 具体动作由 UI 消息泵按最新配置决定，设置关闭或退出时异步卸载钩子。

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{CloseHandle, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, GetProcessIdOfThread, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::keyboard::{mark_shortcut, KeyboardHook};

static HOOK: KeyboardHook = KeyboardHook::new();
// Keep the synthetic tap distinct from Alt+Space (1), overview (2) and notices (3).
pub const SPOTLIGHT_TAP: usize = 4;
static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);

/// 由主线程在启动和每次切换设置时调用。重试不会重复安装。
pub fn set(on: bool) {
    if !on {
        shutdown();
        return;
    }
    // SAFETY: 只读取当前 UI 线程的标识，不跨线程传递 Rust 引用。
    MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    if !HOOK.start("Win key hook", Some(kb_proc), || {}) {
        MAIN_THREAD.store(0, Ordering::Release);
    }
}

pub(crate) fn shutdown() {
    MAIN_THREAD.store(0, Ordering::Release);
    HOOK.stop();
}

#[derive(Clone, Copy, PartialEq)]
enum Tap {
    Idle,
    Held,
    Combo,
}

impl Tap {
    fn step(&mut self, win: bool, down: bool, modified: bool) -> bool {
        if win && !down {
            return std::mem::replace(self, Self::Idle) == Self::Held;
        }
        if win && down {
            if modified {
                *self = Self::Combo;
            } else if *self == Self::Idle {
                *self = Self::Held;
            }
        } else if down && *self == Self::Held {
            *self = Self::Combo;
        }
        false
    }
}

thread_local! {
    // 关闭后立即重开时，旧线程的按下状态不能与新线程的抬起组成一次点击。
    static TAP: Cell<Tap> = const { Cell::new(Tap::Idle) };
}

fn request_tap(tid: u32, post: impl FnOnce(u32) -> bool, suppress: impl FnOnce()) {
    if tid != 0 && post(tid) {
        suppress();
    }
}

fn post_tap(tid: u32) -> bool {
    // SAFETY: 仅在独立轻按结束时查询目标线程，不在每次按键时打开句柄。
    // TID 可能已经失效或被其他进程复用；消息仅包含本地约定的整数。
    unsafe {
        let Ok(thread) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, tid) else { return false };
        let ours = GetProcessIdOfThread(thread) == std::process::id();
        let _ = CloseHandle(thread);
        ours && HOOK.current()
            && MAIN_THREAD.load(Ordering::Acquire) == tid
            && PostThreadMessageW(tid, WM_HOTKEY, WPARAM(SPOTLIGHT_TAP), LPARAM(0)).is_ok()
    }
}

unsafe extern "system" fn kb_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code < 0 || lp.0 == 0 || !HOOK.current() {
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    // SAFETY: WH_KEYBOARD_LL 仅在有效回调期间提供 KBDLLHOOKSTRUCT，不能保存该指针。
    let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
    if k.flags.0 & LLKHF_INJECTED.0 == 0 {
        let vk = k.vkCode as u16;
        let win = vk == VK_LWIN.0 || vk == VK_RWIN.0;
        let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let modified = win
            && down
            && [VK_CONTROL, VK_SHIFT, VK_MENU, if vk == VK_LWIN.0 { VK_RWIN } else { VK_LWIN }]
                .iter()
                .any(|key| GetAsyncKeyState(key.0 as i32) < 0);
        let mut state = TAP.get();
        let tap = state.step(win, down, modified);
        TAP.set(state);
        if tap {
            request_tap(MAIN_THREAD.load(Ordering::Acquire), post_tap, mark_shortcut);
        }
    }
    CallNextHookEx(HHOOK::default(), code, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lone_tap_counts() {
        let mut tap = Tap::Idle;
        let mut step = |win, down| tap.step(win, down, false);
        // tap
        assert!(!step(true, true));
        assert!(!step(true, true)); // auto-repeat
        assert!(step(true, false));
        // Win+E
        assert!(!step(true, true));
        assert!(!step(false, true));
        assert!(!step(false, false));
        assert!(!step(true, false));
        // a stray release with nothing held
        assert!(!step(true, false));
        // the next tap after a shortcut counts again
        assert!(!step(true, true));
        assert!(step(true, false));
    }

    #[test]
    fn held_modifiers_and_repeats_do_not_open_the_panel() {
        let mut tap = Tap::Idle;
        assert!(!tap.step(true, true, true));
        assert!(!tap.step(true, true, false));
        assert!(!tap.step(true, false, false));
        assert!(!tap.step(true, true, false));
        assert!(tap.step(true, false, false));
    }

    #[test]
    fn only_a_delivered_tap_suppresses_start() {
        request_tap(0, |_| panic!("zero TID"), || panic!("missing target"));
        request_tap(37, |_| false, || panic!("failed post"));
        let mut accepted = false;
        request_tap(37, |tid| tid == 37, || accepted = true);
        assert!(accepted);
    }
}
