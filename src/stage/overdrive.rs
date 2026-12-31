//! Stage regression fixtures. Synthetic identifiers are never passed to Win32.
use super::*;
use std::time::Duration;

mod entry;
mod flow;

// Legacy WM_TIMER id. Thunderstorm renders on compositor frames instead.
const REVEAL: usize = 5;

// These arc probes exclude flights. Keep the row-opacity API in one
// place so a separate flight fade does not change their subject.
fn row_opacity(rail: &Rail, slot: usize, id: Id) -> f32 {
    assert!(rail.flight.is_none());
    assert_eq!(rail.rows.ids[slot], Some(id));
    rail.card_visibility(slot)
}

fn switch_preview(rail: &mut Rail, next: &Entry) {
    assert!(crate::flyout::motion() && next.id.marked());
    let previous = rail.flight.as_ref().map(|f| (f.host, f.start));
    let repeated = rail.pending() == Some(next.id);
    // Exercise the group/Pose path, including the same-intent short circuit.
    // Suppress the pending focus action before the first dispatch, as in
    // Thunderstorm's private desktop probes.
    assert!(rail.request(next.id, false, None));
    assert_eq!(rail.intent, Some((next.id, true)));
    rail.intent = Some((next.id, false));
    assert!(rail.flight.is_some());
    assert_eq!(rail.pending(), Some(next.id));
    if repeated {
        assert_eq!(rail.flight.as_ref().map(|f| (f.host, f.start)), previous);
    }
}

#[test]
#[ignore = "private desktop only, via tools/overdrive/isolate.py"]
fn native_switch() {
    let (mut rail, clients) = fixture(7);
    rail.apply(false);
    pump(60);
    let start = Instant::now();
    let mut times = Vec::new();
    let mut ticks = Vec::new();
    let before = gui_counts();
    let mut targets = vec![1, 0, 1, 1, 0, 1, 0, 1];
    let mut seed = 351u32;
    for _ in 0..14 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        targets.push((seed as usize) % clients.len());
    }
    for &index in &targets {
        let t = Instant::now();
        switch_preview(&mut rail, &clients[index]);
        times.push(t.elapsed());
        for _ in 0..3 {
            pump(10);
            let t = Instant::now();
            rail.motion_tick();
            ticks.push(t.elapsed());
            assert_eq!(rail.pending(), Some(clients[index].id));
        }
    }
    println!("requests={} burst_ms={:.1}", times.len(), start.elapsed().as_secs_f64() * 1000.);
    let final_index = *targets.last().unwrap();
    let end = Instant::now();
    while rail.flight.is_some() && end.elapsed() < Duration::from_secs(2) {
        pump(8);
        let t = Instant::now();
        rail.motion_tick();
        ticks.push(t.elapsed());
    }
    pump(50);
    timing("request_submit", &mut times);
    timing("motion_tick", &mut ticks);
    let foreground = unsafe { GetForegroundWindow() };
    println!(
        "selected={final_index} foreground_fixture={:?} GDI_USER={before:?}->{:?}",
        clients.iter().position(|e| e.id.0 == foreground),
        gui_counts()
    );
    assert!(rail.flight.is_none() && rail.pending().is_none());
    assert_eq!(rail.groups[0][0].id, clients[final_index].id);
    for (i, e) in clients.iter().enumerate() {
        assert_eq!(e.id.marked(), i != final_index);
        assert_eq!(unsafe { IsIconic(e.id.0).as_bool() }, i != final_index);
    }

    // A visibility interruption tears down the preview and queued request.
    let other = &clients[(final_index + 1) % clients.len()];
    switch_preview(&mut rail, other);
    pump(22);
    rail.motion_tick();
    rail.block(true);
    rail.motion_tick();
    assert!(rail.flight.is_none() && rail.pending().is_none() && !rail.open);
    for client in &clients {
        client.id.release();
    }
    pump(100);
    for client in &clients {
        assert!(!client.id.marked());
        assert!(!unsafe { IsIconic(client.id.0).as_bool() });
        let mut restored = RECT::default();
        unsafe {
            GetWindowRect(client.id.0, &mut restored).unwrap();
        }
        assert_eq!(restored, client.bounds);
    }
    rail.block(false);
    cancel(rail.host, START);
    // A user's already-minimized window must never acquire our restore marker.
    let manual = clients[6].id;
    unsafe {
        let _ = ShowWindow(manual.0, SW_SHOWMINNOACTIVE);
    }
    rail.groups.retain(|group| group[0].id != manual);
    rail.apply(false);
    pump(50);
    let doomed = rail.groups[1][0].clone();
    assert!(doomed.id.marked());
    switch_preview(&mut rail, &doomed);
    pump(22);
    rail.motion_tick();
    unsafe {
        DestroyWindow(doomed.id.0).unwrap();
    }
    let timeout = Instant::now();
    while rail.flight.is_some() && timeout.elapsed() < Duration::from_secs(2) {
        pump(10);
        rail.motion_tick();
    }
    assert!(rail.flight.is_none() && rail.pending().is_none());
    assert!(!rail.groups.iter().flatten().any(|e| e.id == doomed.id));
    assert!(!manual.marked() && unsafe { IsIconic(manual.0).as_bool() });
    println!("destroyed target retired, manual minimize preserved, GDI_USER={:?}", gui_counts());
    finish(rail, clients);
    pump(30);
    println!("after fixture teardown GDI_USER={:?}", gui_counts());
}

#[test]
fn target_removal_and_recreation_during_reorder() {
    let mut groups = Vec::new();
    let entries = |count: usize| {
        (1..=count)
            .map(|n| Entry {
                id: Id(HWND(n as *mut _), n as u32),
                bounds: rect(10, 20, 400, 300),
                app: n.to_string(),
                title: String::new(),
                layout: None,
            })
            .collect::<Vec<_>>()
    };
    reconcile(&mut groups, entries(5));
    let retired = groups[3][0].id;
    let mut rows = RowMotion::default();
    let mut lift = Default::default();
    let ids = |g: &Vec<Group>| std::array::from_fn(|i| g.get(i).map(|g| g[0].id));
    let start = Instant::now();
    rows.update(ids(&groups), start, true, &mut lift);
    assert!(select(&mut groups, retired, false));
    rows.update(ids(&groups), start, true, &mut lift);
    rows.update(ids(&groups), start + Duration::from_millis(70), true, &mut lift);
    assert!(rows.start.is_some());
    let mut current = entries(5);
    current[3].id.1 += 100;
    let replacement = current[3].id;
    reconcile(&mut groups, current);
    assert!(!select(&mut groups, retired, false));
    assert!(select(&mut groups, replacement, false));
    rows.update(ids(&groups), start + Duration::from_millis(70), true, &mut lift);
    assert!(!rows.ids.contains(&Some(retired)));
    assert_eq!(rows.ids[0], Some(replacement));
    rows.update(ids(&groups), start + Duration::from_secs(1), true, &mut lift);
    assert!(rows.start.is_none());
    assert_eq!(rows.offset, [0.; LIMIT]);
    assert_eq!(rows.opacity, [1.; LIMIT]);
}

fn pump(ms: u64) {
    let start = Instant::now();
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        if start.elapsed() >= Duration::from_millis(ms) {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn fixture(n: i32) -> (Rail, Vec<Entry>) {
    crate::platform::require_fixture_desktop();
    let d = display::Display::primary();
    let mut clients = Vec::new();
    unsafe {
        use windows::Win32::System::Com::*;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        for i in 0..n {
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("OD fixture"),
                WS_OVERLAPPEDWINDOW,
                d.rect.left + 310 + 10 * i,
                d.rect.top + 90 + 12 * i,
                430,
                340,
                None,
                None,
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let icon = LoadIconW(None, IDI_INFORMATION).unwrap();
            SendMessageW(h, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon.0 as isize));
            let mut bounds = RECT::default();
            GetWindowRect(h, &mut bounds).unwrap();
            clients.push(Entry {
                id: Id(h, shell::window_pid(h)),
                app: i.to_string(),
                title: i.to_string(),
                layout: None,
                bounds,
            });
        }
    }
    pump(50);
    let mut rail = Rail::new(d).unwrap();
    reconcile(&mut rail.groups, clients.clone());
    (rail, clients)
}

fn finish(rail: Rail, clients: Vec<Entry>) {
    drop(rail);
    unsafe {
        for client in clients {
            if client.id.valid() {
                DestroyWindow(client.id.0).unwrap();
            }
        }
        windows::Win32::System::Com::CoUninitialize();
    }
}

fn gui_counts() -> (u32, u32) {
    #[link(name = "user32")]
    extern "system" {
        fn GetGuiResources(process: isize, flags: u32) -> u32;
    }
    unsafe { (GetGuiResources(-1, 0), GetGuiResources(-1, 1)) }
}

fn timing(label: &str, values: &mut [Duration]) {
    values.sort_unstable();
    let percentile = |q: usize| values[(values.len() * q).div_ceil(100) - 1].as_secs_f64() * 1000.;
    println!(
        "{label} n={} p50_ms={:.4} p95_ms={:.4} p99_ms={:.4} max_ms={:.4}",
        values.len(),
        percentile(50),
        percentile(95),
        percentile(99),
        percentile(100)
    );
}

#[test]
#[ignore = "private desktop only, via tools/overdrive/isolate.py"]
fn native_arc() {
    let (mut rail, clients) = fixture(9);
    assert!(rail.wide(), "this case requires a landscape display");
    println!("screen={}x{} scale={}", width(rail.screen), height(rail.screen), rail.scale);
    let baseline = gui_counts();
    let mut sample = Vec::with_capacity(240);
    let mut wrong = 0;
    for cycle in 0..3 {
        rail.open = true;
        rail.reveal.v = 1.;
        rail.expanded = true;
        rail.spread.v = 1.;
        rail.scroll.at = 2.;
        rail.paint();
        assert_eq!(rail.visible, 5);
        assert_eq!(rail.thumbs.len(), 5);
        // Cross the 2.5 page boundary in both directions. The same window
        // remains near the pointer. Freeze the lift to isolate identity loss.
        let target = rail.rows.ids[2].unwrap();
        rail.lift[2] = Spring { v: 0.71, speed: 1.5 };
        for i in 0..100 {
            let pos = if i % 2 == 0 { 2.51 } else { 2.49 };
            rail.scroll.at = pos;
            rail.scroll.goal = pos;
            let start = Instant::now();
            rail.paint();
            if i >= 20 {
                sample.push(start.elapsed());
            }
            assert_eq!(rail.sources.len(), 5);
            let index = rail.rows.ids.iter().position(|&id| id == Some(target)).unwrap();
            let lift = &rail.lift[index];
            wrong += usize::from((lift.v, lift.speed) != (0.71, 1.5));
            assert_eq!(rail.sources[index], target);
            let s = rail.slot(index);
            let p = POINT { x: rail.area.left + (s.left + s.right) / 2, y: rail.area.top + (s.top + s.bottom) / 2 };
            assert_eq!(rail.index(p), Some(index));
            pump(0);
        }
        rail.block(true);
        assert!(rail.thumbs.is_empty() && rail.overlay.is_none() && rail.scratch.is_none());
        assert!(rail.lift.iter().all(|x| x.v == 0. && x.speed == 0.));
        rail.block(false);
        cancel(rail.host, START);
        pump(10);
        let after = gui_counts();
        println!("cycle={cycle} GDI_USER={after:?}");
        assert!(after.0 <= baseline.0 + 1 && after.1 <= baseline.1 + 1);
    }
    timing("paint_submit", &mut sample);
    println!("page_crossings=300 incorrect_lift={wrong} initial_GDI_USER={baseline:?}");
    finish(rail, clients);
    assert_eq!(wrong, 0);
}

#[test]
#[ignore = "landscape fixture, tools/overdrive/isolate.py"]
fn native_fold() {
    let (mut rail, clients) = fixture(10);
    assert!(rail.wide());
    let mut worst = 0;
    let mut mismatches = 0;
    let mut tests = 0;
    rail.open = true;
    rail.reveal.v = 1.;
    for boundary in [2.5_f32, 3.5, 4.5, 5.5] {
        for spread in [0.25, 0.5, 0.75] {
            rail.expanded = true;
            rail.spread = Spring { v: spread, speed: -2.0 };
            rail.scroll.at = boundary + 0.0001;
            rail.scroll.goal = 2.;
            rail.paint();
            rail.lift = Default::default();
            rail.lift[1] = Spring { v: 0.6, speed: -0.5 };
            rail.expanded = false;
            rail.paint();
            let start_page = rail.page;
            let id = rail.rows.ids[1].unwrap();
            let before = rail.slot(1);
            let alpha = row_opacity(&rail, 1, id);
            rail.scroll.at = boundary - 0.0001;
            rail.paint();
            assert_eq!(start_page, rail.page + 1);
            assert_eq!(rail.rows.ids[2], Some(id));
            let after = rail.slot(2);
            let jump = before.top.abs_diff(after.top);
            let opacity_error = (alpha - row_opacity(&rail, 2, id)).abs();
            println!(
                "at={boundary} spread={spread} jump_px={jump} alpha_error={opacity_error:.6} offset={:.3}",
                rail.rows.offset[2]
            );
            worst = worst.max(jump);
            if rail.lift[2].v != 0.6 || rail.lift[2].speed != -0.5 || opacity_error > 0.002 {
                mismatches += 1;
            }
            let point = POINT {
                x: rail.area.left + (after.left + after.right) / 2,
                y: rail.area.top + (after.top + after.bottom) / 2,
            };
            if rail.index(point) != Some(2) {
                mismatches += 1;
            }
            // Reverse the fold without advancing the spread or scroll. The
            // returning edge must still be transparent at the page boundary.
            let entering = rail.rows.ids[0].unwrap();
            let opacity = row_opacity(&rail, 0, entering);
            let entry = rail.slot(0);
            rail.expanded = true;
            rail.paint();
            let reversed = row_opacity(&rail, 0, entering);
            let middle = rail.slot(2);
            let delta = opacity.abs().max(reversed.abs()).max((opacity - reversed).abs());
            if delta > 0.002 || entry.top.abs_diff(rail.slot(0).top) > 1 || after != middle || rail.rows.start.is_some()
            {
                println!(
                    "reverse at={boundary} opacity={opacity:.5}->{reversed:.5} centre_jump={}",
                    after.top.abs_diff(middle.top)
                );
                mismatches += 1;
            }
            // Back across the same boundary while expanding.
            rail.scroll.at = boundary + 0.0001;
            rail.paint();
            if rail.rows.ids[1] != Some(id) || rail.slot(1) != before || rail.lift[1].speed != -0.5 {
                mismatches += 1;
            }
            tests += 1;
        }
    }
    finish(rail, clients);
    println!("fold crossings={tests} worst_px={worst} visual_or_hit_errors={mismatches}");
    assert!(worst <= 1 && mismatches == 0);
}

#[test]
#[ignore = "private desktop only, via tools/overdrive/isolate.py"]
fn native_closing_reorder() {
    let (mut rail, clients) = fixture(3);
    crate::flyout::set_motion(true);
    rail.open = true;
    rail.reveal.v = 1.;
    let t = Instant::now();
    rail.paint_at(t);
    assert!(!rail.arc() && rail.visible >= 2);
    rail.groups.swap(0, 1);
    rail.paint_at(t);
    let frame = t + Duration::from_millis(96);
    rail.paint_at(frame);
    let row = (rail.rows.offset[0], rail.rows.speed[0], rail.rows.opacity[0]);
    assert!(row.0 > 0. && row.0 < 1. && row.1 < 0.);
    rail.closing = true;
    rail.reveal.v = 0.87;
    rail.paint_at(frame);
    assert_eq!(row, (rail.rows.offset[0], rail.rows.speed[0], rail.rows.opacity[0]));
    let away = POINT { x: rail.area.right + 20, y: rail.area.top + 20 };
    rail.event_at(WM_MOUSEMOVE, 0, Some(away));
    assert!(rail.closing, "stale pointer event reopened the sidebar");
    rail.paint_at(frame + Duration::from_millis(16));
    assert!(rail.rows.offset[0] > 0. && rail.rows.offset[0] < row.0);
    // 反向展开时尚未完成的行重排仍须沿用原来的时钟。
    rail.closing = false;
    rail.paint_at(frame + Duration::from_millis(42));
    assert_eq!(rail.rows.start, Some(t));
    rail.paint_at(t + Duration::from_millis(500));
    assert!(rail.rows.start.is_none());
    finish(rail, clients);
}

#[test]
#[ignore = "isolated Windows desktop"]
fn native_row_clock() {
    let (mut rail, clients) = fixture(7);
    assert!(rail.wide());
    rail.open = true;
    rail.reveal.v = 1.;
    rail.paint();
    assert!(rail.rows.start.is_none() && rail.scratch.is_none());
    // A genuine structural change must still animate on the real clock.
    rail.groups.swap(0, 1);
    rail.paint();
    let start = rail.rows.start.expect("expected reordering");
    assert!(rail.scratch.is_some());
    let mut frames = 0;
    while rail.rows.start.is_some() && start.elapsed() < Duration::from_secs(3) {
        pump(8);
        rail.animate();
        frames += 1;
        if rail.rows.start.is_some() {
            assert!(rail.scratch.is_some());
        }
    }
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(285));
    assert!(rail.rows.start.is_none());
    rail.hot = None;
    while rail.scratch.is_some() && start.elapsed() < Duration::from_secs(4) {
        pump(8);
        rail.animate();
    }
    assert!(rail.scratch.is_none());
    assert_eq!(rail.rows.offset, [0.; LIMIT]);
    assert!(rail.rows.opacity[..rail.visible].iter().all(|&a| a == 1.));
    assert_eq!(rail.rows.ids[0], Some(rail.groups[0][0].id));
    println!("row_wall_ms={:.3} frames={frames} scratch_released=true", elapsed.as_secs_f64() * 1000.);
    finish(rail, clients);
}

#[test]
fn paging_is_distinct_from_changing_the_list() {
    let mut rows = RowMotion::default();
    rows.ids = page(3);
    assert!(rows.only_paging(&page(2), 2, 1));
    assert!(rows.only_paging(&page(5), 2, 4));
    let mut changed = page(2);
    changed.swap(1, 2);
    assert!(!rows.only_paging(&changed, 2, 1));
    let mut fewer = page(2);
    fewer[LIMIT - 1] = None;
    assert!(!rows.only_paging(&fewer, 2, 1));
    rows.start = Some(Instant::now());
    assert!(!rows.only_paging(&page(2), 2, 1));
}

#[test]
#[ignore = "private desktop only, via tools/overdrive/isolate.py"]
fn native_fold_reorder() {
    let (mut rail, clients) = fixture(10);
    rail.open = true;
    rail.reveal.v = 1.;
    rail.expanded = true;
    rail.spread = Spring { v: 0.4, speed: -2. };
    rail.scroll.at = 2.5001;
    rail.paint();
    assert_eq!(rail.page, 1);
    rail.expanded = false;
    let j = rail.first + rail.page + 1;
    rail.groups.swap(j, j + 1);
    rail.paint();
    assert!(rail.rows.start.is_some());
    let start = rail.rows.start.unwrap();
    let frame = start + Duration::from_millis(115);
    rail.paint_at(frame);
    let before = rail.slot(1);
    let id = rail.rows.ids[1].unwrap();
    let offset = rail.rows.offset[1];
    let velocity = rail.rows.speed[1];
    assert!(offset > 0. && offset < 1.);
    assert!(velocity.abs() > 0.);
    rail.scroll.at = 2.4999;
    rail.paint_at(frame);
    assert_eq!(rail.rows.start, Some(start));
    let after = rail.slot(2);
    assert_eq!(rail.rows.ids[2], Some(id));
    assert!(rail.rows.start.is_some());
    // Reverse while the structural motion is still in progress.
    rail.expanded = true;
    rail.paint_at(frame);
    assert_eq!(rail.rows.start, Some(start));
    let reversed = rail.slot(2);
    assert_eq!((rail.rows.offset[2], rail.rows.speed[2]), (offset, velocity));
    let jump = before.top.abs_diff(after.top);
    let back = after.top.abs_diff(reversed.top);
    println!(
        "combined_fold jump_px={jump} reversal_px={back} old_offset={offset:.4} new_offset={:.4}",
        rail.rows.offset[2]
    );
    assert!(jump <= 1 && back <= 1);
    assert!(rail.rows.start.is_some());
    rail.paint_at(start + Duration::from_millis(500));
    assert!(rail.rows.start.is_none() && rail.rows.offset[2] == 0.);
    finish(rail, clients);
}

#[test]
#[ignore = "private desktop only, via tools/overdrive/isolate.py"]
fn native_pixels() {
    let (mut rail, clients) = fixture(13);
    assert!(rail.wide());
    // Exercise a stack of three and a pair, as well as the single cards.
    for index in [1, 1, 3] {
        let mut extra = rail.groups.pop().unwrap();
        rail.groups[index].append(&mut extra);
    }
    crate::flyout::set_motion(false);
    let mut checked = 0;
    let mut bytes = 0;
    for flat in [false, true] {
        for scale in [1., 1.25, 1.5, 2.] {
            rail.open = true;
            rail.scale = scale;
            rail.flat = flat;
            rail.reveal.speed = 1.; // keep the software surface for comparison
            for i in 0..48 {
                rail.expanded = i >= 8;
                rail.spread.v = if !rail.expanded {
                    0.
                } else if i < 24 {
                    (i - 8) as f32 / 16.
                } else {
                    1.
                };
                rail.reveal.v = if i < 4 { (i + 1) as f32 * 0.25 } else { 1. };
                rail.scroll.at = if !rail.expanded { 0. } else { ((i * 7) % 29) as f32 * 0.26 };
                rail.scroll.goal = rail.scroll.at;
                for (slot, s) in rail.lift.iter_mut().enumerate() {
                    s.v = ((i + slot * 7) % 11) as f32 * 0.1;
                }
                card::FULL_HEIGHT.set(true);
                rail.paint();
                let projected = rail.thumbs.iter().filter(|t| t.plane.is_some()).count();
                if flat {
                    assert_eq!(projected, 0);
                } else {
                    assert_eq!(projected, rail.visible);
                }
                let original = rail.scratch.as_mut().unwrap().bytes().to_vec();
                let icons = rail.badge_buf.as_mut().unwrap().bytes().to_vec();
                card::FULL_HEIGHT.set(false);
                rail.paint();
                let compare = |actual: &[u8], reference: &[u8]| {
                    assert_eq!(actual.len(), reference.len());
                    if actual != reference {
                        let n = actual.iter().zip(reference).position(|(a, b)| a != b).unwrap();
                        panic!(
                            "scale={scale} flat={flat} frame={i} byte={n} full={} candidate={}",
                            reference[n], actual[n]
                        );
                    }
                };
                compare(rail.scratch.as_mut().unwrap().bytes(), &original);
                compare(rail.badge_buf.as_mut().unwrap().bytes(), &icons);
                checked += 1;
                bytes += original.len() + icons.len();
                pump(0);
            }
            rail.block(true);
            assert!(rail.scratch.is_none() && rail.badge_buf.is_none() && rail.overlay.is_none());
            rail.block(false);
            cancel(rail.host, START);
            println!("flat={flat} scale={scale} pairs=48 exact=true");
        }
    }
    finish(rail, clients);
    println!("cpu_surface_pairs={checked} bytes={bytes} differences=0");
}

#[test]
#[ignore = "private desktop only, via tools/overdrive/isolate.py"]
fn native_reveal() {
    let (mut rail, clients) = fixture(11);
    assert!(rail.wide());
    rail.open = true;
    rail.expanded = true;
    let mut worst_x = 0;
    let mut worst_alpha = 0_f32;
    let mut failed = 0;
    let mut visible = 0;
    for closing in [false, true] {
        rail.closing = closing;
        for reveal in [0.35, 0.6, 0.825, 0.96] {
            rail.reveal = Spring { v: reveal, speed: if closing { -3. } else { 3. } };
            for spread in [0.1, 0.55, 1.] {
                rail.spread.v = spread;
                for boundary in [2.5, 3.5, 5.5, 7.5] {
                    rail.scroll.at = boundary - 0.0001;
                    rail.paint();
                    let id = rail.rows.ids[2].unwrap();
                    let before = rail.slot(2);
                    let opacity = row_opacity(&rail, 2, id);
                    rail.scroll.at = boundary + 0.0001;
                    rail.paint();
                    assert_eq!(rail.rows.ids[1], Some(id));
                    let after = rail.slot(1);
                    let alpha = row_opacity(&rail, 1, id);
                    if opacity.min(alpha) >= 0.15 && before.right.min(after.right) > 0 {
                        visible += 1;
                    }
                    // Check the exact same 96 pairs even if a pose is off screen.
                    worst_x = worst_x.max(before.left.abs_diff(after.left));
                    worst_alpha = worst_alpha.max((opacity - alpha).abs());
                    if before.left.abs_diff(after.left) > 1
                        || before.top.abs_diff(after.top) > 1
                        || (opacity - alpha).abs() > 0.002
                    {
                        failed += 1;
                    }
                    pump(0);
                }
            }
        }
    }
    println!("partial_reveal tested=96 visible_pairs={visible} failures={failed} max_dx={worst_x} max_alpha={worst_alpha:.6}");
    assert!(visible > 30 && failed == 0);
    // At rest the two endpoint pages must keep the original stagger.
    for at in [0., 1., 2., 4., 8., 10.] {
        rail.scroll.at = at;
        rail.paint();
        for i in 0..rail.visible {
            let delay = 0.07 * i as f32;
            assert_eq!(rail.row_reveal(i), (rail.reveal.v * (1. + delay) - delay).clamp(0., 1.));
        }
    }
    finish(rail, clients);
}

fn page(first: usize) -> [Option<Id>; LIMIT] {
    std::array::from_fn(|i| Some(Id(HWND((first + i) as *mut _), 7)))
}

#[test]
fn lift_follows_window_across_arc_pages() {
    let mut rows = RowMotion::default();
    let mut lift: [Spring; LIMIT] = Default::default();
    rows.update(page(1), Instant::now(), false, &mut lift);
    lift[2] = Spring { v: 0.61, speed: 3.2 };
    for (first, index) in [(2, 1), (3, 0), (2, 1), (1, 2)] {
        // The integrated update owns hover transfer on both animated and instant changes.
        rows.update(page(first), Instant::now(), false, &mut lift);
        assert_eq!(rows.ids[index], page(1)[2]);
        assert_eq!((lift[index].v, lift[index].speed), (0.61, 3.2));
        assert_eq!(lift.iter().filter(|s| s.v != 0.0).count(), 1);
        assert!(rows.start.is_none());
    }
    let mut replaced = page(1);
    replaced[2].as_mut().unwrap().1 += 1;
    rows.remap_hover(&replaced, &mut lift);
    assert!(lift.iter().all(|s| s.v == 0.0 && s.speed == 0.0));
}

#[test]
fn ordinary_open_and_close_keep_their_original_timing() {
    for hz in [60, 90, 120, 144, 165, 240] {
        for (expand, rate) in [(true, 0.88), (false, 0.79)] {
            let start = if expand { 0.0 } else { 1.0 };
            let mut original = Spring { v: start, speed: 0. };
            let mut actual = Spring { v: start, speed: 0. };
            let dt = 1. / hz as f32;
            for _ in 0..hz {
                let was_active = original.step(expand, dt * rate, false);
                assert_eq!(actual.step_spread(expand, dt, false), was_active);
                assert!((actual.v - original.v).abs() < 0.00001);
                assert!((actual.speed - original.speed * rate).abs() < 0.0001);
            }
            assert_eq!(actual.v, 1. - start);
        }
    }
}

#[test]
fn reversal_keeps_wall_clock_velocity() {
    // Difference quotients on either side of the same rendered pose.
    let dt = 0.0001;
    for expand in [true, false] {
        let mut s = Spring { v: if expand { 0.0 } else { 1.0 }, speed: 0.0 };
        s.step_spread(expand, 0.05 - dt, false);
        let a = s.v;
        s.step_spread(expand, dt, false);
        let b = s.v;
        s.step_spread(!expand, dt, false);
        let before = (b - a) / dt;
        let after = (s.v - b) / dt;
        println!("expand={expand} before={before:.4}/s after={after:.4}/s");
        assert!((before - after).abs() < 0.08);
    }
}

#[test]
fn interruption_trace_converges_on_every_clock() {
    // Same input times on each clock. Split the integration at an input,
    // independent of how often the compositor would sample it.
    let changes = [0, 37, 62, 116, 147, 206, 234, 245, 330, 370, 498, 599, 622, 688];
    let mut reference = None;
    for hz in [60, 90, 120, 144, 165, 240] {
        let mut spring = Spring::default();
        let mut open = false;
        let mut time = 0.0_f64;
        let mut inputs = changes.iter().map(|ms| *ms as f64 / 1000.).peekable();
        for frame in 1..=hz {
            let end = frame as f64 / hz as f64;
            while let Some(&t) = inputs.peek().filter(|&&t| t <= end) {
                spring.step_spread(open, (t - time) as f32, false);
                time = t;
                open = !open;
                inputs.next();
            }
            spring.step_spread(open, (end - time) as f32, false);
            time = end;
            assert!((0.0..=1.0).contains(&spring.v));
            if frame * 3 == hz {
                let expected = *reference.get_or_insert(spring.v);
                assert!((spring.v - expected).abs() < 0.00001);
            }
        }
        assert!(!spring.step_spread(false, 0.5, false));
        assert_eq!((spring.v, spring.speed), (0., 0.));
        spring.step_spread(true, 0.06, false);
        assert!(!spring.step_spread(false, 0., true));
        assert_eq!((spring.v, spring.speed), (0., 0.));
    }
}
