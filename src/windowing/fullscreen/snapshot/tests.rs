use super::*;

#[test]
fn existing_f11_requires_real_client_coverage_or_transition_evidence() {
    let s = screen(1);
    for style in [WS_POPUP.0, WS_CAPTION.0 | WS_THICKFRAME.0] {
        let check =
            |full, work| classify_client(&mut FullscreenHistory::default(), (5, 7), style, true, full, s.rect, work);
        assert!(check(true, s.work));
        assert!(!check(false, s.work));
        assert!(!check(true, s.rect));
        assert!(!check(true, RECT { top: s.rect.top + 1, ..s.rect }));
    }
}

fn screen(n: i32) -> Screen {
    let left = (1 - n) * 1920;
    let top = if n == 3 { -1080 } else { 0 };
    let rect = RECT { left, top, right: left + 1920, bottom: top + 1080 };
    Screen {
        id: HMONITOR(n as usize as _),
        rect,
        work: RECT { top: top + 45, ..rect },
        primary: n == 1,
        ..Default::default()
    }
}
#[test]
fn desktop_layer_repair_does_not_depend_on_a_topmost_workerw() {
    let mut snap = Snapshot { screens: vec![screen(1), screen(2)], ..Default::default() };
    assert!(snap.desktop_exposed());
    assert!(!snap.desktop);
    assert!(!Snapshot::default().desktop_exposed());
    snap.screens[1].resolved = true;
    assert!(!snap.desktop_exposed(), "ordinary wallpaper clicks must not cover apps on the other monitor");
    snap.desktop = true;
    assert!(snap.desktop_exposed());
}

fn window(n: usize) -> HWND {
    HWND(n as _)
}

#[test]
fn physical_edges_and_appbar() {
    for n in 1..=3 {
        let m = screen(n).rect;
        for dpi in [96, 120, 144, 168, 192] {
            let w = RECT { top: m.top + 30 * dpi / 96, ..m };
            for caption in [false, true] {
                assert!(!is_fullscreen_candidate(w, m, w, caption));
                assert!(is_fullscreen_candidate(m, m, w, caption));
                assert!(!is_fullscreen_candidate(RECT { bottom: m.bottom - (w.top - m.top), ..m }, m, w, caption));
            }
            assert!(!is_fullscreen_candidate(m, m, m, true));
            assert!(is_fullscreen_candidate(m, m, m, false));
            for (over, ok) in [(-3, false), (-2, true), (16, true), (17, false), (1920, false)] {
                assert_eq!(covers_monitor(RECT { right: m.right + over, ..m }, m), ok);
                assert_eq!(covers_monitor(RECT { top: m.top - over, ..m }, m), ok);
            }
        }
    }
}
#[test]
fn z_order_and_hotplug() {
    let mut scan = Scan::default();
    for n in 1..=3 {
        let mut s = screen(n);
        if n == 2 {
            s.accept(window(9), 99, s.work, true);
        }
        s.accept(window(n as usize), n as u32, s.rect, false);
        scan.result.screens.push(s);
        assert!(scan.complete());
    }
    assert_eq!(scan.result.owners().map(|o| o.pid).collect::<Vec<_>>(), [1, 3]);
    assert!(!scan.result.on(screen(2).id));
    scan.result.screens.remove(0);
    assert!(!scan.result.has_screen(screen(1).id, screen(1).rect));
    assert!(!scan.result.has_screen(screen(3).id, screen(2).rect));
}
#[test]
fn simultaneous_owners_focus_reuse_and_independent_exit() {
    let mut snapshot = Snapshot::default();
    for n in 1..=2 {
        let mut s = screen(n);
        s.accept(window(n as usize), n as u32, s.rect, false);
        snapshot.screens.push(s);
    }
    for _ in 0..100 {
        for n in [1, 2] {
            let p = snapshot.policy(window(n), n as u32, false, false);
            assert!(p.pause && p.hide_bar && !p.overlay);
            assert_eq!(snapshot.owners().count(), 2);
        }
    }
    let p = snapshot.policy(window(1), 77, false, true);
    assert!(!p.pause && !p.hide_bar && p.overlay);
    let x = snapshot.policy(window(7), 77, true, true);
    assert!(x.pause && x.hide_bar && !x.overlay);
    snapshot.screens[1] = screen(2);
    let p = snapshot.policy(window(2), 2, false, false);
    assert!(!p.pause && p.hide_bar);
    snapshot.screens.swap(0, 1);
    snapshot.screens[0].accept(window(2), 2, screen(2).rect, false);
    snapshot.screens[1] = screen(1);
    let p = snapshot.policy(window(2), 2, false, false);
    assert!(p.pause && !p.hide_bar && !p.overlay);
    assert!(!snapshot.on(screen(1).id) && snapshot.on(screen(2).id));
}
#[test]
fn cache_misses_and_overlays_expire_with_scan() {
    let mut s = Scan::default();
    assert!(!s.skip_process(1, |_| None));
    assert!(!s.skip_process(1, |_| panic!()));
    assert!(s.skip_process(2, |_| Some("SNIPPINGTOOL.EXE".into())));
    assert!(s.skip_process(2, |_| panic!()));
    assert!(!Scan::default().skip_process(2, |_| Some("chrome.exe".into())));
}
#[test]
fn titled_game_yields_only_its_edges_and_keeps_normal_window_semantics() {
    for n in 1..=3 {
        let mut s = screen(n);
        let m = s.rect;
        let id = s.id;
        let game = RECT { top: m.top + 4, right: m.right - 1, bottom: m.bottom - 1, ..m };
        s.accept(window(4), 9, game, true);
        let mut snap = Snapshot { screens: vec![s], ..Default::default() };
        assert!(snap.crowded(id));
        assert!(!snap.on(id) && !snap.policy(window(4), 9, false, true).pause);
        assert_eq!(snap.primary_overlap(30), (n == 1, n == 1));
        for r in [screen(n).work, RECT { left: m.left - 1920, ..m }, RECT { right: m.right - 600, ..m }] {
            snap.screens[0].front = Some(r);
            assert!(!snap.crowded(id));
        }
        snap.screens[0].front = Some(game);
        snap.desktop = true;
        assert!(!snap.crowded(id));
        assert_eq!(snap.primary_overlap(30), (false, false));
    }
}

#[test]
fn solid_bar_looks_past_small_top_window() {
    let mut s = screen(1);
    let m = s.rect;
    let small = RECT { right: m.right - 300, ..m };
    s.accept(window(3), 3, small, true);
    let mut scan = Scan::default();
    scan.result.screens.push(s);
    assert!(scan.complete());
    scan.bar_px = Some(45);
    assert!(!scan.complete() && !covers_bar(small, m, 45));
    scan.result.covered = covers_bar(screen(1).work, m, 45);
    assert!(scan.complete());
}
