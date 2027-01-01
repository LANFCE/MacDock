//! Exercise the controls the settings pane actually exposes. No hooks or system writes.
use super::*;
use serde_json::json;

fn rows() -> Vec<Row> {
    let mut all = Config::default();
    all.stage_manager = true;
    all.ai_usage = true;
    all.app_switcher = true;
    all.menu_bar = true;
    (0..PANES.len()).flat_map(|i| pane_groups(i, &all)).flat_map(|(_, items)| items).collect()
}
fn switches() -> Vec<Key> {
    rows().into_iter().filter_map(|r| if let Row::Switch(k, _) = r { Some(k) } else { None }).collect()
}

#[test]
fn every_visible_switch_pair_in_both_orders() {
    let keys = switches();
    let mut count = 0;
    assert_eq!(keys.len(), 44);
    let defaults = Config::default();
    for (i, &a) in keys.iter().enumerate() {
        for &b in &keys[i + 1..] {
            for (x, y) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
                for steps in [[(a, x), (b, y)], [(b, y), (a, x)]] {
                    let mut c = defaults.clone();
                    for (key, val) in steps {
                        apply(&mut c, key, val);
                        assert!(!apply(&mut c, key, val), "{key:?} must be idempotent");
                    }
                    let restart = c.test_reload();
                    for &k in &keys {
                        let expected = if k == a {
                            x
                        } else if k == b {
                            y
                        } else {
                            value_of(&defaults, k)
                        };
                        assert_eq!(value_of(&restart, k), expected, "{a:?} {b:?} changed {k:?}");
                    }
                    count += 1;
                }
            }
        }
    }
    println!("verified {count} two-key sequences on {} switches", keys.len());
}

#[test]
fn settings_sequences_survive_restart_and_reset() {
    let controls = rows();
    let mut c = Config::default();
    c.pinned = vec!["fixture.exe".to_string()];
    let mut seed = 0x860a7a8u32;
    for n in 0..10000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let pick = |max: usize| (seed.rotate_right(8) as usize) % max;
        let (key, value) = match &controls[seed as usize % controls.len()] {
            Row::Slider(k, _, lo, hi) => (*k, [*lo, *hi, (*lo + *hi) * 0.5][pick(3)]),
            Row::Choice(k, _, choices) => (*k, pick(choices.len()) as f64),
            Row::Switch(k, _) => (*k, 1. - value_of(&c, *k)),
            Row::Dropdown(Key::Language) => (Key::Language, pick(LANGUAGES.len()) as f64),
            _ => (Key::StageSidebar, 1. - value_of(&c, Key::StageSidebar)),
        };
        apply(&mut c, key, value);
        if n % 13 == 0 {
            let r = c.test_reload();
            for row in &controls {
                if let Row::Switch(k, _) | Row::Choice(k, ..) | Row::Slider(k, ..) | Row::Dropdown(k) = row {
                    assert_eq!(value_of(&r, *k), value_of(&c, *k), "step {n} {k:?}");
                }
            }
            assert_eq!(r.pinned, c.pinned);
            c = r;
        }
        if n % 197 == 196 {
            for (k, v) in defaults_differing(&c) {
                apply(&mut c, k, v);
            }
            assert!(defaults_differing(&c).is_empty());
            assert_eq!(c.glass, Config::default().glass);
            assert_eq!(c.pinned, ["fixture.exe"]);
        }
    }
}

#[test]
#[ignore = "exclusive temporary configuration for restart, lock and backup recovery"]
fn settings_disk_matrix() {
    let p = config::path();
    std::fs::create_dir_all(config::dir()).unwrap();
    let legacy = json!({"AppsInDock":true,"Pinned":["fixture.exe"],"Newer":{"doNotChange":17},
        "StageManager":true,"QuickSwitcher":{"trigger":1},"Widgets":{"original":true},
        "WinKeySpotlight":true,"WinKeyFullscreen":true,"WinKeyLaunchpad":true});
    std::fs::write(&p, legacy.to_string()).unwrap();
    let mut c = Config::load();
    assert!(!c.stage_manager && c.quick.trigger == 1);
    c.quick.trigger = 0;
    c.save();
    let mut c = Config::load();
    assert!(!c.stage_manager, "disabling the wheel revived an old Stage flag");
    assert!(c.win_spotlight && !c.win_fullscreen && !c.win_launchpad);
    let keys = switches();
    for n in 0..192 {
        let key = keys[n % keys.len()];
        let value = 1. - value_of(&c, key);
        apply(&mut c, key, value);
        apply(&mut c, Key::DockPosition, (n % 3) as f64);
        apply(&mut c, Key::DockGap, (n % 25) as f64);
        apply(&mut c, Key::IconSize, [16., 38., 85., 128.][n % 4]);
        apply(&mut c, Key::WinSpotlight, (n % 4) as f64);
        if n % 12 == 0 {
            config::save_key("Widgets", json!({"counter":n}));
        }
        c.save();
        let disk = config::read_disk().unwrap();
        assert_eq!(disk["Widgets"]["counter"], n - n % 12);
        assert_eq!(disk["Newer"], legacy["Newer"]);
        assert_eq!(disk["Pinned"], legacy["Pinned"]);
        assert_eq!(config::switcher_options(), (c.switcher_this_screen, c.switcher_per_window));
        let reloaded = Config::load();
        for &k in &keys {
            assert_eq!(value_of(&reloaded, k), value_of(&c, k), "{n} {k:?}");
        }
        for k in [Key::WinSpotlight, Key::IconSize, Key::DockPosition, Key::DockGap] {
            assert_eq!(value_of(&reloaded, k), value_of(&c, k), "{n} {k:?}");
        }
        c = reloaded;
    }
    let backup = std::fs::read(format!("{p}.bak")).unwrap();
    let b: serde_json::Value = serde_json::from_slice(&backup).unwrap();
    for damage in [b"".as_slice(), b"[1]", b"null", b"{", b"\xFF\xFE"] {
        std::fs::write(&p, damage).unwrap();
        let mut copy = Config::load();
        assert_eq!(copy.icon_size, b["DockSize"].as_f64().unwrap());
        copy.auto_hide = !copy.auto_hide;
        copy.save();
        assert_eq!(std::fs::read(&p).unwrap(), damage);
        assert_eq!(std::fs::read(format!("{p}.bak")).unwrap(), backup);
    }
    println!("192 write/restart cycles, 16 interleaved widget writes, 5 damaged configurations");
}

#[test]
fn transient_hotkey_conflicts_do_not_write_an_opt_out() {
    let mut c = Config::default();
    c.quick.trigger = 5;
    c.quick_unavailable();
    c.spotlight_unavailable();
    assert_eq!(c.quick.trigger, 0);
    assert!(!c.spotlight_hotkey);
    apply(&mut c, Key::DockHidden, 1.);
    let r = c.test_reload();
    assert!(r.dock_hidden && r.spotlight_hotkey && r.quick.trigger == 5);
    c.spotlight_chosen();
    c.quick_chosen();
    let r = c.test_reload();
    assert!(!r.spotlight_hotkey && r.quick.trigger == 0);
}
