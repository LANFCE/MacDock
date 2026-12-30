use super::*;

#[test]
fn rapid_repress_survives_previous_commit() {
    let tabs = Tabs::new();
    let mut last = 0;
    for i in 0..10000 {
        let next = tabs.press();
        tabs.finish(last);
        assert!(tabs.active());
        if i % 2 == 0 {
            tabs.deactivate();
        }
        assert!(tabs.release());
        assert!(!tabs.release());
        tabs.deactivate();
        assert!(!tabs.active());
        last = next;
    }
}

#[test]
fn held_alt_and_repeating_tab() {
    let tabs = Tabs::new();
    assert!(!tabs.release());
    let mut last = tabs.press();
    for _ in 0..10000 {
        let next = tabs.press();
        tabs.finish(last);
        assert!(tabs.active());
        last = next;
    }
    assert!(tabs.release());
    assert!(tabs.active());
    tabs.finish(last);
    assert!(!tabs.active());
}

/// Writes target/switcher_glide.png (the square half way from the first app to the third) and
/// target/switcher.png (settled), over the real screen. One app has no icon: its faint tile shows.
#[test]
#[ignore]
fn switcher_snapshot() {
    let _com = crate::platform::com::sta();
    let mut sw = Switcher {
        ticket: 0,
        hwnd: HWND::default(),
        shell: Shell::default(),
        icons: HashMap::new(),
        icon_px: 0,
        loader: None,
        apps: Vec::new(),
        sel: 0,
        shown: true,
        s: 1.0,
        pos: (0, 0),
        size: (1, 1),
        cell: 1.0,
        glass: None,
        glass_job: None,
        surface: None,
        label: None,
        shown_at: None,
        slide: None,
        vdm: None,
        mon: target_monitor(),
        this_screen: true,
        per_window: false,
        vis: 0,
        first: 0,
    };
    for (name, src) in [
        ("File Explorer", r"C:\Windows\explorer.exe"),
        ("Notepad", r"C:\Windows\System32\notepad.exe"),
        ("Command Prompt", r"C:\Windows\System32\cmd.exe"),
        ("Missing", r"C:\nowhere\missing.exe"),
        ("Registry Editor", r"C:\Windows\regedit.exe"),
    ] {
        let key = format!("exe:{src}");
        sw.icons.insert(key.clone(), Icon { name: name.into(), src: src.into(), exe: None, pm: None, px: 0, asked: 0 });
        sw.apps.push(App { icon: key.clone(), key, name: name.into(), wins: Vec::new() });
    }
    sw.place();
    let px = sw.icon_px;
    for ic in sw.icons.values_mut() {
        ic.pm = shell::icon(&ic.src, px).map(|p| crate::tile::native(p, px));
        ic.px = px;
    }
    sw.glass = build_glass(sw.pos, sw.size, sw.s, sw.panel(), true);
    let now = Instant::now();
    sw.slide = Some((sw.cell_origin(0).0, now - Duration::from_millis(30)));
    sw.sel = 2;
    for (file, slide) in [("switcher_glide", sw.slide), ("switcher", None)] {
        sw.slide = slide;
        sw.ensure_label();
        let mut pm = sw.glass.clone().unwrap();
        sw.draw(&mut pm.as_mut(), now);
        let path = format!(r"{}\target\{file}.png", env!("CARGO_MANIFEST_DIR"));
        assert!(gfx::save_png(&path, pm.width(), pm.height(), pm.data()));
    }
}

#[test]
fn listed_keeps_current_desktop_and_optionally_this_screen() {
    // this screen only: a window on the other monitor is out, even on the current desktop
    assert!(listed(true, 1, true, 1));
    assert!(!listed(true, 2, true, 1));
    // all screens: the other monitor's windows are listed
    assert!(listed(true, 2, false, 1));
    // another virtual desktop is out whatever the monitor
    assert!(!listed(false, 1, true, 1));
    assert!(!listed(false, 2, false, 1));
}

// 125% display scale, the laptop screen: the panel inset is 40 DIPs and the name sits 12 DIPs in
const S: f32 = 1.25;
const PX: f32 = 40.0 * S;

#[test]
fn name_x_keeps_a_long_name_inside_a_one_app_panel() {
    // the 25 Nov 2026 crash: one app comes to a 185 px panel, its name to 165 px, and
    // `clamp(px + 12s, px + pw - 12s - tw)` was `clamp(65.0, 55.0)`
    let pw = 185.0;
    assert_eq!(name_x(PX + 16.0 * S + 72.5, 165.0, PX, pw, S), 65.0);
    // a name wider than the whole panel lands on the left inset instead of panicking
    assert_eq!(name_x(PX + 100.0, 300.0, PX, pw, S), 65.0);
}

#[test]
fn name_x_centres_a_short_name_and_stops_at_both_edges() {
    let pw = 500.0;
    assert_eq!(name_x(PX + 100.0, 100.0, PX, pw, S), PX + 50.0); // room to centre: untouched
    assert_eq!(name_x(PX + 20.0, 100.0, PX, pw, S), 65.0); // hugging the left edge
    assert_eq!(name_x(PX + 460.0, 100.0, PX, pw, S), 435.0); // hugging the right edge
}

#[test]
fn post_checked_rejects_null_hwnd_without_self_posting() {
    let previous = HWND_SW.swap(0, Ordering::AcqRel);
    let posted = post_checked(WM_SW_TAB, 0, 1);
    HWND_SW.store(previous, Ordering::Release);
    assert!(!posted);
    let mut msg = MSG::default();
    let queued = unsafe { PeekMessageW(&mut msg, None, WM_SW_TAB, WM_SW_TAB, PM_REMOVE).as_bool() };
    assert!(!queued, "不得向当前线程空队列投递 WM_SW_TAB");
}

#[test]
fn deactivate_keeps_owned_tab_until_tab_keyup() {
    let tabs = Tabs::new();
    let _ = tabs.press();
    assert!(tabs.active());
    // 模拟先松开 Alt 或按 Esc/Enter 结束会话，尚未松开的 Tab key-up 仍必须被吞掉一次。
    tabs.deactivate();
    assert!(!tabs.active());
    assert!(tabs.release());
    assert!(!tabs.release());
}

#[test]
fn tabs_state_machine_recovers_on_cancel_and_post_failure() {
    let tabs = Tabs::new();
    let ticket = tabs.press();
    assert!(tabs.active());
    tabs.finish(ticket);
    tabs.release();
    assert!(!tabs.active());
    assert!(!tabs.release());
    let _ = tabs.press();
    tabs.deactivate();
    tabs.release();
    assert!(!tabs.active());
    assert!(!tabs.release());
}

#[test]
fn shutdown_is_idempotent_when_not_started() {
    if !STARTED.load(Ordering::Acquire) {
        shutdown();
        shutdown();
        assert!(!TABS.active());
        assert!(!BACKTICK_OWNED.load(Ordering::Acquire));
    }
}

#[test]
fn shell_class_detection_matches_known_windows() {
    for name in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let wide: Vec<u16> = name.encode_utf16().collect();
        assert!(is_shell_class(&wide), "{name}");
    }
    for name in ["", "WorkerW2", "Chrome_WidgetWin_1", "progman", "桌面"] {
        let wide: Vec<u16> = name.encode_utf16().collect();
        assert!(!is_shell_class(&wide), "{name}");
    }
    assert!(!is_shell_class(&[0xD800]));
}
