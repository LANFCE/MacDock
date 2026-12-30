//! Entering the arc via a wheel event must preserve the compact cards on
//! the first frame. This exercises the actual event handler without input injection.
use super::*;

fn screen_edges(rail: &Rail, i: usize) -> [i32; 4] {
    let s = rail.slot(i);
    [rail.area.left + s.left, rail.area.top + s.top, rail.area.left + s.right, rail.area.top + s.bottom]
}

#[test]
#[ignore = "landscape fixture, tools/overdrive/isolate.py"]
fn native_entry() {
    let (mut rail, clients) = fixture(12);
    assert!(rail.wide() && crate::flyout::motion());
    let mut cases = 0;
    let mut lost = 0;
    let mut max_edge = 0;
    let mut min_alpha = 1.0_f32;
    for count in [4, 5, 6, 12] {
        for anchor in 0..4 {
            for hot in [None, Some(anchor)] {
                for delta in [-120i16, 120, -30] {
                    rail.collapse();
                    rail.groups = clients[..count].iter().cloned().map(|e| vec![e]).collect();
                    rail.open = true;
                    rail.reveal.v = 1.;
                    rail.hot = hot;
                    rail.lift[anchor].v = 0.6;
                    rail.paint();
                    assert_eq!(rail.visible, 4);
                    let cards: Vec<_> = (0..4).map(|i| (rail.rows.ids[i].unwrap(), screen_edges(&rail, i))).collect();
                    let [x, y, r, b] = cards[anchor].1;
                    let cursor = POINT { x: (x + r) / 2, y: (y + b) / 2 };
                    assert_eq!(rail.index(cursor), Some(anchor));
                    let painted = rail.painted;
                    rail.event_at(WM_MOUSEWHEEL, (delta as u16 as usize) << 16, Some(cursor));
                    assert!(rail.needs_frame() && rail.painted == painted);
                    // The real input pump resets the idle clock. Freeze only
                    // the first scheduled frame, after dispatching the event.
                    rail.tick = Instant::now() + Duration::from_secs(1);
                    rail.frame();
                    assert!(rail.arc() && rail.visible == count.min(LIMIT));
                    assert!(rail.expanded && rail.spread.v == 0.);
                    let target = (anchor as f32 - delta as f32 / 120.).clamp(0., (count - 1) as f32);
                    assert_eq!(rail.scroll.goal, target);
                    for (id, rect) in cards {
                        if let Some(i) = rail.rows.ids.iter().position(|k| *k == Some(id)) {
                            assert_eq!(rail.sources[i], id);
                            min_alpha = min_alpha.min(row_opacity(&rail, i, id));
                            for (a, b) in rect.into_iter().zip(screen_edges(&rail, i)) {
                                max_edge = max_edge.max(a.abs_diff(b));
                            }
                        } else {
                            lost += 1;
                            println!(
                                "missing count={count} anchor={anchor} hot={hot:?} delta={delta} page={}",
                                rail.page
                            );
                        }
                    }
                    cases += 1;
                }
            }
        }
    }
    // A reduced-motion run must still snap to the requested fourth-card-relative target.
    rail.collapse();
    rail.open = true;
    rail.reveal.v = 1.;
    rail.paint();
    rail.hot = Some(3);
    crate::flyout::set_motion(false);
    rail.event_at(WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, Some(POINT::default()));
    assert!(rail.needs_frame());
    rail.frame();
    crate::flyout::set_motion(true);
    assert_eq!((rail.scroll.at, rail.scroll.goal, rail.spread.v), (4., 4., 1.));
    assert!(rail.scratch.is_none() && rail.rows.start.is_none());
    finish(rail, clients);
    println!("opening cases={cases} lost={lost} max_edge_px={max_edge} min_alpha={min_alpha}");
    assert_eq!(lost, 0);
    assert_eq!(min_alpha, 1.);
    assert!(max_edge <= 2);
}

// Screen origins and scale are fixture inputs. Never change the display mode.
#[test]
#[ignore = "isolated Windows desktop only"]
fn native_dpi() {
    let (mut rail, clients) = fixture(9);
    let mut cases = 0;
    let mut clipped = 0;
    let mut same_height = 0;
    let mut missed = 0;
    let mut drift = 0;
    for (w, h) in [
        (1024, 768),
        (1280, 720),
        (1366, 768),
        (1920, 1080),
        (2560, 1440),
        (3440, 1440),
        (3840, 2160),
        (5120, 2880),
        (7680, 4320),
    ] {
        for scale in [1., 1.25, 1.5, 1.75, 2., 2.25, 2.5] {
            rail.collapse();
            rail.screen = rect(if cases % 2 == 0 { -w } else { 0 }, -h / 3, w, h);
            rail.scale = scale;
            rail.open = true;
            rail.reveal.v = 1.;
            rail.lift[0].v = 1.;
            rail.hot = Some(0);
            rail.paint();
            let n = rail.compact_count();
            let cards: Vec<_> = (0..n).map(|i| screen_edges(&rail, i)).collect();
            assert_eq!(n, rail.visible);
            let [x, y, r, b] = cards[0];
            let painted = rail.painted;
            rail.event_at(
                WM_MOUSEWHEEL,
                (-120i16 as u16 as usize) << 16,
                Some(POINT { x: (x + r) / 2, y: (y + b) / 2 }),
            );
            assert!(rail.needs_frame() && rail.painted == painted);
            rail.tick = Instant::now() + Duration::from_secs(1);
            rail.frame();
            assert!(rail.expanded && rail.spread.v == 0.);
            assert_eq!(rail.visible, LIMIT);
            let mut overflow = 0;
            for (i, was) in cards.iter().enumerate() {
                let now = screen_edges(&rail, i);
                for (a, b) in now.iter().zip(was) {
                    drift = drift.max(a.abs_diff(*b));
                }
                let [x, y, r, b] = now;
                overflow = overflow
                    .max(rail.area.left - x)
                    .max(rail.area.top - y)
                    .max(r - rail.area.right)
                    .max(b - rail.area.bottom);
                for p in [
                    POINT { x: (x + r) / 2, y: y + 3 },
                    POINT { x: (x + r) / 2, y: b - 3 },
                    POINT { x: r - 3, y: (y + b) / 2 },
                ] {
                    if rail.index(p) != Some(i) {
                        missed += 1;
                    }
                }
            }
            if overflow > 0 {
                println!(
                    "clipped {w}x{h} scale={scale} rows={n} max_px={overflow} host={}x{}",
                    width(rail.area),
                    height(rail.area)
                );
                clipped += 1;
            }
            // The last zero-spread frame can be folded straight back. The
            // fifth card must disappear without pushing any survivor down.
            rail.fold();
            rail.paint();
            assert_eq!(rail.visible, n);
            assert!(rail.rows.start.is_none());
            assert!(rail.badge_bounds[n..].iter().all(Option::is_none));
            for (i, was) in cards.iter().enumerate() {
                assert_eq!(&screen_edges(&rail, i), was);
            }
            if n > 1 && height(rail.area) == rail.arc_h() {
                // A high-DPI compact host can now be just as tall as the arc.
                // An actual window removal must still reflow, not jump.
                let removed = rail.groups.split_off(n - 1);
                rail.paint();
                assert_eq!(rail.visible, n - 1);
                assert!(rail.rows.start.is_some(), "no reflow at {w}x{h} scale={scale}");
                assert_eq!(rail.rows.offset[0], -0.5);
                assert!(screen_edges(&rail, 0)[1].abs_diff(cards[0][1]) <= 1);
                rail.groups.extend(removed);
                same_height += 1;
            }
            cases += 1;
        }
    }
    assert!(same_height > 0);
    finish(rail, clients);
    println!(
        "dpi_cases={cases} clipped={clipped} misses={missed} drift_px={drift} folds={cases} same_height={same_height}"
    );
    assert_eq!((clipped, missed, drift), (0, 0, 0));
}

// Resize a single active fixture back and forth across the rail while
// the rail is moving. Never request focus or install the global hook.
#[test]
#[ignore = "isolated Windows desktop only"]
fn native_edge_resize() {
    let (mut rail, clients) = fixture(7);
    rail.apply(false);
    pump(80);
    let active = rail.groups[0][0].id;
    assert_eq!(rail.base(), 1);
    SIDEBAR.set(true);
    let mut samples = 0;
    let mut reversals = 0;
    let mut visible = 0;
    let mut covered = 0;
    let focus = unsafe { GetForegroundWindow() };
    for scale in [1., 1.25, 1.5, 2., 2.5] {
        rail.collapse();
        rail.scale = scale;
        let boundary = rail.screen.left + inset(rail.screen) + rail.compact_width() + rail.px(8.);
        let y = rail.screen.top + (height(rail.screen) - 320) / 2;
        for dx in [40, 0, -1, -24, 1, -1, 0, 1, -38, 2, -1, 0] {
            let mut before = RECT::default();
            unsafe {
                SetWindowPos(active.0, HWND::default(), boundary + dx, y, 470 - dx, 320, SWP_NOZORDER | SWP_NOACTIVATE)
                    .unwrap();
                GetWindowRect(active.0, &mut before).unwrap();
            }
            assert_eq!(before.left, boundary + dx);
            assert_eq!(rail.room(), dx >= 0);
            let previous = rail.reveal.speed;
            rail.tick = Instant::now() - Duration::from_millis(16);
            rail.sync_sidebar();
            if dx < 0 {
                assert!(!rail.open || rail.closing);
                covered += 1;
            } else {
                assert!(rail.open && !rail.closing);
                visible += 1;
            }
            for _ in 0..2 {
                rail.tick = Instant::now() - Duration::from_millis(16);
                rail.animate();
                pump(0);
            }
            if previous * rail.reveal.speed < 0. {
                reversals += 1;
            }
            assert_eq!(rail.groups[0][0].id, active);
            assert!(!active.marked() && rail.flight.is_none() && rail.pending().is_none());
            assert!(rail.sources.iter().all(|&id| id != active));
            let mut after = RECT::default();
            unsafe {
                GetWindowRect(active.0, &mut after).unwrap();
                assert!(IsWindowVisible(active.0).as_bool() && !IsIconic(active.0).as_bool());
                assert_eq!(GetForegroundWindow(), focus);
            }
            assert_eq!(before, after);
            samples += 1;
        }
    }
    SIDEBAR.set(false);
    rail.block(true);
    for client in &clients {
        client.id.release();
    }
    pump(80);
    assert!(clients.iter().all(|e| !e.id.marked() && !unsafe { IsIconic(e.id.0) }.as_bool()));
    finish(rail, clients);
    println!("resize_samples={samples} clear={visible} obstructed={covered} reversals={reversals}");
    assert!(reversals >= 5);
}

// Mid-gesture changes use the existing in-process preference only.
#[test]
#[ignore = "isolated Windows desktop only"]
fn native_reduce_motion() {
    let (mut rail, clients) = fixture(10);
    let mut cases = 0;
    for frames in [1, 4, 9, 17] {
        for reopen in [false, true] {
            rail.collapse();
            rail.open = true;
            rail.expanded = true;
            rail.reveal.v = 0.4;
            rail.scroll.goal = 8.;
            for _ in 0..frames {
                rail.tick = Instant::now() - Duration::from_millis(12);
                rail.animate();
            }
            assert!(rail.scroll.velocity > 0. && rail.spread.v > 0.);
            rail.fold();
            rail.tick = Instant::now() - Duration::from_millis(12);
            rail.animate();
            if reopen {
                rail.expanded = true;
                rail.scroll.wheel(-240, rail.available());
            }
            let expected = if reopen { rail.scroll.goal } else { 0. };
            crate::flyout::set_motion(false);
            rail.animate();
            assert_eq!((rail.scroll.at, rail.scroll.velocity), (expected, 0.));
            assert_eq!(rail.spread.v, if reopen { 1. } else { 0. });
            assert_eq!((rail.spread.speed, rail.reveal.speed, rail.reveal.v), (0., 0., 1.));
            assert!(rail.lift.iter().all(|v| v.speed == 0.));
            assert!(rail.rows.start.is_none() && rail.scratch.is_none());
            assert_eq!(rail.visible, if reopen { LIMIT } else { rail.compact_count() });
            let ids = rail.rows.ids;
            // Re-enabling motion must not resume the old gesture, even if
            // a timer notification was already in the queue.
            crate::flyout::set_motion(true);
            rail.event_at(WM_TIMER, REVEAL, Some(POINT::default()));
            rail.frame();
            assert!(!rail.needs_frame());
            assert_eq!(rail.rows.ids, ids);
            assert_eq!((rail.scroll.at, rail.scroll.velocity), (expected, 0.));
            rail.closing = true;
            rail.tick = Instant::now() - Duration::from_millis(16);
            rail.animate();
            assert!(rail.open && rail.reveal.speed < 0.);
            crate::flyout::set_motion(false);
            rail.animate();
            crate::flyout::set_motion(true);
            rail.event_at(WM_TIMER, REVEAL, Some(POINT::default()));
            rail.frame();
            assert!(!rail.needs_frame());
            assert!(!rail.open && rail.thumbs.is_empty() && rail.scratch.is_none());
            assert!(rail.overlay.is_none() && rail.scene.is_none() && rail.sources.is_empty());
            cases += 1;
        }
    }
    finish(rail, clients);
    println!("motion_changes={cases} stale_reveal_events={}", 2 * cases);
}
