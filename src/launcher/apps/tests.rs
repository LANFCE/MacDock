use super::*;

// 这两项都会通过真实写入入口更新当前测试进程的历史文件和缓存版本。
static HISTORY_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn apps(names: &[&str], recent: &[&str]) -> Apps {
    let list =
        names.iter().map(|n| App { name: n.to_string(), spec: format!("shell:AppsFolder\\{n}"), icon: None }).collect();
    let rec = recent.iter().map(|n| format!("shell:AppsFolder\\{n}")).collect();
    let mut a = Apps::empty(list, rec, false);
    a.sort_out();
    a
}

#[test]
fn menu_updates_visible_category_recents_and_identity_without_reopening() {
    let mut a = apps(&["Alpha", "Beta", "Gamma"], &["Beta"]);
    let specs: Vec<_> = a.apps.iter().map(|app| app.spec.clone()).collect();
    let mut data = Categories::default();
    data.insert(specs[0].clone(), "folder:A".into());
    data.insert(specs[1].clone(), "folder:B".into());
    data.insert(specs[2].clone(), CATS[4].0.into());
    a.refresh_menu(Some(data.clone()), vec![specs[1].clone()]);
    a.set_cat(Some(CATS.len()));
    assert_eq!(a.shown, vec![0]);
    data.insert(specs[0].clone(), CATS[4].0.into());
    a.refresh_menu(Some(data.clone()), vec![]);
    assert_eq!(a.cat, None, "an empty folder must not silently switch to the next folder");
    assert!(a.recent.is_empty());
    a.set_cat(Some(4));
    assert_eq!(a.shown, vec![0, 2]);
    data.remove(&specs[0]);
    a.refresh_menu(Some(data.clone()), vec![]);
    assert_eq!(a.cat, Some(4));
    assert_eq!(a.shown, vec![2]);
    a.set_query("Beta".into());
    a.refresh_menu(None, vec![]);
    assert_eq!(a.query, "Beta");
    assert_eq!(a.shown, vec![1]);
    assert_eq!(a.overrides, data);
    assert!(!MENU_DIRTY.get());
}

#[test]
fn escape_clears_search_then_exits() {
    let mut a = apps(&["Terminal"], &[]);
    a.set_query("ter".into());
    assert!(matches!(a.escape(), Cmd::None));
    assert!(matches!(a.escape(), Cmd::Close));
}
#[test]
fn folder_search_and_manual_order() {
    let mut a = apps(&["Word", "Paint", "Edge"], &[]);
    a.overrides.insert(a.apps[2].spec.clone(), "folder:工作".into());
    a.sort_out();
    assert_eq!(a.group_label(a.cat_of[2]), "工作");
    a.set_query("工作".into());
    assert_eq!(a.shown, vec![2]);
    a.set_query(String::new());
    a.order = a.reordered(AppOrder::new(), 2, 0).unwrap();
    a.filter();
    assert_eq!(a.shown, vec![2, 0, 1]);
}
#[test]
fn folder_name_survives_failed_saves_and_unrelated_category_edits() {
    use std::fs;
    fs::create_dir_all(crate::config::dir()).unwrap();
    let path = std::path::PathBuf::from(crate::config::dir()).join("app-categories.json");
    let mut a = apps(&["Word", "Edge"], &[]);
    a.drop_on(ID_APP, ID_SEARCH);
    a.commit("工作");
    let damaged = r#"{"next":{"type":"unrecognized"}}"#;
    fs::write(&path, damaged).unwrap();
    a.char('\r');
    assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
    assert_eq!(a.naming.as_ref(), Some(&a.apps[0].spec));
    assert_eq!(a.query, "工作");
    assert!(a.overrides.is_empty());

    let old = serde_json::json!({"unavailable":"future", "shell:AppsFolder\\Edge":"folder:保留"});
    fs::write(&path, format!("\u{feff}{old}")).unwrap();
    a.char('\r');
    assert!(a.naming.is_none());
    assert!(a.query.is_empty());
    assert_eq!(a.overrides["unavailable"], "future");
    assert_eq!(a.group_label(a.cat_of[0]), "工作");
    assert_eq!(a.group_label(a.cat_of[1]), "保留");
    assert_eq!(load_categories().unwrap(), a.overrides);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(path.with_extension("json.bak")).unwrap()).unwrap(),
        old
    );

    // 另一窗口最近添加的分组和不可见的应用，不能被菜单的自动分类删除。
    let latest = set_category("other", Some("folder:外部改动".into())).unwrap();
    assert_eq!(latest["other"], "folder:外部改动");
    let cleared = set_category(&a.apps[0].spec, None).unwrap();
    assert!(!cleared.contains_key(&a.apps[0].spec));
    assert_eq!(cleared["other"], "folder:外部改动");
    assert_eq!(cleared["unavailable"], "future");

    let full: Categories = (0..MAX_FOLDERS).map(|i| (format!("app{i}"), format!("folder:{i}"))).collect();
    fs::write(&path, serde_json::to_vec(&full).unwrap()).unwrap();
    assert!(set_category("new", Some("folder:extra".into())).is_none());
    assert_eq!(load_categories().unwrap(), full);
    assert!(set_category("new", Some("folder:0".into())).is_some());

    fs::remove_file(&path).unwrap();
    fs::remove_file(path.with_extension("json.bak")).unwrap();
    fs::remove_file(path.with_extension("json.lock")).unwrap();
}

#[test]
fn dragged_order_commits_only_complete_valid_data() {
    use std::fs;
    fs::create_dir_all(crate::config::dir()).unwrap();
    let path = std::path::PathBuf::from(crate::config::dir()).join("app-order.json");
    let backup = path.with_extension("json.bak");
    let mut a = apps(&["Word", "Paint", "Edge"], &[]);
    fs::write(&backup, b"{}").unwrap();
    for invalid in ["{", "[]", r#"{"next":{"groups":[]}}"#, r#"{"Word":-1}"#] {
        fs::write(&path, invalid).unwrap();
        a.drop_on(ID_APP + 2, ID_APP);
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
        assert_eq!(fs::read(&backup).unwrap(), b"{}");
        assert_eq!(a.shown, [0, 1, 2]);
        assert!(a.order.is_empty());
    }

    // 面板打开后其他窗口改变了顺序。应用暂未枚举成功时也要留下原有槽位。
    let latest = serde_json::json!({
        "shell:AppsFolder\\Paint":0, "Unavailable":1,
        "shell:AppsFolder\\Word":2, "shell:AppsFolder\\Edge":3, "Other":90
    });
    fs::write(&path, format!("\u{feff}{latest}")).unwrap();
    let lock = fs::File::create(path.with_extension("json.lock")).unwrap();
    lock.try_lock().unwrap();
    a.drop_on(ID_APP + 2, ID_APP);
    assert_eq!(a.shown, [0, 1, 2]);
    drop(lock);
    a.drop_on(ID_APP + 2, ID_APP);
    assert_eq!(a.shown, [1, 2, 0]);
    assert_eq!(a.order["Unavailable"], 1);
    assert_eq!(a.order["Other"], 90);
    assert_eq!(a.order[&a.apps[2].spec], 2);
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&fs::read(&backup).unwrap()).unwrap(), latest);
    assert_eq!(
        serde_json::from_slice::<std::collections::BTreeMap<String, usize>>(&fs::read(&path).unwrap()).unwrap(),
        a.order
    );
    fs::remove_file(&path).unwrap();
    fs::remove_file(backup).unwrap();
    fs::remove_file(path.with_extension("json.lock")).unwrap();
}

#[test]
fn ime_commit_is_text_only() {
    let mut v = apps(&["搜索", "Test"], &[]);
    v.commit("搜\r\n索");
    assert_eq!(v.query, "搜索");
}

#[test]
fn failed_history_read_must_not_replace_the_file_or_publish_a_change() {
    let _history = HISTORY_TEST.lock().unwrap();
    use std::fs;
    fs::create_dir_all(crate::config::dir()).unwrap();
    let file = std::path::PathBuf::from(crate::config::dir()).join("apps_recent.txt");
    let before = RECENT_EPOCH.load(Ordering::Relaxed);
    let damaged = [0xff, 0xfe, b'a', 0];
    fs::write(&file, damaged).unwrap();
    remember("Paint", r"shell:AppsFolder\Paint");
    assert_eq!(fs::read(&file).unwrap(), damaged);
    assert_eq!(RECENT_EPOCH.load(Ordering::Relaxed), before);
    let too_many = vec!["old.exe"; MAX_RECENTS + 1].join("\n");
    for invalid in ["new-format", "a.exe\0b.exe", &too_many] {
        fs::write(&file, invalid).unwrap();
        remember("Paint", r"shell:AppsFolder\Paint");
        assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
    }

    fs::write(&file, "\u{feff}Word.exe\r\nsetup.exe\r\nEdge.exe").unwrap();
    assert_eq!(load_recents(), ["Word.exe", "Edge.exe"]);
    remember("Invalid", "Extra.exe\n");
    assert_eq!(RECENT_EPOCH.load(Ordering::Relaxed), before);
    remember("Edge", "Edge.exe");
    assert_eq!(load_recents(), ["Edge.exe", "Word.exe"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), "Edge.exe\nWord.exe\nsetup.exe");
    assert_eq!(RECENT_EPOCH.load(Ordering::Relaxed), before + 1);
    remember("Edge", "Edge.exe");
    assert_eq!(RECENT_EPOCH.load(Ordering::Relaxed), before + 1);

    // 菜单打开期间另一窗口改过记录，不能回写弹出时的旧列表。
    remember("Paint", r"shell:AppsFolder\Paint");
    edit_history("word.EXE", false);
    assert_eq!(load_recents(), [r"shell:AppsFolder\Paint", "Edge.exe"]);
    assert_eq!(RECENT_EPOCH.load(Ordering::Relaxed), before + 3);
    edit_history("word.EXE", false);
    assert_eq!(RECENT_EPOCH.load(Ordering::Relaxed), before + 3);
    assert!(!file.with_extension("txt.bak").exists());
    fs::remove_file(&file).unwrap();
    fs::remove_file(file.with_extension("txt.lock")).unwrap();
}

#[test]
fn recent_targets_are_apps_only() {
    for s in [
        r"D:\Docs",
        r"D:\Docs\a.pdf",
        "report.docx",
        "todo.lnk",
        "shell:Downloads",
        "https://a/b.exe",
        "macdock:settings",
        "ms-settings:display",
        "test.cmd",
        "test.zip",
        r"shell:AppsFolder\C:\Docs\readme.txt",
        r"shell:AppsFolder\foo.url",
        r"shell:AppsFolder\setup.exe",
        r"shell:AppsFolder\https://x",
        "SearchHost.exe",
        r"C:\Windows\System32\wscript.exe",
        "abc.exe --foo",
        "file.exe.bak",
    ] {
        assert!(!recent_candidate("", s), "{s}");
    }
    for s in [
        r"shell:AppsFolder\Microsoft.ScreenSketch_8wekyb3d8bbwe!App",
        r"shell:AppsFolder\io.github.clash-verge-rev.clash-verge-rev",
        r"shell:AppsFolder\D:\Delta Force\launcher\delta_force_launcher.exe",
        r"D:\便携应用\我的工具.EXE",
        "cmd.exe",
    ] {
        assert!(recent_candidate("", s), "{s}");
    }
    assert!(!recent_candidate("安装向导", r"shell:AppsFolder\Vendor.Client"));
}

#[test]
fn pending_updater_is_live_only() {
    let pending = r"C:\Users\Test\AppData\Local\antigravity-updater\pending\Antigravity-x64.exe";
    assert!(non_transient("Antigravity-x64", pending));
    assert!(!recent_candidate("Antigravity-x64", pending));
    assert!(!recent_candidate("", "D:/Example-UPDATER/PENDING/App.EXE"));
    assert!(!recent_window(&serde_json::json!({
        "Launch": r"shell:AppsFolder\Vendor.Client", "Exe": pending
    })));
    for installed in [
        r"C:\Users\Test\AppData\Local\Programs\antigravity\Antigravity.exe",
        r"D:\Apps\Antigravity-x64.exe",
        r"D:\pending\client.exe",
        r"D:\app-updater\pending-backup\client.exe",
    ] {
        assert!(recent_candidate("Antigravity", installed));
    }
}

#[test]
fn maintenance_rules_are_vendor_independent() {
    for path in [
        r"C:\VendorUpdater\pending\2.0\Client.exe",
        "D:/app_updater/staging/x64/Player.exe",
        r"C:\App\updates\staged\New.exe",
        r"D:\Updater\Packages\Client.exe",
        "ProductUninstall64.exe",
        "uninst32.exe",
        "ClientBootstrapper.exe",
        "Editor-Install-x64.exe",
        "updatehelper.exe",
        "某产品升级助手.exe",
    ] {
        assert!(!recent_candidate("", path), "{path}");
        assert!(!recent_window(&serde_json::json!({"Launch": r"shell:AppsFolder\Vendor.Main", "Exe": path})));
    }
    for path in [
        "D:/Downloads/Player-x64.exe",
        "D:/updates/Portable.exe",
        "D:/Staged/Client.exe",
        "D:/Updater/Current/Editor.exe",
        "D:/Tools/InstallShieldDesigner.exe",
        "D:/App/Launcher.exe",
    ] {
        assert!(recent_candidate("", path), "{path}");
    }
}

#[test]
fn own_harness_never_becomes_a_recent_app() {
    for spec in [
        r"D:\build\macdock\58c8f1ab3656c58f\out\macdock-58c8f1ab3656c58f.exe",
        "C:/release/MACDOCK-6C5551216FD81E3D.EXE",
        r"shell:AppsFolder\macdock-6c5551216fd81e3d.exe",
    ] {
        assert!(!recent_candidate("", spec));
        assert!(!recent_window(&serde_json::json!({"Launch":r"shell:AppsFolder\Vendor.Client","Exe":spec})));
    }
    for spec in ["MacDock-Studio.exe", "Tools-58c8f1ab3656c58f.exe", "macdock.exe"] {
        assert!(recent_candidate("macdock-58c8f1ab3656c58f", spec));
    }
}

#[test]
fn recent_window_checks_the_process_behind_the_app_id() {
    let mut row = serde_json::json!({"Launch":r"shell:AppsFolder\Vendor.Client","Exe":"setup.exe"});
    assert!(!recent_window(&row));
    row["Exe"] = "Client.exe".into();
    assert!(recent_window(&row));
    row["Launch"] = "notes.txt".into();
    assert!(!recent_window(&row));
}

#[test]
fn filters_transient_processes_without_losing_installed_apps() {
    for spec in [
        r"C:\Downloads\ChromeSetup_123.exe",
        "VSCodeUserSetup-x64-1.exe",
        "steamwebhelper.exe",
        "abc.partial",
        "download.opdownload",
        "AppInstaller64.exe",
        "unins000.exe",
        "安装程序.exe",
        "foo.MSI",
        r"C:\Users\me\AppData\Local\Temp\abc.exe",
        r"C:\App\dependencies\native\powershell\pwsh.exe",
    ] {
        assert!(!recent_candidate("", spec), "{spec}");
    }
    for spec in ["pwsh.exe", "Steam.exe", "微信.exe", "Code.exe", "WindowsTerminal.exe", "SetupDesigner.exe"] {
        assert!(recent_candidate("", spec), "{spec}");
    }
    assert!(!recent_candidate("某软件安装向导", "foo.exe"));
}

#[test]
fn chinese_categories_and_overrides() {
    for (name, c) in [
        ("Flow Launcher", 0),
        ("JetBrains Toolbox", 6),
        ("微信", 4),
        ("腾讯会议", 4),
        ("剪映专业版", 5),
        ("无畏契约", 7),
        ("网易云音乐", 2),
        ("STM32CubeMX", 6),
        ("夸克网盘", 12),
        ("夸克", 9),
        ("Cherry Studio", 8),
        ("Trae CN", 6),
        ("华硕管家", 10),
    ] {
        assert_eq!(category(name), c, "{name}");
    }
    let mut a = apps(&["豆包", "微信", "Visual Studio Installer"], &["Visual Studio Installer"]);
    assert!(a.recent.is_empty());
    a.overrides.insert(a.apps[1].spec.clone(), "AI Assistants".into());
    a.sort_out();
    a.set_query("ai".into());
    assert_eq!(a.shown, [0, 1]);
}

#[test]
fn recent_breaks_search_ties_but_never_beats_prefix() {
    let mut a = apps(&["Code A", "Code B", "Visual Studio Code", "微信"], &["Visual Studio Code", "Code B"]);
    a.set_query("code".into());
    assert_eq!(a.shown, [1, 0, 2]);
    a.set_query("wx".into());
    assert_eq!(a.shown, [3]);
    assert_eq!(category("Ollama"), 8);
}

#[test]
fn categories_from_names() {
    assert_eq!(CATS[category("Visual Studio Code")].0, "Developer Tools");
    assert_eq!(CATS[category("Discord")].0, "Social");
    assert_eq!(CATS[category("Spotify")].0, "Entertainment");
    assert_eq!(CATS[category("Steam")].0, "Games");
    assert_eq!(CATS[category("Google Chrome")].0, "Browsers");
    assert_eq!(CATS[category("Adobe Photoshop 2025")].0, "Creativity");
    assert_eq!(CATS[category("Task Manager")].0, "Utilities");
    assert_eq!(CATS[category("Weather")].0, "Information & Reading");
    // short keys match whole words only
    assert_eq!(CATS[category("Activity Tracker")].0, "Other");
}

#[test]
fn recents_first_then_all_and_categories_filter() {
    let _history = HISTORY_TEST.lock().unwrap();
    let mut a = apps(&["Discord", "Notepad", "Spotify", "Steam", "Zed"], &["Spotify", "Gone App"]);
    assert_eq!(a.recent.len(), 1, "unknown recents are skipped");
    assert_eq!(a.apps[a.recent[0]].name, "Spotify");
    assert_eq!(a.shown.len(), 5);
    // only categories with apps get a chip
    assert!(!a.cats.contains(&3), "no Information & Reading apps");
    a.set_cat(Some(4));
    assert!(a.recent.is_empty());
    assert_eq!(a.shown.iter().map(|&i| a.apps[i].name.as_str()).collect::<Vec<_>>(), ["Discord"]);
    assert!(matches!(a.escape(), Cmd::None));
    assert_eq!(a.cat, None);
    a.set_query("st".into());
    assert_eq!(a.apps[a.shown[0]].name, "Steam");
    assert!(matches!(a.char('\r'), Cmd::Launch(s) if s.ends_with("Steam")));
}

#[test]
fn quarter_screen_layout_and_theme() {
    use windows::Win32::Foundation::RECT;
    let mut a = apps(&["Calculator"], &[]);
    let area = RECT { left: -2560, top: 0, right: 0, bottom: 1440 };
    a.fit_work_area(area, 1.5);
    assert_eq!(a.centered_work_area(), Some((area, 1.5)));
    assert_eq!(((a.width() - 2.0 * MARGIN) * 1.5).round(), 1280.0);
    assert_eq!(((a.glass().unwrap() + 2.0 * PAD.1) * 1.5).round(), 720.0);
    assert!(a.cols > COLS);
    // Sample the composited background away from text and icons.
    let sample = |a: &mut Apps, dark| {
        a.dark = dark;
        let (w, _, px) = crate::flyout::snapshot_glass(a, 1.0);
        (px[((350 * w + 100) * 4) as usize], a.ink(255).0)
    };
    let (paper, ink) = sample(&mut a, false);
    assert!(paper > ink + 100);
    let (paper, ink) = sample(&mut a, true);
    assert!(ink > paper + 100);
}

#[test]
fn scrolling_stays_in_range() {
    let names: Vec<String> = (0..80).map(|i| format!("App {i:02}")).collect();
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let mut a = apps(&refs, &[]);
    assert!(a.max_scroll > 0.0);
    a.wheel(-120 * 50);
    assert_eq!(a.target, a.max_scroll);
    a.wheel(120 * 100);
    assert_eq!(a.target, 0.0);
    // keyboard selection scrolls the selected row into view
    for _ in 0..40 {
        a.key(0x28);
    }
    let (_, y) = a.cell_xy(a.sel, a.width - 2.0 * PAD.0);
    assert!(y + CELL_H <= a.target + (a.height - GRID_Y) + 8.5 && y >= a.target - 0.5, "y {y} target {}", a.target);
}

/// 真实应用目录、中文界面、固定工作区。写入 target/tahoe_apps.png。
#[test]
#[ignore]
fn tahoe_sample() {
    let _apartment = crate::platform::com::sta().expect("STA for launcher snapshot");
    crate::i18n::set("zh-CN");
    crate::gfx::load_fonts();
    crate::launchpad::load_now();
    let mut a = Apps::empty(Vec::new(), vec![], false);
    a.fit_work_area(windows::Win32::Foundation::RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, 1.);
    a.pick_up();
    let (w, h, px) = crate::flyout::snapshot_glass(&mut a, 1.);
    assert!(crate::gfx::save_png("target/tahoe_apps.png", w, h, &px));
}

/// 使用测试配置和光标所在显示器的工作区、缩放。写入仓库 target/apps.png。
#[test]
#[ignore]
fn apps_snapshot() {
    let _apartment = crate::platform::com::sta().expect("STA for launcher snapshot");
    let cfg = crate::config::Config::load();
    crate::i18n::set(&cfg.language);
    crate::gfx::set_interface_font(&cfg.interface_font);
    crate::launchpad::load_now();
    let mut a = Apps::empty(Vec::new(), load_recents(), false);
    let (area, dpi) = crate::display::cursor_work_area();
    a.fit_work_area(area, dpi);
    a.pick_up();
    assert!(a.apps.len() > 10, "only {} apps", a.apps.len());
    let (w, h, px) = crate::flyout::snapshot_glass(&mut a, dpi as f32);
    let path = format!(r"{}\target\apps.png", env!("CARGO_MANIFEST_DIR"));
    assert!(crate::gfx::save_png(&path, w, h, &px));
}
