//! 采集专用 D3D 设备与可替换的缓存代次。动画设备不经过这里。

#[cfg(test)]
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use windows::core::{AgileReference, Interface};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Multithread};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;

// D3D11 句柄由 windows-rs 声明线程安全。WinRT 接口按所在 COM 单元解析，
// 仅在创建或重建帧池时使用，不在普通视频帧上增加跨单元调用。
pub(super) type RuntimeDevice = AgileReference<IDirect3DDevice>;
type Device = (ID3D11Device, ID3D11DeviceContext, RuntimeDevice);

/// The capture workers' D3D device, never the UI thread's (gfx::d3d, which the GPU genie uses): a stuck Close()
/// holding its lock then stalls only capture. Dropped when a worker is replaced, so the next one starts on a fresh
/// device instead of the one that may still be locked.
pub(super) type SharedDevice = Arc<Device>;
// 外层锁仅用于切换代次；内层锁仅由同一代的采集线程持有。
// 驱动若在创建设备或检查设备状态时卡死，UI 仍可换代，不必等它归还内层锁。
// 旧 worker 对旧槽的迟到写入不会覆盖新一代设备。
type DeviceGeneration = Arc<Mutex<std::sync::Weak<Device>>>;

#[derive(Default)]
struct DeviceCache(Mutex<Option<DeviceGeneration>>);

impl DeviceCache {
    fn generation(&self) -> DeviceGeneration {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).clone()
    }

    fn reset(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

static CAP_DEV: DeviceCache = DeviceCache(Mutex::new(None));

#[test]
fn a_stalled_device_does_not_block_replacement() {
    let cache = Arc::new(DeviceCache::default());
    let old = cache.generation();
    assert!(Arc::ptr_eq(&old, &cache.generation()));
    let stalled = old.lock().unwrap();
    let (tx, rx) = channel();
    let worker = {
        let cache = cache.clone();
        std::thread::spawn(move || {
            cache.reset();
            let next = cache.generation();
            assert!(next.try_lock().is_ok());
            tx.send(next).unwrap();
        })
    };
    let next = rx.recv_timeout(std::time::Duration::from_secs(2));
    drop(stalled);
    worker.join().unwrap();
    let next = next.expect("replacement waited on the driver lock");
    assert!(!Arc::ptr_eq(&old, &next));
    assert!(Arc::ptr_eq(&next, &cache.generation()));
}

impl DeviceCache {
    fn get_or_create(&self, create: impl FnOnce() -> Option<Device>) -> Option<SharedDevice> {
        let generation = self.generation();
        let mut slot = generation.lock().ok()?;
        if let Some(d) = slot.upgrade() {
            // SAFETY: 此作用域内 Arc 持有有效设备，恢复检查不借用其它线程的局部内存。
            if unsafe { d.0.GetDeviceRemovedReason() }.is_ok() {
                return Some(d);
            }
        }
        let handle = Arc::new(create()?);
        *slot = Arc::downgrade(&handle);
        Some(handle)
    }
}

fn create_device() -> Option<Device> {
    let (dev, ctx) = crate::gfx::new_d3d()?;
    // SAFETY: gfx::new_d3d 已请求多线程保护。共享立即上下文前必须确认驱动确实支持。
    let protected = unsafe { ctx.cast::<ID3D11Multithread>().ok()?.GetMultithreadProtected() };
    if !protected.as_bool() {
        return None;
    }
    // SAFETY: DXGI 设备在调用期间持有强引用，生成的 WinRT 引用仅在当前 COM 单元内直接使用。
    let rt: IDirect3DDevice =
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>().ok()?) }.ok()?.cast().ok()?;
    Some((dev, ctx, AgileReference::new(&rt).ok()?))
}

pub(super) fn capture_device() -> Option<SharedDevice> {
    CAP_DEV.get_or_create(create_device)
}

#[test]
fn failed_device_initialization_never_publishes_a_partial_device() {
    fn thread_safe<T: Send + Sync>() {}
    thread_safe::<Device>();
    thread_safe::<super::Latest>();
    thread_safe::<super::Teardown>();

    let cache = DeviceCache::default();
    let mut attempts = 0;
    for _ in 0..3 {
        let device = cache.get_or_create(|| {
            attempts += 1;
            None
        });
        assert!(device.is_none());
        assert!(cache.generation().try_lock().unwrap().upgrade().is_none());
    }
    assert_eq!(attempts, 3);
}

pub(super) fn reset_cache() {
    CAP_DEV.reset();
}

#[cfg(test)]
mod offscreen;
