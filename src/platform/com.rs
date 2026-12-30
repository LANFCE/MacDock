//! 工作线程的 COM 生命周期。已有其他模型时不替换公寓，也不释放调用方的初始化。
use std::{marker::PhantomData, rc::Rc};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};

#[must_use = "COM 对象全部释放后才能结束当前线程的公寓"]
pub(crate) struct Apartment {
    initialized: bool,
    // CoUninitialize 必须回到调用 CoInitializeEx 的同一个线程。
    _thread: PhantomData<Rc<()>>,
}

fn initialize(model: COINIT) -> windows::core::Result<Apartment> {
    // SAFETY: 保留参数为空。S_OK 和嵌套初始化的 S_FALSE 都需要配对清理一次。
    unsafe { CoInitializeEx(None, model) }.ok()?;
    Ok(Apartment { initialized: true, _thread: PhantomData })
}

/// 保留既有 MTA 调用方的尽力初始化语义，失败时不改变调用线程的公寓。
pub(crate) fn mta() -> Apartment {
    initialize(COINIT_MULTITHREADED).unwrap_or(Apartment { initialized: false, _thread: PhantomData })
}

/// 依赖 STA 的 Shell 工作线程须先确认初始化成功，错误码可区分 RPC_E_CHANGED_MODE。
pub(crate) fn sta() -> windows::core::Result<Apartment> {
    initialize(COINIT_APARTMENTTHREADED)
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: 唯一构造入口记录了本线程成功的初始化，守卫不可跨线程移动。
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;

    #[test]
    fn checked_sta_balances_nested_calls_and_preserves_existing_mta() {
        std::thread::spawn(|| {
            let first = sta().unwrap();
            let nested = sta().unwrap();
            drop(nested);
            assert!(!mta().initialized);
            drop(first);
            let caller = mta();
            assert!(caller.initialized);
            assert_eq!(sta().err().unwrap().code(), RPC_E_CHANGED_MODE);
            assert_eq!(sta().err().unwrap().code(), RPC_E_CHANGED_MODE);
            drop(caller);
            assert!(sta().is_ok());
        })
        .join()
        .unwrap();
    }

    #[test]
    fn nested_mta_and_preexisting_sta_have_distinct_owners() {
        std::thread::spawn(|| unsafe {
            let first = mta();
            assert!(first.initialized);
            let nested = mta();
            assert!(nested.initialized);
            drop(nested);
            assert!(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err());
            drop(first);
            assert!(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
            let borrowed = mta();
            assert!(!borrowed.initialized);
            drop(borrowed);
            assert!(CoInitializeEx(None, COINIT_MULTITHREADED).is_err());
            CoUninitialize();
            assert!(mta().initialized);
        })
        .join()
        .unwrap();
    }
}
