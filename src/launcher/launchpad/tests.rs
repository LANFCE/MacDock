use super::*;

fn pad(names: &[&str]) -> Launchpad {
    let apps =
        names.iter().map(|n| App { name: n.to_string(), spec: format!("shell:AppsFolder\\{n}"), icon: None }).collect();
    let mut l = Launchpad::empty(apps, false);
    l.filter();
    l
}

#[test]
fn ime_commit_is_text_only() {
    let mut v = pad(&["搜索", "Test"]);
    v.commit("搜\r\n索");
    assert_eq!(v.query, "搜索");
}

#[test]
fn search_ranks_prefix_first() {
    let mut l = pad(&["Microsoft Edge", "Edge Canary", "Paint", "Notepad"]);
    l.set_query("edge".into());
    let names: Vec<&str> = l.shown.iter().map(|&i| l.apps[i].name.as_str()).collect();
    assert_eq!(names, ["Edge Canary", "Microsoft Edge"]);
    l.set_query("pad".into());
    assert_eq!(l.shown.len(), 1);
}

#[test]
fn launchpad_only_needs_a_timer_while_typing() {
    let mut l = Launchpad::empty(Vec::new(), true);
    assert_eq!(l.period_ms(), 0);
    l.click(ID_SEARCH, 0.);
    assert_eq!(l.period_ms(), BLINK_MS as u32);
    l.char('x');
    l.escape(); // clear text, leave the caret visible
    assert_ne!(l.period_ms(), 0);
    l.escape();
    assert_eq!(l.period_ms(), 0);
}

#[test]
fn settings_button_and_search_open_settings() {
    let mut l = Launchpad::empty(
        vec![
            App { name: "Dock Settings".into(), spec: "macdock:settings".into(), icon: None },
            App { name: "Calculator".into(), spec: "shell:AppsFolder\\calc".into(), icon: None },
        ],
        false,
    );
    l.filter();

    // 1. Click settings button directly
    assert!(matches!(l.click(ID_SETTINGS, 0.0), Cmd::Settings));
    assert!(matches!(l.right_click(ID_SETTINGS), Cmd::Settings));

    // 2. Search "settings" and launch via Enter
    l.set_query("settings".into());
    assert_eq!(l.shown.len(), 1);
    assert!(matches!(l.char('\r'), Cmd::Settings));

    // 3. Click app cell
    assert!(matches!(l.click(ID_APP, 0.0), Cmd::Settings));
}

#[test]
fn search_matches_initials_and_near_misses() {
    assert_eq!(initials("Visual Studio Code"), "vsc");
    assert_eq!(initials("PowerShell 7"), "ps7");
    assert_eq!(initials("Microsoft Edge"), "me");
    assert_eq!(rank("Visual Studio Code", "vsc"), Some(2));
    assert_eq!(rank("PowerShell", "ps"), Some(2));
    assert_eq!(rank("Google Chrome", "chrme"), Some(4));
    assert_eq!(rank("Notepad", "ntpd"), Some(4));
    // letters spread far apart are no match, and one or two letters never match that loosely
    assert_eq!(rank("Microsoft Teams Classic", "mtc"), Some(2));
    assert_eq!(rank("Calculator", "cr"), None);
    assert_eq!(rank("Windows Security", "wsy"), None);
    let mut l = pad(&["Visual Studio Code", "Visual Studio Installer", "Code Writer"]);
    l.set_query("vsc".into());
    assert_eq!(l.shown.iter().map(|&i| l.apps[i].name.as_str()).collect::<Vec<_>>(), ["Visual Studio Code"]);
}

#[test]
fn junk_is_skipped() {
    assert!(junk("Uninstall Foo", "x"));
    assert!(junk("卸载微信", "x"));
    assert!(junk("ST-LINK V2 User Manual", "x"));
    assert!(!junk("微信", "x"));
    assert!(junk("Foo website", "x"));
    assert!(junk("Foo", "https://foo"));
    assert!(!junk("Visual Studio Code", "Microsoft.VisualStudioCode"));
}

#[test]
fn paging_and_selection() {
    let names: Vec<String> = (0..80).map(|i| format!("App {i:02}")).collect();
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let mut l = pad(&refs);
    assert_eq!(l.pages(), 3);
    l.turn(1);
    assert_eq!(l.page, 1);
    l.move_sel(PER_PAGE as i32);
    assert_eq!(l.page, 2);
    l.turn(5);
    assert_eq!(l.page, 2);
}

fn swipe_pad() -> Launchpad {
    let names: Vec<String> = (0..80).map(|i| format!("App {i:02}")).collect();
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let mut l = pad(&refs);
    l.motion = true;
    l
}

/// Lift the fingers and let the pages settle.
fn settle(l: &mut Launchpad) {
    if let Some(s) = l.swipe.as_mut() {
        s.at -= std::time::Duration::from_millis(200);
    }
    for _ in 0..200 {
        l.tick();
        l.last_tick = l.last_tick.map(|t| t - std::time::Duration::from_millis(16));
    }
}

#[test]
fn opening_reads_a_catalog_published_before_window_subscription() {
    // 构造面板时目录还是空的，建立窗口前已有结果。没有真实 HWND，也不会有下一条通知。
    let mut panel = Launchpad::empty(Vec::new(), false);
    let _fixture = FixtureCatalog::install();
    panel.opened(0);
    assert_eq!(panel.shown.len(), 24);
    assert_eq!(panel.app_at(ID_APP).unwrap().name, "Application 00");
}

#[test]
fn icon_batches_keep_catalog_string_storage() {
    let mut panel = swipe_pad();
    // 和目录工作线程一样按十个一批送达。每轮保留前几批图标，查询和顺序不变。
    let mut cards = panel.apps.clone();
    let icon = Arc::new(tiny_skia::Pixmap::new(2, 2).unwrap());
    let mut replaced = 0;
    for batch in 0..8 {
        for card in &mut cards[batch * 10..batch * 10 + 10] {
            card.icon = Some(icon.clone());
        }
        let buffers = |app: &App| [app.name.as_ptr(), app.spec.as_ptr()];
        let before: Vec<_> = panel.apps.iter().flat_map(buffers).collect();
        panel.pick_up(&Catalog::new(cards.clone()));
        replaced +=
            before.iter().copied().zip(panel.apps.iter().flat_map(buffers)).filter(|(old, new)| old != new).count();
        assert_eq!(panel.apps.iter().filter(|a| a.icon.is_some()).count(), (batch + 1) * 10);
    }
    eprintln!("80 apps, 8 icon batches, panel name/spec buffers replaced = {replaced}");
    assert_eq!(replaced, 0);
}

#[test]
fn icon_updates_preserve_swipe_and_glide() {
    let mut panel = swipe_pad();
    let mut cards = panel.apps.clone();
    let icon = Arc::new(tiny_skia::Pixmap::new(2, 2).unwrap());
    cards[0].icon = Some(icon.clone());
    let catalog = Catalog::new(cards);

    panel.swipe_by(140.);
    let position = panel.pos;
    assert!(position > 0. && position < 1.);
    panel.pick_up(&catalog);
    assert!(Arc::ptr_eq(panel.apps[0].icon.as_ref().unwrap(), &icon));
    assert_eq!(panel.pos, position);
    assert!(panel.swipe.is_some());
    settle(&mut panel);
    assert_eq!(panel.page, 1);

    panel.turn(1);
    panel.tick_pages(std::time::Instant::now());
    let glide = (panel.pos, panel.page_velocity, panel.sel);
    assert!(glide.0 > 1. && glide.0 < 2. && glide.1 > 0.);
    panel.pick_up(&catalog);
    assert_eq!((panel.pos, panel.page_velocity, panel.sel), glide);

    panel.set_query("app 00".into());
    assert_eq!((panel.page, panel.pos, panel.page_velocity, panel.sel), (0, 0., 0., 0));
    assert!(panel.swipe.is_none());
    assert_eq!(panel.shown, [0]);
}

#[test]
fn changed_catalog_reindexes_matches_and_clamps_pages() {
    let mut panel = swipe_pad();
    panel.set_query("app 00".into());
    assert_eq!(panel.shown, [0]);
    let mut cards = panel.apps.clone();
    cards[0].name = "Renamed".into();
    panel.pick_up(&Catalog::new(cards.clone()));
    assert!(panel.shown.is_empty());

    panel.set_query(String::new());
    panel.turn(2);
    panel.swipe_by(-140.);
    cards.truncate(1);
    panel.pick_up(&Catalog::new(cards));
    assert_eq!(panel.shown, [0]);
    assert_eq!((panel.page, panel.pos, panel.page_velocity, panel.sel), (0, 0., 0., 0));
    assert!(panel.swipe.is_none());
}

#[test]
fn rapid_page_reversal_settles_across_refresh_rates() {
    for hz in [60, 120, 144, 165] {
        let mut pad = swipe_pad();
        pad.go(1);
        let mut now = std::time::Instant::now();
        for frame in 0..hz {
            if frame == hz / 12 {
                pad.go(0);
            }
            now += std::time::Duration::from_secs_f64(1. / hz as f64);
            pad.tick_pages(now);
            assert!((0.0..=1.0).contains(&pad.pos));
        }
        assert_eq!((pad.pos, pad.page_velocity), (0., 0.));
    }
}

#[test]
fn touchpad_swipe_follows_and_snaps() {
    let mut l = swipe_pad();
    // a slow drag halfway: the pages sit where the fingers are
    for _ in 0..5 {
        l.wheel(-70);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!((l.pos - 0.5).abs() < 0.01, "pos {}", l.pos);
    assert!(l.animating());
    settle(&mut l);
    assert_eq!(l.page, 1);
    assert_eq!(l.pos, 1.0);

    // a small slow pull springs back
    for _ in 0..2 {
        l.hwheel(-20);
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    settle(&mut l);
    assert_eq!(l.page, 1);

    // a long drag still turns only one page
    for _ in 0..30 {
        l.hwheel(120 + 1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(l.pos < 2.2, "pos {}", l.pos); // the last page: only the rubber band past it
    settle(&mut l);
    assert_eq!(l.page, 2);

    // past the last page it gives a little, then comes back
    for _ in 0..4 {
        l.hwheel(100);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(l.pos > 2.0 && l.pos < 2.2, "pos {}", l.pos);
    settle(&mut l);
    assert_eq!((l.page, l.pos), (2, 2.0));

    // a mouse wheel notch still turns a page at once
    l.wheel(120);
    assert_eq!(l.page, 1);
}

/// Real app list rendered to target/launchpad.png (cargo test launchpad_snapshot -- --ignored).
#[test]
#[ignore]
fn launchpad_snapshot() {
    let _apartment = crate::platform::com::sta().expect("STA for launcher snapshot");
    let apps: Vec<App> = enumerate()
        .into_iter()
        .map(|(name, spec)| App {
            icon: crate::shell::icon(&spec, ICON_PX).map(|p| Arc::new(crate::tile::native(p, ICON_PX))),
            name,
            spec,
        })
        .collect();
    assert!(apps.len() > 10, "only {} apps", apps.len());
    let mut l = Launchpad::empty(apps, false);
    l.filter();
    let (w, h, px) = crate::flyout::snapshot_stage(&mut l, 1536.0, 864.0, 1.25);
    let path = format!(r"{}\target\launchpad.png", env!("CARGO_MANIFEST_DIR"));
    assert!(crate::gfx::save_png(&path, w, h, &px));
}
