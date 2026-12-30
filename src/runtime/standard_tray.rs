//! 仅显示一个普通权限托盘。无配置写入、无第二个 Dock、无向管理进程转发的接口。
use super::*;

fn args(mut input: impl Iterator<Item = String>) -> Option<(u32, HWND, POINT)> {
    let pid = input.next()?.parse::<u32>().ok()?;
    let window = input.next()?.parse::<isize>().ok()?;
    let x = input.next()?.parse::<i32>().ok()?;
    let y = input.next()?.parse::<i32>().ok()?;
    if pid == 0 || window == 0 || input.next().is_some() || x.unsigned_abs() > 1_000_000 || y.unsigned_abs() > 1_000_000
    {
        return None;
    }
    Some((pid, HWND(window as _), POINT { x, y }))
}

pub(super) fn run() {
    if !diagnostics::integrity().is_ok_and(|v| (0x2000..0x3000).contains(&v)) {
        return;
    }
    let Some((pid, old, point)) = args(std::env::args_os().skip(2).map(|s| s.to_string_lossy().into_owned())) else {
        return;
    };
    // SAFETY: 当前线程首次创建窗口前设置 DPI。仅查询父窗口，不发送命令。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let Ok(parent) = FindWindowW(w!("MacDockRs"), w!("Dock")) else { return };
        if shell::window_pid(parent) != pid {
            return;
        }
        // 等原面板真正销毁并归还 Explorer，避免两个 Shell_TrayWnd 同时托管。
        for _ in 0..50 {
            if shell::window_pid(old) != pid {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if shell::window_pid(old) == pid || shell::window_pid(parent) != pid || shell::exclusive_fullscreen() {
            return;
        }
        let Ok(lock) = windows::Win32::System::Threading::CreateMutexW(None, false, w!("Local\\MacDock.StandardTray"))
        else {
            return;
        };
        let _lock = windows::core::Owned::new(lock);
        if windows::Win32::Foundation::GetLastError() == windows::Win32::Foundation::ERROR_ALREADY_EXISTS {
            return;
        }
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return;
        }
        show(parent, pid, point);
        windows::Win32::System::Com::CoUninitialize();
    }
}

fn show(parent: HWND, pid: u32, p: POINT) {
    gfx::load_fonts();
    let d = display::at_point(p);
    let content = Box::new(fly_tray::TrayFly::new());
    let Some(mut panel) = flyout::Flyout::open(menubar::Extra::Tray, content, p.x, p.y, d.scale) else { return };
    let mut batch = Vec::new();
    let mut msg = MSG::default();
    let start = std::time::Instant::now();
    // 只处理此面板事件。空闲时阻塞等正常 Flyout 的计时器，不创建后台服务。
    'panel: loop {
        if events::take_batch(&mut batch) {
            for event in batch.drain(..) {
                if let Ev::Fly(h, e) = event {
                    if h == panel.hwnd.0 as isize && panel.handle(e).is_some() {
                        break 'panel;
                    }
                }
            }
        }
        if shell::window_pid(parent) != pid || start.elapsed().as_secs() >= 120 {
            break;
        }
        if panel.animating() {
            panel.anim_tick();
        }
        // SAFETY: MSG 只交给本线程窗口，动画只在有帧任务时唤醒。
        unsafe {
            if !events::empty() {
                continue;
            }
            if panel.animating() {
                MsgWaitForMultipleObjectsEx(None, 12, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    continue;
                }
                if msg.message == WM_QUIT {
                    break;
                }
            } else if !crate::platform::messages::next(&mut msg) {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    panel.shutdown();
}

#[test]
fn standard_tray_accepts_only_bounded_coordinates_and_numeric_identity() {
    let parse = |s: &str| args(s.split_whitespace().map(str::to_owned));
    assert!(parse("12 3 -1920 40").is_some());
    for bad in ["0 3 0 0", "1 0 0 0", "1 3 0 -2147483648", "1 3 0 0 --restore", "1 3 0"] {
        assert!(parse(bad).is_none());
    }
}
