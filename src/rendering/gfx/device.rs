//! UI 线程 D3D11 设备和设备构造函数。采集任务使用独立的设备与上下文。
use std::cell::RefCell;
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext};

type Device = (ID3D11Device, ID3D11DeviceContext);

enum AnimationDevice {
    Cold,
    Deferred,
    Creating(Receiver<Option<Device>>),
    Ready(Device),
    Failed,
}

thread_local! {
    static D3D: RefCell<AnimationDevice> = const { RefCell::new(AnimationDevice::Cold) };
}

pub(crate) fn release_idle_device() {
    // 关闭接收端也撤销尚未完成的预热。迟到的设备随发送失败释放，不会进入新一代。
    D3D.with(|slot| slot.replace(AnimationDevice::Cold));
}

/// 设备建立在部分驱动上需几百毫秒。只把创建工作交给短命线程，
/// HWND、交换链、立即上下文的实际使用仍然归 UI 线程。
pub(crate) fn prepare_d3d() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static CREATING: AtomicBool = AtomicBool::new(false);
    D3D.with_borrow_mut(|state| {
        if !matches!(state, AnimationDevice::Cold | AnimationDevice::Deferred) {
            return;
        }
        // 切屏或暂停会丢弃接收端。上一代线程尚未结束时，下一帧再试，
        // 避免 UI 线程转入同步创建，或反复建线程抢占驱动。
        if CREATING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            *state = AnimationDevice::Deferred;
            return;
        }
        let (tx, rx) = sync_channel(1);
        if std::thread::Builder::new()
            .name("genie-device".into())
            .spawn(move || {
                let result = new_d3d();
                CREATING.store(false, Ordering::Release);
                let _ = tx.send(result);
            })
            .is_ok()
        {
            *state = AnimationDevice::Creating(rx);
        } else {
            *state = AnimationDevice::Failed;
            CREATING.store(false, Ordering::Release);
        }
    });
}

fn pending(state: &mut AnimationDevice) -> bool {
    let AnimationDevice::Creating(rx) = state else { return matches!(state, AnimationDevice::Deferred) };
    *state = match rx.try_recv() {
        Ok(Some(device)) => AnimationDevice::Ready(device),
        Ok(None) | Err(TryRecvError::Disconnected) => AnimationDevice::Failed,
        Err(TryRecvError::Empty) => return true,
    };
    false
}

pub(crate) fn d3d_pending() -> bool {
    if D3D.with_borrow(|s| matches!(s, AnimationDevice::Deferred)) {
        prepare_d3d();
    }
    D3D.with_borrow_mut(pending)
}

/// UI 动画独占的线程本地设备。设备丢失后，下一次绘制按需重建。
pub(crate) fn d3d() -> Option<Device> {
    D3D.with_borrow_mut(|state| {
        if pending(state) || matches!(state, AnimationDevice::Failed) {
            return None;
        }
        if let AnimationDevice::Ready((dev, ctx)) = state {
            // SAFETY: 预热线程已经交出设备及上下文的唯一所有权。
            if unsafe { dev.GetDeviceRemovedReason() }.is_ok() {
                return Some((dev.clone(), ctx.clone()));
            }
        }
        *state = AnimationDevice::Cold;
        let device = new_d3d()?;
        *state = AnimationDevice::Ready(device.clone());
        Some(device)
    })
}

/// A new D3D11 device with BGRA support and multithread protection on, for whoever must not share `d3d()`.
pub(crate) fn new_d3d() -> Option<(
    windows::Win32::Graphics::Direct3D11::ID3D11Device,
    windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
)> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::*;
    let (mut dev, mut ctx) = (None, None);
    unsafe {
        // SAFETY: 两个输出槽均为空，特性级别数组与输出槽在调用期间保持有效。
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1]),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
        .ok()?;
    }
    let (dev, ctx): (ID3D11Device, ID3D11DeviceContext) = (dev?, ctx?);
    if let Ok(mt) = ctx.cast::<ID3D11Multithread>() {
        let _ = unsafe { mt.SetMultithreadProtected(true) };
    }
    Some((dev, ctx))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_device_cannot_resurrect_or_block_ui() {
        let (tx, rx) = sync_channel(1);
        D3D.with(|s| s.replace(AnimationDevice::Creating(rx)));
        assert!(d3d_pending());
        release_idle_device();
        assert!(tx.send(None).is_err());
        assert!(!d3d_pending());
        D3D.with(|s| s.replace(AnimationDevice::Deferred));
        assert!(d3d().is_none(), "never start a synchronous second creation");
        release_idle_device();
        let (tx, rx) = sync_channel(1);
        drop(tx);
        let mut state = AnimationDevice::Creating(rx);
        assert!(!pending(&mut state));
        assert!(matches!(state, AnimationDevice::Failed));
    }
}
