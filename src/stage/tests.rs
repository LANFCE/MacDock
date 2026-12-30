use super::*;
fn fake(n: usize) -> Entry {
    Entry {
        id: Id(HWND(n as *mut _), n as u32),
        bounds: rect(80, 50, 800, 600),
        app: n.to_string(),
        layout: None,
        title: n.to_string(),
    }
}
#[test]
fn missing_edge_surface_stays_inactive_until_an_independent_event() {
    let mut rail = Rail::for_host(
        HWND::default(),
        display::Display { id: Default::default(), rect: rect(0, 0, 1920, 1080), scale: 1., primary: true },
    );
    rail.open = true;
    rail.animating = true;
    rail.collapse();
    assert!(!rail.open && rail.sidebar_dirty && !rail.needs_frame());
    assert_eq!(rail.area, RECT::default());
    for _ in 0..3 {
        rail.sync_sidebar();
        assert_eq!(rail.area, RECT::default());
        assert!(!rail.open && rail.sidebar_dirty && !rail.needs_frame());
    }
    rail.block(true);
    assert!(!rail.sidebar_dirty && !rail.needs_frame());
}

#[test]
fn failed_host_present_keeps_previous_hit_and_launch_geometry() {
    // 空 HWND 触发真实的宿主提交失败。竖屏的空侧栏无需创建图层或访问外部窗口。
    let mut rail = Rail::for_host(
        HWND::default(),
        display::Display { id: Default::default(), rect: rect(0, 0, 720, 1280), scale: 1., primary: true },
    );
    rail.open = true;
    let prior = Instant::now();
    let old = rect(10, 20, 30, 40);
    rail.area = old;
    rail.painted = Some(prior);
    rail.cards[0] = Some((fake(1).id, Pose::new(old)));
    rail.badge_bounds[0] = Some((old, 0.75));
    rail.paint();
    assert!(rail.sidebar_dirty);
    assert_eq!(rail.area, old);
    assert_eq!(rail.painted, Some(prior));
    assert_eq!(rail.cards[0].unwrap().1.bounds, old);
    assert_eq!(rail.badge_bounds[0], Some((old, 0.75)));
    assert!(!rail.needs_frame());
}

#[test]
fn left_dock_inset_is_monitor_local() {
    let a = rect(-1920, 0, 1920, 1080);
    set_dock_inset(Some((a, 80)));
    assert_eq!(inset(a), 80);
    assert_eq!(inset(rect(0, 0, 1920, 1080)), 0);
    set_dock_inset(None);
    assert_eq!(inset(a), 0);
}
#[test]
fn wallpaper_click_rejects_drag_and_hold() {
    let p = POINT { x: -200, y: 34 };
    assert!(click(p, p, 100));
    assert!(!click(p, POINT { x: -210, ..p }, 100));
    assert!(!click(p, p, 620));
}
#[test]
#[ignore]
fn wallpaper_probe() {
    unsafe {
        use windows::Win32::System::Com::*;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        for d in std::iter::once(display::Display::primary()).chain(display::secondary()) {
            for i in 1..10 {
                for j in 1..10 {
                    let p = POINT { x: d.rect.left + width(d.rect) * i / 10, y: d.rect.top + height(d.rect) * j / 10 };
                    if blank(p) {
                        println!("wallpaper {},{} {}", p.x, p.y, crate::class_of(WindowFromPoint(p)));
                        CoUninitialize();
                        return;
                    }
                }
            }
        }
        CoUninitialize();
        panic!("No exposed wallpaper detected");
    }
}
#[test]
fn fullscreen_matches_only_its_monitor() {
    let screen = rect(-1920, 0, 1920, 1080);
    assert!(covers_monitor(screen, screen));
    assert!(covers_monitor(rect(-1928, -8, 1936, 1096), screen));
    assert!(!covers_monitor(rect(0, 0, 1920, 1080), screen));
    assert!(!covers_monitor(rect(-1920, 30, 1920, 990), screen));
}
#[test]
fn auto_group_respects_split_and_profiles() {
    let mut gs = Vec::new();
    let list = || {
        let mut v = vec![fake(1), fake(2), fake(3)];
        v[1].app = "1".into();
        v[2].app = "1#profile:b".into();
        v
    };
    reconcile(&mut gs, list());
    assert_eq!((gs.len(), gs[0].len()), (2, 2));
    assert!(split(&mut gs, fake(2).id));
    reconcile(&mut gs, list());
    assert_eq!(gs.len(), 3);
    assert!(select(&mut gs, fake(3).id, true));
    reconcile(&mut gs, list());
    assert_eq!((gs.len(), gs[0].len()), (2, 2));
}
#[test]
fn split_merge_and_reused_handles() {
    let mut gs = Vec::new();
    reconcile(&mut gs, (1..6).map(fake).collect());
    assert!(select(&mut gs, fake(4).id, true));
    assert_eq!((gs.len(), gs[0].len()), (4, 2));
    assert!(select(&mut gs, fake(2).id, false));
    assert!(split(&mut gs, fake(4).id));
    assert!(!split(&mut gs, fake(4).id));
    let mut reused = fake(4);
    reused.id.1 = 777;
    reconcile(&mut gs, vec![fake(2), reused]);
    assert_eq!(gs.len(), 2);
    assert!(!select(&mut gs, fake(4).id, false));
}
#[test]
fn arc_wheel_reverses_and_clamps() {
    let mut s = Scroll::default();
    s.wheel(-30, 9);
    s.wheel(-90, 9);
    assert_eq!(s.goal, 1.);
    s.step(0.016, false);
    assert!(s.at > 0. && s.at < 1.);
    s.wheel(-2400, 9);
    assert_eq!(s.goal, 8.);
    for _ in 0..6 {
        s.step(0.016, false);
    }
    s.wheel(2400, 9);
    for _ in 0..100 {
        s.step(0.016, false);
    }
    assert_eq!((s.at, s.velocity), (0., 0.));
    s.wheel(-120, 0);
    assert_eq!(s.goal, 0.);
}
#[test]
fn perspective_covers_every_column_and_hover_settles() {
    let mut spring = Spring::default();
    for i in 0..100 {
        spring.step(i < 6 || i >= 11, 0.016, false);
        assert!((0.0..=1.0).contains(&spring.v));
    }
    assert_eq!(spring.v, 1.);
    for w in [28, 97, 127, 211] {
        let r = rect(-10, 20, w, 80);
        let (mut x, mut u) = (r.left, 0);
        for i in 0..BANDS {
            let (src, dst) = band(r, (1920, 1080), i, 1.);
            assert_eq!((src.left, dst.left), (u, x));
            assert!(width(dst) > 0 && height(dst) > 0);
            (u, x) = (src.right, dst.right);
        }
        assert_eq!((u, x), (1920, r.right));
    }
}
#[test]
fn sidebar_reorder_tracks_window_identity() {
    let mut m = RowMotion::default();
    let mut lift: [Spring; LIMIT] = Default::default();
    let ids = |a: [usize; 4]| std::array::from_fn(|i| a.get(i).map(|&id| fake(id).id));
    let t = Instant::now();
    let at = |ms| t + std::time::Duration::from_millis(ms);
    m.update(ids([1, 2, 3, 4]), t, true, &mut lift);
    lift[1].v = 0.7;
    m.update(ids([5, 1, 2, 4]), t, true, &mut lift);
    assert_eq!(m.offset[1], -1.);
    assert_eq!(m.offset[3], 0.);
    assert_eq!(lift[2].v, 0.7);
    m.update(ids([5, 1, 2, 4]), at(135), true, &mut lift);
    assert!(m.offset[1] > -1. && m.offset[1] < 0.);
    let y = 1. + m.offset[1];
    m.update(ids([3, 5, 1, 2]), at(135), true, &mut lift);
    assert!((2. + m.offset[2] - y).abs() < 0.001);
    m.update(ids([3, 5, 1, 2]), at(510), true, &mut lift);
    assert!(m.start.is_none() && m.offset[2] == 0.);
    m.update(ids([1, 2, 3, 4]), at(520), false, &mut lift);
    assert!(m.start.is_none() && m.opacity[0] == 1.);
}
#[test]
fn motion_uses_monitor_coordinates() {
    let screen = rect(-1920, -360, 1920, 1080);
    let r = local(rect(-1820, -310, 1300, 900), screen);
    let t = rect(10, 300, 150, 80);
    assert_eq!(r, rect(100, 50, 1300, 900));
    assert_eq!(tween(r, t, 0.), r);
    assert_eq!(tween(r, t, 1.), t);
    for i in 0..100 {
        let a = tween(t, r, i as f32 / 100.);
        assert!((150..=1300).contains(&width(a)));
    }
    assert!(!enabled());
}
#[link(name = "psapi")]
unsafe extern "system" {
    fn GetProcessMemoryInfo(h: isize, b: *mut usize, n: u32) -> i32;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetGuiResources(h: isize, kind: u32) -> u32;
}
pub(super) fn sample(s: &str) -> (u32, u32) {
    let mut m = [0usize; 10];
    unsafe {
        assert_ne!(GetProcessMemoryInfo(-1, m.as_mut_ptr(), 80), 0);
        let res = (GetGuiResources(-1, 0), GetGuiResources(-1, 1));
        println!(
            "{s} WS={:.2} peak={:.2} private={:.2} GDI/USER={res:?}",
            m[2] as f64 / 1048576.,
            m[1] as f64 / 1048576.,
            m[9] as f64 / 1048576.
        );
        res
    }
}
#[test]
#[ignore = "isolated stage windows on a Windows desktop"]
fn stage_live() {
    unsafe {
        let _ =
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let mut list = vec![];
        let d = display::Display::primary();
        for i in 0..7 {
            // A running second Dock may draw an unrelated genie over the sampling
            // point. Also allow a non-overlapping arrangement for that environment.
            let bounds = if std::env::var_os("STAGE_SEPARATE").is_some() && i != 1 {
                rect(d.rect.left + 10 * i, d.rect.top + 110 + 15 * i, 390, 420)
            } else {
                rect(d.rect.left + 600 + 10 * i, d.rect.top + 110 + 15 * i, 790, 570)
            };
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Stage test"),
                WS_OVERLAPPEDWINDOW,
                bounds.left,
                bounds.top,
                width(bounds),
                height(bounds),
                None,
                None,
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap();
            if let Ok(icon) = LoadIconW(
                None,
                [IDI_INFORMATION, IDI_WARNING, IDI_APPLICATION, IDI_QUESTION, IDI_INFORMATION][i as usize % 5],
            ) {
                SendMessageW(h, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon.0 as isize));
            }
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            list.push(Entry {
                id: Id(h, shell::window_pid(h)),
                bounds,
                app: i.to_string(),
                layout: None,
                title: format!("Stage test {}", i + 1),
            });
        }
        let mut msg = MSG::default();
        let mut pump = |ms: u128| {
            let start = Instant::now();
            while start.elapsed().as_millis() < ms {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        pump(60);
        let clients = list.clone();
        let before = sample("baseline");
        let mut r = Rail::new(d).unwrap();
        let second = display::secondary().into_iter().filter_map(Rail::new).collect::<Vec<_>>();
        sample("collapsed");
        if std::env::var_os("STAGE_IDLE").is_some() {
            let cpu = || {
                use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
                let mut a = Default::default();
                let mut b = Default::default();
                let mut k = Default::default();
                let mut u = Default::default();
                GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap();
                [k, u].iter().map(|t| ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64).sum::<u64>()
            };
            let mut m = MSG::default();
            let mut n = 0;
            let start = Instant::now();
            let before = cpu();
            SetTimer(r.host, 900, 10000, None);
            while crate::platform::messages::next(&mut m) {
                if m.hwnd == r.host && m.message == WM_TIMER && m.wParam.0 == 900 {
                    break;
                }
                n += 1;
                DispatchMessageW(&m);
            }
            cancel(r.host, 900);
            println!(
                "idle {:.3}s CPU {:.3}ms messages {}",
                start.elapsed().as_secs_f32(),
                (cpu() - before) as f64 / 10000.,
                n
            );
        }
        reconcile(&mut r.groups, list);
        r.apply(false);
        pump(80);
        assert_eq!(r.available(), clients.len() - 1);
        if std::env::var_os("STAGE_FRAME_CHECK").is_some() {
            crate::flyout::set_motion(true);
            let next = r.groups[1][0].clone();
            let b = next.bounds;
            r.open = true;
            r.reveal.v = 1.;
            r.paint();
            pump(100);
            r.choose(next.id, false, 0);
            let start = Instant::now();
            let mut forced = 0;
            let mut darkest = 255;
            while start.elapsed().as_millis() < 700 {
                pump(3);
                if r.flight.is_some() {
                    r.motion_tick();
                }
                if !IsIconic(next.id.0).as_bool() && std::env::var_os("STAGE_TEST_CLEAR").is_some() {
                    use windows::Win32::Graphics::Gdi::*;
                    let dc = GetDC(next.id.0);
                    let clear = r.flight.as_ref().is_some_and(|f| {
                        f.restoring.is_some() || f.landed.is_some_and(|t| t.elapsed().as_millis() < 35)
                    });
                    if clear {
                        forced += 1;
                    }
                    PatBlt(dc, 140, 70, 150, 140, if clear { BLACKNESS } else { WHITENESS }).unwrap();
                    ReleaseDC(next.id.0, dc);
                }
                let _ = DwmFlush();
                if start.elapsed().as_millis() < 190 {
                    continue;
                }
                let image = gfx::capture_screen(b.left + 180, b.top + 130, 32, 32).unwrap();
                let avg = image.data().chunks_exact(4).map(|p| p[0] as u32).sum::<u32>() / 1024;
                if !IsIconic(next.id.0).as_bool() {
                    if std::env::var_os("STAGE_TRACE").is_some() {
                        let mut layers = vec![];
                        let mut win = GetTopWindow(None);
                        while let Ok(h) = win {
                            let mut bounds = RECT::default();
                            if IsWindowVisible(h).as_bool()
                                && GetWindowRect(h, &mut bounds).is_ok()
                                && contains(bounds, POINT { x: b.left + 180, y: b.top + 130 })
                            {
                                layers.push(if h == next.id.0 { "target".to_string() } else { crate::class_of(h) });
                                if h == next.id.0 || layers.len() > 5 {
                                    break;
                                }
                            }
                            win = GetWindow(h, GW_HWNDNEXT);
                        }
                        println!(
                            "frame={} bright={} forced={} still={} layers={layers:?}",
                            start.elapsed().as_millis(),
                            avg,
                            forced,
                            r.flight.as_ref().is_some_and(|f| f.still.is_some())
                        );
                    }
                    darkest = darkest.min(avg);
                }
            }
            if std::env::var_os("STAGE_TEST_CLEAR").is_some() {
                println!("forced blank frames={forced}, minimum displayed luminance={darkest}");
                assert!(forced > 0 && darkest > 240);
            }
            drop(r);
            for e in &clients {
                let _ = DestroyWindow(e.id.0);
            }
            return;
        }
        assert!(select(&mut r.groups, clients[1].id, true));
        r.apply(false);
        pump(80);
        r.wallpaper(false);
        pump(80);
        assert_eq!(r.available(), r.groups.len());
        assert!(clients.iter().all(|e| e.id.marked()));
        r.wallpaper(false);
        pump(80);
        assert!(clients[..2].iter().all(|e| e.id.marked() && IsIconic(e.id.0).as_bool()));
        pump(260);
        r.motion_tick();
        pump(80);
        r.motion_tick();
        pump(115);
        r.motion_tick();
        assert!(clients[..2].iter().all(|e| !e.id.marked() && !IsIconic(e.id.0).as_bool()));
        assert!(split(&mut r.groups, clients[1].id));
        r.apply(false);
        pump(80);
        assert!(r.groups[1][0].id.marked());
        assert!(r.groups[1][0].layout.is_some());
        // Test native placement drift without moving any user window.
        let parked = &r.groups[1][0];
        let mut altered = parked.layout.unwrap();
        altered.rcNormalPosition.left += 47;
        altered.rcNormalPosition.right += 47;
        altered.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
        SetWindowPlacement(parked.id.0, &altered).unwrap();
        parked.restore();
        pump(80);
        let mut actual = RECT::default();
        GetWindowRect(parked.id.0, &mut actual).unwrap();
        assert_eq!(actual, parked.bounds);
        assert!(!IsIconic(parked.id.0).as_bool());
        println!("placement drift repaired");
        r.apply(false);
        pump(50);
        r.open = true;
        r.reveal.v = 1.;
        r.reset_scroll();
        r.paint();
        println!("projected={}", r.thumbs.iter().filter(|t| t.plane.is_some()).count());
        assert_eq!(r.thumbs.len(), r.visible);
        if r.wide() {
            assert!(r.thumbs.iter().all(|t| t.parts.len() == 1));
        }
        assert!(!r.sources.contains(&r.groups[0][0].id));
        assert_eq!(r.sources[0], r.groups[1][0].id);
        println!("active excluded, compact {}x{}", width(r.area), height(r.area));
        sample("visible");
        r.sync_sidebar();
        for _ in 0..42 {
            if !r.open {
                break;
            }
            r.tick = Instant::now() - std::time::Duration::from_millis(16);
            r.animate();
            pump(1);
        }
        assert!(!r.open && r.thumbs.is_empty() && r.overlay.is_none());
        r.block(true);
        assert!(!IsWindowVisible(r.host).as_bool());
        r.block(false);
        cancel(r.host, START);
        assert!(!r.open && width(r.area) <= 10);
        println!("auto-hide, full-screen suppression, edge restore OK");
        SIDEBAR.set(true);
        let active = r.groups[0][0].id.0;
        let original = r.groups[0][0].bounds;
        // Exercise only the temporary fixture, never reposition a user window.
        SetWindowPos(
            active,
            HWND::default(),
            d.rect.left + 10,
            d.rect.top + height(d.rect) / 3,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        )
        .unwrap();
        assert!(!r.room());
        SetWindowPos(
            active,
            HWND::default(),
            original.left,
            original.top,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        )
        .unwrap();
        SIDEBAR.set(false);
        r.open = true;
        r.reveal.v = 1.;
        r.paint();
        if std::env::var_os("ARC_QUICK").is_some() {
            r.expanded = true;
            r.spread.v = 1.;
            r.scroll.at = 2.;
            r.scroll.goal = 2.;
            r.paint();
            let _ = DwmFlush();
            pump(250);
            let pm = gfx::capture_screen(r.area.left, r.area.top, width(r.area) as u32, height(r.area) as u32).unwrap();
            gfx::save_png("target/arc.png", pm.width(), pm.height(), pm.data());
            drop(r);
            for e in &clients {
                let _ = DestroyWindow(e.id.0);
            }
            return;
        }
        if r.wide() {
            assert!(!r.expanded);
            r.hot = Some(0);
            let fg = GetForegroundWindow();
            for delta in [-120i16, -120, -120, -120, -120, 120, 120, 120, 120, 120] {
                r.event(WM_MOUSEWHEEL, (delta as u16 as usize) << 16);
                assert!(r.expanded);
                r.spread.step(true, 0.016, true);
                r.scroll.step(0.016, true);
                r.paint();
                let i = r.scroll.at as usize - r.page;
                let dest = r.slot(i);
                assert_eq!(
                    r.index(POINT { x: r.area.left + dest.left + 16, y: r.area.top + height(r.area) / 2 }),
                    Some(i)
                );
                assert_eq!(r.sources[i], r.groups[r.base() + r.scroll.at as usize][0].id);
                pump(1);
            }
            println!("wheel round trip, focus unchanged={}", fg == GetForegroundWindow());
            crate::flyout::set_motion(true);
            r.scroll.at = (r.available() - 1) as f32;
            r.paint();
            r.fold();
            assert!(r.arc());
            for frame in 0..40 {
                let prev = r.spread.v;
                r.tick = Instant::now() - std::time::Duration::from_millis(16);
                r.animate();
                // A reversal preserves velocity and may coast briefly.
                assert!((prev - r.spread.v).abs() < 0.25, "frame={frame}, {prev} -> {}", r.spread.v);
                if frame <= 4 {
                    assert!(r.spread.v <= prev);
                }
                if frame == 4 {
                    assert!(r.arc());
                    r.event(WM_MOUSEWHEEL, (120usize) << 16);
                    assert!(r.expanded && r.spread.v > 0.);
                    r.fold();
                }
            }
            assert!(!r.arc() && r.page == 0 && width(r.area) == r.compact_width());
            println!("deep return and interrupted fold OK");
        }
        let handles = r.thumbs.iter().map(|t| t.parts[0].0).collect::<Vec<_>>();
        for i in 0..12 {
            r.hot = Some(i % r.visible);
            r.paint();
        }
        assert!(handles.iter().copied().eq(r.thumbs.iter().map(|t| t.parts[0].0)));
        let _ = DwmFlush();
        pump(90);
        crate::flyout::set_motion(true);
        // The hover trace supplies 16 ms per frame. Age an in-flight row
        // transition by that same interval even on a fast release build.
        let mut age = r.rows.start.map(|s| s.elapsed());
        let mut frame = |r: &mut Rail| {
            let now = Instant::now();
            let dt = std::time::Duration::from_millis(16);
            r.tick = now - dt;
            if let (Some(start), Some(elapsed)) = (&mut r.rows.start, &mut age) {
                *elapsed += dt;
                *start = now - *elapsed;
            }
            let previous = r.rows.start;
            r.animate();
            assert!(r.rows.start.is_none() || r.rows.start == previous, "unexpected hover reordering");
        };
        let t = Instant::now();
        for n in 0..40 {
            r.hot = if n < 12 {
                Some(2)
            } else if n < 24 {
                Some(0)
            } else {
                None
            };
            frame(&mut r);
            // Keep the synthetic windows responsive even on an unoptimized build.
            if n % 8 == 7 {
                pump(1);
            }
        }
        println!("40 hover frames in {:?}", t.elapsed());
        r.hot = None;
        for _ in 0..25 {
            pump(1);
            frame(&mut r);
        }
        pump(1);
        assert!(r.rows.start.is_none() && r.lift.iter().all(|v| v.speed == 0.));
        assert!(r.scratch.is_none());
        if r.wide() && r.visible >= 3 {
            let stayed = r.groups[1][0].id;
            let first = r.slot(0).top;
            r.groups[1..=3].rotate_right(1);
            r.paint();
            assert_eq!(r.slot(1).top, first);
            r.rows.start = Some(Instant::now() - std::time::Duration::from_millis(120));
            r.paint();
            let mid = r.slot(1);
            let p = POINT { x: r.area.left + mid.left + 18, y: r.area.top + (mid.top + mid.bottom) / 2 };
            assert_eq!(r.index(p), Some(1));
            assert_eq!(r.rows.ids[1], Some(stayed));
            r.rows.start = Some(Instant::now() - std::time::Duration::from_millis(400));
            r.animate();
            assert!(first < mid.top && mid.top < r.slot(1).top && r.rows.start.is_none());
            println!("live sidebar reflow + moving hit test OK: {first} -> {} -> {}", mid.top, r.slot(1).top);
        }
        let now = Instant::now();
        for i in 0..80 {
            let e = r.groups[1][0].clone();
            assert!(select(&mut r.groups, e.id, false));
            r.apply(false);
            r.hot = Some(i % 4);
            for j in 0..4 {
                r.lift[j].v = if j == i % 4 { 1. } else { 0. };
            }
            r.paint();
            pump(10);
            assert!(!IsIconic(e.id.0).as_bool());
            assert!(r.groups[1][0].id.marked());
            assert!(IsIconic(r.groups[1][0].id.0).as_bool());
            if i == 9 || i == 79 {
                sample(&format!("switch {}", i + 1));
            }
        }
        assert!(!r.sources.contains(&r.groups[0][0].id));
        println!("80 switches in {:?}", now.elapsed());
        if std::env::var_os("STAGE_PREVIEW").is_some() {
            r.scroll.at = 2.;
            r.scroll.goal = 2.;
            let extra = r.groups.last().unwrap()[0].clone();
            r.groups[1].push(extra);
            r.paint();
            let _ = DwmFlush();
            pump(90);
            if let Some(pm) = gfx::capture_screen(r.area.left, r.area.top, width(r.area) as u32, height(r.area) as u32)
            {
                gfx::save_png("target/stage-probe.png", pm.width(), pm.height(), pm.data());
                r.groups[1].pop();
            }
        }
        let a = r.slot(0);
        let b = r.slot(1);
        crate::flyout::set_motion(true);
        let f = Flight::start(d.rect, Pose::new(fit(a, clients[1].bounds)), b, Some(&clients[0]), &clients[1], None)
            .unwrap();
        while f.step() {
            pump(15);
        }
        drop(f);
        sample("after animation");
        for turn in 0..3 {
            let old = r.groups[0][0].clone();
            let next = r.groups[1][0].clone();
            assert!(select(&mut r.groups, next.id, false));
            let previous = r.flight.take();
            r.flight = Flight::start(d.rect, Pose::new(fit(a, next.bounds)), b, Some(&old), &next, previous.as_ref());
            if let Some(prev) = previous {
                let cur = r.flight.as_ref().unwrap();
                for track in &cur.tracks {
                    if let Some(last) = prev.find(track.id) {
                        // Exact rendered bounds PLUS alpha and all velocities.
                        assert_eq!(track.origin, last.last.get());
                        assert_eq!(track.last.get(), last.last.get());
                    }
                }
            }
            r.launch(false);
            if turn == 0 {
                assert!(!old.id.marked() && !IsIconic(old.id.0).as_bool());
            }
            pump(35);
            r.motion_tick();
            pump(30);
            assert!(old.id.marked());
            assert_eq!(r.pending(), Some(next.id));
            assert!(IsIconic(next.id.0).as_bool());
            if turn == 0 {
                continue;
            }
            r.motion_tick();
            pump(350);
            r.motion_tick();
            // Simulate a late UI tick after an asynchronous restore.
            pump(20);
            r.motion_tick();
            pump(110);
            r.motion_tick();
            assert!(r.flight.as_ref().is_some_and(|f| f.landed.is_some() && f.step()));
            pump(155);
            r.motion_tick();
            assert!(r.flight.is_none() && !next.id.marked() && !IsIconic(next.id.0).as_bool());
            assert!(old.id.marked());
        }
        println!("first-frame overlap, slow handoff, full fade and reversal OK");
        r.collapse();
        assert!(r.thumbs.is_empty());
        for e in &clients {
            e.id.release();
        }
        pump(100);
        for e in &clients {
            assert!(!e.id.marked());
            assert!(!IsIconic(e.id.0).as_bool());
            let mut b = RECT::default();
            GetWindowRect(e.id.0, &mut b).unwrap();
            assert_eq!(b, e.bounds);
        }
        let e = r.groups[0][0].clone();
        drop(r);
        drop(second);
        pump(80);
        let after = sample("disabled");
        assert!(after.0 <= before.0 + 12 && after.1 <= before.1 + 6);
        let hwnd = e.id.0;
        let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        pump(60);
        assert!(IsZoomed(hwnd).as_bool());
        e.id.park();
        // The async window operation may span more than one compositor frame.
        for _ in 0..30 {
            pump(10);
            if IsIconic(hwnd).as_bool() {
                break;
            }
        }
        assert!(IsIconic(hwnd).as_bool());
        e.id.release();
        pump(60);
        let restored = IsZoomed(hwnd).as_bool();
        let _ = ShowWindow(hwnd, SW_RESTORE);
        assert!(restored, "lost maximized state");
        pump(80);
        let mut maximized = e.clone();
        let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        pump(60);
        maximized.remember();
        maximized.id.park();
        pump(100);
        maximized.restore();
        pump(100);
        assert!(IsZoomed(hwnd).as_bool());
        let _ = ShowWindow(hwnd, SW_RESTORE);
        pump(60);
        let warm = sample("maximize only");
        for _ in 0..25 {
            let mut rail = Rail::new(d).unwrap();
            rail.groups = vec![vec![e.clone()]];
            rail.open = true;
            rail.paint();
            rail.collapse();
        }
        pump(80);
        let end = sample("25 reopen cycles");
        assert!(end.0 <= warm.0 + 1 && end.1 <= warm.1 + 1);
        for e in &clients {
            let _ = DestroyWindow(e.id.0);
        }
    }
}
