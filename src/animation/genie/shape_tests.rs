use super::*;

#[test]
fn reclaim_device_after_inactivity_even_while_typing() {
    let recent = Duration::from_secs(8);
    assert!(!device_expired(0, recent, DEVICE_KEEP));
    assert!(!device_expired(0, DEVICE_KEEP, recent));
    assert!(device_expired(0, DEVICE_KEEP, DEVICE_KEEP));
    assert!(!device_expired(DEVICE_IDLE_MS - 1, recent, recent));
    assert!(device_expired(DEVICE_IDLE_MS, recent, recent));
}

#[test]
fn tight_overlay_contains_every_mesh_row() {
    let win = R { x: -1820., y: -34., w: 1442., h: 901. };
    for margin in [0., 34., 51., 68., 102., 136.] {
        for (pour, x, y) in [(Pour::Down, -900., 990.), (Pour::Left, -1920., 200.), (Pour::Right, -52., 300.)] {
            let icon = R { x, y, w: 48., h: 48. };
            let area = frame_bounds(icon, win, margin).grow(2.);
            for step in 0..=100 {
                for (l, r, t) in shape_toward(win.grow(margin), icon, step as f64 / 100., pour) {
                    if pour == Pour::Down {
                        assert!(l >= area.x && r <= area.right() && t >= area.y && t <= area.bottom());
                    } else {
                        assert!(l >= area.y && r <= area.bottom() && t >= area.x && t <= area.right());
                    }
                }
            }
        }
    }
}

#[test]
#[ignore]
fn hidden_peak_probe() {
    #[link(name = "psapi")]
    unsafe extern "system" {
        fn GetProcessMemoryInfo(h: isize, buf: *mut usize, size: u32) -> i32;
    }
    fn sample(stage: &str) {
        let mut m = [0usize; 10]; // x64 PROCESS_MEMORY_COUNTERS_EX
        assert_ne!(unsafe { GetProcessMemoryInfo(-1, m.as_mut_ptr(), 80) }, 0);
        println!(
            "{stage} WS {:.2} peak {:.2} private {:.2}",
            m[2] as f64 / 1048576.,
            m[1] as f64 / 1048576.,
            m[9] as f64 / 1048576.
        );
    }
    sample("base");
    let mut pix = Pixmap::new(1920, 978).unwrap();
    pix.fill(tiny_skia::Color::WHITE);
    let img = Arc::new(pix);
    let win = R { x: 0., y: 0., w: 1920., h: 978. };
    let icon = R { x: 1200., y: 1000., w: 50., h: 50. };
    sample("snapshot");
    let mut g = Gpu::new().unwrap();
    sample("device");
    for _ in 0..2 {
        let area = if std::env::var_os("MACDOCK_PROBE_OLD_BOUNDS").is_some() {
            win.union(&icon).grow(MARGIN_MAX)
        } else {
            frame_bounds(icon, win, 0.).grow(2.)
        };
        g.set_area(area.x as i32, area.y as i32, area.w as u32 + 2, area.h as u32 + 2).unwrap();
        sample("buffers");
        for i in 0..45 {
            g.draw(&img, &shape(win, icon, i as f64 / 45.), (area.x, area.y), 1.).unwrap();
        }
        sample("draw");
        g.release_texture();
        g.release_buffers();
        sample("hidden");
    }
    drop(g);
    drop(img);
    crate::gfx::release_idle_device();
    std::thread::sleep(Duration::from_millis(300));
    sample("idle");
}

#[test]
#[ignore = "isolated test window and compositor"]
fn minimize_cover_live() {
    unsafe {
        let mut g = Genie::new();
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Minimize probe"),
            WS_OVERLAPPEDWINDOW,
            120,
            120,
            320,
            220,
            HWND::default(),
            HMENU::default(),
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let key = h.0 as isize;
        let mut probe = RECT::default();
        GetWindowRect(h, &mut probe).unwrap();
        let (frame, shown) = screen_frame(probe, SNAP_W, Some((h, g.hwnd))).unwrap();
        assert!(shown && frame.data().chunks_exact(4).all(|p| p[3] == 255));
        g.handle(GenieEv::Display);
        assert!(!IsWindowVisible(g.hwnd).as_bool() && g.gpu.is_none());
        let mut off = RECT::default();
        GetWindowRect(g.hwnd, &mut off).unwrap();
        assert_eq!((off.right - off.left, off.bottom - off.top), (1, 1));
        let full = print_scaled(h, probe, 320).unwrap();
        assert_eq!((full.width(), full.height()), (320, 220));
        assert!(full.data().chunks_exact(4).all(|p| p[3] == 255));
        let small = print_scaled(h, probe, 160).unwrap();
        assert_eq!((small.width(), small.height()), (160, 110));
        assert!(small.data().chunks_exact(4).all(|p| p[3] == 255));
        let win = R { x: 120., y: 120., w: 320., h: 220. };
        let icon = R { x: 320., y: 540., w: 44., h: 44. };
        g.capture_id = 42;
        g.capture_pid = std::process::id();
        g.capture_at = Instant::now();
        g.capture = Some((key, win, Arc::new(Mutex::new(Some(full)))));
        g.handle(GenieEv::Captured(41));
        assert!(g.take_ready(key, 0).is_none());
        assert!(g.take_ready(key + 1, g.capture_pid).is_none());
        assert!(g.take_ready(key, g.capture_pid).is_some());
        assert!(g.take_ready(key, g.capture_pid).is_none());
        g.defer_gpu_retry();
        assert!(g.retry_gpu_at.is_some());
        g.handle(GenieEv::Display);
        assert!(g.retry_gpu_at.is_none());
        let mut img = Pixmap::new(320, 220).unwrap();
        img.fill(tiny_skia::Color::from_rgba8(78, 138, 202, 255));
        g.store(key, img, win);
        let img = g.snaps[&key].img.clone();
        let flush = || windows::Win32::Graphics::Dwm::DwmFlush().unwrap();
        for event in [GenieEv::Up(key, false), GenieEv::Timer(TIMER_DISARM)] {
            assert!(g.cover(&img, win));
            g.armed = Some((key, img.clone(), win));
            g.handle(event);
            assert!(!IsWindowVisible(g.hwnd).as_bool() && g.armed.is_none());
        }
        g.minimize_from_dock(h, vec![h], icon, Pour::Down);
        g.frame();
        flush();
        assert!(IsWindowVisible(g.overlay()).as_bool() && !IsIconic(h).as_bool());
        assert!(g.reverse_click(&[h]) && !g.busy() && !IsIconic(h).as_bool());
        g.gpu = None;
        g.gpu_tried = false;
        assert!(g.cover(&img, win));
        g.armed = Some((key, img.clone(), win));
        g.handle(GenieEv::Up(key, true));
        g.handle(GenieEv::Timer(TIMER_DISARM));
        assert!(g.armed.is_some());
        let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
        flush();
        let sample = || {
            let dc = GetDC(HWND::default());
            let p = GetPixel(dc, 245, 210).0;
            ReleaseDC(HWND::default(), dc);
            eprintln!("cover pixel {p:x}");
            assert!((p & 255).abs_diff(202) < 12 && ((p >> 8) & 255).abs_diff(138) < 12);
        };
        sample();
        g.on_minimize_start(h, icon, Pour::Down);
        assert!(g.busy());
        for _ in 0..2 {
            g.frame();
            flush();
            sample();
        }
        assert!(g.gpu.is_none() || !IsWindowVisible(g.hwnd).as_bool());
        // Another title-bar minimize can arrive during the restore fade.
        let a = g.anim.as_mut().unwrap();
        a.restore = true;
        a.finished = Some(Instant::now());
        g.snaps.clear();
        g.on_minimize_start(h, icon, Pour::Down);
        assert!(g.anim.as_ref().is_some_and(|a| !a.restore && a.finished.is_none()));
        assert!(g.snaps.contains_key(&key));
        g.handle(GenieEv::Display);
        g.handle(GenieEv::Display);
        assert!(!g.busy() && g.gpu.is_none() && !g.gpu_tried && g.surface.is_none());
        let _ = DestroyWindow(h);
        let _ = DestroyWindow(g.hwnd);
    }
}

#[test]
#[ignore = "requires a composited desktop and synthetic test surfaces"]
fn dock_handoff_live() {
    // 两个无焦点色块模拟应用及其下层。只读测试色块中心一点的分类，
    // 不记录屏幕内容，不最小化桌面上其他进程的窗口。
    use windows::Win32::Graphics::Dwm::DwmFlush;
    unsafe {
        let mut g = Genie::new();
        let tile = create_overlay().expect("test background");
        let app = create_overlay().expect("test foreground");
        let mut backing = Surface::new(160, 120).unwrap();
        backing.pixmap().fill(tiny_skia::Color::from_rgba8(26, 203, 38, 255));
        backing.present(tile, 396, 292);
        let _ = ShowWindow(tile, SW_SHOWNOACTIVATE);
        let flush = || DwmFlush().unwrap();
        let green = || {
            let dc = GetDC(HWND::default());
            assert!(!dc.0.is_null());
            let rgb = GetPixel(dc, 472, 352).0;
            ReleaseDC(HWND::default(), dc);
            ((rgb >> 8) & 255) > 175 && (rgb & 255) < 65
        };
        flush();
        assert!(green(), "no visible compositor test tile");
        let mut flashes = 0;
        for pass in 0..8 {
            if pass % 2 == 0 {
                g.last_overlay = Instant::now() - Duration::from_secs(3);
                g.handle(GenieEv::Timer(TIMER_COOL));
                assert!(g.gpu.is_none());
                crate::gfx::release_idle_device();
                g.warm_device();
                let wait = Instant::now();
                while crate::gfx::d3d_pending() && wait.elapsed() < Duration::from_secs(3) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                println!("device prepare_us={}", wait.elapsed().as_micros());
            }
            let (w, h) = if pass % 4 < 2 { (800, 540) } else { (1260, 740) };
            let win = R { x: 80., y: 80., w: w as f64, h: h as f64 };
            let icon = R { x: 660., y: 892., w: 48., h: 48. };
            let mut image = Pixmap::new(w, h).unwrap();
            image.fill(tiny_skia::Color::from_rgba8(168, 91, 69, 255));
            let mut foreground = Surface::new(w, h).unwrap();
            foreground.pixmap().data_mut().copy_from_slice(image.data());
            foreground.present(app, 80, 80);
            let _ = ShowWindow(app, SW_SHOWNOACTIVATE);
            flush();
            assert!(!green());
            let start = Instant::now();
            assert!(g.play(0, Arc::new(image), win, icon, false, Then::Minimize(vec![]), Then::Nothing, Pour::Down));
            let admission = start.elapsed().as_micros();
            let mut release = None;
            let mut exposed = false;
            let mut frames = 0;
            let mut gaps = Vec::new();
            let mut last = Instant::now();
            let mut trace = String::new();
            while g.busy() && start.elapsed() < Duration::from_secs(4) {
                g.frame();
                if release.is_none() && g.anim.as_ref().is_some_and(|a| matches!(a.started, Then::Nothing)) {
                    release = Some(start.elapsed().as_micros());
                    assert!(IsWindowVisible(g.hwnd).as_bool(), "opaque cover must survive the minimize request");
                    let _ = ShowWindow(app, SW_HIDE);
                }
                flush();
                let now = Instant::now();
                gaps.push(now.duration_since(last).as_micros());
                last = now;
                let under = green();
                trace.push(if under { '_' } else { '#' });
                if (under && frames < 4) || (exposed && !under) {
                    flashes += 1;
                }
                exposed |= under;
                frames += 1;
            }
            assert!(exposed && release.is_some() && !g.busy());
            gaps.sort_unstable();
            println!("handoff pass={pass} gpu={} frames={frames} admission_us={admission} release_us={} p50_us={} p95_us={} trace={trace}",g.gpu.is_some(),release.unwrap(),gaps[frames/2],gaps[frames*95/100]);
        }
        g.reset_overlay();
        for hwnd in [app, tile, g.hwnd] {
            let _ = DestroyWindow(hwnd);
        }
        assert_eq!(flashes, 0, "underlay visible before motion or between frames");
    }
}

#[test]
#[ignore = "isolated test windows and compositor"]
fn minimize_underlay_live() {
    // A solid layered tile behind the overlay must appear once and never
    // disappear again as the window starts moving. Do not touch user windows.
    unsafe {
        let mut g = Genie::new();
        let tile = create_overlay().expect("test tile overlay");
        let mut back = Surface::new(160, 120).unwrap();
        back.pixmap().fill(tiny_skia::Color::from_rgba8(20, 220, 20, 255));
        back.present(tile, 180, 160);
        let _ = ShowWindow(tile, SW_SHOWNOACTIVATE);
        let flush = || windows::Win32::Graphics::Dwm::DwmFlush().unwrap();
        let visible = || {
            let dc = GetDC(HWND::default());
            let rgb = GetPixel(dc, 250, 198).0;
            ReleaseDC(HWND::default(), dc);
            ((rgb >> 8) & 255) > 185 && (rgb & 255) < 60
        };
        flush();
        assert!(visible());
        let win = R { x: 140., y: 130., w: 260., h: 190. };
        let icon = R { x: 330., y: 470., w: 40., h: 40. };
        let mut image = Pixmap::new(260, 190).unwrap();
        image.fill(tiny_skia::Color::from_rgba8(60, 60, 220, 255));
        let img = Arc::new(image);
        for pass in 0..2 {
            assert!(g.play(0, img.clone(), win, icon, false, Then::Nothing, Then::Nothing, Pour::Down));
            assert!(IsWindowVisible(g.hwnd).as_bool());
            let mut revealed = false;
            let mut frames = 0;
            while g.busy() && frames < 300 {
                g.frame();
                flush();
                let now = visible();
                if frames < 3 {
                    assert!(!now, "exposed before motion");
                }
                assert!(!revealed || now, "tile flashed on frame {frames}");
                revealed |= now;
                frames += 1;
            }
            assert!(revealed && !g.busy());
            eprintln!("underlay pass={pass} frames={frames} gpu={}", g.gpu.is_some());
        }
        g.reset_overlay();
        let _ = DestroyWindow(tile);
        let _ = DestroyWindow(g.hwnd);
    }
}

#[test]
#[ignore = "isolated test windows and compositor"]
fn overlapping_minimize_live() {
    unsafe {
        let mut g = Genie::new();
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Queue probe"),
            WS_POPUP,
            50,
            50,
            300,
            200,
            HWND::default(),
            HMENU::default(),
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
        let key = h.0 as isize;
        let win = R { x: 50., y: 50., w: 300., h: 200. };
        let icon = R { x: 250., y: 450., w: 44., h: 44. };
        let img = Pixmap::new(300, 200).unwrap();
        g.store(key, img.clone(), win);
        assert!(g.play(0, Arc::new(img.clone()), win, icon, false, Then::Nothing, Then::Nothing, Pour::Down));
        for _ in 0..100 {
            g.on_minimize_start(h, icon, Pour::Down);
        }
        assert_eq!(g.minimizes.len(), 1);
        g.minimizes.front_mut().unwrap().at -= Duration::from_millis(1250);
        g.anim.as_mut().unwrap().finished = Some(Instant::now());
        g.frame();
        assert!(g.anim.as_ref().is_some_and(|a| !a.restore && a.items[0].h == key));
        g.reset_overlay();
        g.snaps.clear();
        let slot = Arc::new(Mutex::new(None));
        g.capture = Some((key, win, slot.clone()));
        g.capture_pid = std::process::id();
        g.capture_at = Instant::now();
        g.on_minimize_start(h, icon, Pour::Down);
        assert_eq!(g.minimizes.len(), 1);
        *slot.lock().unwrap() = Some(img);
        g.captured(g.capture_id);
        g.frame();
        assert!(g.anim.as_ref().is_some_and(|a| !a.restore && a.items[0].h == key));
        assert!(g.defer_minimize(h, icon, Pour::Down, true));
        assert!(g.reverse_click(&[h]) && g.minimizes.is_empty());
        g.reset_overlay();
        assert!(g.defer_minimize(h, icon, Pour::Down, false));
        let _ = DestroyWindow(h);
        g.frame();
        assert!(!g.busy());
        forget(key);
        let _ = DestroyWindow(g.hwnd);
    }
}

#[test]
#[ignore = "real Win32 windows and DWM"]
fn queued_restore_keeps_snapshot() {
    unsafe {
        let mut g = Genie::new();
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Restore test"),
            WS_POPUP,
            50,
            50,
            300,
            200,
            HWND::default(),
            HMENU::default(),
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
        assert!(IsIconic(h).as_bool());
        let key = h.0 as isize;
        let win = R { x: 50., y: 50., w: 300., h: 200. };
        let icon = R { x: 250., y: 450., w: 44., h: 44. };
        g.store(key, Pixmap::new(300, 200).unwrap(), win);
        assert!(g.play(
            0,
            Arc::new(Pixmap::new(300, 200).unwrap()),
            win,
            icon,
            false,
            Then::Nothing,
            Then::Nothing,
            Pour::Down
        ));
        for _ in 0..100 {
            g.restore(h, vec![h], icon, Pour::Down);
        }
        assert_eq!(g.restores.len(), 1);
        assert!(g.snaps.contains_key(&key));
        g.anim.as_mut().unwrap().finished = Some(Instant::now());
        g.frame();
        let a = g.anim.as_ref().unwrap();
        assert!(a.restore && a.items[0].h == key && g.restores.is_empty());
        assert!(g.reverse_click(&[h]));
        g.restore(h, vec![h], icon, Pour::Down);
        assert!(g.anim.as_ref().unwrap().restore);
        g.anim = None;
        g.hide_overlay();
        let _ = DestroyWindow(h);
        let _ = DestroyWindow(g.hwnd);
    }
}

#[test]
#[ignore = "real Win32 windows and DWM"]
fn restore_pair_live() {
    unsafe {
        let mut g = Genie::new();
        let icon = R { x: 320., y: 540., w: 44., h: 44. };
        let windows = [80, 460].map(|x| {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Restore probe"),
                WS_OVERLAPPEDWINDOW,
                x,
                120,
                320,
                220,
                HWND::default(),
                HMENU::default(),
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap()
        });
        for round in 0..3 {
            for (i, h) in windows.into_iter().enumerate() {
                let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
                assert!(IsIconic(h).as_bool());
                let mut img = Pixmap::new(320, 220).unwrap();
                img.fill(tiny_skia::Color::from_rgba8(204, 132, 54, 255));
                g.store(h.0 as isize, img, R { x: 80. + 380. * i as f64, y: 120., w: 320., h: 220. });
                for _ in 0..20 {
                    g.restore(h, vec![h], icon, Pour::Down);
                }
            }
            assert_eq!(g.restores.len(), 1);
            let start = Instant::now();
            let mut frames = [0, 0];
            let mut last = [None, None];
            let mut worst = [0u128; 2];
            while g.busy() && start.elapsed() < Duration::from_secs(6) {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                g.frame();
                if let Some(a) = &g.anim {
                    if a.restore && a.finished.is_none() {
                        let i = windows.iter().position(|h| h.0 as isize == a.items[0].h).unwrap();
                        let now = Instant::now();
                        if let Some(prev) = last[i].replace(now) {
                            worst[i] = worst[i].max(now.duration_since(prev).as_micros());
                        }
                        frames[i] += 1;
                    }
                }
                let _ = windows::Win32::Graphics::Dwm::DwmFlush();
            }
            println!("round {round} frames {frames:?}, max gaps us {worst:?}, {:?}", start.elapsed());
            assert!(!g.busy() && frames.iter().all(|n| *n >= 4));
            assert!(windows.iter().all(|h| !IsIconic(*h).as_bool() && IsWindowVisible(*h).as_bool()));
            assert!(!IsWindowVisible(g.hwnd).as_bool());
        }
        for h in windows {
            let _ = DestroyWindow(h);
        }
        let _ = DestroyWindow(g.hwnd);
    }
}
#[test]
#[ignore = "native DWM batch test with synthetic surfaces"]
fn sync_batch_live() {
    unsafe {
        let mut g = Genie::new();
        for n in [1, 1, 2, 3, 5, 10] {
            let items = (0..n)
                .map(|i| {
                    let mut pm = Pixmap::new(320, 220).unwrap();
                    pm.fill(tiny_skia::Color::from_rgba8(20 * i, 100, 160, 255));
                    Item {
                        h: 0,
                        pid: 0,
                        img: Arc::new(pm),
                        win: R { x: 40. + 55. * i as f64, y: 120., w: 320., h: 220. },
                    }
                })
                .collect();
            let t = Instant::now();
            assert!(g.play_set(
                items,
                R { x: 320., y: 540., w: 44., h: 44. },
                false,
                Then::Nothing,
                Then::Nothing,
                Pour::Down
            ));
            let mut count = 0;
            while g.anim.is_some() && t.elapsed() < Duration::from_secs(3) {
                g.frame();
                count += 1;
                let _ = windows::Win32::Graphics::Dwm::DwmFlush();
            }
            assert!(g.anim.is_none());
            println!("n={n} frames={count} elapsed={:?} gpu={}", t.elapsed(), g.gpu.is_some());
        }
        let _ = DestroyWindow(g.hwnd);
    }
}
#[test]
#[ignore = "100 native minimize/restore cycles on private test windows"]
fn native_cycles_live() {
    unsafe {
        let handles: Vec<_> = (0..5)
            .map(|i| {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("cycle"),
                    WS_OVERLAPPEDWINDOW,
                    50 + 100 * i,
                    80,
                    180,
                    130,
                    HWND::default(),
                    HMENU::default(),
                    GetModuleHandleW(None).unwrap(),
                    None,
                )
                .unwrap()
            })
            .collect();
        for &h in &handles {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        let pump = |minimized: bool| {
            let t = Instant::now();
            loop {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                if handles.iter().all(|&h| IsIconic(h).as_bool() == minimized) {
                    break;
                }
                assert!(t.elapsed() < Duration::from_secs(2));
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        for _ in 0..100 {
            minimize_all(&handles);
            pump(true);
            restore_all(handles[0], &handles);
            pump(false);
        }
        for h in handles {
            let _ = DestroyWindow(h);
        }
    }
}
#[test]
fn reverse_preserves_position_and_velocity() {
    for hz in [60, 120, 144, 240, 300] {
        let mut h = Playhead::new();
        assert!(!h.advance(0.24, 0.5));
        h.backwards = true;
        assert!(!h.advance(0.24, 0.5));
        assert_eq!((h.time, h.speed), (0.24, 1.0));
        let mut ended = false;
        for i in 1..=hz {
            if h.advance(0.24 + i as f64 / hz as f64, 0.5) {
                ended = true;
                break;
            }
        }
        assert!(ended && h.time == 0.0);
    }
}

#[test]
fn delayed_present_does_not_skip_or_repay_frames() {
    let mut h = Playhead::new();
    for i in 1..=30 {
        h.present(i as f64 / 300.0, 0.5);
    }
    h.present(0.20, 0.5);
    assert!((h.time - 0.109).abs() < 1e-8);
    h.present(0.204, 0.5);
    assert!((h.time - 0.113).abs() < 1e-8);
    h.backwards = true;
    for i in 1..=100 {
        h.present(0.204 + i as f64 * 0.004, 0.5);
    }
    assert_eq!(h.time, 0.0);
}

#[test]
fn animated_workday_with_stalls_and_reversals() {
    for hz in [60, 90, 120, 144, 165, 240] {
        for n in 0..2000 {
            let mut head = Playhead::new();
            let mut now = 0.0;
            let mut done = false;
            for i in 1..=hz * 2 {
                now += if i == hz / 5 { 0.150 } else { 1.0 / hz as f64 };
                if i == hz / 4 || (n % 2 == 0 && i == hz / 4 + 2) {
                    head.backwards = !head.backwards;
                }
                let before = head.time;
                done = head.present(now, 0.5);
                assert!((head.time - before).abs() <= 0.04001);
                if done {
                    break;
                }
            }
            assert!(done);
            assert_eq!(head.time, if n % 2 == 0 { 0.5 } else { 0.0 });
        }
    }
}

#[test]
fn rapid_clicks_settle_at_last_target() {
    for n in [10000, 10001] {
        let mut h = Playhead::new();
        h.advance(0.25, 0.5);
        for _ in 0..n {
            h.backwards = !h.backwards;
            let old = h.time;
            h.advance(h.last + 0.004, 0.5);
            assert!((h.time - old).abs() < 0.00401);
        }
        assert!(h.advance(h.last + 1.0, 0.5));
        assert_eq!(h.time, if n % 2 == 1 { 0.0 } else { 0.5 });
    }
}

#[test]
fn mesh_survives_overlap_and_negative_monitor_origins() {
    let icon = R { x: -760.0, y: 960.0, w: 44.0, h: 44.0 };
    for height in [1.0, 350.0, 860.0, 940.0] {
        let win = R { x: -1900.0, y: 100.0, w: 1100.0, h: height };
        let first = shape(win, icon, 0.0);
        assert_eq!(first[ROWS], (win.x, win.right(), win.bottom()));
        for frame in 0..=150 {
            let rows = shape(win, icon, frame as f64 / 150.0);
            assert!(rows.windows(2).all(|r| r[0].2 <= r[1].2));
            assert!(rows.iter().all(|&(l, r, y)| l <= r && y.is_finite()));
            if frame == 150 {
                let (l, r, y) = rows[0];
                assert_eq!(y, icon.y);
                assert!((l + r - icon.x - icon.right()).abs() < 1e-6);
                assert!((r - l - 0.48 * icon.w).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn reversible_stream_has_no_pinches() {
    let icon = R { x: -628., y: 980., w: 42., h: 42. };
    for (w, h) in [(3800., 160.), (500., 1150.), (2100., 900.), (48., 44.)] {
        let win = R { x: -2200., y: 14., w, h };
        let mut prev = shape(win, icon, 0.);
        for frame in 1..=240 {
            let p = frame as f64 / 240.;
            let mesh = shape(win, icon, p);
            let back = shape(win, icon, 1. - (1. - p));
            for (k, &(l, r, y)) in mesh.iter().enumerate() {
                assert!(r - l >= 0.48 * icon.w - 1e-6);
                assert!((l - back[k].0).abs() < 1e-7 && (y - back[k].2).abs() < 1e-7);
                assert!((l - prev[k].0).abs() < 0.045 * w + 45.);
            }
            prev = mesh;
        }
    }
}

#[test]
fn neck_meets_the_icon_without_a_wide_cut() {
    let icon = R { x: 1350., y: 1000., w: 44., h: 44. };
    for h in [60., 400., 850., 899.] {
        let win = R { x: 50., y: 100., w: 1600., h };
        let (l, r, _) = (0..=180).map(|i| shape(win, icon, i as f64 / 180.)[ROWS]).find(|row| row.2 >= icon.y).unwrap();
        assert!((r - l - 0.48 * icon.w).abs() < 1e-5);
    }
}

#[test]
fn side_funnel_lands_on_the_inward_edge() {
    let win = R { x: 500.0, y: 200.0, w: 800.0, h: 500.0 };
    let left = R { x: 40.0, y: 420.0, w: 64.0, h: 64.0 };
    let rows = shape_toward(win, left, 1.0, Pour::Left);
    let edge = left.x + left.w;
    assert!(
        rows.iter().all(|r| (r.2 - edge).abs() < 2.0),
        "left dock should reach the icon's right edge, got {:?}",
        rows.last()
    );
    assert!(rows.iter().all(|r| (r.2 - left.bottom()).abs() > 20.0));

    let right = R { x: 1800.0, y: 420.0, w: 64.0, h: 64.0 };
    let win = R { x: 200.0, y: 180.0, w: 900.0, h: 600.0 };
    let rows = shape_toward(win, right, 1.0, Pour::Right);
    assert!(
        rows.iter().all(|r| (r.2 - right.x).abs() < 2.0),
        "right dock should reach the icon's left edge, got {:?}",
        rows.last()
    );
    assert!(rows.iter().all(|r| (r.2 - right.bottom()).abs() > 20.0));
}
