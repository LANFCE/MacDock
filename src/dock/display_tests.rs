use super::*;

#[test]
#[ignore = "isolated native Dock, simulated fullscreen state"]
fn fullscreen_edge_live() {
    let h = create_window();
    let mut cfg = Config::default();
    cfg.live_glass = false;
    cfg.hide_taskbar = false;
    cfg.hide_delay_ms = 1000.;
    let mut d = Dock::new(h, cfg, Display::primary());
    d.set_fullscreen(true);
    d.fullscreen_edge(true, false);
    assert!(d.hidden);
    d.cfg.dock_over_fullscreen = true;
    d.fullscreen_edge(false, false);
    assert!(d.hidden);
    d.fullscreen_edge(true, true);
    assert!(d.hidden);
    d.cfg.dock_hidden = true;
    d.fullscreen_edge(true, false);
    assert!(d.hidden);
    d.cfg.dock_hidden = false;
    d.fullscreen_edge(true, false);
    assert!(!d.hidden && unsafe { IsWindowVisible(h).as_bool() });
    d.cfg.dock_over_fullscreen = false;
    d.set_fullscreen(true);
    assert!(d.hidden);
    unsafe {
        DestroyWindow(h).unwrap();
    }
}

#[test]
#[ignore = "isolated Windows desktop, hidden native Dock"]
fn preview_dwell_resets_on_display_change_live() {
    let h = create_window();
    let mut cfg = Config::default();
    cfg.live_glass = false;
    cfg.auto_hide = true;
    cfg.hide_taskbar = false;
    let mut dock = Dock::new(h, cfg, Display::primary());
    dock.fan_hover = Some(("sample".into(), Instant::now(), true));
    dock.spring = Some(("sample".into(), Instant::now(), false));
    dock.handle(DockEv::DisplaySettled);
    dock.apply_display();
    assert!(dock.fan_hover.is_none());
    assert!(dock.spring.is_none());
    dock.shutdown();
    unsafe {
        DestroyWindow(h).unwrap();
    }
}

#[test]
#[ignore = "isolated Windows desktop, hidden native Dock"]
fn stalled_retraction_live() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let h = create_window();
    let mut cfg = Config::default();
    cfg.live_glass = false;
    cfg.auto_hide = true;
    cfg.hide_delay_ms = 0.;
    cfg.hide_speed = 1.;
    let mut d = Dock::new(h, cfg, Display::primary());
    d.items.push(Item::new("stall".into(), "stall".into(), None, 0.));
    for edge in ["bottom", "left", "right"] {
        d.cfg.dock_position = edge.into();
        d.fit_window();
        d.hide = 0.;
        d.peek_until = Instant::now() + Duration::from_secs(2);
        d.frame_at((-1000., -1000.));
        assert!(!d.drawn.is_empty());
        // Remove the layered style on our isolated HWND to reject the final frame.
        let ex = unsafe { GetWindowLongW(h, GWL_EXSTYLE) };
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            SetWindowLongW(h, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as i32));
        }
        d.peek_until = Instant::now();
        d.last_t = d.clock.elapsed().as_secs_f64() - 0.8;
        d.sweep_from = Some(20.);
        d.glint_velocity = 300.;
        d.frame_at((-1000., -1000.));
        assert_eq!(d.hide, 1., "{edge}");
        assert_eq!(d.glint_velocity, 0.);
        assert!(d.parked && d.drawn.is_empty() && d.retry_paint.is_some(), "{edge}");
        assert!(!unsafe { IsWindowVisible(h) }.as_bool());
        unsafe {
            SetWindowLongW(h, GWL_EXSTYLE, ex);
        }
        d.retry_paint = Some(Instant::now());
        d.handle(DockEv::Wake);
        d.frame_at((-1000., -1000.));
        assert!(!d.parked && !d.drawn.is_empty() && d.retry_paint.is_none());
        assert!(unsafe { IsWindowVisible(h) }.as_bool());
        d.peek(1.);
        d.last_t = d.clock.elapsed().as_secs_f64() - 0.8;
        d.frame_at((-1000., -1000.));
        assert_eq!(d.hide, 0.);
    }
    unsafe {
        DestroyWindow(h).unwrap();
    }
}

#[test]
#[ignore = "isolated Windows desktop, hidden native Dock"]
fn live_glass_retracts_and_rearms_on_all_edges() {
    use windows::Win32::Foundation::RECT;
    let h = create_window();
    let mut cfg = Config::default();
    cfg.auto_hide = true;
    cfg.live_glass = true;
    cfg.hide_delay_ms = 0.;
    let mut d = Dock::new(h, cfg, Display::primary());
    d.backdrop = Some(crate::backdrop::Backdrop::detached_test_feed());
    d.glass = Pixmap::new(64, 64);
    d.items.push(Item::new("idle".into(), "idle".into(), None, 0.));
    for (auto_hide, maximized) in [(true, false), (false, true)] {
        d.cfg.auto_hide = auto_hide;
        d.cfg.hide_maximized = maximized;
        d.maximized = maximized;
        for edge in ["bottom", "left", "right"] {
            d.cfg.dock_position = edge.into();
            d.fit_window();
            d.drawn.clear();
            for _ in 0..3 {
                // The last partly visible frame must still carry live glass.
                d.hide = 0.9;
                d.frame_at((-1000., -1000.));
                assert_ne!(d.backdrop.as_ref().unwrap().region(), RECT::default(), "{edge}");
                d.hide = 1.;
                d.frame_at((-1000., -1000.));
                for e in [DockEv::BackdropReady, DockEv::BackdropFirst, DockEv::BackdropRecheck] {
                    d.handle(e);
                    assert_eq!(d.backdrop.as_ref().unwrap().region(), RECT::default(), "{edge}");
                }
                // Reopen from the edge, then handle a geometry notification
                // before the first live crop. Don't extend the original deadline.
                d.peek_until = Instant::now() + Duration::from_secs(10);
                d.last_t = d.clock.elapsed().as_secs_f64() - 0.016;
                // A private, non-input desktop has no readable screen DC. Feed
                // a known band through the real slide, compositor and timer paths.
                d.frame_with_capture((-1000., -1000.), |_, _, w, h| {
                    let mut pm = Pixmap::new(w, h)?;
                    pm.fill(Color::from_rgba8(78, 102, 158, 255));
                    Some(pm)
                });
                assert!(d.hide < 1., "{edge}");
                assert_ne!(d.backdrop.as_ref().unwrap().region(), RECT::default(), "{edge}");
                let first = d.bd_seed_until.expect("first frame uses a fresh screen band");
                let band = &d.behind.as_ref().unwrap().3;
                assert_eq!(band.pixel(band.width() / 2, band.height() / 2).unwrap().alpha(), 255);
                let generation = d.backdrop_gen;
                d.handle(DockEv::BackdropRecheck);
                assert_eq!(d.bd_seed_until, Some(first));
                d.frame_with_capture((-1000., -1000.), |_, _, _, _| panic!("must not re-sample our own Dock"));
                assert_eq!(d.bd_seed_until, Some(first));
                assert_eq!(d.backdrop_gen, generation);
                // Simulate an inaccessible live source and expire the seed without sleeping.
                d.bd_seed_until = Some(Instant::now());
                d.handle(DockEv::BackdropRecheck);
                assert_eq!(d.backdrop_gen, generation + 1);
                assert!(d.bd_seed_until.is_none());
                d.frame_at((-1000., -1000.));
                assert!(d.bd_seed_until.is_none());
                let band = &d.behind.as_ref().unwrap().3;
                assert_eq!(band.pixel(band.width() / 2, band.height() / 2).unwrap().alpha(), 0);
                // An unreadable display must fall back without retrying per frame.
                d.hide = 1.;
                d.peek_until = Instant::now();
                d.frame_at((-1000., -1000.));
                d.peek_until = Instant::now() + Duration::from_secs(10);
                d.last_t = d.clock.elapsed().as_secs_f64() - 0.016;
                d.frame_with_capture((-1000., -1000.), |_, _, _, _| None);
                assert!(d.bd_seed_until.is_none());
                assert_ne!(d.backdrop.as_ref().unwrap().region(), RECT::default());
                d.peek_until = Instant::now();
            }
        }
    }
    unsafe {
        DestroyWindow(h).unwrap();
    }
}

#[test]
#[ignore = "creates a temporary native window on an isolated Windows desktop"]
fn maximize_autohide_live() {
    let display = Display::primary();
    let mut cfg = Config::default();
    cfg.hide_maximized = true;
    cfg.auto_hide = false;
    cfg.dock_gap = 21.;
    unsafe {
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Dock test"),
            WS_OVERLAPPEDWINDOW,
            display.rect.left + 40,
            display.rect.top + 40,
            300,
            220,
            None,
            None,
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let mut d = Dock::new(h, cfg, display);
        assert_eq!(d.bottom_gap(), 21.);
        d.yield_edges(true);
        assert!(d.slides_away() && !d.auto_hide_requested() && !d.fullscreen);
        d.yield_edges(false);
        assert!(!d.slides_away() && !d.cfg.auto_hide);
        d.cfg.dock_position = "left".into();
        assert_eq!(d.bottom_gap(), 5.);
        d.cfg.dock_position = "bottom".into();
        for (mode, expected) in [
            (SW_SHOWNORMAL, false),
            (SW_MAXIMIZE, true),
            (SW_RESTORE, false),
            (SW_MAXIMIZE, true),
            (SW_SHOWMINNOACTIVE, false),
            (SW_HIDE, false),
        ] {
            let _ = ShowWindow(h, mode);
            d.maximized = d.maximized_here(h);
            assert_eq!(d.slides_away(), expected, "{mode:?}");
            d.display.id = Default::default();
            assert!(!d.maximized_here(h));
            d.display = display;
        }
        DestroyWindow(h).unwrap();
        assert!(!d.maximized_here(h));
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop with an extended display"]
fn secondary_window_lands_on_its_monitor() {
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
    use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let screens = crate::display::secondary();
    assert!(!screens.is_empty(), "connect a second monitor in Extend mode");
    for screen in screens {
        let hwnd = create_window();
        let mut cfg = Config::default();
        cfg.auto_hide = true;
        let mut dock = Dock::new(hwnd, cfg, screen);
        // Render while hidden (never show, register an AppBar or change user settings).
        dock.fit_window();
        dock.frame();
        let mut rect = windows::Win32::Foundation::RECT::default();
        unsafe {
            GetWindowRect(hwnd, &mut rect).unwrap();
        }
        let actual = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
        assert_eq!(actual, screen.id);
        assert_eq!(rect.bottom, screen.rect.bottom);
        assert!(((rect.left + rect.right) - (screen.rect.left + screen.rect.right)).abs() <= 2);
        unsafe {
            DestroyWindow(hwnd).unwrap();
        }
    }
}
