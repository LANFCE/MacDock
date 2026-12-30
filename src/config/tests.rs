use super::*;

#[test]
fn config_clones_share_widget_payload_but_not_save_state() {
    use std::collections::HashSet;
    let tiles: Vec<_> = (0..crate::widget_cfg::MAX_TILES)
        .map(|i| json!({"Kind":"countdown","Text":format!("Widget {i:02}")}))
        .collect();
    let cfg = Config::from_value(Some(json!({
        "AppsInDock":true, "Widgets":{"Tiles":tiles}, "AutoHide":false
    })))
    .unwrap();
    cfg.remember();
    // 所有副本同时存活，非空字符串地址的数量就是实际保留的文本缓冲区数。
    let mut copies = vec![cfg.clone(); 128];
    let buffers: HashSet<_> = copies
        .iter()
        .flat_map(|copy| copy.extra["Widgets"]["Tiles"].as_array().unwrap())
        .map(|tile| tile["Text"].as_str().unwrap().as_ptr())
        .collect();
    println!("128 config copies, {} distinct text buffers", buffers.len());
    assert_eq!(buffers.len(), crate::widget_cfg::MAX_TILES);
    copies[0].auto_hide = true;
    copies[0].remember();
    assert_eq!(copies[0].saved.borrow().as_ref().unwrap()["AutoHide"], true);
    assert_eq!(cfg.saved.borrow().as_ref().unwrap()["AutoHide"], false);
    let mut output = copies[0].to_value();
    output["Widgets"]["Tiles"][0]["Text"] = json!("changed");
    assert_eq!(cfg.extra["Widgets"]["Tiles"][0]["Text"], "Widget 00");
}

#[test]
fn recovery_view_does_not_hide_corruption_or_restore_deleted_settings() {
    use std::fs;
    fs::create_dir_all(dir()).unwrap();
    let file = format!("{}\\recovery-view.json", dir());
    let backup = format!("{file}.bak");
    fs::write(&backup, r#"{"Widgets":{"Columns":3}}"#).unwrap();
    // A deliberate reset (no main file) is different from a damaged primary.
    assert!(snapshot_at(&file).is_none());
    fs::write(&file, b"{}").unwrap();
    assert_eq!(snapshot_at(&file), Some(json!({})));
    fs::write(&file, b"[]").unwrap();
    assert!(checked_read(&file).is_err());
    assert_eq!(snapshot_at(&file).unwrap()["Widgets"]["Columns"], 3);
    fs::write(&backup, b"null").unwrap();
    assert_eq!(snapshot_at(&file), Some(json!({"AppsInDock":true})));
    assert_eq!(fs::read(&file).unwrap(), b"[]");
    fs::remove_file(&file).unwrap();
    fs::remove_file(&backup).unwrap();
}

#[test]
#[ignore = "run alone in a test process, uses a PID-specific temporary configuration"]
fn config_recovery_and_interleaved_saves() {
    use std::fs;
    fs::create_dir_all(dir()).unwrap();
    let file = path();
    assert!(file.contains("macdock-test-"));
    let mut legacy = json!({
        "Pinned":["first.exe", "last.exe"],
        "QuickSwitcher":{"trigger":2,"Future":{"opaque":7}},
        "Widgets":{"Tiles":[],"Future":42},
        "LaunchpadStyle":"classic","WinKeyLaunchpad":true
    });
    fs::write(&file, legacy.to_string()).unwrap();
    let mut migrated = Config::load();
    assert!(migrated.win_fullscreen);
    legacy["Pinned"] = json!(["first.exe", APPS_ITEM, "last.exe"]);
    legacy["AppsInDock"] = json!(true);
    assert_eq!(read_disk(), Some(legacy.clone()));
    migrated.pinned.remove(1);
    migrated.try_save().unwrap();
    assert_eq!(Config::load().pinned, ["first.exe", "last.exe"]);
    assert_eq!(read_disk().unwrap()["QuickSwitcher"], legacy["QuickSwitcher"]);
    let mut shortcuts = Config::load();
    let mut wheel = shortcuts.clone();
    wheel.quick = super::quick::Prefs::read(json!({
        "trigger":2, "tap_previous":true, "apps":["C:/one.exe", "C:/two.exe"]
    }));
    wheel.try_save().unwrap();
    shortcuts.quick.trigger = 3;
    shortcuts.try_save().unwrap();
    let quick = &read_disk().unwrap()["QuickSwitcher"];
    assert_eq!(quick["trigger"], 3);
    assert_eq!(quick["tap_previous"], true);
    assert_eq!(quick["apps"][1], "C:/two.exe");
    assert_eq!(quick["Future"]["opaque"], 7);
    let mut protected = Config::load();
    assert!(!protected.stage_icons_only);
    assert!(protected.save_stage_fallback());
    assert!(protected.stage_icons_only && Config::load().stage_icons_only);
    protected.stage_icons_only = false;
    protected.try_save().unwrap();
    assert!(!Config::load().stage_icons_only, "用户显式恢复实时预览后，重启不能再切回保护模式");
    fs::write(&file, r#"{"AppsInDock":true,"WinKeyLaunchpad":true,"LaunchpadStyle":"classic","Future":{"x":1}}"#)
        .unwrap();
    let mut first = Config::load();
    assert!(first.win_fullscreen);
    let mut second = first.clone();
    first.pinned = vec!["new.exe".into()];
    first.try_save().unwrap();
    second.auto_hide = !second.auto_hide;
    save_key("WidgetPosition", json!([34, 56]));
    second.try_save().unwrap();
    let saved = read_disk().unwrap();
    assert_eq!(saved["WidgetPosition"], json!([34, 56]));
    assert_eq!(saved["Pinned"], json!(["new.exe"]));
    assert_eq!(saved["Future"]["x"], 1);
    assert_eq!(saved["WinKeyFullscreen"], true);
    assert_eq!(Config::load().auto_hide, second.auto_hide);
    let layout = json!({"Columns":3, "Tiles":[{"Kind":"date", "Text":"备份"}]});
    save_key("Widgets", layout);
    save_key("SwitcherThisScreen", json!(true));
    save_key("SwitcherPerWindow", json!(true));
    save_key("Future", json!({"x":2}));
    let backup = fs::read(format!("{file}.bak")).unwrap();
    for bad in ["{broken", "null", "[]", ""] {
        fs::write(&file, bad).unwrap();
        let cfg = Config::load();
        assert!(cfg.try_save().is_err());
        assert!(read_disk().is_none(), "诊断应报告损坏的主文件");
        assert_eq!(switcher_options(), (true, true));
        let widgets = crate::widget_cfg::WidgetCfg::load();
        assert_eq!(widgets.columns, 3);
        assert_eq!(widgets.tiles[0].text, "备份");
        let generation = crate::widget_cfg::saves();
        widgets.save();
        assert_eq!(crate::widget_cfg::saves(), generation, "失败时不能通知其他窗口重载");
        assert_eq!(fs::read_to_string(&file).unwrap(), bad);
        assert_eq!(fs::read(format!("{file}.bak")).unwrap(), backup);
    }
    let stale = crate::widget_cfg::WidgetCfg::default();
    for oversized in [
        json!({"WidgetItems":vec!["clock"; crate::widget_cfg::MAX_TILES + 1]}),
        json!({"Widgets":{"Tiles":vec![json!({"Kind":"date"}); crate::widget_cfg::MAX_TILES + 1]}}),
    ] {
        let bytes = serde_json::to_vec(&oversized).unwrap();
        fs::write(&file, &bytes).unwrap();
        assert!(!stale.save());
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert_eq!(fs::read(format!("{file}.bak")).unwrap(), backup);
    }
    fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
    let mut c = Config::load();
    c.win_fullscreen = false;
    let mut perm = fs::metadata(&file).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&file, perm.clone()).unwrap();
    let failed = c.try_save().is_err();
    // 恢复当前测试临时设置的只读属性，以便继续验证后续写入与清理测试文件。
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    fs::set_permissions(&file, perm).unwrap();
    assert!(failed);
    assert_eq!(read_disk().unwrap(), saved);
    c.try_save().unwrap();
    assert!(!Config::load().win_fullscreen);
    assert_display_profiles_isolated();
}

// 与主配置的交错写入必须在同一独立测试进程中执行，避免干扰其他设置测试。
fn assert_display_profiles_isolated() {
    use std::fs;
    let cfg = path();
    let cfg_before = fs::read(&cfg).unwrap();
    let cfg_backup = fs::read(format!("{cfg}.bak")).unwrap();
    let profiles = format!("{}\\display-profiles.json", dir());
    let backup = format!("{profiles}.bak");
    let first = json!({"A":{"local":true,"future":5}});
    fs::write(&profiles, format!("\u{feff}{first}")).unwrap();
    assert_eq!(read_display_profiles().unwrap(), Some(first.clone()));

    // 锁冲突必须在调用合并闭包前返回，主配置锁与显示器锁各自独立。
    let lock = fs::File::create(format!("{profiles}.lock")).unwrap();
    lock.try_lock().unwrap();
    assert!(update_display_profiles(|_| panic!("显示器锁已被占用")).is_err());
    transaction(|old| Ok(old.unwrap().clone())).unwrap();
    drop(lock);

    let mut second = first.clone();
    second["B"] = json!({"local":true});
    let cfg_lock = fs::File::create(format!("{cfg}.lock")).unwrap();
    cfg_lock.try_lock().unwrap();
    update_display_profiles(|old| {
        assert_eq!(old, Some(&first));
        Ok(second.clone())
    })
    .unwrap();
    drop(cfg_lock);
    assert_eq!(read_display_profiles().unwrap(), Some(second.clone()));
    assert_eq!(checked_read(&backup).unwrap(), Some(first.clone()));
    assert_eq!(fs::read(&cfg).unwrap(), cfg_before);
    assert_eq!(fs::read(format!("{cfg}.bak")).unwrap(), cfg_backup);

    update_display_profiles(|old| Ok(old.unwrap().clone())).unwrap();
    assert!(update_display_profiles(|_| Ok(Value::Null)).is_err());
    assert!(update_display_profiles(|_| Err(std::io::ErrorKind::InvalidData.into())).is_err());
    assert!(save_key("TestIndependent", json!(true)));
    assert_eq!(read_display_profiles().unwrap(), Some(second));
    assert_eq!(checked_read(&backup).unwrap(), Some(first.clone()));

    fs::write(&profiles, "[]").unwrap();
    assert!(read_display_profiles().is_err());
    assert!(update_display_profiles(|_| panic!("损坏文件不能进入合并")).is_err());
    assert_eq!(fs::read(&profiles).unwrap(), b"[]");
    assert_eq!(checked_read(&backup).unwrap(), Some(first.clone()));

    fs::remove_file(&profiles).unwrap();
    assert!(read_display_profiles().unwrap().is_none());
    update_display_profiles(|old| {
        assert!(old.is_none());
        Ok(json!({}))
    })
    .unwrap();
    assert_eq!(checked_read(&backup).unwrap(), Some(first));
    assert_eq!(read_display_profiles().unwrap(), Some(json!({})));
    fs::remove_file(&profiles).unwrap();
    fs::remove_file(backup).unwrap();
    fs::remove_file(format!("{profiles}.lock")).unwrap();
}

#[test]
fn fullscreen_migration_precedes_cleanup() {
    for (launch, spot, explicit, result) in [
        (true, false, None, true),
        (true, true, None, false),
        (false, false, None, false),
        (true, false, Some(false), false),
    ] {
        let mut v =
            json!({"AppsInDock":true,"WinKeyLaunchpad":launch,"WinKeySpotlight":spot,"LaunchpadStyle":"classic"});
        if let Some(b) = explicit {
            v["WinKeyFullscreen"] = json!(b);
        }
        Config::clean_visuals(&mut v);
        assert!(v.get("LaunchpadStyle").is_none());
        assert_eq!(Config::from_value(Some(v)).unwrap().win_fullscreen, result);
    }
}

#[test]
#[ignore = "requires exclusive temporary test config"]
fn dock_edge_disk_cycle() {
    let mut c = Config::default();
    for pos in ["left", "right", "bottom"] {
        c.dock_position = pos.into();
        c.save();
        assert_eq!(Config::load().dock_position, pos);
    }
}

#[test]
fn ai_usage_is_opt_in_and_preserves_the_users_choice() {
    let fresh = Config::default();
    assert!(!fresh.ai_usage && !fresh.claude_usage_oauth);
    assert_eq!(fresh.to_value()["AiUsage"], Value::Bool(false));
    for settings in [
        json!({"AppsInDock": true}),
        json!({"AppsInDock": true, "AiUsage": null}),
        json!({"AppsInDock": true, "AiUsage": "true"}),
    ] {
        assert!(!Config::from_value(Some(settings)).unwrap().ai_usage);
    }
    for on in [false, true] {
        let cfg = Config::from_value(Some(json!({"AppsInDock": true, "AiUsage": on}))).unwrap();
        assert_eq!(cfg.ai_usage, on);
        let reloaded = Config::from_value(Some(cfg.to_value())).unwrap();
        assert_eq!(reloaded.ai_usage, on);
        assert!(!reloaded.claude_usage_oauth);
    }
}

#[test]
fn spotlight_hotkey_and_alt_backtick_round_trip() {
    // a config from before these settings keeps Alt+Space and Alt+` on, as they were or as the feature's default
    let old = Config::from_value(Some(json!({ "AppsInDock": true }))).unwrap();
    assert!(old.spotlight_hotkey && old.alt_backtick);
    let saved = old.to_value();
    assert_eq!(saved["SpotlightHotkey"], Value::Bool(true));
    assert_eq!(saved["AltBacktick"], Value::Bool(true));

    let off = Config::from_value(Some(json!({ "SpotlightHotkey": false, "AltBacktick": false, "AppsInDock": true })))
        .unwrap();
    assert!(!off.spotlight_hotkey && !off.alt_backtick);
    let again = Config::from_value(Some(off.to_value())).unwrap();
    assert!(!again.spotlight_hotkey && !again.alt_backtick);
}

#[test]
fn win_key_mode_upgrades_and_persists() {
    let mut c =
        Config::from_value(Some(json!({"AppsInDock":true,"WinKeyLaunchpad":true,"LaunchpadStyle":"classic"}))).unwrap();
    assert!(c.win_fullscreen && c.win_launchpad);
    c.win_fullscreen = false;
    let c = Config::from_value(Some(c.to_value())).unwrap();
    assert!(!c.win_fullscreen && c.win_launchpad);
}
#[test]
fn feedback_settings_preserve_existing_wheel() {
    let mut c = Config::from_value(Some(json!({"AppsInDock":true,"MenuBar":false,"WinKeySpotlight":true,
        "QuickSwitcher":{"trigger":2,"apps":["","C:/apps/one.exe"]}})))
    .unwrap();
    assert!(c.win_spotlight && !c.win_launchpad && !c.dock_status);
    assert_eq!(c.right_actions, [true; 4]);
    assert!(c.music_controls);
    c.music_controls = false;
    c.dock_status = true;
    c.right_actions = [false, true, true, false];
    let read = Config::from_value(Some(c.to_value())).unwrap();
    assert!(read.dock_status && !read.menu_bar && read.win_spotlight);
    assert_eq!(read.right_actions, c.right_actions);
    assert!(!read.music_controls);
    assert_eq!(read.quick.trigger, 2);
    assert_eq!(read.to_value()["QuickSwitcher"]["apps"][1], "C:/apps/one.exe");
}

#[test]
fn quick_switcher_excludes_stage_and_keeps_empty_slots() {
    let cfg = Config::from_value(Some(json!({"AppsInDock":true,"StageManager":true,
        "QuickSwitcher":{"trigger":2,"apps":["","C:/apps/one.exe"]}})))
    .unwrap();
    assert!(!cfg.stage_manager);
    assert_eq!(cfg.quick.trigger, 2);
    assert_eq!(cfg.to_value()["QuickSwitcher"]["apps"][1], "C:/apps/one.exe");
    assert_eq!(Config::default().quick.trigger, 0);
}

#[test]
fn old_recents_drop_staged_update_but_keep_installed_app() {
    let c = Config::from_value(Some(json!({
        "AppsInDock": true,
        "Recent": [
            {"Key":"run:temp","Launch":r"C:\Users\Test\AppData\Local\antigravity-updater\pending\Antigravity-x64.exe"},
            {"Key":"run:app","Launch":r"C:\Programs\antigravity\Antigravity.exe"}
        ]
    })))
    .unwrap();
    assert_eq!(c.recent.len(), 1);
    assert_eq!(c.recent[0]["Key"], "run:app");
}

#[test]
fn window_and_fullscreen_settings_default_off_and_round_trip() {
    // a config written before these existed (every 0.8.0 one) gets the defaults, which keep the dock as it was,
    // and keeps everything else
    let old = Config::from_value(Some(json!({ "AutoHide": true, "IconSize": 48.0, "AppsInDock": true }))).unwrap();
    assert!(!old.dock_hidden && !old.window_dots && !old.click_cycles && !old.menu_bar_fullscreen);
    assert_eq!(old.window_preview, "fan");
    assert!(old.auto_hide);
    assert!(!old.hide_maximized);
    assert_eq!(old.icon_size, 48.0);
    let saved = old.to_value();
    assert_eq!(saved["DockHidden"], Value::Bool(false));
    assert_eq!(saved["WindowDots"], Value::Bool(false));
    assert_eq!(saved["ClickCycles"], Value::Bool(false));
    assert_eq!(saved["MenuBarFullscreen"], Value::Bool(false));
    assert_eq!(saved["WindowPreview"], Value::String("fan".into()));

    // each one turned on survives a save and a load
    let set = Config::from_value(Some(json!({
        "DockHidden": true, "WindowPreview": "picker", "WindowDots": true, "ClickCycles": true,
        "MenuBarFullscreen": true, "AppsInDock": true,
    })))
    .unwrap();
    assert!(set.dock_hidden && set.window_dots && set.click_cycles && set.menu_bar_fullscreen);
    assert_eq!(set.window_preview, "picker");
    let again = Config::from_value(Some(set.to_value())).unwrap();
    assert!(again.dock_hidden && again.window_dots && again.click_cycles && again.menu_bar_fullscreen);
    assert_eq!(again.window_preview, "picker");
    // a value this build does not know falls back to the default instead of breaking the hover
    let odd = Config::from_value(Some(json!({ "WindowPreview": "grid", "AppsInDock": true }))).unwrap();
    assert_eq!(odd.window_preview, "fan");
}

#[test]
fn tests_never_write_the_real_config() {
    let real = format!("{}\\MacDock", std::env::var("APPDATA").unwrap_or_default()).to_ascii_lowercase();
    assert!(!dir().to_ascii_lowercase().starts_with(&real));
    assert!(path().starts_with(&dir()));
}

#[test]
fn interface_font_round_trips() {
    let mut cfg = Config::default();
    assert_eq!(cfg.interface_font, "auto");
    cfg.interface_font = "测试字体".into();
    assert_eq!(Config::from_value(Some(cfg.to_value())).unwrap().interface_font, "测试字体");
}

#[test]
fn language_choices_round_trip() {
    for &(code, _) in crate::i18n::LANGUAGES {
        let mut cfg = Config::default();
        cfg.language = code.into();
        assert_eq!(Config::from_value(Some(cfg.to_value())).unwrap().language, code);
    }
}

#[test]
fn update_checks_default_on_and_preserve_saved_choice() {
    assert!(Config::default().update_check);
    assert!(Config::default().cleaned()["YunineUpdateCheck"] == true);
    for legacy in [false, true] {
        let mut value = json!({"AppsInDock":true, "UpdateCheck":legacy});
        assert!(Config::from_value(Some(value.clone())).unwrap().update_check);
        for enabled in [false, true] {
            value["YunineUpdateCheck"] = Value::Bool(enabled);
            let cfg = Config::from_value(Some(value.clone())).unwrap();
            assert_eq!(cfg.update_check, enabled);
            let saved = cfg.cleaned();
            assert_eq!(saved["YunineUpdateCheck"], enabled);
            assert_eq!(Config::from_value(Some(saved)).unwrap().update_check, enabled);
        }
    }
}
#[test]
fn stage_is_opt_in_and_survives_clean_save() {
    assert!(!Config::default().stage_manager);
    for on in [true, false] {
        let mut c = Config::default();
        c.stage_manager = on;
        c.stage_sidebar = on;
        c.stage_icons_only = on;
        let mut v = c.to_value();
        v["AppsInDock"] = Value::Bool(true);
        Config::clean_visuals(&mut v);
        let saved = Config::from_value(Some(v)).unwrap();
        assert_eq!((saved.stage_manager, saved.stage_sidebar, saved.stage_icons_only), (on, on, on));
    }
}
#[test]
fn secondary_docks_default_true_and_round_trip() {
    let default = Config::default();
    assert!(default.secondary_docks);
    assert_eq!(default.to_value()["SecondaryDocks"], Value::Bool(true));

    let parsed = Config::from_value(Some(json!({ "SecondaryDocks": false, "AppsInDock": true }))).unwrap();
    assert!(!parsed.secondary_docks);
    let legacy = Config::from_value(Some(json!({ "MenuBar": true, "AppsInDock": true }))).unwrap();
    assert!(legacy.secondary_docks);
    assert_eq!(
        Config::from_value(Some(json!({ "SecondaryDocks": "false", "AppsInDock": true }))).unwrap().secondary_docks,
        true
    );
    let legacy_saved = legacy.to_value();
    assert_eq!(legacy_saved["SecondaryDocks"], Value::Bool(true));
}

#[test]
fn optional_controls_preserve_previous_defaults() {
    let old = Config::from_value(Some(json!({"AppsInDock":true,"FullscreenReveal":true}))).unwrap();
    assert!(old.confirm_close && !old.clock_seconds && !old.dock_over_fullscreen && !old.bar_auto_hide);
    let mut cfg = old;
    cfg.confirm_close = false;
    cfg.clock_seconds = true;
    cfg.dock_over_fullscreen = true;
    cfg.bar_auto_hide = true;
    let read = Config::from_value(Some(cfg.to_value())).unwrap();
    assert!(!read.confirm_close && read.clock_seconds && read.dock_over_fullscreen && read.bar_auto_hide);
}
#[test]
fn menu_bar_solid_is_off_by_default_and_saved_under_its_name() {
    assert!(!Config::default().menu_bar_solid);
    let on = Config::from_value(Some(json!({ "MenuBarSolidWhenMaximized": true, "AppsInDock": true }))).unwrap();
    assert!(on.menu_bar_solid);
    assert_eq!(on.to_value()["MenuBarSolidWhenMaximized"], Value::Bool(true));
}

#[test]
fn dock_position_round_trips_and_unknown_falls_back() {
    assert_eq!(Config::default().dock_position, "bottom");
    assert_eq!(DockEdge::parse("bottom").as_str(), "bottom");
    assert_eq!(Config::default().to_value()["DockPosition"], Value::String("bottom".into()));
    for pos in ["left", "bottom", "right"] {
        let parsed = Config::from_value(Some(json!({ "DockPosition": pos, "AppsInDock": true }))).unwrap();
        assert_eq!(parsed.dock_position, pos);
        let mut disk = parsed.to_value();
        Config::clean_visuals(&mut disk);
        let again = Config::from_value(Some(disk)).unwrap();
        assert_eq!(again.dock_position, pos);
    }
    let odd = Config::from_value(Some(json!({ "DockPosition": "top", "AppsInDock": true }))).unwrap();
    assert_eq!(odd.dock_position, "bottom");
    let legacy = Config::from_value(Some(json!({ "IconSize": 40.0, "AppsInDock": true }))).unwrap();
    assert_eq!(legacy.dock_position, "bottom");
    assert_eq!(legacy.icon_size, 40.0);
}

#[test]
fn cross_axis_grows_inward() {
    assert_eq!(DockEdge::Left.cross_sign(), 1.0);
    assert_eq!(DockEdge::Right.cross_sign(), -1.0);
    assert_eq!(DockEdge::Bottom.cross_sign(), -1.0);
    assert!(DockEdge::Left.vertical() && DockEdge::Right.vertical() && !DockEdge::Bottom.vertical());
    assert_eq!(along_centers(&[40.0, 40.0], 8.0), vec![20.0, 68.0]);
    // a bigger icon stays on the screen edge and extends inward
    let left_small = icon_cross(DockEdge::Left, 6.0, 8.0, 40.0, 0.0);
    let left_big = icon_cross(DockEdge::Left, 6.0, 8.0, 70.0, 0.0);
    assert_eq!(left_small, left_big);
    assert!(left_big + 70.0 > left_small + 40.0);
    let right_small = icon_cross(DockEdge::Right, 200.0, 8.0, 40.0, 0.0);
    let right_big = icon_cross(DockEdge::Right, 200.0, 8.0, 70.0, 0.0);
    assert!(right_big < right_small);
    assert!((right_big + 70.0 - (200.0 - 8.0)).abs() < 0.01);
    let bottom_small = icon_cross(DockEdge::Bottom, 800.0, 8.0, 40.0, 0.0);
    let bottom_big = icon_cross(DockEdge::Bottom, 800.0, 8.0, 70.0, 0.0);
    assert!(bottom_big < bottom_small);
}

#[test]
fn live_glass_default_on_and_takes_the_guessed_name() {
    assert!(Config::default().live_glass);
    let off = Config::from_value(Some(json!({ "LiveGlass": false, "AppsInDock": true }))).unwrap();
    assert!(!off.live_glass);
    // #12 wrote "DockLiquidGlass": it now works, and is saved back under the real name
    let guessed = Config::from_value(Some(json!({ "DockLiquidGlass": false, "AppsInDock": true }))).unwrap();
    assert!(!guessed.live_glass);
    let saved = guessed.to_value();
    assert_eq!(saved["LiveGlass"], Value::Bool(false));
    assert!(saved.get("DockLiquidGlass").is_none());
    let both =
        Config::from_value(Some(json!({ "DockLiquidGlass": false, "LiveGlass": true, "AppsInDock": true }))).unwrap();
    assert!(both.live_glass);
}
