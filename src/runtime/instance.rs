//! 与历史版本共享内核互斥体。退出和启动中途返回都必须释放所有权。
use std::{marker::PhantomData, rc::Rc, time::Duration};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

const RESTART_ATTEMPTS: usize = 200;
const RETRY: Duration = Duration::from_millis(100);

/// 所有权属于获得互斥体的线程，不得跨线程析构。
pub(super) struct Instance(HANDLE, PhantomData<Rc<()>>);

impl Instance {
    pub(super) fn acquire(restart: bool) -> Option<Self> {
        let attempts = if restart { RESTART_ATTEMPTS } else { 1 };
        for i in 0..attempts {
            if i != 0 {
                std::thread::sleep(RETRY);
            }
            // SAFETY: 历史版本的固定名称是静态宽字符串。
            if let Some(instance) = unsafe { Self::try_once(w!("MacDock.Singleton")) } {
                return Some(instance);
            }
        }
        None
    }

    unsafe fn try_once(name: PCWSTR) -> Option<Self> {
        // SAFETY: 私有调用方保证名称在 CreateMutexW 返回前有效且以 NUL 结尾。
        let handle = unsafe { CreateMutexW(None, false, name) }.ok()?;
        // 旧进程可能在图形驱动退出时挂起。判断内核所有权，允许接管遗弃的互斥体。
        match unsafe { WaitForSingleObject(handle, 0) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Some(Self(handle, PhantomData)),
            _ => {
                // 本线程未获得所有权，仅关闭本次打开的句柄。
                unsafe {
                    let _ = CloseHandle(handle);
                }
                None
            }
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: 只有成功获取的实例能够构造此类型，且 Drop 在同线程执行一次。
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::HSTRING;

    fn attempt(name: String) -> bool {
        std::thread::spawn(move || {
            let name = HSTRING::from(name.as_str());
            unsafe { Instance::try_once(PCWSTR(name.as_ptr())) }.is_some()
        })
        .join()
        .unwrap()
    }

    #[test]
    fn another_thread_can_start_after_early_return() {
        let name = format!("MacDock.Test.Instance.{}", std::process::id());
        let wide = HSTRING::from(name.as_str());
        let guard = unsafe { Instance::try_once(PCWSTR(wide.as_ptr())) }.unwrap();
        assert!(!attempt(name.clone()));
        drop(guard);
        assert!(attempt(name));
    }

    #[test]
    fn recovers_mutex_abandoned_by_terminating_owner() {
        let name = format!("MacDock.Test.Abandoned.{}", std::process::id());
        let wide = HSTRING::from(name.as_str());
        // 只保留命名对象的引用，模拟旧进程尚未释放的句柄。
        let kept = unsafe { CreateMutexW(None, false, &wide) }.unwrap();
        let owner = name.clone();
        std::thread::spawn(move || unsafe {
            let wide = HSTRING::from(owner.as_str());
            let handle = CreateMutexW(None, false, &wide).unwrap();
            assert_eq!(WaitForSingleObject(handle, 0), WAIT_OBJECT_0);
            CloseHandle(handle).unwrap();
        })
        .join()
        .unwrap();
        let acquired = unsafe { Instance::try_once(PCWSTR(wide.as_ptr())) };
        unsafe {
            CloseHandle(kept).unwrap();
        }
        assert!(acquired.is_some());
        drop(acquired);
        assert!(attempt(name));
    }
}
