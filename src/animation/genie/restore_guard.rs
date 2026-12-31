use super::*;

#[test]
#[ignore = "isolated Win32 windows, no system preferences changed"]
fn stale_restore_live() {
    unsafe {
        let mut g = Genie::new();
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Queued intent"),
            WS_OVERLAPPEDWINDOW,
            90,
            70,
            320,
            240,
            None,
            None,
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let _ = ShowWindow(h, SW_MAXIMIZE);
        let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
        let pid = shell::window_pid(h);
        let before = shell::FOCUS_CALLS.load(Ordering::Relaxed);
        let stale = pid.wrapping_add(1);
        let icon = R { x: 270., y: 490., w: 40., h: 40. };
        g.minimizes.push_back(WaitingMinimize {
            h,
            pid: stale,
            icon,
            pour: Pour::Down,
            dock: true,
            at: Instant::now(),
            group: Vec::new(),
        });
        g.restores.push_back(WaitingRestore {
            wins: vec![(h, stale)],
            icon,
            pour: Pour::Down,
            focus: shell::FocusRequest::claim(),
        });
        assert!(!g.reverse_click(&[h]), "a recycled handle is not a second click");
        assert_eq!((g.minimizes.len(), g.restores.len()), (1, 1));
        g.minimizes.clear();
        g.restores.clear();
        Then::Restore(vec![(h, pid.wrapping_add(1))], shell::FocusRequest::claim()).run();
        assert!(IsIconic(h).as_bool());
        let icon = R { x: 270., y: 490., w: 40., h: 40. };
        g.store(h.0 as isize, Pixmap::new(320, 240).unwrap(), R { x: 90., y: 70., w: 320., h: 240. });
        // 模拟同一 HWND 被另一进程复用。旧图不能出现在预热、最小化或恢复路径。
        let key = h.0 as isize;
        assert!(g.snapshot(key).is_some());
        let old = g.snaps.get_mut(&key).unwrap();
        let rect = old.rect;
        old.pid = pid.wrapping_add(1);
        assert!(g.snapshot(key).is_none());
        assert!(g.take_snapshot(key).is_none());
        assert!(g.snaps.is_empty());
        g.store_for(key, pid.wrapping_add(1), Pixmap::new(32, 24).unwrap(), rect);
        assert!(g.snaps.is_empty(), "stale capture must never enter the cache");
        g.store(h.0 as isize, Pixmap::new(320, 240).unwrap(), rect);
        g.restore(h, vec![h], icon, Pour::Down);
        assert!(g.anim.as_ref().is_some_and(|a| a.finished.is_none()));
        let newest = shell::FocusRequest::claim();
        g.reset_overlay();
        let start = Instant::now();
        while start.elapsed().as_millis() < 500 {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = DispatchMessageW(&msg);
            }
            if !IsIconic(h).as_bool() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!IsIconic(h).as_bool() && IsZoomed(h).as_bool());
        assert!(newest.current() && !g.busy());
        assert_eq!(before, shell::FOCUS_CALLS.load(Ordering::Relaxed));
        DestroyWindow(h).unwrap();
        DestroyWindow(g.hwnd).unwrap();
    }
}

#[test]
#[ignore = "isolated Windows desktop, fixture windows only"]
fn external_restore_handoff_live() {
    crate::platform::require_fixture_desktop();
    // 只操作本线程创建的测试窗口。触发前台回调前，先由应用自行完成恢复。
    unsafe {
        let mut g = Genie::new();
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Restore handoff"),
            WS_OVERLAPPEDWINDOW,
            90,
            70,
            320,
            240,
            None,
            None,
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
        let key = h.0 as isize;
        let win = R { x: 90., y: 70., w: 320., h: 240. };
        let icon = R { x: 270., y: 490., w: 40., h: 40. };
        let calls = shell::FOCUS_CALLS.load(Ordering::Relaxed);
        g.store(key, Pixmap::new(320, 240).unwrap(), win);
        g.restore(h, vec![h], icon, Pour::Down);
        assert!(g.anim.is_some());
        g.on_foreground_or_moved(h);
        assert!(g.anim.is_some(), "stale notice cancelled a real restore");
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        g.on_foreground_or_moved(h);
        assert!(g.anim.is_none(), "real window and Genie preview would remain visible together");
        assert!(!IsWindowVisible(g.overlay()).as_bool());
        assert_eq!(shell::FOCUS_CALLS.load(Ordering::Relaxed), calls);
        assert!(!IsIconic(h).as_bool());
        assert!(g.snapshot(key).is_some());

        // 成组恢复中第一个窗口先出现，第二个仍要回到原位，不得覆盖更新的焦点选择。
        let other = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Peer"),
            WS_OVERLAPPEDWINDOW,
            460,
            70,
            320,
            240,
            None,
            None,
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let _ = ShowWindow(other, SW_SHOWMINNOACTIVE);
        let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
        g.store(other.0 as isize, Pixmap::new(320, 240).unwrap(), R { x: 460., ..win });
        g.restore(h, vec![h, other], icon, Pour::Down);
        assert_eq!(g.anim.as_ref().unwrap().items.len(), 2);
        let latest = shell::FocusRequest::claim();
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        g.on_foreground_or_moved(h);
        let start = Instant::now();
        while IsIconic(other).as_bool() && start.elapsed() < Duration::from_secs(1) {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!IsIconic(other).as_bool() && latest.current() && g.anim.is_none());
        assert_eq!(shell::FOCUS_CALLS.load(Ordering::Relaxed), calls);
        g.reset_overlay();
        DestroyWindow(other).unwrap();
        DestroyWindow(h).unwrap();
        DestroyWindow(g.hwnd).unwrap();
    }
}

#[test]
#[ignore = "interactive Windows desktop"]
fn mixed_placement() {
    fn flush() {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = DispatchMessageW(&msg);
            }
        }
    }
    unsafe {
        let [a, b] = [80, 470].map(|x| {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Placement test"),
                WS_OVERLAPPEDWINDOW,
                x,
                120,
                340,
                240,
                HWND::default(),
                HMENU::default(),
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap()
        });
        let _ = ShowWindow(a, SW_MAXIMIZE);
        let _ = ShowWindow(b, SW_SHOW);
        let _ = ShowWindow(b, SW_MINIMIZE);
        let _ = ShowWindow(a, SW_MINIMIZE);
        assert!(IsIconic(a).as_bool() && IsIconic(b).as_bool());
        shell::take_restore_counts();
        restore_all(a, &[a, b, a]);
        flush();
        let counts = shell::take_restore_counts();
        assert!(IsZoomed(a).as_bool(), "calls, commands: {counts:?}");
        assert!(!IsIconic(b).as_bool() && !IsZoomed(b).as_bool());
        let _ = ShowWindow(a, SW_RESTORE);
        let mut before = RECT::default();
        GetWindowRect(a, &mut before).unwrap();
        let _ = ShowWindow(b, SW_MINIMIZE);
        restore_all(a, &[b]);
        flush();
        assert_eq!(shell::take_restore_counts(), (2, 1));
        assert!(!IsIconic(b).as_bool());
        let _ = ShowWindow(a, SW_MINIMIZE);
        restore_all(a, &[a]);
        flush();
        let mut after = RECT::default();
        GetWindowRect(a, &mut after).unwrap();
        assert_eq!(before, after);
        for h in [a, b] {
            let _ = DestroyWindow(h);
        }
        assert_eq!(counts, (2, 2));
    }
}
