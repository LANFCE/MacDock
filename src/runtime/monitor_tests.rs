use super::*;

#[test]
#[ignore = "isolated native application list and modal menu"]
fn apps_context_live() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let _catalog = launchpad::FixtureCatalog::install();
        let hwnd = dock::create_window();
        let mut cfg = Config::default();
        cfg.auto_hide = true;
        cfg.hide_taskbar = false;
        cfg.live_glass = false;
        cfg.pinned = vec![config::APPS_ITEM.into()];
        cfg.launchpad_style = "window".into();
        let mut app = App {
            dock: Dock::new(hwnd, cfg, display::Display::primary()),
            secondary: vec![],
            genie: None,
            bar: None,
            fly: None,
            win: None,
            win_widgets: false,
            fullscreen: false,
            bar_foreground: HWND::default(),
            fs_history: Default::default(),
            bar_away: false,
            explorer_bar: None,
            desktop_pending: false,
            desktop_exposed: false,
            started: [false; 4],
        };
        // Dock 在测试实例内命中图标。面板通过真实窗口消息接收客户区坐标。
        app.dock.aim_apps();
        let drain = |app: &mut App| {
            for _ in 0..12 {
                let events = EVENTS.with(|v| std::mem::take(&mut *v.borrow_mut()));
                if events.is_empty() {
                    break;
                }
                for e in events {
                    if matches!(e, Ev::Fly(..) | Ev::Dock(_, DockEv::Down | DockEv::Up)) {
                        let kind = match &e {
                            Ev::Fly(_, flyout::FlyEv::Deactivated) => "deactivate",
                            Ev::Fly(_, flyout::FlyEv::RightUp(..)) => "manage",
                            Ev::Fly(_, flyout::FlyEv::MenuEscape) => "menu escape",
                            Ev::Fly(_, flyout::FlyEv::MenuOutside) => "outside",
                            Ev::Fly(_, flyout::FlyEv::Key(..)) => "key",
                            Ev::Fly(_, flyout::FlyEv::Char(..)) => "char",
                            Ev::Fly(_, flyout::FlyEv::Tick) => "timer",
                            Ev::Fly(_, flyout::FlyEv::Data) => "data",
                            _ => "other",
                        };
                        let before = app.fly.is_some();
                        app.handle(e);
                        if before && app.fly.is_none() {
                            eprintln!("app list closed on {kind}, foreground={:?}", GetForegroundWindow());
                        }
                    }
                }
            }
        };
        for mode in ["window", "outside", "classic"] {
            app.dock.cfg.launchpad_style = if mode == "classic" { "classic" } else { "window" }.into();
            app.dock.aim_apps();
            for m in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                SendMessageW(hwnd, m, WPARAM(0), LPARAM(0));
                drain(&mut app);
            }
            let panel = app.fly.as_ref().expect("Dock Apps click").hwnd;
            let _ = SetForegroundWindow(panel);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(panel);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, panel, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            eprintln!("opened {mode} panel={panel:?} foreground={:?}", GetForegroundWindow());
            let mut points = vec![];
            for _ in 0..60 {
                let f = app.fly.as_mut().unwrap();
                f.handle(flyout::FlyEv::Data);
                points = f.app_points(mode == "classic");
                if points.len() >= 12 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            assert!(points.len() >= 11, "{} cells", points.len());
            let base = app.dock.cfg.pinned.len();
            let steps = match mode {
                "window" => 12,
                "outside" => 1,
                _ => 1,
            };
            for i in 0..steps {
                let (x, y) = points[i.min(10)];

                let lp = LPARAM((x | (y << 16)) as isize);
                for m in [WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP] {
                    SendMessageW(panel, m, WPARAM(0), lp);
                }
                if mode == "outside" {
                    menu::APP_PROBE.set(3);
                }
                if mode == "window" {
                    if i == 11 {
                        PostMessageW(panel, WM_KEYDOWN, WPARAM(27), LPARAM(0)).unwrap();
                    } else {
                        menu::APP_PROBE.set(if i == 10 { 2 } else { 1 });
                    }
                }
                drain(&mut app);
                if mode == "outside" {
                    assert!(app.fly.is_none());
                    break;
                }
                assert_eq!(
                    app.fly.as_ref().map(|f| f.hwnd),
                    Some(panel),
                    "list was dismissed during {mode} action {i}"
                );
                assert!(IsWindowVisible(panel).as_bool());
                // 非激活的测试桌面没有全局前台。验证真实线程的活动窗口和键盘焦点，
                // 同时保留可交互桌面上的前台窗口断言。
                use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus};
                assert_eq!(GetActiveWindow(), panel, "the list must stay active");
                assert_eq!(GetFocus(), panel, "keyboard focus must return to the list");
                if std::env::var_os("OD_TEST_DESKTOP").is_none() {
                    assert_eq!(GetForegroundWindow(), panel);
                }
                if mode == "window" {
                    assert_eq!(app.dock.cfg.pinned.len(), base + (i + 1).min(10));
                }
            }
            if mode != "outside" {
                SendMessageW(panel, WM_KEYDOWN, WPARAM(27), LPARAM(0));
                drain(&mut app);
            }
            assert!(app.fly.is_none());
            println!("{mode}: pins {}", app.dock.cfg.pinned.len());
        }
        DestroyWindow(hwnd).unwrap();
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop with an extended display"]
fn secondary_toggle_preserves_primary_and_does_not_quit() {
    let displays = display::secondary();
    assert!(!displays.is_empty(), "connect an extended display");
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
    let hwnd = dock::create_window();
    let mut cfg = Config::default();
    cfg.auto_hide = true; // do not reserve work area or alter the running shell in this test
    cfg.hide_taskbar = false;
    cfg.badges = false;
    let mut app = App {
        dock: Dock::new(hwnd, cfg, display::Display::primary()),
        secondary: Vec::new(),
        genie: None,
        bar: None,
        fly: None,
        win: None,
        win_widgets: false,
        fullscreen: false,
        bar_foreground: HWND::default(),
        fs_history: Default::default(),
        bar_away: false,
        explorer_bar: None,
        desktop_pending: false,
        desktop_exposed: false,
        started: [false; 4],
    };
    app.reconcile_displays();
    assert_eq!(app.secondary.len(), displays.len());
    let first = app.secondary[0].hwnd;
    app.reconcile_displays();
    assert_eq!(app.secondary[0].hwnd, first);
    app.dock.cfg.secondary_docks = false;
    app.reconcile_displays();
    assert!(app.secondary.is_empty());
    unsafe {
        assert!(!IsWindow(first).as_bool());
        assert!(IsWindow(hwnd).as_bool());
        assert!(!PeekMessageW(&mut MSG::default(), HWND::default(), WM_QUIT, WM_QUIT, PM_NOREMOVE).as_bool());
        DestroyWindow(hwnd).unwrap();
        windows::Win32::System::Ole::OleUninitialize();
    }
}
