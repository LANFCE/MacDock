fn fixture() -> View {
    let screen = rect(0, 0, 640, 400);
    let windows = (0..2)
        .map(|i| shell::AppWindow {
            hwnd: HWND::default(),
            pid: 0,
            title: format!("Test {i}"),
            exe: None,
            aumid: None,
            window_aumid: None,
            profile_directory: None,
            relaunch: None,
        })
        .collect();
    let cards = (0..2)
        .map(|i| {
            let end = rect(20 + i * 300, 140, 240, 160);
            Card { image: Some(Thumb(0)), still: None, start: end, end }
        })
        .collect();
    View {
        hwnd: HWND::default(),
        screen,
        scale: 1,
        surface: gfx::Surface::new(640, 400).unwrap(),
        wallpaper: None,
        windows,
        cards,
        selected: 0,
        page: 0,
        preview: false,
        cols: 2,
        cap: 2,
        began: Instant::now(),
        moving: false,
        names: Default::default(),
        hover_space: None,
        edit: None,
        exiting: None,
        controls: vec![],
        ids: vec![],
        current: GUID::zeroed(),
        first: 0,
        layout: vec![],
        minis: vec![],
        drag: None,
        ghost: None,
        failed: false,
        discard_release: false,
        layer_failed: false,
    }
}

#[test]
fn failed_host_never_leaves_interactive_overview_or_a_cached_drag_position() {
    let mut v = fixture();
    v.draw();
    assert!(v.layer_failed);
    VIEW.with(|c| c.replace(Some(v)));
    assert!(close_failed_layer());
    assert!(with(|_| ()).is_none());
    assert!(!close_failed_layer());

    let mut ghost = DragPreview { hwnd: HWND::default(), thumb: None, size: (0, 0) };
    assert!(!ghost.place(0, 0, 0, 10));
    assert!(!ghost.place(0, 0, 12, 10));
    assert_eq!(ghost.size, (0, 0));
}

#[test]
fn failed_capture_and_cancellation_do_not_click_desktop_controls_on_release() {
    let mut v = fixture();
    v.controls.push((rect(5, 5, 60, 60), Action::New));
    let card = (160 << 16) | 40;
    let add = (20 << 16) | 20;
    assert!(v.event(WM_LBUTTONDOWN, 1, card).is_none());
    assert!(v.drag.is_none() && v.discard_release);
    assert!(v.event(WM_LBUTTONUP, 0, add).is_none());
    for message in [WM_CANCELMODE, WM_CAPTURECHANGED, WM_MOUSEMOVE] {
        v.drag = Some((0, 40, 160, true));
        assert!(v.event(message, 0, card).is_none());
        assert!(v.drag.is_none() && v.ghost.is_none());
        assert!(v.event(WM_LBUTTONUP, 0, add).is_none());
    }
    v.drag = Some((0, 40, 160, false));
    assert!(v.event(WM_LBUTTONUP, 0, card).is_none());
    assert!(v.drag.is_none());
    assert!(v.event(WM_LBUTTONDOWN, 1, add).is_none());
    assert!(matches!(v.event(WM_LBUTTONUP, 0, add), Some(Action::New)));
}

#[test]
fn failed_overview_preview_repaints_once_and_keeps_live_neighbours() {
    assert!(Thumb::register(HWND::default(), HWND::default()).is_none());
    let mut v = fixture();
    let mut count = 0;
    v.animate_with(|_, _| {
        count += 1;
        count == 2
    });
    assert_eq!(count, 2);
    assert!(v.cards[0].image.is_none() && v.cards[1].image.is_some());
    assert!(v.surface.bytes().iter().any(|&b| b != 0), "fallback panel was not painted");
    v.animate_with(|_, _| {
        count += 1;
        true
    });
    assert_eq!(count, 3, "failed card must not keep submitting");
}

#[test]
fn completed_overview_animation_submits_each_surviving_preview_once() {
    let mut v = fixture();
    v.moving = true;
    v.began = Instant::now() - std::time::Duration::from_secs(1);
    let mut count = 0;
    v.animate_with(|_, _| {
        count += 1;
        true
    });
    assert_eq!(count, 2);
    assert!(!v.moving);
    assert!(v.cards.iter().all(|c| c.image.is_some()));
}

#[test]
#[ignore = "isolated desktop only, own DWM hosts and capture"]
fn preview_hosts_live() {
    crate::platform::require_fixture_desktop();

    struct Host(HWND);
    impl Drop for Host {
        fn drop(&mut self) {
            release_if_owned(self.0);
            // SAFETY: 仅销毁本次测试在同一线程创建的非激活窗口。
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    fn host(x: i32) -> Host {
        unsafe {
            let h = Host(
                CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("Preview fixture"),
                    WS_POPUP,
                    x,
                    50,
                    640,
                    400,
                    HWND::default(),
                    HMENU::default(),
                    GetModuleHandleW(None).unwrap(),
                    None,
                )
                .unwrap(),
            );
            let mut layer = gfx::Surface::new(640, 400).unwrap();
            layer.pixmap().fill(Color::from_rgba8(73, 120, 155, 255));
            assert!(layer.try_present(h.0, x, 50, 255));
            let _ = ShowWindow(h.0, SW_SHOWNOACTIVATE);
            assert!(IsWindowVisible(h.0).as_bool());
            h
        }
    }
    let source = host(80);
    let owner = host(50);
    let mut v = fixture();
    v.hwnd = owner.0;
    for w in &mut v.windows {
        w.hwnd = source.0;
        w.pid = std::process::id();
    }
    for c in &mut v.cards {
        let thumb = Thumb::register(owner.0, source.0).unwrap();
        let size = unsafe { DwmQueryThumbnailSourceSize(thumb.0) }.unwrap();
        assert!(size.cx > 0 && size.cy > 0);
        c.image = Some(thumb);
    }
    v.draw();
    assert!(!v.layer_failed && v.cards.iter().all(|c| c.image.is_some()));

    // 模拟第一格已不可用的零句柄。真实 DWM 拒绝这次更新时，另一格仍显示实时画面。
    v.cards[0].image = Some(Thumb(0));
    v.animate();
    assert!(!v.layer_failed && v.cards[0].image.is_none() && v.cards[1].image.is_some());
    let at = (160 << 16) | 340;
    assert!(try_capture(source.0));
    v.event(WM_LBUTTONDOWN, 1, at);
    assert!(v.drag.is_none() && owns_capture(source.0));
    v.event(WM_CANCELMODE, 0, 0);
    assert!(owns_capture(source.0));
    assert!(release_if_owned(source.0));

    v.event(WM_LBUTTONDOWN, 1, at);
    assert!(v.drag.is_some() && owns_capture(owner.0));
    v.event(WM_CAPTURECHANGED, 0, 0);
    assert!(v.drag.is_some() && owns_capture(owner.0));
    v.event(WM_MOUSEMOVE, 1, at + 40);
    let ghost = v.ghost.as_ref().expect("drag must create a live layer").hwnd;
    assert!(unsafe { IsWindowVisible(ghost) }.as_bool());
    v.event(WM_CANCELMODE, 0, 0);
    assert!(v.drag.is_none() && v.ghost.is_none() && !owns_capture(owner.0));
    assert!(!unsafe { IsWindow(ghost) }.as_bool());
    assert!(v.event(WM_LBUTTONUP, 0, at).is_none());
    assert!(unsafe { IsWindowVisible(source.0) }.as_bool());
}

#[test]
#[ignore = "interactive DWM check, temporary windows only"]
fn overview_live() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let mut handles = vec![];
        let mut surfaces = vec![];
        for i in 0..4 {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Overview test"),
                WS_POPUP,
                100,
                120,
                640,
                360,
                HWND::default(),
                HMENU::default(),
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap();
            let mut sf = gfx::Surface::new(640, 360).unwrap();
            sf.pixmap().fill(Color::from_rgba8(180, 90 + i * 25, 60, 255));
            label(&mut sf.pixmap(), &format!("Preview {}", i + 1), 320, 180, 36, 500);
            sf.present(hwnd, 100 + i as i32 * 120, 120 + i as i32 * 90);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            handles.push(hwnd);
            surfaces.push(sf);
        }
        for pass in 0..3 {
            TEST_WINS.with(|wins| {
                *wins.borrow_mut() = handles
                    .iter()
                    .enumerate()
                    .map(|(i, &hwnd)| shell::AppWindow {
                        hwnd,
                        pid: std::process::id(),
                        title: format!("测试窗口 {}", i + 1),
                        exe: None,
                        aumid: None,
                        window_aumid: None,
                        profile_directory: None,
                        relaunch: None,
                    })
                    .collect()
            });
            open();
            let hwnd = with(|v| {
                assert_eq!(v.cards.len(), 4);
                assert!(v.cards.iter().all(|c| c.image.is_some()));
                v.moving = false;
                v.animate();
                v.hwnd
            })
            .unwrap();
            DwmFlush().unwrap();
            SendMessageW(hwnd, WM_KEYDOWN, WPARAM(39), LPARAM(0));
            assert_eq!(with(|v| v.selected), Some(1));
            SendMessageW(hwnd, WM_KEYDOWN, WPARAM(32), LPARAM(0));
            SendMessageW(hwnd, WM_KEYDOWN, WPARAM(32), LPARAM(1 << 30));
            assert_eq!(with(|v| v.zoom().is_some()), Some(true));
            SendMessageW(hwnd, WM_KEYDOWN, WPARAM(27), LPARAM(0));
            assert_eq!(with(|v| v.preview), Some(false));
            let p = with(|v| v.cards[1].end).unwrap();
            let at = LPARAM((((p.top + 5) << 16) | (p.left + 5)) as isize);
            SendMessageW(hwnd, WM_RBUTTONUP, WPARAM(0), at);
            assert_eq!(with(|v| v.preview), Some(true));
            SendMessageW(hwnd, WM_MOUSEWHEEL, WPARAM(120 << 16), LPARAM(0));
            assert_eq!(with(|v| v.selected), Some(0));
            SendMessageW(hwnd, WM_RBUTTONUP, WPARAM(0), at);
            assert_eq!(with(|v| v.preview), Some(false));
            if pass == 0 {
                DwmFlush().unwrap();
                let r = with(|v| v.screen).unwrap();
                let img = crate::genie::grab(r, 940).unwrap();
                let path = format!(r"{}/target/overview.png", env!("CARGO_MANIFEST_DIR"));
                assert!(gfx::save_png(&path, img.width(), img.height(), img.data()));
            }
            SendMessageW(hwnd, WM_KEYDOWN, WPARAM(27), LPARAM(0));
            if awake() {
                with(|v| v.began = Instant::now() - std::time::Duration::from_millis(300));
                frame();
            }
            assert!(!IsWindow(hwnd).as_bool());
            assert!(with(|_| ()).is_none());
        }
        for h in handles {
            let _ = DestroyWindow(h);
        }
    }
}
#[test]
#[ignore = "creates and removes one private test desktop"]
fn spaces_drop_live() {
    unsafe {
        let _ =
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let s = Spaces::read().unwrap();
        let pid = std::env::var("DOCK_PROBE_PID").unwrap().parse::<u32>().unwrap();
        let h = FindWindowW(None, w!("MacDock isolated desktop probe 19A")).unwrap();
        assert_eq!(shell::window_pid(h), pid);
        assert!(IsWindowVisible(h).as_bool());
        assert_eq!(s.of(h), Some(s.current));
        let dest = s.create().unwrap();
        assert!(!s.ids().contains(&dest));
        struct Cleanup(GUID, GUID);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                close();
                println!("cleanup {:?} {:?}", self.0, Spaces::cleanup(self.0, self.1));
            }
        }
        let _guard = Cleanup(dest, s.current);
        let extra = Spaces::read().unwrap();
        assert!(extra.rename(dest, "临时验证"));
        assert_eq!(extra.names().get(&dest).map(String::as_str), Some("临时验证"));
        assert!(extra.reorder(dest, 0));
        assert_eq!(Spaces::read().unwrap().ids()[0], dest);
        TEST_WINS.with(|wins| {
            wins.borrow_mut().push(shell::AppWindow {
                hwnd: h,
                pid,
                title: "测试窗口".into(),
                exe: None,
                aumid: None,
                window_aumid: None,
                profile_directory: None,
                relaunch: None,
            })
        });
        open();
        let (hwnd, src, dst) = with(|v| {
            v.moving = false;
            v.draw();
            if !v.controls.iter().any(|(_, a)| matches!(a,Action::Space(i) if v.ids[*i]==dest)) {
                v.scroll(1);
            }
            let r = v.controls.iter().find(|(_, a)| matches!(a,Action::Space(i) if v.ids[*i]==dest)).unwrap().0;
            (v.hwnd, v.cards[0].end, r)
        })
        .unwrap();
        let pos = |r: RECT| LPARAM((((r.top + r.bottom) / 2) << 16 | ((r.left + r.right) / 2)) as isize);
        SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), pos(src));
        SendMessageW(hwnd, WM_MOUSEMOVE, WPARAM(1), pos(dst));
        assert_eq!(with(|v| v.ghost.is_some()), Some(true));
        SendMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), pos(dst));
        DwmFlush().unwrap();
        assert_eq!(s.of(h), Some(dest));
        assert_eq!(with(|v| v.cards.is_empty() && v.minis.iter().any(|m| m.0 == dest && m.2.is_some())), Some(true));
        assert!(shell::Shell::overview_windows(true).iter().any(|w| w.hwnd == h));
        assert_eq!(Spaces::read().unwrap().current, s.current);
        close();
        assert_eq!(shell::window_pid(h), pid);
        SendMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        for _ in 0..40 {
            if !IsWindow(h).as_bool() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
}
use super::*;
#[test]
#[ignore = "requires two monitors"]
fn move_probe_to_second_monitor() {
    unsafe {
        let a = crate::display::Display::primary().rect;
        let b = crate::display::secondary()[0].rect;
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Monitor test"),
            WS_POPUP,
            a.left + 10,
            a.top + 20,
            400,
            240,
            HWND::default(),
            HMENU::default(),
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let point = POINT { x: (b.left + b.right) / 2, y: (b.top + b.bottom) / 2 };
        assert!(!move_monitor(h, 0, point, a));
        assert!(move_monitor(h, std::process::id(), point, a));
        let mut r = RECT::default();
        GetWindowRect(h, &mut r).unwrap();
        assert!(inside(b, r.left, r.top));
        let mut ghost = DragPreview::new(h, std::process::id()).unwrap();
        let handle = ghost.hwnd;
        assert!(ghost.follow(POINT { x: a.left + 80, y: a.top + 80 }, r));
        assert!(ghost.follow(point, r));
        let mut preview = RECT::default();
        GetWindowRect(handle, &mut preview).unwrap();
        assert!(inside(b, preview.left, preview.top));
        drop(ghost);
        assert!(!IsWindow(handle).as_bool());
        let _ = DestroyWindow(h);
    }
}
#[test]
fn overview_cards_fit_monitors() {
    for (w, h, u) in [(1920, 1080, 1), (1600, 2560, 2), (1280, 720, 1), (3840, 2160, 2)] {
        for n in 1..=12 {
            let (_, cards) = grid(w, h, n, u);
            for (i, &cell) in cards.iter().enumerate() {
                let r = fit(cell, 1920, 1080);
                assert!(r.left >= 0 && r.top >= 0 && r.right <= w && r.bottom <= h);
                for b in &cards[..i] {
                    assert!(
                        cell.left >= b.right || cell.right <= b.left || cell.top >= b.bottom || cell.bottom <= b.top
                    );
                }
            }
        }
    }
}
