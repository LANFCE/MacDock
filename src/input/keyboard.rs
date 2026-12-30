//! 低级按键钩子的安装、停止和重试。策略和按键状态由各调用方持有。
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Mutex,
};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::platform::{messages, report_error};

/// 每次启用对应一份独立的安装请求。迟到的旧线程不得撤销新请求。
#[derive(Default)]
struct Request {
    serial: usize,
    running: bool,
}

impl Request {
    fn begin(&mut self) -> Option<usize> {
        if self.running {
            return None;
        }
        self.serial = self.serial.wrapping_add(1);
        self.running = true;
        Some(self.serial)
    }

    fn owns(&self, serial: usize) -> bool {
        self.running && self.serial == serial
    }
}

pub(crate) struct KeyboardHook {
    request: Mutex<Request>,
    // 仅在消息队列创建后发布。钩子回调不获取互斥锁，也不等待主线程。
    thread: AtomicU32,
}

impl KeyboardHook {
    pub(crate) const fn new() -> Self {
        Self { request: Mutex::new(Request { serial: 0, running: false }), thread: AtomicU32::new(0) }
    }

    fn attach(&self, serial: usize, tid: u32) -> bool {
        let request = self.request.lock().unwrap_or_else(|e| e.into_inner());
        if tid == 0 || !request.owns(serial) {
            return false;
        }
        self.thread.store(tid, Ordering::Release);
        true
    }

    fn retire(&self, serial: usize) -> bool {
        let mut request = self.request.lock().unwrap_or_else(|e| e.into_inner());
        if !request.owns(serial) {
            return false;
        }
        request.running = false;
        self.thread.store(0, Ordering::Release);
        true
    }

    fn schedule(&self, launch: impl FnOnce(usize) -> std::io::Result<()>) -> std::io::Result<()> {
        let Some(serial) = self.request.lock().unwrap_or_else(|e| e.into_inner()).begin() else {
            return Ok(());
        };
        launch(serial).inspect_err(|_| {
            self.retire(serial);
        })
    }

    /// 返回值表示是否已调度。之后安装失败或消息泵异常退出时，调用 on_lost。
    pub(crate) fn start(
        &'static self,
        name: &'static str,
        callback: HOOKPROC,
        on_lost: impl FnOnce() + Send + 'static,
    ) -> bool {
        let result = self.schedule(|serial| {
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || {
                    let result = self.run(serial, callback);
                    let unexpected = self.retire(serial);
                    if let Err(error) = result {
                        report_error(name, error);
                    }
                    if unexpected {
                        on_lost();
                    }
                })
                .map(|_| ())
        });
        if let Err(error) = result {
            report_error(name, error);
            return false;
        }
        true
    }

    fn run(&self, serial: usize, callback: HOOKPROC) -> windows::core::Result<()> {
        let mut msg = MSG::default();
        // SAFETY: 当前模块句柄是借用值。先建立本线程队列，才能让停止方投递 WM_QUIT。
        let module = unsafe { GetModuleHandleW(None)? };
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        }
        if !self.attach(serial, unsafe { GetCurrentThreadId() }) {
            return Ok(());
        }

        // SAFETY: callback 是静态系统回调，模块在整个线程存活期间驻留。安装成功仅解绑一次。
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, callback, module, 0)? };
        while self.current() && messages::next(&mut msg) {
            // SAFETY: 仅派发本线程成功取出的消息。
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        unsafe { UnhookWindowsHookEx(hook) }
    }

    pub(crate) fn current(&self) -> bool {
        // SAFETY: 低级钩子只在安装它的线程上回调。切换期间旧线程一律放行。
        self.thread.load(Ordering::Acquire) == unsafe { GetCurrentThreadId() }
    }

    pub(crate) fn stop(&self) {
        let mut request = self.request.lock().unwrap_or_else(|e| e.into_inner());
        request.running = false;
        let tid = self.thread.swap(0, Ordering::AcqRel);
        if tid != 0 {
            // SAFETY: 旧线程退出前必须先经过 retire，同一把锁保证投递时 TID 尚未被复用。
            // 队列满时下一条消息也会触发 current 检查。这里不能等待钩子线程退出。
            let result = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            drop(request);
            if let Err(error) = result {
                report_error("keyboard hook quit", error);
            }
        }
    }
}

/// VK 0xE8 沿用历史行为，只在快捷操作已有接收方时阻止默认系统菜单。
pub(crate) fn mark_shortcut() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: flags, ..Default::default() } },
    };
    // SAFETY: 两条 INPUT 都是完整的键盘事件，数组在同步调用期间保持有效。
    unsafe {
        SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_spawn_and_install_are_retryable_without_real_hooks() {
        let hook = KeyboardHook::new();
        assert!(hook.schedule(|_| Err(std::io::ErrorKind::Other.into())).is_err());
        let mut first = 0;
        hook.schedule(|serial| {
            first = serial;
            Ok(())
        })
        .unwrap();
        assert!(!hook.attach(first, 0));
        assert!(hook.attach(first, 17));
        hook.schedule(|_| panic!("duplicate install")).unwrap();
        assert!(hook.retire(first)); // GetModuleHandle/SetWindowsHookEx 失败或消息循环退出。
        assert_eq!(hook.thread.load(Ordering::Acquire), 0);
        hook.schedule(|serial| {
            assert_ne!(first, serial);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn cancelled_installer_cannot_claim_the_next_hook() {
        let hook = KeyboardHook::new();
        let mut old = 0;
        hook.schedule(|serial| {
            old = serial;
            Ok(())
        })
        .unwrap();
        hook.stop(); // 尚未发布 TID，无系统消息。
        let mut new = 0;
        hook.schedule(|serial| {
            new = serial;
            Ok(())
        })
        .unwrap();
        assert!(!hook.attach(old, 19));
        assert!(hook.attach(new, 20));
        assert!(!hook.retire(old));
        assert_eq!(hook.thread.load(Ordering::Acquire), 20);
        assert!(hook.retire(new));
    }
}
