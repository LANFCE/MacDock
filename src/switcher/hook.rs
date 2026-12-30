//! 切换器独立低级键盘钩子线程（WH_KEYBOARD_LL）与快捷键状态协同。

use super::*;

// Each accepted Tab gets a distinct odd ticket. The UI can finish only the
// ticket it actually processed, even when the next key is still being posted.
pub(super) struct Tabs {
    ticket: AtomicUsize,
    owned: AtomicBool,
}

impl Tabs {
    pub(super) const fn new() -> Self {
        Self { ticket: AtomicUsize::new(0), owned: AtomicBool::new(false) }
    }

    pub(super) fn press(&self) -> usize {
        self.owned.store(true, Ordering::Relaxed);
        let previous = self
            .ticket
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.wrapping_add(2) | 1))
            .unwrap_or_else(|n| n);
        previous.wrapping_add(2) | 1
    }

    pub(super) fn release(&self) -> bool {
        self.owned.swap(false, Ordering::Relaxed)
    }

    pub(super) fn finish(&self, ticket: usize) {
        let _ = self.ticket.compare_exchange(ticket, ticket & !1, Ordering::Relaxed, Ordering::Relaxed);
    }

    pub(super) fn active(&self) -> bool {
        self.ticket.load(Ordering::Relaxed) & 1 != 0
    }

    pub(super) fn deactivate(&self) {
        self.ticket.fetch_and(!1, Ordering::Relaxed);
    }
}

fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                ..Default::default()
            },
        },
    }
}

/// VK 0xE8 is unassigned: it only tells the foreground app that Alt was used for a shortcut.
pub(super) fn dummy_key() {
    unsafe {
        SendInput(&[key_input(0xE8, false), key_input(0xE8, true)], size_of::<INPUT>() as i32);
    }
}

pub(super) fn down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) < 0 }
}

pub(super) fn post_checked(msg: u32, wp: usize, lp: isize) -> bool {
    // 禁止向空 HWND 调用 PostMessageW：Win32 会把它投递到当前钩子线程而非报错。
    let hwnd = Switcher::hwnd();
    if hwnd.is_invalid() {
        return false;
    }
    // SAFETY: hwnd 已校验非空，仅异步投递整数消息，不跨线程借用任何指针。
    unsafe { PostMessageW(hwnd, msg, WPARAM(wp), LPARAM(lp)).is_ok() }
}

unsafe extern "system" fn kb_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
    let vk = k.vkCode as u16;
    if vk == 0xE8 && k.flags.0 & LLKHF_INJECTED.0 != 0 {
        return CallNextHookEx(HHOOK::default(), code, wp, lp); // our own dummy key
    }
    let is_down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    // Alt may already be up. Pair the release with the consumed down, and
    // leave Tab-up alone if the key was originally pressed in another app.
    if vk == VK_TAB.0 && !is_down {
        if TABS.release() {
            return LRESULT(1);
        }
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    if vk == VK_OEM_3.0 && !is_down {
        if BACKTICK_OWNED.swap(false, Ordering::AcqRel) {
            return LRESULT(1);
        }
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    let win_down = down(VK_LWIN.0 as i32) || down(VK_RWIN.0 as i32);
    let alt = (vk == VK_TAB.0 || vk == VK_OEM_3.0) && (k.flags.0 & LLKHF_ALTDOWN.0 != 0 || down(VK_MENU.0 as i32));
    if vk == VK_TAB.0 && alt && !win_down {
        let ticket = TABS.press();
        let back = down(VK_SHIFT.0 as i32);
        if !post_checked(WM_SW_TAB, back as usize, ticket as isize) {
            TABS.finish(ticket);
            TABS.release();
            return CallNextHookEx(HHOOK::default(), code, wp, lp);
        }
        return LRESULT(1);
    }
    let active = TABS.active();
    // Alt+` (the key under Esc): this hook exists only while the switcher runs, and an Alt+Tab session keeps its keys
    if vk == VK_OEM_3.0 && alt && !active && BACKTICK.load(Ordering::Relaxed) && !win_down {
        if is_down {
            if post_checked(WM_SW_CYCLE, down(VK_SHIFT.0 as i32) as usize, 0) {
                BACKTICK_OWNED.store(true, Ordering::Release);
                return LRESULT(1);
            }
            return CallNextHookEx(HHOOK::default(), code, wp, lp);
        }
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    if !active {
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    if !is_down && (vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0) {
        // 只结束会话，保留 TABS.owned 给尚未松开的配对 Tab key-up 消费。
        TABS.deactivate();
        let _ = post_checked(WM_SW_COMMIT, 0, 0);
        return CallNextHookEx(HHOOK::default(), code, wp, lp);
    }
    let msg = match VIRTUAL_KEY(vk) {
        VK_ESCAPE => Some((WM_SW_CANCEL, 0)),
        VK_LEFT => Some((WM_SW_MOVE, 0)),
        VK_RIGHT => Some((WM_SW_MOVE, 1)),
        VK_HOME => Some((WM_SW_MOVE, 2)),
        VK_END => Some((WM_SW_MOVE, 3)),
        VK_RETURN => Some((WM_SW_COMMIT, 0)),
        VK_Q => Some((WM_SW_QUIT, 0)),
        VK_H => Some((WM_SW_HIDE, 0)),
        _ => None,
    };
    if let Some((m, w)) = msg {
        if is_down {
            if !post_checked(m, w, 0) {
                // 切换器窗口失效时立刻退出会话并放行系统按键，Tab key-up 仍由其自身分支配对吞掉。
                TABS.deactivate();
                return CallNextHookEx(HHOOK::default(), code, wp, lp);
            }
            if m == WM_SW_CANCEL || m == WM_SW_COMMIT {
                TABS.deactivate();
            }
        }
        return LRESULT(1);
    }
    CallNextHookEx(HHOOK::default(), code, wp, lp)
}

/// The keyboard hook on a thread of its own that does nothing else. Windows calls a low-level hook through
/// its thread's message loop and passes the key on when the hook does not answer in time; while the switcher
/// thread was busy (listing windows, loading icons, capturing the glass, switching apps) a quick second
/// Alt+Tab reached Windows and opened its own switcher. Windows also drops a hook that keeps timing out.
pub(super) fn hook_thread() -> bool {
    let spawned = std::thread::Builder::new().name("switcher-hook".into()).spawn(|| unsafe {
        struct HookExit(u32);
        impl Drop for HookExit {
            fn drop(&mut self) {
                let _ = HOOK_TID.compare_exchange(self.0, 0, Ordering::AcqRel, Ordering::Relaxed);
            }
        }
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let tid = windows::Win32::System::Threading::GetCurrentThreadId();
        HOOK_TID.store(tid, Ordering::Release);
        let _exit = HookExit(tid);
        if STOPPING.load(Ordering::Acquire) {
            let _ = post_checked(WM_CLOSE, 0, 0);
            return;
        }
        let hinst = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(err) => {
                crate::platform::report_error("switcher hook module handle", err);
                let _ = post_checked(WM_CLOSE, 0, 0);
                return;
            }
        };
        let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), hinst, 0) {
            Ok(h) => h,
            Err(err) => {
                crate::platform::report_error("install switcher keyboard hook", err);
                let _ = post_checked(WM_CLOSE, 0, 0);
                return;
            }
        };
        if STOPPING.load(Ordering::Acquire) {
            let _ = UnhookWindowsHookEx(hook);
            return;
        }
        while crate::platform::messages::next(&mut msg) {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(hook);
    });
    match spawned {
        Ok(_) => true,
        Err(err) => {
            crate::platform::report_error("start switcher hook thread", err);
            false
        }
    }
}
