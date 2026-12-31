use super::*;
use std::time::Duration;
unsafe fn windows() -> (Rail, Vec<Entry>) {
    windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED)
        .ok()
        .unwrap();
    crate::flyout::set_motion(true);
    SIDEBAR.set(false);
    let d = display::Display::primary();
    let mut r = Rail::new(d).unwrap();
    let list = (0..7)
        .map(|i| {
            let bounds = rect(d.rect.left + 350 + 34 * i, d.rect.top + 65 + 37 * i, 690 + 34 * i, 640 - 31 * i);
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Fixture"),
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
            SendMessageW(
                h,
                WM_SETICON,
                WPARAM(ICON_BIG as usize),
                LPARAM(LoadIconW(None, IDI_INFORMATION).unwrap().0 as isize),
            );
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            Entry {
                id: Id(h, shell::window_pid(h)),
                bounds,
                app: i.to_string(),
                layout: None,
                title: format!("Fixture {i}"),
            }
        })
        .collect::<Vec<_>>();
    reconcile(&mut r.groups, list.clone());
    r.apply(false);
    (r, list)
}
unsafe fn pump(r: &mut Rail) {
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
        if msg.hwnd == r.host && msg.message == WM_TIMER {
            r.event(msg.message, msg.wParam.0);
        } else {
            DispatchMessageW(&msg);
        }
    }
}
unsafe fn delay(r: &mut Rail, ms: u64) {
    let start = Instant::now();
    while start.elapsed().as_millis() < ms as u128 {
        pump(r);
        r.frame();
        std::thread::sleep(Duration::from_millis(1));
    }
}
unsafe fn close(r: Rail, list: &[Entry]) {
    drop(r);
    for e in list {
        if e.id.valid() {
            DestroyWindow(e.id.0).unwrap();
        }
    }
    windows::Win32::System::Com::CoUninitialize();
}
#[test]
#[ignore]
fn preview_modes_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 80);
        r.open = true;
        r.reveal.v = 1.;
        r.flat = true; // Exercise public DWM registration without the projected extension.
        r.paint();
        let assert_registered = |rail: &Rail, expected: &[Id]| {
            assert_eq!(rail.sources, expected);
            assert_eq!(rail.thumbs.len(), expected.len());
            // 延迟重试也保留行号。必须确认真实缩略图已登记并成功提交过画面。
            assert!(rail
                .thumbs
                .iter()
                .all(|t| { t.plane.is_none() && !t.parts.is_empty() && t.retry_after.is_none() && t.last.is_some() }));
        };
        let ids = r.cards.iter().flatten().map(|(id, _)| *id).collect::<Vec<_>>();
        assert!(ids.len() > 1);
        assert_registered(&r, &ids);
        RAILS.with(|rails| rails.borrow_mut().push(r));
        set_icons_only(true);
        RAILS.with(|rails| {
            let rails = rails.borrow();
            let rail = &rails[0];
            assert!(rail.scene.is_none() && rail.thumbs.is_empty() && rail.sources.is_empty());
            assert!(rail.cards.iter().flatten().map(|(id, _)| *id).eq(ids.iter().copied()));
        });
        set_icons_only(false);
        let mut r = RAILS.with(|rails| rails.borrow_mut().pop().unwrap());
        assert_registered(&r, &ids);
        // A dead source must not shift subsequent cards or their input targets.
        let dead = ids[0];
        DestroyWindow(dead.0).unwrap();
        r.paint();
        assert!(!r.sources.contains(&dead));
        assert!(r.cards.iter().flatten().map(|(id, _)| *id).eq(ids.iter().copied()));
        assert_registered(&r, &ids[1..]);
        close(r, &list);
    }
}

#[test]
#[ignore]
fn motion_pacing_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 80);
        // Warm the compositor and row icons.
        r.open = true;
        r.reveal.v = 1.;
        r.paint();
        let mut costs = Vec::with_capacity(240);
        for i in 0..240 {
            r.hot = Some((i / 15) % r.visible);
            r.tick = Instant::now() - Duration::from_micros(4167);
            let now = Instant::now();
            r.animate();
            costs.push(now.elapsed().as_micros());
            pump(&mut r);
        }
        println!("HOVER_US={costs:?}");
        r.collapse();
        let mut intervals = vec![];
        let mut flushes = 0;
        for n in 0..10 {
            let old = r.groups[0][0].clone();
            let next = r.groups[1][0].clone();
            assert!(select(&mut r.groups, next.id, false));
            let side = r.return_slot();
            r.flight = Flight::start(r.screen, Pose::new(fit(side, next.bounds)), side, Some(&old), &next, None);
            r.launch(false);
            assert_eq!(r.pending(), Some(next.id));
            let start = Instant::now();
            let mut prev = None;
            let mut last = 0.;
            let mut costs = vec![];
            while r.flight.is_some() {
                assert!(start.elapsed().as_secs() < 3);
                let at = Instant::now();
                pump(&mut r);
                r.frame();
                let p = r.flight.as_ref().map_or(1., |f| if f.priming { 0. } else { f.progress() });
                if p > last {
                    if let Some(before) = prev {
                        intervals.push(at.duration_since(before).as_micros());
                    }
                    prev = Some(at);
                    last = p;
                    costs.push(at.elapsed().as_micros());
                }
                if DwmFlush().is_ok() {
                    flushes += 1;
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            delay(&mut r, 20);
            println!("switch {n} finished={}us submit_cost_us={costs:?}", start.elapsed().as_micros());
            assert!(!IsIconic(next.id.0).as_bool() && old.id.marked());
        }
        println!("successful flushes={flushes}");
        println!("FLIGHT_INTERVAL_US={intervals:?}");
        close(r, &list);
    }
}
#[test]
#[ignore]
fn target_closed_midflight_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 100);
        let old = r.groups[0][0].clone();
        let next = r.groups[1][0].clone();
        assert!(select(&mut r.groups, next.id, false));
        let side = r.return_slot();
        r.flight = Flight::start(r.screen, Pose::new(fit(side, next.bounds)), side, Some(&old), &next, None);
        r.launch(false);
        delay(&mut r, 130);
        assert!(old.id.marked());
        DestroyWindow(next.id.0).unwrap();
        delay(&mut r, 650);
        let valid = list.iter().filter(|e| e.id.valid() && !IsIconic(e.id.0).as_bool()).count();
        println!("surviving unminimized windows after target closed: {valid}");
        assert!(!old.id.marked() && !IsIconic(old.id.0).as_bool());
        assert!(r.flight.is_none() && r.pending().is_none());
        close(r, &list);
        assert_eq!(valid, 1);
    }
}

#[test]
#[ignore = "temporary windows on a dedicated Windows test desktop, no external input"]
fn redirect_stress_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 70);
        SIDEBAR.set(true);
        r.open = true;
        r.reveal.v = 1.;
        r.paint();
        let before = super::tests::sample("before stress");
        let mut switches = 0;
        for n in 0..240 {
            let i = [2, 2, 0, 1, 3, 2, 3, 3, 1, 0][n % 10];
            let i = i % r.visible;
            let id = r.rows.ids[i].unwrap();
            let old = r.groups[0][0].id;
            let prior = r.rows.ids;
            let interrupted = r.flight.as_ref().and_then(|f| f.find(id)).map(|t| t.last.get());
            r.choose(id, false, i);
            // Never try to steal real input focus from the test runner.
            assert_eq!(r.intent, Some((id, true)));
            r.intent = Some((id, false));
            assert_eq!(r.rows.ids[i], Some(old));
            for j in 0..r.visible {
                if j != i {
                    assert_eq!(prior[j], r.rows.ids[j]);
                }
            }
            let f = r.flight.as_ref().unwrap();
            if let Some(p) = interrupted {
                assert_eq!(f.find(id).unwrap().origin, p);
            }
            assert!(f.retiring.len() <= LIMIT && f.tracks.len() == 2);
            let t = f.find(old).unwrap().dest;
            let a = r.slot(i);
            assert!(
                (t.top + height(t) / 2 - (r.area.top - r.screen.top + a.top + height(a) / 2)).abs() < r.pitch() / 2
            );
            let point = POINT { x: r.area.left + a.left + 16, y: r.area.top + a.top + height(a) / 2 };
            assert_eq!(r.index(point), Some(i));
            r.frame();
            delay(&mut r, if n % 12 == 0 { 84 } else { 7 });
            switches += 1;
        }
        let id = r.pending().unwrap();
        delay(&mut r, 820);
        assert!(r.pending().is_none() && r.flight.is_none());
        for e in &list {
            assert_eq!(e.id.marked(), e.id != id);
            assert_eq!(IsIconic(e.id.0).as_bool(), e.id != id);
        }
        // A slide away, return, immediate reversal and a final return.
        r.wallpaper(false);
        delay(&mut r, 75);
        assert_eq!(r.peek, Some(id));
        r.wallpaper(false);
        delay(&mut r, 95);
        assert_eq!(r.pending(), Some(id));
        r.wallpaper(false);
        delay(&mut r, 65);
        assert_eq!(r.peek, Some(id));
        r.wallpaper(false);
        delay(&mut r, 650);
        assert!(r.flight.is_none() && r.peek.is_none() && !id.marked());
        // Turning off motion finishes only the latest requested switch.
        let next = r.rows.ids[0].unwrap();
        r.choose(next, false, 0);
        r.intent = Some((next, false));
        crate::flyout::set_motion(false);
        r.frame();
        delay(&mut r, 80);
        assert!(!next.marked() && r.flight.is_none() && r.pending().is_none());
        crate::flyout::set_motion(true);
        let after = super::tests::sample("after stress");
        assert!(after.0 <= before.0 + 8 && after.1 <= before.1 + 4);
        println!(
            "verified {switches} live redirections, badge hit tests, desktop reversals, interrupted motion disable"
        );
        close(r, &list);
    }
}

// Opt in with the installed Chrome executable on a dedicated Windows test
// desktop. Never take an HWND from the user's existing browser profile.
#[test]
#[ignore = "isolated desktop and MACDOCK_CHROME_TEST_EXE, fresh profile and blank tabs only"]
fn chrome_restore_live() {
    use std::process::{Child, Command};
    use std::thread::sleep;
    use windows::Win32::Foundation::BOOL;
    unsafe fn browser_windows(pid: u32) -> Vec<HWND> {
        unsafe extern "system" fn visit(h: HWND, ptr: LPARAM) -> BOOL {
            let (pid, out) = &mut *(ptr.0 as *mut (u32, Vec<HWND>));
            if shell::window_pid(h) == *pid
                && IsWindowVisible(h).as_bool()
                && crate::class_of(h) == "Chrome_WidgetWin_1"
                && GetWindowLongW(h, GWL_STYLE) as u32 & WS_MINIMIZEBOX.0 != 0
            {
                out.push(h);
            }
            true.into()
        }
        let mut args = (pid, Vec::<HWND>::new());
        let _ = EnumWindows(Some(visit), LPARAM((&mut args as *mut _) as isize));
        args.1
    }
    struct Browser(Child);
    impl Drop for Browser {
        fn drop(&mut self) {
            unsafe {
                for h in browser_windows(self.0.id()) {
                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                for _ in 0..160 {
                    if self.0.try_wait().is_ok_and(|v| v.is_some()) {
                        return;
                    }
                    sleep(Duration::from_millis(50));
                }
                eprintln!("Test browser did not exit within 8s.");
            }
        }
    }
    fn wait(mut condition: impl FnMut() -> bool) {
        let now = Instant::now();
        while !condition() {
            assert!(now.elapsed() < Duration::from_secs(8), "window state timed out");
            sleep(Duration::from_millis(10));
        }
    }
    unsafe fn placement(h: HWND) -> WINDOWPLACEMENT {
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(h, &mut p).unwrap();
        p
    }
    let exe = std::env::var_os("MACDOCK_CHROME_TEST_EXE").expect("explicit isolated Chrome opt-in");
    let profile = std::env::temp_dir().join(format!("macdock-test-browser-{}", std::process::id()));
    std::fs::create_dir(&profile).unwrap();
    let spawn = || {
        Command::new(&exe)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--no-default-browser-check",
                "--no-first-run",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-sync",
                "--disable-default-apps",
                "--disable-extensions",
                "--disable-background-mode",
                "--metrics-recording-only",
                "--host-resolver-rules=MAP * ~NOTFOUND",
                "--new-window",
                "about:blank",
                "about:blank",
            ])
            .spawn()
            .unwrap()
    };
    unsafe {
        let app = Browser(spawn());
        let pid = app.0.id();
        wait(|| !browser_windows(pid).is_empty());
        sleep(Duration::from_millis(900));
        let a = browser_windows(pid)[0];
        let mut second = spawn();
        wait(|| browser_windows(pid).len() >= 2);
        let b = browser_windows(pid).into_iter().find(|h| *h != a).unwrap();
        sleep(Duration::from_millis(900));
        assert!(second.try_wait().is_ok_and(|v| v.is_some()));
        assert_eq!(shell::window_pid(a), pid);
        assert_eq!(shell::window_pid(b), pid);
        println!("isolated browser ready, 2 windows, 2 blank URLs requested per window");
        let mut foreground = 0;
        for i in 0..24 {
            let zoom = i % 3 != 0;
            let both = i % 4 == 0;
            let mode = if zoom { SW_MAXIMIZE } else { SW_RESTORE };
            if IsZoomed(a).as_bool() != zoom {
                let _ = ShowWindowAsync(a, mode);
            }
            wait(|| IsZoomed(a).as_bool() == zoom && !IsIconic(a).as_bool());
            if IsZoomed(b).as_bool() {
                let _ = ShowWindowAsync(b, SW_RESTORE);
                wait(|| !IsZoomed(b).as_bool());
            }
            sleep(Duration::from_millis(80));
            let normal = placement(a).rcNormalPosition;
            let other = placement(b).rcNormalPosition;
            PostMessageW(a, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0)).unwrap();
            if both {
                PostMessageW(b, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0)).unwrap();
            }
            wait(|| IsIconic(a).as_bool() && IsIconic(b).as_bool() == both);
            let marked = placement(a).flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0;
            let list = if both { vec![a, b, a] } else { vec![a] };
            let _ = shell::take_restore_counts();
            if i % 2 == 0 {
                crate::genie::restore_all(a, &list);
                let n = if both { 2 } else { 1 };
                assert_eq!(shell::take_restore_counts(), (n, n));
            } else {
                crate::genie::restore_async(a, list);
            }
            wait(|| !IsIconic(a).as_bool() && !IsIconic(b).as_bool());
            sleep(Duration::from_millis(90));
            foreground += (GetForegroundWindow() == a) as usize;
            assert_eq!(IsZoomed(a).as_bool(), zoom, "case={i}, WPF flag={marked}");
            assert!(!IsZoomed(b).as_bool());
            assert_eq!(placement(a).rcNormalPosition, normal, "case={i}");
            assert_eq!(placement(b).rcNormalPosition, other);
        }
        println!(
            "24 SC_MINIMIZE / Dock restores, 16 maximized, 8 normal, 6 mixed groups; foreground matches={foreground}"
        );
        let id = Id(a, pid);
        let mut e = Entry { id, bounds: RECT::default(), app: "chrome".into(), layout: None, title: String::new() };
        for i in 0..8 {
            let zoom = i % 2 == 0;
            if IsZoomed(a).as_bool() != zoom {
                let _ = ShowWindowAsync(a, if zoom { SW_MAXIMIZE } else { SW_RESTORE });
            }
            wait(|| IsZoomed(a).as_bool() == zoom);
            sleep(Duration::from_millis(90));
            e.remember();
            let normal = placement(a).rcNormalPosition;
            e.id.park();
            wait(|| IsIconic(a).as_bool());
            e.restore();
            wait(|| !IsIconic(a).as_bool());
            sleep(Duration::from_millis(90));
            assert_eq!(IsZoomed(a).as_bool(), zoom);
            assert_eq!(placement(a).rcNormalPosition, normal);
        }
        println!("8 Stage park/restore with layout checks");
    }
}

#[test]
#[ignore = "private Win32 desktop, synthetic windows only"]
fn close_during_handoff_live() {
    unsafe {
        for after_dissolve_starts in [false, true] {
            let (mut r, list) = windows();
            delay(&mut r, 45);
            let old = r.groups[0][0].id;
            let id = r.groups[2][0].id;
            assert!(r.request(id, false, None));
            r.intent = Some((id, false));
            let start = Instant::now();
            while !r.flight.as_ref().is_some_and(|f| {
                if after_dissolve_starts {
                    f.landed.is_some()
                } else {
                    f.restoring.is_some()
                }
            }) {
                assert!(start.elapsed().as_secs() < 2);
                pump(&mut r);
                r.frame();
                std::thread::sleep(Duration::from_millis(1));
            }
            DestroyWindow(id.0).unwrap();
            delay(&mut r, 620);
            let shown = list.iter().filter(|e| e.id.valid() && !IsIconic(e.id.0).as_bool()).count();
            println!("closed during dissolve={after_dissolve_starts}, visible={shown}");
            assert_eq!(shown, 1);
            assert!(!old.marked() && !IsIconic(old.0).as_bool());
            assert!(r.flight.is_none() && r.pending().is_none());
            close(r, &list);
        }
    }
}

#[test]
#[ignore = "private Win32 desktop, synthetic windows only"]
fn redirect_during_async_restore_live() {
    interrupted_restore(Duration::ZERO)
}

#[test]
#[ignore = "private Windows test desktop and delayed synthetic window"]
fn slow_app_retarget_live() {
    interrupted_restore(Duration::from_millis(580))
}

#[test]
#[ignore = "private Win32 desktop: worker holds a restore request for 580 ms"]
fn slow_app_handoff_live() {
    run_delayed_restore(Duration::from_millis(580), false);
}

#[test]
#[ignore = "private desktop, receiver does not process its restore within the budget"]
fn unresponsive_cover_live() {
    run_delayed_restore(Duration::from_millis(1600), false);
}

fn interrupted_restore(wait: Duration) {
    run_delayed_restore(wait, true);
}

fn run_delayed_restore(wait: Duration, redirect: bool) {
    use std::sync::mpsc;
    unsafe {
        let (mut r, mut list) = windows();
        delay(&mut r, 60);
        let (ready, window) = mpsc::sync_channel(0);
        let (next, commands) = mpsc::sync_channel(0);
        let worker = std::thread::spawn(move || {
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Slow restore"),
                WS_OVERLAPPEDWINDOW,
                180,
                160,
                640,
                480,
                None,
                None,
                GetModuleHandleW(None).unwrap(),
                None,
            )
            .unwrap();
            let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
            ready.send(h.0 as usize).unwrap();
            // Simulate a window whose thread has not yet run its posted restore.
            while commands.recv_timeout(Duration::from_secs(6)).unwrap_or(false) {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                ready.send(h.0 as usize).unwrap();
            }
            DestroyWindow(h).unwrap();
        });
        let h = HWND(window.recv_timeout(Duration::from_secs(4)).unwrap() as *mut _);
        let id = Id(h, shell::window_pid(h));
        SetPropW(h, MARK, HANDLE(id.1 as usize as *mut _)).unwrap();
        assert!(id.marked() && IsIconic(h).as_bool());
        r.groups.push(vec![Entry {
            id,
            bounds: rect(180, 160, 640, 480),
            app: "lag".into(),
            title: "slow".into(),
            layout: None,
        }]);
        let destination = r.groups[2][0].id;
        assert!(r.request(id, false, None));
        r.intent = Some((id, false));
        let start = Instant::now();
        while r.pending().is_some() {
            assert!(start.elapsed().as_secs() < 3);
            pump(&mut r);
            r.frame();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(IsIconic(h).as_bool());
        if !redirect {
            let start = Instant::now();
            let mut gap = None;
            let mut wakeups = 0;
            while start.elapsed() < wait {
                pump(&mut r);
                if r.needs_frame() {
                    r.frame();
                    wakeups += 1;
                }
                if gap.is_none()
                    && IsIconic(h).as_bool()
                    && !r.flight.as_ref().is_some_and(|f| f.restoring.is_some() && f.find(id).is_some())
                {
                    gap = Some(start.elapsed());
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            RAILS.set(vec![r]);
            if wait > MAX_RESTORE_WAIT {
                assert!(!transitioning() && !animating(), "expired cover still active");
            }
            let repeat_claimed = activate_parked(h);
            let mut r = RAILS.take().pop().unwrap();
            println!("wait={wait:?} gap_at={gap:?} repeat_claimed={repeat_claimed} checked={wakeups}");
            next.send(true).unwrap();
            window.recv_timeout(Duration::from_secs(3)).unwrap();
            delay(&mut r, 335);
            assert!(!IsIconic(h).as_bool());
            assert!(r.pending().is_none() && r.flight.is_none());
            next.send(false).unwrap();
            worker.join().unwrap();
            r.retain_live();
            close(r, &list);
            if wait > MAX_RESTORE_WAIT {
                assert!(gap.is_some_and(|at| at + Duration::from_millis(50) >= MAX_RESTORE_WAIT));
                assert!(!repeat_claimed, "a stalled request must allow retry after expiry");
            } else {
                assert!(gap.is_none() && repeat_claimed, "gap_at={gap:?} repeat_claimed={repeat_claimed}");
            }
            return;
        }
        delay(&mut r, wait.as_millis() as u64);
        assert!(r.request(destination, false, None));
        r.intent = Some((destination, false));
        // Deliver the previous restore only AFTER the third request.
        next.send(true).unwrap();
        window.recv_timeout(Duration::from_secs(3)).unwrap();
        let early_leak = !IsIconic(h).as_bool();
        delay(&mut r, 660);
        next.send(true).unwrap();
        window.recv_timeout(Duration::from_secs(3)).unwrap();
        let corrected = id.marked() && IsIconic(h).as_bool();
        println!("early previous window exposed={early_leak}, final parked={corrected}");
        assert!(!destination.marked() && !IsIconic(destination.0).as_bool());
        next.send(false).unwrap();
        worker.join().unwrap();
        r.retain_live();
        list.retain(|e| e.id.valid());
        close(r, &list);
        assert!(!early_leak && corrected);
    }
}

#[test]
#[ignore = "private Win32 desktop, synthetic windows only"]
fn moving_takeoff_and_pointer_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 50);
        SIDEBAR.set(true);
        r.open = true;
        r.reveal.v = 1.;
        r.paint();
        let i = 1;
        r.lift[i].v = 0.4;
        r.painted = Some(Instant::now() - Duration::from_millis(10));
        r.paint();
        let (id, pose) = r.cards[i].unwrap();
        assert!(pose.velocity[2] > 0.);
        let p = POINT {
            x: r.screen.left + pose.bounds.left + 10,
            y: r.screen.top + pose.bounds.top + height(pose.bounds) / 2,
        };
        assert_eq!(r.index(p), Some(i));
        r.event_at(WM_LBUTTONDOWN, 0, Some(p));
        assert_eq!(r.drag.unwrap().0, id);
        r.event_at(WM_LBUTTONUP, 0, Some(p));
        assert_eq!(r.pending(), Some(id));
        r.intent = Some((id, false));
        let track = r.flight.as_ref().unwrap().find(id).unwrap();
        assert_eq!(track.origin, pose);
        assert_eq!(track.last.get(), pose);
        delay(&mut r, 650);
        assert!(r.flight.is_none() && !id.marked());
        println!("moving takeoff position, size, alpha, velocity and delivered click verified");
        close(r, &list);
    }
}

#[test]
#[ignore = "dedicated Windows test desktop, no external input"]
fn peek_reentered_from_dock_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 60);
        r.wallpaper(false);
        delay(&mut r, 100);
        let id = list[0].id;
        let rendered = r.flight.as_ref().unwrap().find(id).unwrap().last.get();
        assert!(r.request(id, false, None));
        assert_eq!(r.pending(), Some(id), "Dock bypassed desktop return");
        r.intent = Some((id, false));
        let f = r.flight.as_ref().unwrap();
        assert_eq!(f.find(id).unwrap().origin, rendered);
        delay(&mut r, 590);
        assert!(r.flight.is_none() && r.peek.is_none());
        assert!(!IsIconic(id.0).as_bool() && !id.marked());
        close(r, &list);
    }
}

#[test]
#[ignore = "dedicated Windows test desktop, no external input"]
fn join_during_switch_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 70);
        let (a, b, c) = (list[0].id, list[1].id, list[2].id);
        assert!(r.request(b, false, None));
        r.intent = Some((b, false));
        delay(&mut r, 142);
        let render = r.flight.as_ref().unwrap().find(b).unwrap().last.get();
        assert!(r.request(c, true, None));
        r.intent = Some((c, false));
        let f = r.flight.as_ref().unwrap();
        assert_eq!(f.find(b).map(|t| t.origin), Some(render), "Shift joined an invisible pending window");
        assert!(f.find(a).is_some());
        delay(&mut r, 620);
        assert!(r.groups[0].len() == 2 && r.pending().is_none());
        for e in &list {
            let out = e.id != b && e.id != c;
            assert_eq!(e.id.marked(), out);
            assert_eq!(IsIconic(e.id.0).as_bool(), out);
        }
        // When leaving the pair both peers must depart, even before the next reversal.
        assert!(r.request(a, false, None));
        r.intent = Some((a, false));
        delay(&mut r, 85);
        let first = r.flight.as_ref().unwrap();
        let b_visible = first.find(b).expect("second window vanished on departure").last.get();
        assert!(b_visible.alpha.value > 0.);
        assert!(r.request(b, false, None));
        r.intent = Some((b, false));
        assert_eq!(r.flight.as_ref().unwrap().find(b).unwrap().origin, b_visible);
        delay(&mut r, 580);
        assert!(a.marked() && !b.marked() && !c.marked());
        close(r, &list);
    }
}

#[test]
#[ignore = "temporary windows on two independent rails on an isolated desktop"]
fn newest_focus_intent_live() {
    unsafe {
        let (mut left, l) = windows();
        let (mut right, r) = windows();
        delay(&mut left, 60);
        let first = l[1].id;
        let last = r[2].id;
        let before = shell::FOCUS_CALLS.load(Ordering::Relaxed);
        assert!(left.request(first, false, None));
        delay(&mut left, 43);
        assert!(left.focus.current());
        assert!(right.request(last, false, None));
        assert!(right.focus.current() && !left.focus.current());
        // The first visual handoff must still run, but may not reclaim focus.
        delay(&mut left, 650);
        assert!(!IsIconic(first.0).as_bool() && !first.marked());
        assert_eq!(shell::FOCUS_CALLS.load(Ordering::Relaxed), before);
        let newer = std::thread::spawn(shell::FocusRequest::claim).join().unwrap();
        assert!(newer.current() && !right.focus.current());
        delay(&mut right, 650);
        assert!(!IsIconic(last.0).as_bool() && !last.marked());
        assert_eq!(shell::FOCUS_CALLS.load(Ordering::Relaxed), before);
        close(left, &l);
        close(right, &r);
    }
}

// Verify the combined path: a nearly invisible row can still have a fully
// actionable app badge because its live thumbnail is on the flight host.
#[test]
#[ignore = "synthetic pointer on a private Windows test desktop"]
fn returning_badge_reversal_live() {
    unsafe {
        let (mut rail, list) = windows();
        pump(&mut rail);
        SIDEBAR.set(true);
        rail.open = true;
        rail.reveal.v = 1.;
        rail.paint();
        assert!(rail.wide() && rail.visible == 4);
        let a = list[0].id;
        let b = list[1].id;
        let side = rail.px((44. * rail.unit()).clamp(36., 50.)) as u32;
        let mut icon = tiny_skia::Pixmap::new(side, side).unwrap();
        icon.fill(tiny_skia::Color::from_rgba8(32, 56, 78, 255));
        rail.icons.push((a, Some(icon)));
        let calls = shell::FOCUS_CALLS.load(Ordering::Relaxed);
        rail.choose(b, false, 0);
        assert_eq!(rail.pending(), Some(b));
        rail.intent = Some((b, false));
        let f = rail.flight.as_ref().unwrap();
        let host = f.host;
        let card = f.card_alpha(a);
        assert!(rail.rows.start.is_some());
        assert_eq!(rail.rows.ids[0], Some(a));
        let (bounds, alpha) = rail.badge_bounds[0].unwrap();
        assert!(rail.card_visibility(0) < 0.15 && alpha > 0.5);
        assert_eq!(rail.cards[0].unwrap().1.alpha.value, rail.card_visibility(0) * card);
        let point = POINT { x: rail.area.left + bounds.left + 1, y: rail.area.top + bounds.bottom - 1 };
        assert_eq!(rail.index(point), Some(0));
        rail.event_at(WM_LBUTTONDOWN, 0, Some(point));
        assert_eq!(rail.drag.unwrap().0, a);
        // The first badge is already clickable. Deliver release after
        // the two normal compositor steps that park the outgoing window.
        rail.frame();
        rail.frame();
        pump(&mut rail);
        assert!(a.marked() && b.marked());
        let last = rail.flight.as_ref().unwrap().find(a).unwrap().last.get();
        rail.event_at(WM_LBUTTONUP, 0, Some(point));
        assert_eq!(rail.intent, Some((a, true)));
        rail.intent = Some((a, false));
        let f = rail.flight.as_ref().unwrap();
        assert_eq!(f.host, host);
        assert_eq!(f.find(a).unwrap().origin, last);
        let deadline = Instant::now() + Duration::from_secs(3);
        while rail.needs_frame() || rail.flight.is_some() {
            assert!(Instant::now() < deadline);
            pump(&mut rail);
            rail.frame();
        }
        pump(&mut rail);
        assert_eq!(rail.groups[0][0].id, a);
        assert!(rail.pending().is_none() && rail.scratch.is_none());
        assert_eq!(calls, shell::FOCUS_CALLS.load(Ordering::Relaxed));
        for e in &list {
            assert_eq!(e.id.marked(), e.id != a);
            assert_eq!(IsIconic(e.id.0).as_bool(), e.id != a);
        }
        rail.collapse();
        assert!(rail.badge_bounds.iter().all(Option::is_none));
        assert_eq!(rail.index(point), None);
        assert!(!rail.needs_frame());
        close(rail, &list);
    }
}

#[test]
#[ignore = "maximize only a private fixture during its incoming preview"]
fn maximize_while_incoming_live() {
    unsafe {
        let (mut rail, list) = windows();
        pump(&mut rail);
        let b = list[1].id;
        let c = list[2].id;
        let placement = || {
            let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            GetWindowPlacement(b.0, &mut p).unwrap();
            p.rcNormalPosition
        };
        let normal = placement();
        let start = |rail: &mut Rail, id| {
            assert!(rail.request(id, false, None));
            assert_eq!(rail.pending(), Some(id));
            rail.intent = Some((id, false));
            rail.frame();
            rail.frame();
            pump(rail);
        };
        let settle = |rail: &mut Rail| {
            let until = Instant::now() + Duration::from_secs(3);
            while rail.flight.is_some() {
                assert!(Instant::now() < until);
                pump(rail);
                rail.frame();
            }
            pump(rail);
            assert!(rail.pending().is_none());
        };
        let calls = shell::FOCUS_CALLS.load(Ordering::Relaxed);
        start(&mut rail, b);
        assert!(rail.flight.is_some() && b.marked());
        let _ = ShowWindow(b.0, SW_MAXIMIZE);
        assert!(IsZoomed(b.0).as_bool());
        let mut expected = RECT::default();
        GetWindowRect(b.0, &mut expected).unwrap();
        rail.follow_visible(b, visible_list(&list, &[]));
        settle(&mut rail);
        for again in [false, true] {
            if again {
                start(&mut rail, c);
                settle(&mut rail);
                assert!(b.marked() && IsIconic(b.0).as_bool());
                start(&mut rail, b);
                settle(&mut rail);
            }
            let mut actual = RECT::default();
            GetWindowRect(b.0, &mut actual).unwrap();
            assert_eq!(rail.groups[0][0].id, b);
            assert!(
                IsZoomed(b.0).as_bool() && !b.marked(),
                "second switch={again}, zoomed={}, parked={}, rect={actual:?}",
                IsZoomed(b.0).as_bool(),
                b.marked()
            );
            assert_eq!(actual, expected);
            assert_eq!(placement(), normal);
            assert_eq!(calls, shell::FOCUS_CALLS.load(Ordering::Relaxed));
        }
        close(rail, &list);
    }
}

#[test]
#[ignore = "dedicated Windows test desktop, synthetic pointer messages only"]
fn stage_batched_input_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 70);
        r.open = true;
        r.reveal.v = 1.;
        r.paint();
        let rendered = r.painted;
        for n in 0..401 {
            let p = r.slot(n % 3);
            let hit = POINT { x: r.area.left + p.left + 40, y: r.area.top + p.top + 30 };
            r.event_at(WM_MOUSEMOVE, 0, Some(hit));
        }
        assert_eq!(r.hot, Some(400 % 3));
        assert_eq!(r.painted, rendered);
        assert!(r.animating);
        r.frame();
        assert!(r.painted > rendered);
        let rendered = r.painted;
        for _ in 0..100 {
            r.event_at(WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, None);
        }
        assert_eq!(r.painted, rendered);
        assert_eq!(r.scroll.goal, (r.available() - 1) as f32);
        r.frame();
        assert!(r.painted > rendered);
        close(r, &list);
    }
}

#[test]
#[ignore = "temporary window geometry on the isolated test desktop"]
fn resize_while_active_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 50);
        let (a, b) = (list[0].id, list[1].id);
        SetWindowPos(a.0, None, 438, 208, 486, 333, SWP_NOZORDER | SWP_NOACTIVATE).unwrap();
        let mut actual = RECT::default();
        GetWindowRect(a.0, &mut actual).unwrap();
        assert_ne!(list[0].bounds, actual);
        assert!(r.request(b, false, None));
        r.intent = Some((b, false));
        let first = r.flight.as_ref().unwrap().find(a).unwrap();
        assert_eq!(first.origin.bounds, local(actual, r.screen));
        delay(&mut r, 90);
        assert!(r.request(a, false, None));
        r.intent = Some((a, false));
        let dest = r.flight.as_ref().unwrap().find(a).unwrap().dest;
        assert_eq!(dest, local(actual, r.screen));
        delay(&mut r, 590);
        let mut restored = RECT::default();
        GetWindowRect(a.0, &mut restored).unwrap();
        assert_eq!(actual, restored);
        close(r, &list);
    }
}

#[test]
#[ignore = "dedicated Windows test desktop, no external input"]
fn wallpaper_during_priming_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 70);
        let (a, b) = (list[0].id, list[1].id);
        assert!(r.request(b, false, None));
        r.intent = Some((b, false));
        r.frame();
        assert!(r.flight.as_ref().unwrap().priming);
        let frame = r.flight.as_ref().unwrap().find(a).unwrap().last.get();
        r.wallpaper(false);
        let preserved = r.flight.as_ref().and_then(|f| f.find(a)).is_some_and(|t| t.last.get() == frame);
        delay(&mut r, 510);
        let unparked = list.iter().filter(|e| !e.id.marked() || !IsIconic(e.id.0).as_bool()).count();
        println!("inherited original frame={preserved}, windows still visible={unparked}");
        assert_eq!(r.peek, Some(b));
        assert_eq!(unparked, 0);
        assert!(preserved);
        r.wallpaper(false);
        delay(&mut r, 580);
        assert!(!b.marked() && a.marked() && !IsIconic(b.0).as_bool());
        close(r, &list);
    }
}

#[test]
#[ignore = "dedicated Windows test desktop, no external input"]
fn wallpaper_switch_target_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 70);
        let (a, b) = (list[0].id, list[1].id);
        r.wallpaper(false);
        delay(&mut r, 98);
        let frame = r.flight.as_ref().unwrap().find(a).unwrap().last.get();
        assert!(frame.velocity[0].abs() > 10.);
        assert!(r.request(b, false, None));
        assert_eq!(r.pending(), Some(b));
        r.intent = Some((b, false));
        assert_eq!(r.flight.as_ref().unwrap().find(a).map(|t| t.last.get()), Some(frame));
        delay(&mut r, 560);
        assert!(r.peek.is_none() && r.flight.is_none() && !b.marked() && a.marked());
        close(r, &list);
    }
}

#[test]
#[ignore = "dedicated Windows test desktop, no external input"]
fn wallpaper_while_joining_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 70);
        let (a, b) = (list[0].id, list[1].id);
        assert!(r.request(b, true, None));
        r.intent = Some((b, false));
        delay(&mut r, 90);
        let prior = r.flight.as_ref().unwrap().find(b).unwrap().last.get();
        r.wallpaper(false);
        assert_eq!(r.peek, Some(b));
        assert_eq!(r.pending(), None);
        assert_eq!(r.flight.as_ref().unwrap().find(b).unwrap().last.get(), prior);
        delay(&mut r, 110);
        let av = r.flight.as_ref().unwrap().find(a).unwrap().last.get();
        r.wallpaper(false);
        assert_eq!(r.flight.as_ref().unwrap().find(a).unwrap().last.get(), av);
        delay(&mut r, 570);
        assert!(r.peek.is_none() && r.flight.is_none() && !b.marked() && !a.marked());
        assert_eq!(list.iter().filter(|e| !IsIconic(e.id.0).as_bool()).count(), 2);
        close(r, &list);
    }
}

fn visible_list(list: &[Entry], omitted: &[Id]) -> Vec<shell::AppWindow> {
    list.iter()
        .filter(|e| e.id.valid() && !omitted.contains(&e.id))
        .map(|e| shell::AppWindow {
            hwnd: e.id.0,
            pid: e.id.1,
            title: e.title.clone(),
            exe: Some(e.app.clone()),
            aumid: None,
            window_aumid: None,
            profile_directory: None,
            relaunch: None,
        })
        .collect()
}

#[test]
#[ignore = "dedicated Windows test desktop, no external input"]
fn parked_window_temporarily_absent_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 90);
        let (b, c, d) = (list[1].id, list[2].id, list[3].id);
        let joined = r.groups.remove(2);
        r.groups[1].extend(joined);
        let layout = r.groups[1][1].layout.unwrap();
        let bounds = r.groups[1][1].bounds;
        assert!(b.marked() && c.marked() && d.marked());
        let first = visible_list(&list, &[c, d]);
        r.update_entries(first);
        assert!(!r.groups.iter().flatten().any(|e| [c, d].contains(&e.id)));
        // No timer, only process the next list supplied by the shell.
        for _ in 0..8 {
            r.update_entries(visible_list(&list, &[c, d]));
        }
        DestroyWindow(d.0).unwrap();
        let all = visible_list(&list, &[]);
        r.update_entries(all);
        assert!(r.groups.iter().flatten().any(|e| e.id == c), "the parked window never returned");
        let group = r.groups.iter().find(|g| g.iter().any(|e| e.id == b)).unwrap();
        let restored = group.iter().find(|e| e.id == c).expect("lost the join");
        assert_eq!(restored.bounds, bounds);
        assert_eq!(restored.layout.unwrap().rcNormalPosition, layout.rcNormalPosition);
        assert_eq!(r.groups.iter().flatten().count(), 6);
        assert!(r.absent.is_empty(), "closed or restored windows leaked metadata");
        r.update_entries(visible_list(&list, &[b, c]));
        r.update_entries(visible_list(&list, &[]));
        assert_eq!(r.groups.iter().find(|g| g.iter().any(|e| e.id == b)).unwrap().len(), 2);
        assert!(r.request(c, false, None));
        r.intent = Some((c, false));
        delay(&mut r, 550);
        assert!(!c.marked() && !b.marked() && !IsIconic(b.0).as_bool() && !IsIconic(c.0).as_bool());
        close(r, &list);
    }
}

#[test]
#[ignore = "private Windows test desktop and synthetic windows"]
fn close_reverses_from_last_pixel_live() {
    unsafe {
        let (mut r, list) = windows();
        delay(&mut r, 70);
        let outgoing = list[0].id;
        for (n, wait) in [59, 142, 282].into_iter().enumerate() {
            let id = list[1 + n].id;
            assert!(r.request(id, false, None));
            r.intent = Some((id, false));
            delay(&mut r, wait);
            let flight = r.flight.as_ref().unwrap();
            let host = flight.host;
            let pose = flight.find(outgoing).unwrap().last.get();
            assert!(outgoing.marked());
            DestroyWindow(id.0).unwrap();
            r.frame();
            let returning = r.flight.as_ref().expect("closing the target must not snap the prior window back");
            assert_eq!(returning.host, host);
            assert_eq!(r.pending(), Some(outgoing));
            assert_eq!(returning.find(outgoing).unwrap().origin, pose);
            delay(&mut r, 600);
            assert!(!outgoing.marked() && !IsIconic(outgoing.0).as_bool());
            assert!(r.flight.is_none() && r.pending().is_none());
        }
        close(r, &list);
    }
}

#[test]
#[ignore = "private Win32 desktop, synthetic switcher selections, no keyboard input"]
fn switching_between_split_stages_live() {
    unsafe {
        let (mut rail, list) = windows();
        delay(&mut rail, 60);
        let (a, b, c) = (list[0].id, list[1].id, list[2].id);
        let host = rail.host;
        pick_host(host);
        TRACK_TAP.store(true, Ordering::Relaxed);
        RAILS.set(vec![rail]);
        let post = |id: Id| {
            let raw = id.0 .0 as usize;
            assert!(std::thread::spawn(move || from_switcher(HWND(raw as _))).join().unwrap());
        };
        let dispatch = || {
            let mut msg = MSG::default();
            assert!(PeekMessageW(&mut msg, host, PICK, PICK, PM_REMOVE).as_bool());
            DispatchMessageW(&msg);
            assert!(!PeekMessageW(&mut msg, host, PICK, PICK, PM_REMOVE).as_bool());
            let events = crate::EVENTS.take();
            let mut wakes = 0;
            for e in events {
                if let crate::Ev::Stage(h, PICK, w, p) = e {
                    event(h, PICK, w, p);
                    wakes += 1;
                }
            }
            assert_eq!(wakes, 1);
        };
        // Coalesce input while leaving the switcher responsive. A newer Dock
        // selection must take precedence over the queued Alt+Tab choice.
        post(b);
        post(c);
        let _newer = shell::FocusRequest::claim();
        dispatch();
        RAILS.with(|v| assert!(v.borrow()[0].pending().is_none()));
        post(c);
        post(b);
        dispatch();
        let mut rails = RAILS.take();
        let mut rail = rails.pop().unwrap();
        assert_eq!(rail.pending(), Some(b));
        assert!(rail.focus.current());
        rail.intent = Some((b, false));
        delay(&mut rail, 95);
        let origin = rail.flight.as_ref().unwrap().find(b).unwrap().last.get();
        RAILS.set(vec![rail]);
        post(c);
        dispatch();
        let mut rail = RAILS.take().pop().unwrap();
        assert_eq!(rail.pending(), Some(c));
        assert_eq!(rail.flight.as_ref().unwrap().find(b).unwrap().origin, origin);
        rail.intent = Some((c, false));
        delay(&mut rail, 610);
        assert!(a.marked() && b.marked() && !c.marked());
        for e in &list {
            assert_eq!(IsIconic(e.id.0).as_bool(), e.id != c);
        }
        RAILS.set(vec![rail]);
        post(b);
        DestroyWindow(b.0).unwrap();
        dispatch();
        let rail = RAILS.take().pop().unwrap();
        assert!(rail.pending().is_none() && !c.marked());
        pick_host(HWND::default());
        TRACK_TAP.store(false, Ordering::Relaxed);
        assert!(!from_switcher(a.0));
        close(rail, &list);
    }
}

#[test]
#[ignore = "private Win32 desktop, fake minimize timestamps"]
fn minimize_notice_order_live() {
    unsafe {
        let (mut rail, list) = windows();
        delay(&mut rail, 50);
        let id = list[1].id;
        RemovePropW(id.0, MARK).unwrap();
        rail.restoring.push((id, 2));
        RAILS.set(vec![rail]);
        assert!(minimize_event(id.0, u32::MAX - 3));
        RAILS.with(|v| assert_eq!(v.borrow()[0].restoring.len(), 1));
        assert!(!minimize_event(id.0, 30));
        let rail = RAILS.take().pop().unwrap();
        assert!(rail.restoring.is_empty());
        close(rail, &list);
    }
}

#[test]
#[ignore = "synthetic foreground notifications and real Win32 fixture windows only"]
fn visible_target_handoff_live() {
    unsafe {
        let (mut rail, list) = windows();
        pump(&mut rail);
        let (b, c) = (list[1].id, list[2].id);
        assert!(b.marked() && IsIconic(b.0).as_bool());
        // 应用自行还原时，停放标记比窗口的真实状态晚一步更新。
        let _ = ShowWindow(b.0, SW_SHOWNOACTIVATE);
        assert!(b.marked() && !IsIconic(b.0).as_bool());
        assert!(rail.request_as(b, false, None, None, Some(rect(360, 850, 48, 48))));
        assert!(rail.flight.is_none() && rail.pending().is_none(), "visible window got a second landing");
        pump(&mut rail);
        assert!(!b.marked() && !IsIconic(b.0).as_bool());
        // 真正停放的窗口仍从图标飞入。飞行中目标自行还原则交回真实窗口。
        assert!(rail.request_as(c, false, None, None, Some(rect(412, 850, 48, 48))));
        assert_eq!(rail.pending(), Some(c));
        rail.intent = Some((c, false));
        rail.motion_tick();
        pump(&mut rail);
        assert!(rail.flight.as_ref().unwrap().find(c).is_some());
        let calls = shell::FOCUS_CALLS.load(Ordering::Relaxed);
        let _ = ShowWindow(c.0, SW_SHOWNOACTIVATE);
        rail.motion_tick();
        assert!(rail.pending().is_none());
        assert!(rail.flight.as_ref().is_none_or(|f| f.find(c).is_none()));
        pump(&mut rail);
        assert!(b.marked() && IsIconic(b.0).as_bool());
        assert!(!c.marked() && !IsIconic(c.0).as_bool());
        assert_eq!(calls, shell::FOCUS_CALLS.load(Ordering::Relaxed));
        close(rail, &list);
    }
}

#[test]
#[ignore = "synthetic foreground notifications and real Win32 fixture windows only"]
fn external_foreground_redirect_live() {
    unsafe {
        let (mut rail, list) = windows();
        delay(&mut rail, 75);
        let (a, b, c, d) = (list[0].id, list[1].id, list[2].id, list[3].id);
        assert!(rail.request(b, false, None));
        rail.intent = Some((b, false));
        delay(&mut rail, 110);
        let f = rail.flight.as_ref().unwrap();
        let host = f.host;
        let before = f.find(b).unwrap().last.get();
        let a0 = f.find(a).unwrap().last.get();
        // A newly raised app is already visible when EVENT_SYSTEM_FOREGROUND arrives.
        let _ = ShowWindow(c.0, SW_SHOWNOACTIVATE);
        let count = shell::FOCUS_CALLS.load(Ordering::Relaxed);
        rail.follow_visible(c, visible_list(&list, &[]));
        assert!(rail.intent.is_none());
        assert!(!c.marked() && !IsIconic(c.0).as_bool());
        let f = rail.flight.as_ref().expect("do not throw away the in-flight handoff");
        assert_eq!(host, f.host);
        assert!(f.find(c).is_none(), "already visible app must not have a duplicate preview");
        assert_eq!(f.find(b).unwrap().last.get(), before);
        assert_eq!(f.find(a).unwrap().last.get(), a0);
        delay(&mut rail, 65);
        let b1 = rail.flight.as_ref().unwrap().find(b).unwrap().last.get();
        assert!(rail.request(b, false, None));
        rail.intent = Some((b, false));
        assert_eq!(rail.flight.as_ref().unwrap().find(b).unwrap().origin, b1);
        delay(&mut rail, 115);
        let _ = ShowWindow(d.0, SW_SHOWNOACTIVATE);
        rail.follow_visible(d, visible_list(&list, &[]));
        delay(&mut rail, 610);
        assert!(rail.pending().is_none() && rail.flight.is_none());
        for e in &list {
            assert_eq!(e.id.marked(), e.id != d);
            assert_eq!(IsIconic(e.id.0).as_bool(), e.id != d);
        }
        assert_eq!(shell::FOCUS_CALLS.load(Ordering::Relaxed), count);
        close(rail, &list);
    }
}

#[test]
#[ignore = "private Win32 desktop, synthetic screen geometry, no display settings changed"]
fn preserve_motion_on_dpi_live() {
    unsafe {
        let (mut rail, list) = windows();
        delay(&mut rail, 55);
        let a = list[0].id;
        let b = list[1].id;
        let c = list[2].id;
        let host = rail.host;
        assert!(rail.request(b, false, None));
        rail.intent = Some((b, false));
        delay(&mut rail, 99);
        let f = rail.flight.as_ref().unwrap();
        let motion = f.host;
        let before = f.find(b).unwrap().last.get();
        let mut screen = display::Display::primary();
        screen.scale = if (screen.scale - 1.5).abs() < 0.01 { 1.25 } else { 1.5 };
        let mut secondary = screen;
        secondary.rect = rect(screen.rect.left - 1280, screen.rect.top - 240, 1280, 1024);
        secondary.primary = false;
        let mut rails = vec![rail];
        for displays in [vec![screen], vec![screen, secondary], vec![screen]] {
            rails = replace_displays(rails, &displays);
            let r = &rails[0];
            println!(
                "DPI {:.2}, screens {}, same host={}, pending={}, parked={}",
                screen.scale,
                displays.len(),
                r.host == host,
                r.pending() == Some(b),
                list.iter().filter(|e| e.id.marked()).count()
            );
            assert_eq!(r.host, host);
            assert_eq!(r.pending(), Some(b));
            assert_eq!(rails.len(), displays.len());
            assert_eq!(r.scale, screen.scale as f32);
            assert!(a.marked() && b.marked() && c.marked());
            assert_eq!(r.flight.as_ref().unwrap().host, motion);
            assert_eq!(r.flight.as_ref().unwrap().find(b).unwrap().last.get(), before);
        }
        let mut rail = rails.pop().unwrap();
        delay(&mut rail, 580);
        for e in &list {
            assert_eq!(e.id.marked(), e.id != b);
            assert_eq!(IsIconic(e.id.0).as_bool(), e.id != b);
        }
        close(rail, &list);
    }
}

#[test]
#[ignore = "isolated Win32 test desktop: choose a parked window from the Dock"]
fn stage_dock_origin_live() {
    unsafe {
        let (mut rail, list) = windows();
        delay(&mut rail, 60);
        let (a, b, c) = (list[0].id, list[1].id, list[2].id);
        let screen = rail.screen;
        let choose_dock = |r: Rail, id: Id, icon: RECT| {
            RAILS.set(vec![r]);
            assert!(activate_from_dock(id.0, || icon));
            let mut r = RAILS.take().pop().unwrap();
            assert_eq!(r.pending(), Some(id));
            r.intent = Some((id, false));
            r
        };
        let bottom = rect(screen.left + 720, screen.bottom - 78, 54, 54);
        let left = rect(screen.left + 8, screen.top + 563, 50, 50);
        let right = rect(screen.right - 72, screen.top + 380, 62, 62);
        let at_icon = |r: &Rail, id: Id, icon: RECT| {
            let p = r.flight.as_ref().unwrap().find(id).unwrap().origin.bounds;
            let icon = local(icon, screen);
            assert!(
                ((p.left + p.right) - (icon.left + icon.right)).abs() <= 1
                    && ((p.top + p.bottom) - (icon.top + icon.bottom)).abs() <= 1,
                "takeoff {p:?} should match clicked icon {icon:?}"
            );
            assert!(width(p) > 0 && height(p) > 0 && width(p) <= width(icon) && height(p) <= height(icon));
        };
        rail = choose_dock(rail, b, bottom);
        at_icon(&rail, b, bottom);
        delay(&mut rail, 87);
        let pixel = rail.flight.as_ref().unwrap().find(a).unwrap().last.get();
        rail = choose_dock(rail, a, left);
        assert_eq!(
            rail.flight.as_ref().unwrap().find(a).unwrap().origin,
            pixel,
            "a reversal must take the already submitted frame over a new icon origin"
        );
        delay(&mut rail, 605);
        assert!(!a.marked() && b.marked() && c.marked());
        rail = choose_dock(rail, c, left);
        at_icon(&rail, c, left);
        delay(&mut rail, 96);
        let pixel = rail.flight.as_ref().unwrap().find(c).unwrap().last.get();
        rail = choose_dock(rail, b, right);
        at_icon(&rail, b, right);
        assert_eq!(rail.flight.as_ref().unwrap().find(c).unwrap().origin, pixel);
        delay(&mut rail, 615);
        assert!(a.marked() && !b.marked() && c.marked());
        assert_eq!(rail.groups[0][0].id, b);
        assert!(rail.flight.is_none());
        close(rail, &list);
    }
}

#[test]
fn dock_pose_coordinates() {
    let monitor = rect(-2560, -180, 2560, 1440);
    let portrait = rect(-1800, 100, 480, 960);
    let icon = rect(-2550, 320, 80, 80);
    assert_eq!(dock_pose(icon, monitor, portrait).unwrap().bounds, rect(30, 500, 40, 80));
    assert!(dock_pose(rect(80, 900, 60, 60), monitor, portrait).is_none());
    assert!(dock_pose(rect(-700, 200, 0, 80), monitor, portrait).is_none());
}

#[test]
#[ignore = "private Win32 desktop, hand over a landed window to Genie"]
fn minimize_during_handoff_live() {
    unsafe {
        for landed in [false, true] {
            let (mut rail, list) = windows();
            delay(&mut rail, 60);
            let id = list[2].id;
            assert!(rail.request(id, false, None));
            rail.intent = Some((id, false));
            let start = Instant::now();
            while !rail.flight.as_ref().is_some_and(|f| if landed { f.landed.is_some() } else { f.restoring.is_some() })
            {
                pump(&mut rail);
                rail.frame();
                assert!(start.elapsed() < Duration::from_secs(2));
            }
            pump(&mut rail);
            assert!(!id.marked() && !IsIconic(id.0).as_bool());
            let _ = ShowWindow(id.0, SW_SHOWMINNOACTIVE);
            RAILS.set(vec![rail]);
            let tick = windows::Win32::System::SystemInformation::GetTickCount();
            assert!(!minimize_event(id.0, tick));
            let mut rail = RAILS.take().pop().unwrap();
            assert!(
                !rail.flight.as_ref().is_some_and(|f| f.find(id).is_some()),
                "Stage overlay still owns window when Genie takes over: landed={landed}"
            );
            delay(&mut rail, 500);
            assert!(IsIconic(id.0).as_bool() && !id.marked());
            close(rail, &list);
        }
    }
}
