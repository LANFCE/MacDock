use super::{best_pinned_match, launcher_of, Item};
use crate::shell::AppWindow;
use windows::Win32::Foundation::HWND;

fn item(key: &str, aumid: Option<&str>, exe: Option<&str>) -> Item {
    let mut item = Item::new(key.to_string(), key.to_string(), None, 1.0);
    item.aumid = aumid.map(str::to_string);
    item.exe = exe.map(str::to_string);
    if key.ends_with("brave-default") {
        item.profile_directory = Some("Default".into());
    }
    if key.ends_with("brave-work") {
        item.profile_directory = Some("Profile 1".into());
    }
    item
}

fn window(aumid: Option<&str>, exe: Option<&str>) -> AppWindow {
    AppWindow {
        hwnd: HWND::default(),
        pid: 1,
        exe: exe.map(str::to_string),
        aumid: aumid.map(str::to_string),
        window_aumid: aumid.map(str::to_string),
        profile_directory: None,
        relaunch: None,
        title: String::new(),
    }
}

#[test]
#[ignore = "isolated native Dock identity and hidden-window checks"]
fn stale_click_targets_live() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    crate::platform::require_fixture_desktop();
    let mut recent = item("run:sample", None, Some(r"C:\Test\Sample.exe"));
    assert!(recent.recent_launch());
    assert!(!item("pin:sample", None, None).recent_launch());
    assert!(!item("run:brave-work", None, None).recent_launch());
    let host = super::create_window();
    let push = |it: &mut Item, pid| {
        let mut w = window(None, None);
        w.hwnd = host;
        w.pid = pid;
        it.wins.push(w);
    };
    let me = std::process::id();
    unsafe {
        let _ = ShowWindow(host, SW_SHOWNOACTIVATE);
        push(&mut recent, me);
        push(&mut recent, me.wrapping_add(1));
        recent.retain_click_targets();
        assert_eq!(recent.wins.len(), 1);
        assert!(!recent.recent_launch());
        let _ = ShowWindow(host, SW_HIDE);
        recent.retain_click_targets();
        assert!(recent.recent_launch());
        push(&mut recent, me);
        DestroyWindow(host).unwrap();
        recent.retain_click_targets();
        assert!(recent.wins.is_empty());
    }
}

#[test]
#[ignore = "isolated native Dock sorting"]
fn drag_regions_live() {
    use super::{create_window, Config, DestroyWindow, Display, Dock};
    let h = create_window();
    let mut cfg = Config::default();
    cfg.auto_hide = true;
    cfg.live_glass = false;
    cfg.pinned = vec!["a".into(), "b".into()];
    let mut d = Dock::new(h, cfg, Display::primary());
    d.win_h = 800.;
    d.win_w = 800.;
    for edge in ["bottom", "left", "right"] {
        d.cfg.dock_position = edge.into();
        d.items = ["pin:a", "pin:b", "run:c", "run:d", "trash"]
            .map(|k| {
                let mut it = item(k, None, None);
                if k.starts_with("run:") {
                    it.wins.push(window(None, None));
                }
                if it.pinned() {
                    it.launch = Some(k[4..].into());
                }
                it
            })
            .into();
        for _ in 0..100 {
            for (i, it) in d.items.iter_mut().enumerate() {
                it.slot_x = 50. * i as f64;
                it.size = 40.;
            }
            let k = d.items[2].key.clone();
            d.pressed = Some(k.clone());
            d.press_pt = (0., 0.);
            let (x, y) = match edge {
                "bottom" => (240., d.win_h),
                "left" => (0., 240.),
                _ => (d.win_w, 240.),
            };
            d.drag_to(&k, 2, x, y);
            assert_eq!(d.items[3].key, k);
            d.refresh(false);
            assert_eq!(d.items[3].key, k);
            assert!(d.on_up().is_none());
            assert!(!d.config_dirty);
            assert_eq!(d.cfg.pinned, ["a", "b"]);
            let k = d.items[0].key.clone();
            d.pressed = Some(k.clone());
            d.drag_to(&k, 0, x, y);
            assert_eq!(d.items[1].key, k);
            d.dragging = false;
        }
    }
    unsafe {
        let _ = DestroyWindow(h);
    }
}
#[test]
fn preview_click_requires_original_live_process_and_dock_membership() {
    use super::events::current_pick;
    let h = HWND(7usize as *mut _);
    let mut app = item("run:sample", None, None);
    let mut win = window(None, None);
    win.hwnd = h;
    win.pid = 23;
    app.wins.push(win);
    let mut items = [app];
    assert!(current_pick(&items, h, 23, 23));
    assert!(!current_pick(&items, h, 23, 24));
    assert!(!current_pick(&items, h, 24, 24));
    assert!(!current_pick(&items, h, 0, 0));
    assert!(!current_pick(&items, HWND::default(), 23, 23));
    items[0].leaving = true;
    assert!(!current_pick(&items, h, 23, 23));
    assert!(!current_pick(&[], h, 23, 23));
}

#[test]
fn running_drag_is_session_only() {
    let mut r = item("run:editor", None, None);
    assert!(!r.reorderable());
    r.wins.push(window(None, None));
    assert!(r.reorderable() && !r.pinned());
    r.leaving = true;
    assert!(!r.reorderable());
    assert!(!item("trash", None, None).reorderable());
    assert!(item("pin:browser", None, None).reorderable());
}
#[test]
fn pinned_package_also_covers_recent_and_running_windows() {
    let id = "Example_abc!Main";
    let mut pin = item("pin:example.lnk", Some(id), None);
    let recent = serde_json::json!({"Launch":"shell:AppsFolder\\Example_abc!Main","Aumid":id});
    let mut running = window(Some(id), Some(r"C:\Other\app.exe"));
    running.window_aumid = None;
    assert_eq!(best_pinned_match(std::slice::from_ref(&pin), &running), Some(0));
    assert!(super::groups::covered(std::slice::from_ref(&pin), &recent));
    pin.profile_directory = Some("Profile 1".into());
    assert!(!super::groups::covered(&[pin], &recent));
}

#[test]
#[ignore = "requires a user-provided original Paint alias .lnk and running Paint"]
fn paint_alias_live() {
    unsafe {
        windows::Win32::System::Ole::OleInitialize(None).unwrap();
    }
    let original = std::env::var("MACDOCK_TEST_PAINT_LINK").unwrap();
    let alias = crate::shell::link_target(&original).unwrap();
    let id = crate::pins::Identity::read(&original);
    let app = "Microsoft.Paint_8wekyb3d8bbwe!App";
    assert_eq!(id.id.as_deref(), Some(app));
    let app_spec = format!("shell:AppsFolder\\{app}");
    let mut pins = vec!["macdock:apps".to_owned()];
    assert!(crate::pins::relocate(&mut pins, 0, vec![original.clone()]));
    assert!(crate::pins::contains(&pins, &app_spec));
    assert_eq!(crate::pins::insert(&mut pins, 0, vec![app_spec, alias.clone()]), 0);
    assert!(crate::pins::relocate(&mut pins, 2, vec![alias]));
    assert_eq!(pins, ["macdock:apps".to_owned(), original]);
    let pin = item("pin:paint", id.id.as_deref(), id.exe.as_deref());
    let wins = crate::shell::Shell::default().app_windows();
    let paint: Vec<_> = wins
        .iter()
        .filter(|w| w.exe.as_deref().is_some_and(|p| p.to_ascii_lowercase().ends_with("\\mspaint.exe")))
        .collect();
    assert!(!paint.is_empty(), "no visible Paint windows");
    for w in &paint {
        assert_eq!(best_pinned_match(std::slice::from_ref(&pin), w), Some(0));
    }
    eprintln!("Paint windows matched to one pin: {}", paint.len());
    unsafe {
        windows::Win32::System::Ole::OleUninitialize();
    }
}

#[test]
fn window_aumid_beats_shared_process_executable() {
    let items = [
        item("pin:brave-default", Some("Brave.Default"), Some(r"C:\\Brave\\brave.exe")),
        item("pin:brave-work", Some("Brave.Work"), Some(r"C:\\Brave\\brave.exe")),
    ];
    let mut work = window(Some("Brave.Default"), Some(r"C:\\Brave\\brave.exe"));
    work.window_aumid = Some("Brave.Default".into());
    work.profile_directory = Some("Profile 1".into());
    assert_eq!(best_pinned_match(&items, &work), Some(1));
    let mut default = window(Some("Brave.Default"), Some(r"C:\\Brave\\brave.exe"));
    default.profile_directory = Some("Default".into());
    assert_eq!(best_pinned_match(&items, &default), Some(0));
}

#[test]
fn shared_executable_fallback_is_unpinned_when_identity_is_ambiguous() {
    let items = [
        item("pin:brave-default", Some("Brave.Default"), Some(r"C:\\Brave\\brave.exe")),
        item("pin:brave-work", Some("Brave.Work"), Some(r"C:\\Brave\\brave.exe")),
    ];
    assert_eq!(best_pinned_match(&items, &window(None, Some(r"C:\\Brave\\brave.exe"))), None);
}

#[test]
fn profile_match_requires_same_executable_and_unambiguous_profile() {
    let mut different_app = window(None, Some(r"C:\\Other\\app.exe"));
    different_app.profile_directory = Some("Profile 1".into());
    let items = [
        item("pin:brave-default", None, Some(r"C:\\Brave\\brave.exe")),
        item("pin:brave-work", None, Some(r"C:\\Brave\\brave.exe")),
    ];
    assert_eq!(best_pinned_match(&items, &different_app), None);
    let mut work = window(None, Some(r"C:\\Brave\\brave.exe"));
    work.profile_directory = Some("Profile 1".into());
    assert_eq!(best_pinned_match(&items, &work), Some(1));
}

#[test]
fn launcher_fallback_still_matches_squirrel_apps() {
    assert!(launcher_of(r"C:\\App\\Update.exe", r"C:\\App\\app-1.2.3\\App.exe"));
    assert!(!launcher_of(r"C:\\App\\Update.exe", r"C:\\Other\\App.exe"));
}
