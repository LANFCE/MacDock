use super::*;

fn spot(names: &[&str]) -> Spotlight {
    let list =
        names.iter().map(|n| App { name: n.to_string(), spec: format!("shell:AppsFolder\\{n}"), icon: None }).collect();
    let mut s = Spotlight::empty(list, false);
    s.filter();
    s
}

fn typed(s: &mut Spotlight, q: &str) {
    s.set_query(String::new());
    for c in q.chars() {
        s.char(c);
    }
}

fn app_names(s: &Spotlight) -> Vec<&str> {
    s.hits.iter().filter_map(|h| if let Hit::App(i) = h { Some(s.apps[*i].name.as_str()) } else { None }).collect()
}

#[test]
fn local_scopes_stay_local() {
    let mut s = spot(&["Calendar", "Code"]);
    s.set_query("应用：Code".into());
    assert_eq!(s.hits, [Hit::App(1)]);
    s.set_query("file:code".into());
    assert!(s.hits.is_empty());
    s.set_query("settings:wifi".into());
    assert!(matches!(s.hits.first(), Some(Hit::Setting(_))));
    assert!(!s.hits.contains(&Hit::Web));
    s.set_query("app:".into());
    assert!(s.hits.is_empty());
}

#[test]
fn results_rank_and_end_with_the_web() {
    let mut s = spot(&["Visual Studio Code", "Code Writer", "Calculator", "Chrome"]);
    assert_eq!(s.rows(), 0);
    assert_eq!(s.want_h(), BAR);
    typed(&mut s, "code");
    assert_eq!(app_names(&s), ["Code Writer", "Visual Studio Code"]);
    assert_eq!(s.rows(), 3);
    assert_eq!(s.h, s.want_h()); // no motion: it jumps
    s.key(0x26); // up from the first wraps to the web row
    match s.char('\r') {
        Cmd::Launch(u) => assert_eq!(u, "https://www.google.com/search?q=code"),
        _ => panic!("enter on the web row should search"),
    }
    assert!(matches!(s.escape(), Cmd::None));
    assert!(s.query.is_empty());
    assert!(matches!(s.escape(), Cmd::Close));
    assert_eq!(encode("a b&c"), "a+b%26c");
}

#[test]
fn ime_commit_is_text_only() {
    let mut v = spot(&["搜索", "Test"]);
    v.commit("搜\r\n索");
    assert_eq!(v.query, "搜索");
}

#[test]
fn apps_opened_lately_come_first_among_equals() {
    let mut s = spot(&["Calendar", "Calculator", "Camera"]);
    s.used = vec!["shell:AppsFolder\\Camera".into()];
    typed(&mut s, "ca");
    assert_eq!(app_names(&s), ["Camera", "Calendar", "Calculator"]);
}

#[test]
fn sums_are_worked_out_and_copied() {
    assert_eq!(calc("2+3*4"), Some(14.0));
    assert_eq!(calc("(1+2) * 3"), Some(9.0));
    assert_eq!(calc("2^3^2"), Some(512.0));
    assert_eq!(calc("200*10%"), Some(20.0));
    assert_eq!(calc("3x4"), Some(12.0));
    assert_eq!(calc("10 / 4"), Some(2.5));
    assert_eq!(calc("-2+5"), Some(3.0));
    assert_eq!(calc("(2+3"), Some(5.0)); // still typing
    assert_eq!(calc("=7-10"), Some(-3.0));
    for not in ["12", "-5", "abc", "1/0", "2+", "c++", "1..2+1", "", "()"] {
        assert_eq!(calc(not), None, "{not:?}");
    }
    assert_eq!(format_number(14.0), "14");
    assert_eq!(format_number(2.5), "2.5");
    assert_eq!(format_number(1.0 / 3.0), "0.3333333333");
    assert_eq!(format_number(-0.0), "0");
    assert_eq!(format_number(1e20), "1e20");

    let mut s = spot(&["Calculator"]);
    typed(&mut s, "12*12");
    assert_eq!(s.hits.first(), Some(&Hit::Calc));
    match s.char('\r') {
        Cmd::Copy(v) => assert_eq!(v, "144"),
        _ => panic!("enter on the sum should copy it"),
    }
}

#[test]
fn settings_pages_answer_to_multilingual_queries() {
    let mut s = spot(&["Bluetooth LE Explorer"]);
    let page =
        |s: &Spotlight| s.hits.iter().find_map(|h| if let Hit::Setting(i) = h { Some(PAGES[*i].uri) } else { None });
    typed(&mut s, "壁纸");
    assert_eq!(page(&s), Some("ms-settings:personalization-background"));
    typed(&mut s, "分辨率");
    assert_eq!(page(&s), Some("ms-settings:display"));
    typed(&mut s, "layar");
    assert_eq!(page(&s), Some("ms-settings:display"));
    typed(&mut s, "dark mode");
    assert_eq!(page(&s), Some("ms-settings:colors"));
    typed(&mut s, "mode gelap");
    assert_eq!(page(&s), Some("ms-settings:colors"));
    typed(&mut s, "wallpaper");
    assert_eq!(page(&s), Some("ms-settings:personalization-background"));
    // an app that starts with the search goes above a page found by one of its words
    typed(&mut s, "bluetooth");
    assert_eq!(s.hits[0], Hit::App(0));
    assert_eq!(page(&s), Some("ms-settings:bluetooth"));
    match s.open(s.hits.iter().position(|h| matches!(h, Hit::Setting(_))).unwrap()) {
        Cmd::Launch(u) => assert_eq!(u, "ms-settings:bluetooth"),
        _ => panic!("a page opens its ms-settings: address"),
    }
}

#[test]
fn spotlight_icon_batches_reuse_results_and_strings() {
    let mut cards: Vec<_> = (0..80)
        .map(|i| App { name: format!("App {i:02}"), spec: format!("application-{i:02}.exe"), icon: None })
        .collect();
    let docs: Arc<[Recent]> = (0..600)
        .map(|i| Recent { name: format!("Document {i:03}.md"), link: format!("sample-{i:03}.md"), folder: false })
        .collect();
    let mut panel = Spotlight::empty(Vec::new(), false);
    panel.apply_snapshot(&Catalog::new(cards.clone()), docs.clone());
    typed(&mut panel, "app:app");
    panel.sel = 2;
    let hits = panel.hits.clone();
    let icon = Arc::new(tiny_skia::Pixmap::new(2, 2).unwrap());
    let buffers = |panel: &Spotlight| {
        panel
            .apps
            .iter()
            .flat_map(|app| [app.name.as_ptr(), app.spec.as_ptr()])
            .chain(panel.recent.iter().flat_map(|doc| [doc.name.as_ptr(), doc.link.as_ptr()]))
            .collect::<Vec<_>>()
    };
    let mut replaced = 0;
    for batch in 0..8 {
        for card in &mut cards[batch * 10..batch * 10 + 10] {
            card.icon = Some(icon.clone());
        }
        let before = buffers(&panel);
        panel.apply_snapshot(&Catalog::new(cards.clone()), docs.clone());
        let after = buffers(&panel);
        assert_eq!((before.len(), after.len()), (1360, 1360));
        replaced += before.into_iter().zip(after).filter(|(old, new)| old != new).count();
        assert_eq!(panel.apps.iter().filter(|a| a.icon.is_some()).count(), (batch + 1) * 10);
        assert_eq!(panel.hits, hits);
        assert_eq!(panel.sel, 2);
    }
    eprintln!("80 apps, 600 documents, 8 icon batches, Spotlight buffers replaced = {replaced}");
    assert_eq!(replaced, 0);

    // 同样的名称和路径数量也可能来自新目录，不能只比较长度。
    cards[0].name = "Renamed".into();
    let catalog = Catalog::new(cards);
    panel.apply_snapshot(&catalog, docs);
    assert!(!panel.hits.contains(&Hit::App(0)));
    panel.apply_snapshot(&catalog, Arc::default());
    assert!(panel.recent.is_empty());
}

#[test]
fn scoped_file_suffix_matches_recent_documents() {
    let mut s = spot(&["PDF Reader"]);
    s.recent = ["report.PDF", "other.pdf", "report.docx"]
        .into_iter()
        .map(|name| Recent { name: name.into(), link: String::new(), folder: false })
        .collect();
    typed(&mut s, "文件：.pdf report");
    assert_eq!(s.hits, vec![Hit::File(0)]);
    typed(&mut s, "file:.pdf");
    assert_eq!(s.hits.len(), 2);
}

#[test]
fn recent_files_are_found_and_rows_are_shared_out() {
    let mut s = spot(&[
        "Report Builder",
        "Remote Desktop Connection",
        "Registry Editor",
        "Reader",
        "Recorder",
        "Resource Monitor",
    ]);
    s.recent = ["report.docx", "Reports", "notes.txt", "rent.xlsx"]
        .iter()
        .map(|n| Recent { name: n.to_string(), link: format!("C:\\Recent\\{n}.lnk"), folder: !looks_like_file(n) })
        .collect();
    typed(&mut s, "re");
    assert_eq!(s.rows(), MAX_ROWS + 1, "full, plus the web row");
    let files: Vec<&str> = s
        .hits
        .iter()
        .filter_map(|h| if let Hit::File(i) = h { Some(s.recent[*i].name.as_str()) } else { None })
        .collect();
    assert!(!files.is_empty() && files[0] == "report.docx", "{files:?}");
    assert_eq!(app_names(&s).len(), 5);
    assert_eq!(s.hits.iter().filter(|h| matches!(h, Hit::Setting(_))).count(), 2);
    assert!(s.recent[1].folder && !s.recent[0].folder);
    typed(&mut s, "notes");
    assert!(matches!(s.open(0), Cmd::Launch(l) if l == "C:\\Recent\\notes.txt.lnk"));
    assert!(
        looks_like_file("a.tar")
            && !looks_like_file("Downloads")
            && !looks_like_file(".git")
            && !looks_like_file("v1.longext")
    );
}

/// 真实应用目录和模拟文件。依次写入 spotlight.png、spotlight_calc.png 和 spotlight_settings.png。
#[test]
#[ignore]
fn spotlight_snapshot() {
    let _apartment = crate::platform::com::sta().expect("STA for launcher snapshot");
    crate::launchpad::load_now();
    for (q, file) in [("co", "spotlight"), ("12*12", "spotlight_calc"), ("display", "spotlight_settings")] {
        let mut s = Spotlight::empty(Vec::new(), false);
        s.pick_up();
        s.recent = vec![
            Recent { name: "contract.pdf".into(), link: "C:\\x.lnk".into(), folder: false },
            Recent { name: "Code".into(), link: "C:\\y.lnk".into(), folder: true },
        ]
        .into();
        typed(&mut s, q);
        s.blink = Instant::now();
        let (w, h, px) = crate::flyout::snapshot_glass(&mut s, 1.25);
        let path = format!(r"{}\target\{file}.png", env!("CARGO_MANIFEST_DIR"));
        assert!(crate::gfx::save_png(&path, w, h, &px));
    }
}
