//! WGC 帧池与设备生命周期的离屏硬件探针。所有计数仅来自本测试进程。

use super::super::{cleanup, now_ms, retirement, Teardown};
use super::create_device;
use std::sync::mpsc::channel;
use windows::Graphics::Capture::Direct3D11CaptureFramePool;
use windows::Graphics::DirectX::DirectXPixelFormat;

/// 不读取任何窗口像素。离屏帧池在另一 MTA 内解析设备、重建及关闭。
#[test]
#[ignore = "requires a hardware D3D11 device and Windows.Graphics.Capture"]
fn capture_device_cross_thread_live() {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    fn handles() -> u32 {
        let mut n = 0;
        // SAFETY: 伪句柄指向当前进程，n 在调用期间可写。
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n).unwrap() }
        n
    }

    fn report(label: &str) {
        use std::io::Write;
        println!("WGC {label} t={} ms handles={}", now_ms(), handles());
        std::io::stdout().flush().unwrap();
    }

    let _com = crate::platform::com::mta();
    let device = create_device().expect("hardware D3D11 with multithread protection");
    std::thread::spawn(move || {
        let _com = crate::platform::com::mta();
        let fmt = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let size = windows::Graphics::SizeInt32 { Width: 32, Height: 24 };
        let measured = std::env::var_os("MACDOCK_WGC_SOAK").is_some();
        report("initial");
        for _ in 0..64 {
            drop(device.2.resolve().unwrap());
        }
        report("resolved x64");
        let gate = retirement::Gate::new(|| {});
        let batch = std::env::var_os("MACDOCK_WGC_RAW").is_none().then(|| {
            let (tx, rx) = channel();
            let worker = std::thread::spawn(move || {
                let _com = crate::platform::com::mta();
                cleanup::run(rx)
            });
            (tx, worker)
        });
        let close = |pool: Direct3D11CaptureFramePool| {
            if let Some((tx, _)) = &batch {
                let teardown = Teardown { context: device.1.clone(), pool, session: None, token: None };
                tx.send(cleanup::Work::Close(teardown, gate.retire())).unwrap();
            } else {
                pool.Close().unwrap();
            }
        };
        for i in 0..66 {
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !gate.may_start() {
                assert!(std::time::Instant::now() < limit, "closure stalled");
                std::thread::yield_now();
            }
            let rt = device.2.resolve().unwrap();
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, fmt, 2, size).unwrap();
            close(pool);
            if i == 1 {
                report("created x2");
            }
        }
        report("created x66");
        {
            let rt = device.2.resolve().unwrap();
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, fmt, 2, size).unwrap();
            let resized = batch.as_ref().map(|(tx, _)| cleanup::ResizeSignal::new(tx.clone()));
            for i in 0..66 {
                let size = windows::Graphics::SizeInt32 { Width: 32 + i % 2, Height: 24 };
                pool.Recreate(&rt, fmt, 2, size).unwrap();
                if let Some(signal) = &resized {
                    signal.notify(&device.1);
                }
            }
            close(pool);
        }
        report("one pool resized x66");
        if let Some((tx, worker)) = batch {
            // 保持发件端存活，验证无需新帧或断开通道就能提交最后一批。
            std::thread::sleep(std::time::Duration::from_millis(500));
            report("idle after batch");
            drop(tx);
            let n = worker.join().unwrap();
            println!("async submissions: {n}");
            assert!((1..133).contains(&n));
        }
        if std::env::var_os("MACDOCK_WGC_FLUSH").is_some() {
            for count in [1, 2, 3] {
                let rt = device.2.resolve().unwrap();
                for _ in 0..64 {
                    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, fmt, count, size).unwrap();
                    pool.Close().unwrap();
                }
                report(&format!("{count} buffers x64"));
                // SAFETY: 此线程独占测试设备，只处理本测试创建的离屏资源。
                unsafe { device.1.Flush() };
                report("after flush");
                std::thread::sleep(std::time::Duration::from_millis(250));
                report("after flush +250ms");
                rt.Trim().unwrap();
                report("after trim");
                std::thread::sleep(std::time::Duration::from_millis(250));
                report("after trim +250ms");
            }
        }
        if measured {
            for seconds in [1, 4, 10, 15, 30, 60] {
                std::thread::sleep(std::time::Duration::from_secs(seconds));
                report("device retained");
            }
        }
        drop(device);
        report("device dropped");
        if measured {
            for seconds in [1, 4, 10, 15, 30] {
                std::thread::sleep(std::time::Duration::from_secs(seconds));
                report("device retired");
            }
        }
    })
    .join()
    .unwrap();
}
