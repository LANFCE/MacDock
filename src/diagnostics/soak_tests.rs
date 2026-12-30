//! 隔离私有桌面上的可控多阶段资源压测夹具。
//! 仅创建本进程自有的合成测试窗口与离屏 Surface，严禁触碰真实桌面或用户配置目录。

use std::io::Write;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmRegisterThumbnail, DwmUnregisterThumbnail};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, ShowWindow, HMENU, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

struct OwnedWindow(HWND);

impl Drop for OwnedWindow {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: 仅销毁当前隔离测试线程创建的自有 HWND。
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

struct OwnedThumbnail(isize);

impl Drop for OwnedThumbnail {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: 仅注销当前测试登记的自有 DWM 缩略图句柄。
            unsafe {
                let _ = DwmUnregisterThumbnail(self.0);
            }
        }
    }
}

fn env_u64(name: &str, default: u64, max: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok()).map(|v| v.min(max)).unwrap_or(default)
}

fn process_handles() -> u32 {
    let mut count = 0u32;
    // SAFETY: GetCurrentProcess 返回当前进程伪句柄，count 在调用期间可写。
    unsafe {
        let _ = GetProcessHandleCount(GetCurrentProcess(), &mut count);
    }
    count
}

fn emit_phase(phase: &str, edge: &str, elapsed_ms: u128, detail: &str) {
    let handles = process_handles();
    println!("SOAK_PHASE,{phase},{edge},elapsed_ms={elapsed_ms},handles={handles},{detail}");
    let _ = std::io::stdout().flush();
}

fn create_synthetic_window(layered: bool, width: i32, height: i32) -> Option<OwnedWindow> {
    let (ex_style, style) = if layered {
        (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP)
    } else {
        (WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW)
    };
    // SAFETY: 仅在 require_fixture_desktop() 验证过的隔离私有桌面上创建 STATIC 合成窗口。
    unsafe {
        let inst = GetModuleHandleW(None).ok()?;
        let hwnd = CreateWindowExW(
            ex_style,
            w!("STATIC"),
            w!("MacDockSoakFixture"),
            style,
            24,
            24,
            width.max(16),
            height.max(16),
            HWND::default(),
            HMENU::default(),
            inst,
            None,
        )
        .ok()?;
        Some(OwnedWindow(hwnd))
    }
}

#[test]
#[ignore = "isolated desktop multi-phase soak fixture"]
fn multi_phase_resource_soak_live() {
    crate::platform::require_fixture_desktop();

    let idle_ms = env_u64("MACDOCK_SOAK_IDLE_MS", 400, 60_000);
    let win_iters = env_u64("MACDOCK_SOAK_WINDOW_ITERS", 40, 2_000);
    let surf_iters = env_u64("MACDOCK_SOAK_SURFACE_ITERS", 30, 2_000);
    let resize_iters = env_u64("MACDOCK_SOAK_RESIZE_ITERS", 25, 2_000);
    let settle_ms = env_u64("MACDOCK_SOAK_SETTLE_MS", 600, 180_000);

    // 阶段 A：静置基线
    let t_a = Instant::now();
    emit_phase("A", "start", 0, &format!("idle_ms={idle_ms}"));
    std::thread::sleep(Duration::from_millis(idle_ms));
    emit_phase("A", "end", t_a.elapsed().as_millis(), "ok");

    // 阶段 B：高频合成窗口创建、显隐切换与销毁
    let t_b = Instant::now();
    emit_phase("B", "start", 0, &format!("iters={win_iters}"));
    let mut created = 0u64;
    for i in 0..win_iters {
        let size = 180 + ((i % 4) as i32) * 32;
        if let Some(win) = create_synthetic_window(false, size, size * 2 / 3) {
            unsafe {
                let _ = ShowWindow(win.0, SW_SHOW);
                let _ = ShowWindow(win.0, SW_HIDE);
            }
            created += 1;
        }
    }
    emit_phase("B", "end", t_b.elapsed().as_millis(), &format!("created={created}"));

    // 阶段 C：反复创建销毁浮窗、离屏 Surface 及 DWM 缩略图
    let t_c = Instant::now();
    emit_phase("C", "start", 0, &format!("iters={surf_iters}"));
    let source = create_synthetic_window(true, 240, 160);
    let mut thumbs_ok = 0u64;
    if let Some(src) = &source {
        if let Some(mut sf) = crate::gfx::Surface::new(240, 160) {
            sf.pixmap().fill(tiny_skia::Color::from_rgba8(64, 128, 220, 255));
            let _ = sf.try_present(src.0, 24, 24, 255);
        }
        unsafe {
            let _ = ShowWindow(src.0, SW_SHOW);
        }
        for i in 0..surf_iters {
            let (w, h) = (160 + ((i % 5) as u32) * 40, 100 + ((i % 4) as u32) * 30);
            if let Some(host) = create_synthetic_window(true, w as i32, h as i32) {
                if let Some(mut sf) = crate::gfx::Surface::new(w, h) {
                    sf.pixmap().fill(tiny_skia::Color::from_rgba8(32, 48, 64, 220));
                    let _ = sf.try_present(host.0, 60, 60, 255);
                }
                if let Ok(raw) = unsafe { DwmRegisterThumbnail(host.0, src.0) } {
                    let _thumb = OwnedThumbnail(raw);
                    if raw != 0 {
                        thumbs_ok += 1;
                    }
                }
            }
        }
    }
    drop(source);
    emit_phase("C", "end", t_c.elapsed().as_millis(), &format!("thumbs_ok={thumbs_ok}"));

    // 阶段 D：最小化恢复与画布尺寸变化重建
    let t_d = Instant::now();
    emit_phase("D", "start", 0, &format!("iters={resize_iters}"));
    if let Some(win) = create_synthetic_window(true, 200, 120) {
        unsafe {
            let _ = ShowWindow(win.0, SW_SHOW);
        }
        for i in 0..resize_iters {
            let (w, h) = (200 + ((i % 6) as u32) * 64, 120 + ((i % 5) as u32) * 48);
            if let Some(mut sf) = crate::gfx::Surface::new(w, h) {
                sf.pixmap().fill(tiny_skia::Color::from_rgba8(20, 30, 40, 240));
                let _ = sf.try_present(win.0, 40, 40, 255);
            }
            unsafe {
                let _ = ShowWindow(win.0, SW_MINIMIZE);
                let _ = ShowWindow(win.0, SW_RESTORE);
            }
        }
    }
    emit_phase("D", "end", t_d.elapsed().as_millis(), "ok");

    // 阶段 H：停止操作回落等待
    let t_h = Instant::now();
    emit_phase("H", "start", 0, &format!("settle_ms={settle_ms}"));
    std::thread::sleep(Duration::from_millis(settle_ms));
    emit_phase("H", "end", t_h.elapsed().as_millis(), "ok");
}
