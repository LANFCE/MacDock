//! 快捷应用轮盘单元测试与隔离窗口/原生渲染探针。

use super::*;
#[test]
fn wheel_action_labels() {
    assert_eq!(action_label(0, 0, false), tr("Launch app", "启动应用"));
    assert_eq!(action_label(1, 0, true), tr("Switch window", "切换窗口"));
    assert!(action_label(3, 1, true).starts_with("2 / 3 "));
    assert!(action_label(2, 4, true).starts_with("2 / 2 "));
    assert_eq!(action_label(0, 0, true), tr("Window closed", "窗口已关闭"));
}
#[test]
fn fast_release_coordinates_and_taps() {
    let p = POINT { x: -75000, y: 81000 };
    let q = unpack(pack(p));
    assert_eq!((p.x, p.y), (q.x, q.y));
    assert!(is_tap(true, p, p, u32::MAX - 20, 40));
    assert!(!is_tap(false, p, p, 20, 65));
    assert!(!is_tap(true, p, p, 0, 166));
    for i in 0..8 {
        let a = i as f32 * FRAC_PI_4;
        let end = unpack(pack(POINT { x: p.x + (80. * a.sin()) as i32, y: p.y - (80. * a.cos()) as i32 }));
        assert!(!is_tap(true, p, end, 1, 30));
        assert_eq!(direction((end.x - p.x) as f32, (end.y - p.y) as f32, None), Some(i));
        assert_eq!(direction(0., 0., Some(i)), None);
    }
    let mut prefs = Prefs::read(json!({"trigger":5}));
    assert!(!prefs.tap);
    prefs.tap = true;
    assert!(Prefs::read(prefs.json()).tap);
}
#[test]
fn high_resolution_scroll() {
    let mut rem = 0;
    for _ in 0..3 {
        assert_eq!(step(0, &mut rem, 30, 3), 0);
    }
    assert_eq!(step(0, &mut rem, 30, 3), 2);
    assert_eq!(step(2, &mut rem, -120, 3), 0);
    assert_eq!(step(0, &mut rem, -240, 3), 2);
    assert_eq!(step(1, &mut rem, 120, 0), 0);
}
#[test]
fn angular_and_radial_hysteresis() {
    for i in 0..8 {
        let a = i as f32 * FRAC_PI_4;
        let (x, y) = a.sin_cos();
        assert_eq!(direction(x * 60., -y * 60., None), Some(i));
        assert_eq!(direction(x * 22., -y * 22., None), None);
        assert_eq!(direction(x * 22., -y * 22., Some(i)), Some(i));
        assert_eq!(direction(x * 15., -y * 15., Some(i)), None);
        for delta in [0.39, 0.40, 0.42] {
            let (x, y) = (a + delta).sin_cos();
            assert_eq!(direction(x * 70., -y * 70., Some(i)), Some(i));
        }
        let (x, y) = (a + 0.51).sin_cos();
        assert_eq!(direction(x * 70., -y * 70., Some(i)), Some((i + 1) % 8));
    }
}
#[test]
fn negative_monitors_edges_and_dpi() {
    for (left, top, width, height) in
        [(-1920, -640, 1920, 1080), (0, 0, 2560, 1440), (2560, -900, 1080, 1920), (-240, 0, 240, 320)]
    {
        let r = RECT { left, top, right: left + width, bottom: top + height };
        for dpi in [96, 120, 144, 192, 288] {
            for x in [left, left + width / 2, r.right - 1] {
                for y in [top, top + height / 2, r.bottom - 1] {
                    let pos = Layout::fit(POINT { x, y }, r, dpi).unwrap();
                    assert!(
                        pos.x >= left
                            && pos.y >= top
                            && pos.x + pos.size as i32 <= r.right
                            && pos.y + pos.size as i32 <= r.bottom
                    );
                    assert_eq!(direction(0., -40., None), Some(0));
                }
            }
        }
    }
}
#[test]
fn fixed_pins_swap_and_clear() {
    let mut p = Prefs::default();
    assert_eq!(p.trigger, 0);
    let list = [r"C:\a.exe".into(), r"C:\b.exe".into(), "macdock:apps".into()];
    p.seed(&list);
    assign(p.seed(&[]), 1, list[0].clone());
    assert_eq!(p.seed(&[])[0], list[1]);
    assign(p.seed(&[]), 0, String::new());
    assert!(p.seed(&list)[0].is_empty());
    assert_eq!(p.seed(&list)[1], list[0]);
    assert_eq!(Prefs::read(p.json()), p);
    let invalid = Prefs::read(json!({"trigger":256,"apps":["http://bad.exe","file.bat"]}));
    assert_eq!(invalid.trigger, 0);
    assert!(invalid.slots.unwrap().iter().all(String::is_empty));
}
#[test]
#[ignore = "native minimize/restore of a disposable owned test window"]
fn quick_window_cycle() {
    unsafe {
        let original = GetForegroundWindow();
        let inst = GetModuleHandleW(None).unwrap();
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Quick Switcher test"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            inst,
            None,
        )
        .unwrap();
        let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
        assert!(IsIconic(h).as_bool());
        // Exercise fast release without showing a ring, moving the pointer,
        // or launching a real app. Use a single deliberately mapped test slot.
        let mut wheel = Wheel::new(1, vec![], [None; 8]).unwrap();
        let rect = crate::display::Display::primary().rect;
        let origin = POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
        let east = POINT { x: origin.x + 150, y: origin.y };
        wheel.side = Some(0);
        let start = Instant::now();
        for msg in [CANCEL, TAP, RAW_END] {
            wheel.event(BEGIN, pack(origin));
            let g = wheel.gesture.as_mut().unwrap();
            assert!(g.glass.is_none());
            g.browse.windows[2] = vec![(h, std::process::id())];
            g.running[2] = true;
            wheel.indices[2] = Some(0);
            if msg == CANCEL {
                wheel.event(CANCEL, 0);
                wheel.event(RAW_END, pack(east));
            } else {
                wheel.event(msg, pack(if msg == TAP { origin } else { east }));
            }
            wheel.indices[2] = None;
            assert!(wheel.gesture.is_none());
            if msg != RAW_END {
                assert!(IsIconic(h).as_bool());
            }
        }
        println!("3 fast gestures ms={:.2}", start.elapsed().as_secs_f64() * 1000.);
        // Keep the multi-window scroll path independent of physical cursor input.
        let second = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Wheel second"),
            WS_POPUP,
            0,
            0,
            160,
            90,
            None,
            None,
            inst,
            None,
        )
        .unwrap();
        let _ = ShowWindow(second, SW_SHOWMINNOACTIVE);
        wheel.event(BEGIN, pack(origin));
        let g = wheel.gesture.as_mut().unwrap();
        let pid = std::process::id();
        g.selected = Some(2);
        g.browse.windows[2] = vec![(h, pid), (second, pid)];
        g.browse.shown = true;
        wheel.event(SCROLL, (-120i16) as usize);
        let g = wheel.gesture.as_ref().expect("a queued scroll must retain the highlighted app without a pointer");
        assert_eq!(g.targets[2], Some((second, pid)));
        assert!(g.browse.preview.is_some());
        DestroyWindow(second).unwrap();
        wheel.event(SCROLL, 120);
        assert_eq!(wheel.gesture.as_ref().unwrap().targets[2], Some((h, pid)));
        wheel.event(CANCEL, 0);
        assert_eq!(SCROLL_OWNER.load(Ordering::Relaxed), 0);
        // 使用本进程的模拟侧键，不移动真实指针，不切换到外部应用。
        for (trigger, msg, locked) in [(5, RAW_END, false), (7, RAW_END, true), (8, TAP, true)] {
            wheel.trigger = trigger;
            // 轻按返回在纯逻辑测，隔离测试不激活真实的上一窗口。
            wheel.event(BEGIN, pack(origin));
            let g = wheel.gesture.as_mut().unwrap();
            g.browse.shown = true;
            wheel.event(msg, pack(POINT { x: origin.x + 1, ..origin }));
            assert_eq!(wheel.gesture.as_ref().is_some_and(|g| g.browse.pinned), locked);
            if locked {
                let mut data = MSLLHOOKSTRUCT { pt: origin, flags: LLMHF_INJECTED, ..Default::default() };
                let hook = |msg, data: &MSLLHOOKSTRUCT| {
                    click_pick::intercept(wheel.h.0 as isize, 1, msg, LPARAM(data as *const _ as isize))
                };
                assert!(!hook(WM_LBUTTONDOWN, &data));
                data.flags = 0;
                assert!(hook(WM_LBUTTONDOWN, &data));
                assert!(!hook(WM_RBUTTONUP, &data));
                assert!(hook(WM_LBUTTONUP, &data));
                assert!(!hook(WM_LBUTTONUP, &data));
                let mut pick = MSG::default();
                assert!(PeekMessageW(&mut pick, wheel.h, PICK, PICK, PM_REMOVE).as_bool());
                wheel.event(PICK, pick.wParam.0);
                assert!(wheel.gesture.is_none());
            }
            wheel.event(CANCEL, 0);
        }
        wheel.side = None;
        drop(wheel);
        let mut m = MSG::default();
        for _ in 0..25 {
            while PeekMessageW(&mut m, h, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            if !IsIconic(h).as_bool() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        let restored = valid_window(h, std::process::id()) && !IsIconic(h).as_bool();
        let overlay = Wheel::new(1, vec![], [None; 8]).unwrap();
        let pos = Layout::at(POINT { x: 500, y: 500 }).unwrap();
        for _ in 0..20 {
            let thumb = Preview::show(overlay.h, (h, std::process::id()), pos).expect("DWM preview");
            let id = thumb.0;
            drop(thumb);
            assert!(windows::Win32::Graphics::Dwm::DwmQueryThumbnailSourceSize(id).is_err());
        }
        if GetForegroundWindow() == h {
            let _ = SetForegroundWindow(original);
        }
        DestroyWindow(h).unwrap();
        assert!(restored);
        assert!(!valid_window(h, std::process::id()));
        assert!(Preview::show(overlay.h, (h, std::process::id()), pos).is_none());
    }
}
#[test]
fn no_reserved_bindings() {
    for k in 1..5 {
        let (mods, vk) = binding(k);
        assert_ne!(vk, VK_TAB.0 as u32);
        assert_ne!(vk, VK_F3.0 as u32);
        assert!(![b'N' as u32, b'L' as u32].contains(&vk));
        if vk == 32 {
            assert_ne!(mods, MOD_ALT | MOD_NOREPEAT);
        }
    }
}
fn stats(label: &str) {
    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(p: isize, c: *mut usize, len: u32) -> i32;
    }
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let mut mem = [0usize; 11];
        let size = std::mem::size_of_val(&mem) as u32;
        let p = GetCurrentProcess();
        assert_ne!(GetProcessMemoryInfo(p.0 as isize, mem.as_mut_ptr(), size), 0);
        let (mut a, mut b, mut k, mut u) = Default::default();
        GetProcessTimes(p, &mut a, &mut b, &mut k, &mut u).unwrap();
        let cpu = |f: windows::Win32::Foundation::FILETIME| ((f.dwHighDateTime as u64) << 32) + f.dwLowDateTime as u64;
        println!(
            "{label}: WS={:.2}MiB private={:.2}MiB cpu={:.3}ms",
            mem[2] as f64 / 1048576.,
            mem[9] as f64 / 1048576.,
            (cpu(k) + cpu(u)) as f64 / 10000.
        );
    }
}
#[test]
#[ignore = "read-only native rendering and hotkey registration on an interactive Windows desktop"]
fn quick_probe() {
    unsafe {
        use windows::Win32::System::Com::*;
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        crate::i18n::set("zh-CN");
        gfx::load_fonts();
        let mut cfg = crate::config::Config::default();
        if let Ok(s) =
            std::fs::read_to_string(format!(r"{}\MacDock-Preview-V2\config.json", std::env::var("APPDATA").unwrap()))
        {
            if let Ok(v) = serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')) {
                if let Some(a) = v["Pinned"].as_array() {
                    cfg.pinned = a.iter().filter_map(|v| v.as_str().map(String::from)).collect();
                }
            }
        }
        let mut dock = Dock::new(HWND::default(), cfg, crate::display::Display::primary());
        let mut prefs = Prefs::default();
        prefs.trigger = 1;
        prefs.seed(&dock.cfg.pinned);
        stats("cold");
        for s in prefs.seed(&dock.cfg.pinned).iter().filter(|s| !s.is_empty()) {
            let item = dock.pinned_item(s);
            dock.items.push(item);
        }
        stats("warm");
        let start = Instant::now();
        assert!(install(&mut dock, &prefs));
        println!("prepare_ms={:.2} pid={}", start.elapsed().as_secs_f64() * 1000., std::process::id());
        assert!(Wheel::new(1, vec![], [None; 8]).is_none());
        stats("idle-start");
        std::thread::sleep(std::time::Duration::from_millis(2500));
        stats("idle-end");
        STATE.with(|st| {
            let mut st = st.borrow_mut();
            let q = st.as_mut().unwrap();
            assert!(q.gesture.is_none());
            let at = Instant::now();
            let running = q.snapshot().map(|e| e.is_some());
            println!(
                "slots={} icons={} snapshot_ms={:.2}",
                q.pins.len(),
                q.pins.iter().filter(|p| p.icon.is_some()).count(),
                at.elapsed().as_secs_f64() * 1000.
            );
            let m = crate::display::Display::primary().rect;
            let center = POINT { x: (m.left + m.right) / 2, y: (m.top + m.bottom) / 2 };
            for i in 0..6 {
                let t = Instant::now();
                let mut gesture = q.begin(center, GetForegroundWindow()).unwrap();
                gesture.paint(&q.pins, &q.indices, q.h, Instant::now());
                println!("gesture{} ms={:.2}", i, t.elapsed().as_secs_f64() * 1000.);
                if i == 0 {
                    stats("held");
                }
                q.gesture = Some(gesture);
                q.event(CANCEL, 0);
                q.event(END, 0);
                assert!(q.gesture.is_none());
            }
            stats("released");
            let n = 462;
            let pos = Layout { x: 0, y: 0, size: n, s: 1.5 };
            let now = Instant::now();
            let mut g = Gesture {
                pos,
                origin: pos.center(),
                source: HWND::default(),
                start: now,
                fade: None,
                selected: None,
                last: now,
                weights: [0.; 8],
                glass: backdrop(pos, false),
                browse: Default::default(),
                surface: gfx::Surface::new(n, n).unwrap(),
                labels: Default::default(),
                running,
                targets: [None; 8],
                hook: HHOOK::default(),
            };
            let render = Instant::now();
            for i in 0..48 {
                g.selected = Some((i / 6) % 8);
                let a = g.selected.unwrap() as f32 * FRAC_PI_4;
                g.browse.light = (a.sin(), -a.cos());
                g.browse.detail = None;
                g.paint(&q.pins, &q.indices, q.h, now + std::time::Duration::from_millis(16 * i as u64 + 120));
                if i == 17 {
                    assert!(gfx::save_png("target/quick-ring.png", n, n, g.surface.bytes()));
                }
            }
            println!("48_frames_ms={:.2}", render.elapsed().as_secs_f64() * 1000.);
            for (name, count) in [("launch", 0), ("switch", 1), ("multiple", 3), ("cancel", 0)] {
                g.selected = (name != "cancel").then_some(2);
                g.browse.light = if g.selected.is_some() { (1., 0.) } else { (0., 0.) };
                g.browse.detail = None;
                g.browse.windows[2] = vec![(HWND::default(), 0); count];
                g.running[2] = count > 0;
                g.browse.index = usize::from(count > 1);
                g.paint(
                    &q.pins,
                    &q.indices,
                    q.h,
                    now + std::time::Duration::from_millis(
                        1000 + count as u64 * 200 + if name == "cancel" { 1000 } else { 0 },
                    ),
                );
                assert!(gfx::save_png(&format!("target/quick-{name}.png"), n, n, g.surface.bytes()));
            }
            q.gesture = Some(g);
            q.event(CANCEL, 0);
            q.event(END, 0);
            assert!(q.gesture.is_none());
            assert!(!IsWindowVisible(q.h).as_bool());
            assert!(!valid_window(q.h, 0));
        });
        stop();
        stats("disabled");
        let tmp = Wheel::new(1, vec![], [None; 8]).unwrap();
        let handle = tmp.h;
        drop(tmp);
        assert!(!valid_window(handle, std::process::id()));
    }
}
