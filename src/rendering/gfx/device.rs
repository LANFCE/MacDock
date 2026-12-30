//! UI 线程 D3D11 设备和设备构造函数。采集任务使用独立的设备与上下文。
thread_local! {
    static D3D: std::cell::RefCell<Option<(windows::Win32::Graphics::Direct3D11::ID3D11Device, windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext)>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn release_idle_device() {
    D3D.with(|slot| {
        slot.borrow_mut().take();
    });
}

/// UI 动画独占的线程本地设备。设备丢失后，下一次绘制按需重建。
pub(crate) fn d3d() -> Option<(
    windows::Win32::Graphics::Direct3D11::ID3D11Device,
    windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
)> {
    D3D.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((dev, _)) = c.as_ref() {
            if unsafe { dev.GetDeviceRemovedReason() }.is_err() {
                *c = None;
            }
        }
        if c.is_none() {
            *c = Some(new_d3d()?);
        }
        c.clone()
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
