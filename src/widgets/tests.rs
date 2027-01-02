//! 组件卡片与隔离桌面回归。含实桌面交互的探针只在相应环境单独运行。
use super::*;
use crate::menu::Entry;
use windows::Win32::Foundation::{LPARAM, WPARAM};

#[test]
#[ignore = "run alone in a test process, uses a PID-specific temporary configuration"]
fn widget_context_menu_and_drag_reject_external_layout_changes() {
    use serde_json::json;
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;

    let path = crate::config::path();
    assert!(path.contains(&format!("macdock-test-{}", std::process::id())));
    fs::create_dir_all(crate::config::dir()).unwrap();
    let initial = json!({
        "Widgets": {
            "Tiles": [
                {"Kind": "clock", "Origin": [10, 20], "Future": {"v": 7}},
                {"Kind": "date", "Origin": [200, 20]}
            ],
            "Columns": 2
        }
    });
    fs::write(&path, initial.to_string()).unwrap();

    // 右键菜单打开后，外部替换了配置文件；删除操作必须拒绝覆盖外部内容。
    let (stale_cfg, stale_baseline) = crate::widget_cfg::EditBaseline::load();
    let revision = crate::widget_cfg::saves();
    let external = json!({
        "Widgets": {
            "Tiles": [
                {"Kind": "weather", "Text": "深圳", "Origin": [50, 60], "Future": 99}
            ],
            "Columns": 3
        },
        "Other": "keep"
    })
    .to_string();
    fs::write(&path, &external).unwrap();
    assert!(!Widgets::apply_act(stale_cfg, stale_baseline, Act::Remove(0)));
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert_eq!(crate::widget_cfg::saves(), revision);

    // 拖动保存遇外部移动或类型变化时拒绝覆盖；匹配时成功更新且保留未知字段。
    assert!(!crate::widget_cfg::save_drag_position(0, "clock", Some((10, 20)), (99, 88)));
    assert!(!crate::widget_cfg::save_drag_position(0, "weather", Some((10, 20)), (99, 88)));
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert!(crate::widget_cfg::save_drag_position(0, "weather", Some((50, 60)), (120, 140)));
    assert_eq!(crate::widget_cfg::saves(), revision + 1);
    let saved = crate::config::snapshot().unwrap();
    assert_eq!(saved["Other"], "keep");
    assert_eq!(saved["Widgets"]["Tiles"][0]["Origin"], json!([120, 140]));
    assert_eq!(saved["Widgets"]["Tiles"][0]["Future"], 99);

    // 文件被外部独占锁住或损坏时，右键菜单和拖动保存均不得破坏原文件。
    let (cfg, baseline) = crate::widget_cfg::EditBaseline::load();
    let current = fs::read_to_string(&path).unwrap();
    let locked = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    assert!(!Widgets::apply_act(cfg, baseline, Act::Remove(0)));
    assert!(!crate::widget_cfg::save_drag_position(0, "weather", Some((120, 140)), (1, 2)));
    drop(locked);
    assert_eq!(fs::read_to_string(&path).unwrap(), current);

    fs::write(&path, "{broken").unwrap();
    let (cfg, baseline) = crate::widget_cfg::EditBaseline::load();
    assert!(!Widgets::apply_act(cfg, baseline, Act::Remove(0)));
    assert!(!crate::widget_cfg::save_drag_position(0, "weather", Some((120, 140)), (1, 2)));
    assert_eq!(fs::read_to_string(&path).unwrap(), "{broken");
    let _ = fs::remove_dir_all(crate::config::dir());
}

#[test]
fn preset_origin_matches_expected_corners() {
    let wa = windows::Win32::Foundation::RECT { left: 0, top: 30, right: 1920, bottom: 1080 };
    let tl = layout::preset_origin("top-left", wa, 1.0, 1.0, 200, 200);
    let tr = layout::preset_origin("top-right", wa, 1.0, 1.0, 200, 200);
    let bl = layout::preset_origin("bottom-left", wa, 1.0, 1.0, 200, 200);
    let br = layout::preset_origin("bottom-right", wa, 1.0, 1.0, 200, 200);
    assert_eq!(tl, (-2, 24));
    assert_eq!(tr, (1722, 24));
    assert_eq!(bl, (-2, 882));
    assert_eq!(br, (1722, 882));
}

#[test]
fn compact_widget_menu_keeps_delete_scoped_to_selected_tile() {
    let cfg = WidgetCfg {
        tiles: vec![crate::widget_cfg::Tile::new("clock"), crate::widget_cfg::Tile::new("notes")],
        ..Default::default()
    };
    let (entries, acts) = Widgets::build_context_menu(&cfg, 1, WidgetMenu::Root);
    let (clock, other) = Widgets::build_context_menu(&cfg, 0, WidgetMenu::Root);
    assert_eq!(clock.len(), 5);
    assert!(matches!(other[0], Some(Act::Edit(0))));
    assert_eq!(entries.len(), 9);
    assert!(matches!(
        acts.as_slice(),
        [
            Some(Act::EditNote),
            Some(Act::CopyNote),
            Some(Act::ClearNote),
            None,
            Some(Act::Edit(1)),
            Some(Act::Page(WidgetMenu::Size)),
            Some(Act::Page(WidgetMenu::More)),
            None,
            Some(Act::Remove(1))
        ]
    ));
    assert!(matches!(entries.last(), Some(Entry::Item { danger: true, .. })));
    for page in [WidgetMenu::Size, WidgetMenu::More] {
        let (_, other) = Widgets::build_context_menu(&cfg, 1, page);
        assert!(matches!(other[0], Some(Act::Page(WidgetMenu::Root))));
        assert!(!other.iter().any(|a| matches!(a, Some(Act::Remove(_)))));
    }
    assert!(Widgets::build_context_menu(&cfg, 2, WidgetMenu::Root).0.is_empty());
}

#[test]
#[ignore]
fn widget_menu_preview() {
    crate::i18n::set("zh-CN");
    gfx::load_fonts();
    let cfg = WidgetCfg { tiles: vec![crate::widget_cfg::Tile::new("notes")], ..Default::default() };
    crate::menu::preview_widget(&Widgets::build_context_menu(&cfg, 0, WidgetMenu::Root).0);
}

#[test]
#[ignore = "interactive rain card with a partial occluder"]
fn rain_card_recovery_live() {
    use crate::widget_cfg::Tile;
    use std::time::{Duration, Instant};
    unsafe fn pump(ms: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    let mut tile = Tile::new("weather");
    tile.text = "Rain probe".into();
    tile.origin = Some((350, 180));
    widget_data::seed_rain();
    let mut cfg = WidgetCfg { tiles: vec![tile], ..Default::default() };
    cfg.save();
    start();
    set_raised(true);
    let h = STATE.with(|s| s.borrow()[0].hwnd);
    let pixels = || with(h, |w| w.surface.as_mut().unwrap().bytes().to_vec()).unwrap();
    unsafe {
        pump(120);
        let initial = pixels();
        pump(150);
        assert!(initial != pixels(), "unobstructed rain must move without hover");
        let r = with(h, |w| w.card()).unwrap();
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let cover = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("BUTTON"),
            w!(""),
            WS_POPUP,
            x - 21,
            y - 21,
            42,
            42,
            HWND::default(),
            HMENU::default(),
            None,
            None,
        )
        .unwrap();
        let _ = ShowWindow(cover, SW_SHOWNOACTIVATE);
        pump(120);
        assert_eq!(WindowFromPoint(POINT { x, y }), cover);
        assert_eq!(WindowFromPoint(POINT { x: r.left + 20, y }), h);
        let a = pixels();
        pump(240);
        let b = pixels();
        let changed = a.iter().zip(&b).filter(|(a, b)| a != b).count();
        println!("partial cover changed bytes: {changed}");
        assert!(changed > 100, "visible rain froze behind a small central obstruction");
        SetWindowPos(
            cover,
            HWND_TOPMOST,
            r.left - 10,
            r.top - 10,
            r.right - r.left + 20,
            r.bottom - r.top + 20,
            SWP_NOACTIVATE,
        )
        .unwrap();
        pump(160);
        let clock = with(h, |w| {
            assert!(w.surface.is_none(), "covered card should release its staging surface");
            w.sky.as_ref().unwrap().2
        })
        .unwrap();
        pump(300);
        assert!(with(h, |w| w.surface.is_none()).unwrap());
        DestroyWindow(cover).unwrap();
        pump(450);
        assert_eq!(clock, with(h, |w| w.sky.as_ref().unwrap().2).unwrap());
        let resumed = pixels();
        pump(150);
        assert!(resumed != pixels(), "rain must move after the surface is recreated");
        // Simulate lost timer delivery, including while the hover light
        // would otherwise suppress the normal rain timer.
        with(h, |w| {
            let _ = KillTimer(h, TIMER_SKY);
            let mut l = Light::new((20., 30.));
            l.ticking = true;
            w.light = Some(l);
            w.sky_check -= Duration::from_secs(2);
        })
        .unwrap();
        check_weather_animation();
        let a = pixels();
        pump(180);
        assert!(a != pixels());
        with(h, |w| w.pointer_light(Some((50., 65.)))).unwrap();
        pump(350);
        let hovered = pixels();
        pump(120);
        assert!(hovered != pixels());
        with(h, |w| w.pointer_light(None)).unwrap();
        pump(320);
        let after = pixels();
        pump(150);
        assert!(after != pixels(), "rain stopped after pointer exit");
        pause(true);
        let a = pixels();
        pump(140);
        assert!(a == pixels());
        pause(false);
        pump(120);
        let a = pixels();
        pump(150);
        assert!(a != pixels());
    }
    set_raised(false);
    cfg.tiles.clear();
    cfg.save();
    reload();
}

#[test]
#[ignore = "interactive wallpaper crop and notification test"]
fn wallpaper_burst_live() {
    use crate::widget_cfg::Tile;
    let mut cfg = WidgetCfg { tiles: vec![Tile::new("date"), Tile::new("clock")], ..Default::default() };
    cfg.save();
    start();
    let h = STATE.with(|s| s.borrow()[0].hwnd);
    let original = with(h, |w| {
        assert!(!w.update_glass(true));
        let plate = w.glass.as_ref().unwrap().clone();
        // Supply a different real wallpaper crop without changing the user's desktop.
        w.pos.0 += 240;
        w.build_glass();
        w.pos.0 -= 240;
        if w.glass.as_ref().unwrap().data() == plate.data() {
            // A solid wallpaper has identical crops.
            w.wall_hash ^= 1;
            w.glass.as_mut().unwrap().fill(Color::TRANSPARENT);
        }
        (plate, w.pos, w.rotate_at)
    })
    .unwrap();
    let begin = std::time::Instant::now();
    unsafe {
        for _ in 0..10 {
            SendMessageW(h, WM_SETTINGCHANGE, WPARAM(0x14), LPARAM(0));
        }
        let mut ticks = 0;
        while begin.elapsed().as_millis() < 3300 {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let sample = msg.hwnd == h && msg.message == WM_TIMER && msg.wParam.0 == TIMER_WALLPAPER;
                DispatchMessageW(&msg);
                if sample {
                    ticks += 1;
                    println!("sample {} complete at {} ms", ticks, begin.elapsed().as_millis());
                    with(h, |w| {
                        assert!(w.glass.as_ref().unwrap().data() == original.0.data());
                        assert_eq!(w.pos, original.1);
                        assert_eq!(w.rotate_at, original.2);
                    })
                    .unwrap();
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        assert_eq!(ticks, WALL_DELAYS.len());
        with(h, |w| {
            assert!(!w.update_glass(true));
            assert_eq!(w.wall_step, WALL_DELAYS.len());
        })
        .unwrap();
        pause(true);
        refresh_wallpaper();
        assert!(with(h, |w| w.glass.is_none()).unwrap());
        pause(false);
        assert!(with(h, |w| w.glass.is_some()).unwrap());
    }
    cfg.tiles.clear();
    cfg.save();
    reload();
}

#[test]
#[ignore = "interactive extended display"]
fn layout_burst_live() {
    let current = geometry();
    assert!(!current.is_empty());
    LAST_GEOMETRY.with(|g| *g.borrow_mut() = current.clone());
    assert!(!layout_changed());
    LAST_GEOMETRY.with(|g| g.borrow_mut()[0].1.bottom -= 1);
    assert!(layout_changed());
    LAST_GEOMETRY.with(|g| *g.borrow_mut() = current.clone());
    LAST_GEOMETRY.with(|g| g.borrow_mut()[0].0.scale += 0.25);
    assert!(layout_changed());
    LAST_GEOMETRY.with(|g| *g.borrow_mut() = current);
    assert!(!layout_changed());
}

#[test]
#[ignore = "isolated desktop with a temporary widget layout"]
fn stack_drag_after_rotation_live() {
    crate::platform::require_fixture_desktop();
    let mut cfg = WidgetCfg {
        tiles: ["clock", "date"].into_iter().map(crate::widget_cfg::Tile::new).collect(),
        ..Default::default()
    };
    for tile in &mut cfg.tiles {
        tile.stack = 1;
        tile.origin = Some((70, 80));
    }
    cfg.save();
    start();
    let hwnd = STATE.with(|s| s.borrow()[0].hwnd);
    with(hwnd, |w| {
        let index = w.index;
        w.pos = (180, 180);
        w.snap_or_save_drag();
        let first = w.pos;
        assert!(w.scroll_stack(120));
        w.transition(true);
        assert_ne!(index, w.index);
        w.pos = (260, 260);
        w.snap_or_save_drag();
        assert_ne!(first, w.pos);
        let saved = WidgetCfg::load();
        assert_eq!(saved.tiles.len(), 2);
        assert!(saved.tiles.iter().all(|t| t.origin == Some(w.pos)));
    })
    .unwrap();
}

#[test]
#[ignore = "interactive extended display"]
fn independent_widget_windows() {
    use crate::widget_cfg::Tile;
    let second = crate::display::secondary()[0];
    let cfg = WidgetCfg { tiles: vec![Tile::new("clock"), Tile::new("date")], ..Default::default() };
    cfg.save();
    start();
    let handles = STATE.with(|s| s.borrow().iter().map(|w| w.hwnd).collect::<Vec<_>>());
    assert_eq!(handles.len(), 2);
    assert_ne!(handles[0], handles[1]);
    let other = with(handles[1], |w| w.pos).unwrap();
    let dest = (second.rect.left + 120, second.rect.top + 120);
    with(handles[0], |w| {
        w.pos = dest;
        w.snap_or_save_drag();
    })
    .unwrap();
    reload();
    assert_eq!(with(handles[0], |w| w.pos), Some(dest));
    assert_eq!(with(handles[1], |w| w.pos), Some(other));
    let (cfg, baseline) = crate::widget_cfg::EditBaseline::load();
    assert_eq!(cfg.tiles[0].origin, Some(dest));
    Widgets::apply_act(cfg, baseline, Act::Stack(0, 1));
    assert_eq!(STATE.with(|s| s.borrow().len()), 1);
    let hwnd = handles[0];
    with(hwnd, |w| {
        let (x, y, width, _) = w.rects[0];
        w.pointer_light(Some((x + width * 0.5, y + 12.)));
        assert!(w.light.is_some());
        w.light.as_mut().unwrap().last -= std::time::Duration::from_secs(1);
        w.light_tick();
        assert!(!w.light.as_ref().unwrap().ticking);
        let begin = std::time::Instant::now();
        for i in 0..90 {
            w.light.as_mut().unwrap().point.0 = x + width * (i as f32 / 90.);
            w.paint_light();
        }
        println!("90 light frames including presentation {:?} {:?}", w.size, begin.elapsed());
        w.pointer_light(None);
        w.light.as_mut().unwrap().last -= std::time::Duration::from_secs(1);
        w.light_tick();
        assert!(w.light.is_none());
        for _ in 0..24 {
            w.pointer_light(Some((x + width * 0.5, y + 12.)));
            assert!(w.light.is_some());
            w.finish_light();
            assert!(w.light.is_none());
        }
    })
    .unwrap();
    let plate = with(hwnd, |w| w.glass.as_ref().unwrap().clone()).unwrap();
    for active in [false, true, false, true] {
        set_raised(active);
        with(hwnd, |w| {
            assert!(w.blend.is_none());
            assert!(w.glass.as_ref().unwrap().data() == plate.data());
        })
        .unwrap();
    }
    set_raised(false);
    let first = with(hwnd, |w| w.index).unwrap();
    unsafe {
        SendMessageW(hwnd, WM_MOUSEWHEEL, WPARAM(120 << 16), LPARAM(0));
    }
    let second = with(hwnd, |w| w.index).unwrap();
    assert_ne!(first, second);
    with(hwnd, |w| {
        assert!(w.blend.is_some());
        assert!(w.rotate_at.saturating_duration_since(std::time::Instant::now()).as_secs() >= 295);
        assert!(!w.rotate_stack());
        w.transition(false);
        assert!(w.scroll_stack(-120));
        w.transition(true);
        assert_eq!(w.index, first);
        assert!(w.blend.is_none());
        w.scroll_stack(120);
        w.transition(true);
    })
    .unwrap();
    assert_eq!(with(hwnd, |w| w.pos), Some(other));
    with(hwnd, |w| {
        w.pos = dest;
        w.snap_or_save_drag();
    })
    .unwrap();
    assert!(WidgetCfg::load().tiles.iter().all(|t| t.origin == Some(dest)));
    with(hwnd, |w| {
        assert!(w.scroll_stack(-120));
        w.transition(true);
        assert_eq!(w.index, first);
        w.pos = other;
        w.snap_or_save_drag();
    })
    .unwrap();
    assert!(WidgetCfg::load().tiles.iter().all(|t| t.origin == Some(other)));
    let (cfg, baseline) = crate::widget_cfg::EditBaseline::load();
    Widgets::apply_act(cfg, baseline, Act::Size(1, Size::Wide));
    assert!(WidgetCfg::load().tiles.iter().all(|t| t.size == Size::Wide));
    let (cfg, baseline) = crate::widget_cfg::EditBaseline::load();
    Widgets::apply_act(cfg, baseline, Act::Detach(0));
    assert_eq!(STATE.with(|s| s.borrow().len()), 2);
    let (mut cfg, baseline) = crate::widget_cfg::EditBaseline::load();
    assert!(cfg.tiles.iter().all(|t| t.stack == 0));
    cfg.resize_group(1, Size::Small);
    cfg.tiles[1].origin = Some(other);
    assert!(baseline
        .commit(|disk| {
            *disk = cfg.clone();
            true
        })
        .is_some());
    let (cfg, baseline) = crate::widget_cfg::EditBaseline::load();
    Widgets::apply_act(cfg, baseline, Act::Remove(0));
    STATE.with(|s| {
        let list = s.borrow();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].cfg.tiles[0].kind, "date");
        assert_eq!(list[0].pos, other);
    });
    let mut cfg = WidgetCfg::load();
    cfg.tiles.clear();
    cfg.save();
    reload();
    assert!(handles.iter().all(|&h| !unsafe { IsWindow(h) }.as_bool()));
}

#[test]
fn light_reverses_and_settles() {
    let mut l = Light::new((30., 50.));
    l.target = (95., 83.);
    for _ in 0..6 {
        l.advance(0.016);
    }
    let peak = l.power;
    l.leaving = true;
    l.advance(0.016);
    assert!(l.power > 0. && l.power < peak);
    l.leaving = false;
    for _ in 0..30 {
        l.advance(0.016);
    }
    assert!(!l.advance(0.016));
    assert_eq!(l.point, l.target);
    assert_eq!(l.power, 1.);
    l.leaving = true;
    assert!(!l.advance(10.));
    assert_eq!(l.power, 0.);
}

#[test]
fn light_preserves_foreground_and_shadow() {
    for u in [0.7, 1., 1.25, 1.5, 2.] {
        let side = (208. * u) as u32;
        let mut plate = Pixmap::new(side, side).unwrap();
        plate.fill(Color::from_rgba8(48, 68, 82, 255));
        let mut fg = Pixmap::new(side, side).unwrap();
        let i = ((side / 3 * side + side / 2) * 4) as usize;
        fg.data_mut()[i..i + 4].copy_from_slice(&[22, 46, 78, 255]);
        let mut l = Light::new((104. * u, 42. * u));
        l.power = 1.;
        l.foreground = Some(fg);
        let mut out = plate.clone();
        l.paint(out.data_mut(), &plate, (22. * u, 22. * u, 164. * u, 164. * u), u);
        assert_eq!(&out.data()[i..i + 4], &[22, 46, 78, 255]);
        assert_eq!(&out.data()[..4], &plate.data()[..4]);
        assert!(out.data().iter().zip(plate.data()).filter(|(a, b)| a != b).count() > 1000);
    }
}

#[test]
fn moving_light_samples_wallpaper_not_only_a_highlight() {
    let mut p = Pixmap::new(208, 208).unwrap();
    for (i, c) in p.data_mut().chunks_exact_mut(4).enumerate() {
        let v = if i % 208 < 100 { 20 } else { 180 };
        c.copy_from_slice(&[v, v, v, 255]);
    }
    let mut l = Light::new((65., 90.));
    l.power = 1.;
    let mut dst = p.clone();
    let rect = (22., 22., 164., 164.);
    l.paint(dst.data_mut(), &p, rect, 1.);
    assert!(dst.data()[(90 * 208 + 101) * 4] < 150);
    l.power = 0.;
    l.paint(dst.data_mut(), &p, rect, 1.);
    assert_eq!(dst.data(), p.data());
}

#[test]
fn gallery_readout_cards_have_distinct_pixels() {
    let a = preview("traffic").unwrap();
    let b = preview("storage").unwrap();
    assert_eq!(a.width(), 164);
    assert!(a.data().iter().zip(b.data()).filter(|(x, y)| x != y).count() > 500);
}

#[test]
fn cards_keep_separate_surfaces_and_offsets() {
    let mut cfg = WidgetCfg::default();
    cfg.tiles = vec![crate::widget_cfg::Tile::new("clock"), crate::widget_cfg::Tile::new("date")];
    cfg.columns = 2;
    let mut a = fake(cfg.clone());
    let mut b = fake(cfg.clone());
    b.index = 1;
    a.configure(&cfg, &[]);
    b.configure(&cfg, &[]);
    let before = b.pos;
    assert_ne!(a.pos, before);
    assert_eq!(a.rects.len(), 1);
    assert_eq!(b.rects.len(), 1);
    cfg.tiles[0].origin = Some((320, 240));
    a.configure(&cfg, &[]);
    b.configure(&cfg, &[]);
    assert_eq!(before, b.pos);
    assert_eq!(a.cfg.tiles[0].kind, "clock");
    assert_eq!(b.cfg.tiles[0].kind, "date");
    assert_eq!(a.size, b.size);
}

#[test]
fn dates() {
    assert_eq!(civil(1970, 1, 1), 0);
    assert_eq!(weekday(2026, 11, 30), 1); // a Monday
    assert_eq!(days_in(2028, 2), 29);
    assert_eq!(days_in(2026, 12), 31);
    let today = (2026, 11, 30);
    assert_eq!(countdown_target("", today), Some((2026, 12, 25)));
    assert_eq!(countdown_target("03-01", today), Some((2027, 3, 1)));
    assert_eq!(countdown_target("2027-07-14", today), Some((2027, 7, 14)));
    assert_eq!(countdown_target("14/07/2027", today), Some((2027, 7, 14)));
    assert_eq!(countdown_target("2027-02-30", today), None);
    assert_eq!(countdown_target("soon", today), None);
}

fn fake(cfg: WidgetCfg) -> Widgets {
    Widgets { cfg, ..Widgets::blank(0, HWND::default(), false) }
}

fn data(n: usize, weather: Option<Result<Weather, String>>) -> Data {
    let mut t = SYSTEMTIME::default();
    (t.wYear, t.wMonth, t.wDay, t.wDayOfWeek, t.wHour, t.wMinute) = (2026, 12, 3, 4, 10, 9);
    let tasks = vec![
        (true, "Stretch".to_string()),
        (false, "Reply to Dina about the slides".to_string()),
        (false, "Buy milk".to_string()),
        (false, "Gym".to_string()),
        (false, "Read".to_string()),
    ];
    let media = Some(Media {
        buttons: 7,
        liked: None,
        source: String::new(),
        title: "Last Christmas".into(),
        artist: "Wham!".into(),
        playing: true,
        art: None,
    });
    let notes = Arc::new(
        "Pick up the parcel before 5.\nCall the bank about the card, and ask about the yearly fee too.".to_string(),
    );
    Data {
        t,
        power: Some((64, false, false)),
        cpu: 0.23,
        mem: 0.58,
        dsk: 0.71,
        media,
        media_lyrics: None,
        lyric_size: 85,
        lyric_color: (0xFF, 0xE6, 0x99),
        stock_sat: 52,
        ai: None,
        notes,
        tasks,
        task_version: 0,
        weather: vec![weather; n],
        stocks: vec![None; n],
    }
}

#[test]
fn tall_stocks_packs_and_previews() {
    let (placed, cols, rows) = crate::widget_cfg::pack(&[Size::Tall], 2);
    assert_eq!(placed, vec![(0, 0, 2, 3)]);
    assert_eq!((cols, rows), (2, 3));
    let (placed_x, cols_x, rows_x) = crate::widget_cfg::pack(&[Size::ExtraTall], 2);
    assert_eq!(placed_x, vec![(0, 0, 2, 4)]);
    assert_eq!((cols_x, rows_x), (2, 4));
    let pm = preview("stocks").expect("stocks gallery preview");
    assert!(pm.width() >= 164 && pm.height() >= 164);
}

thread_local! { static WX: std::cell::RefCell<Option<Weather>> = const { std::cell::RefCell::new(None) }; }

fn shot(name: &str, tiles: Vec<crate::widget_cfg::Tile>, cols: usize, glass: &str) {
    unsafe {
        let _ =
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let n = tiles.len();
    let mut w = fake(WidgetCfg { tiles, columns: cols, glass: glass.into(), ..WidgetCfg::default() });
    w.place();
    w.s = 1.5;
    w.festive = true;
    w.place();
    w.festive = true;
    w.build_glass();
    let wx = WX.with(|w| w.borrow().clone()).unwrap_or(Weather {
        dusk: 0.,
        place: "Tangerang".into(),
        temp: 31.4,
        code: 2,
        day: true,
        hi: 33.0,
        lo: 25.0,
        precip: 0.0,
        wind_x: 0.,
        rain_at: None,
    });
    let pm = w.draw_all(&data(n, Some(Ok(wx)))).unwrap();
    let path = format!("target/widgets_{name}.png");
    assert!(gfx::save_png(&path, pm.width(), pm.height(), pm.data()));
}

#[test]
#[ignore]
fn weather_snapshot() {
    use crate::widget_cfg::{Size::*, Tile};
    let tile = |s| Tile { size: s, text: "Tangerang".into(), ..Tile::new("weather") };
    shot("weather", vec![tile(Small), tile(Wide), tile(Large)], 4, "frosted");
    for (name, code, day, rain) in [
        ("weather_rain", 51u32, true, Some((17u32, 81u32))),
        ("weather_night", 0, false, None),
        ("weather_storm", 95, true, None),
    ] {
        WX.with(|w| {
            *w.borrow_mut() = Some(Weather {
                dusk: 0.,
                place: "Tangerang".into(),
                temp: if day { 31.9 } else { 26.0 },
                code,
                day,
                hi: 33.0,
                lo: 25.0,
                precip: 0.03,
                wind_x: 0.,
                rain_at: rain,
            })
        });
        shot(name, vec![tile(Small), tile(Wide)], 4, "frosted");
    }
    WX.with(|w| *w.borrow_mut() = None);
}

#[test]
#[ignore]
fn rain_motion_preview() {
    use crate::widget_cfg::Tile;
    use std::io::Write;
    crate::i18n::set("zh-CN");
    gfx::load_fonts();
    unsafe {
        let _ =
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let mut tile = Tile::new("weather");
    tile.text = "杭州".into();
    let mut w = fake(WidgetCfg { tiles: vec![tile], glass: "frosted".into(), ..WidgetCfg::default() });
    w.s = 2.;
    w.size = (416, 416);
    w.rects = vec![(44., 44., 328., 328.)];
    w.pos = (180, 210);
    w.cfg.scale = 1.;
    w.build_glass();
    let wx = Weather {
        dusk: 0.,
        place: "杭州".into(),
        temp: 6.,
        code: 61,
        day: false,
        hi: 8.,
        lo: 4.,
        precip: 0.5,
        wind_x: 0.22,
        rain_at: Some((7, 85)),
    };
    let pm = w.draw_all(&data(1, Some(Ok(wx)))).unwrap();
    let bg = gfx::widget_wallpaper(w.pos, 416, 416).unwrap();
    let mut video = std::io::BufWriter::new(std::fs::File::create("target/rain.bgra").unwrap());
    let mut frame = pm.clone();
    let mut out = bg.clone();
    for index in 0..180 {
        frame.data_mut().copy_from_slice(pm.data());
        card_rain(&mut frame.as_mut(), w.rects[0], 2., index as f64 / 45., 0.22, rain_strength(61, 0.5));
        out.data_mut().copy_from_slice(bg.data());
        gfx::over_sparse(out.data_mut(), frame.data());
        if index == 48 {
            assert!(gfx::save_png("target/rain-still.png", 416, 416, out.data()));
        }
        video.write_all(out.data()).unwrap();
    }
}

#[test]
fn rain_is_time_based_and_clipped() {
    assert!(rain_strength(61, 0.2) < rain_strength(65, 4.));
    for u in [0.7, 1., 1.5, 2.] {
        let side = (208. * u) as u32;
        let mut p = Pixmap::new(side, side).unwrap();
        let mut prev = vec![0; p.data().len()];
        for i in 0..24 {
            p.data_mut().fill(0);
            card_rain(
                &mut p.as_mut(),
                (22. * u, 22. * u, 164. * u, 164. * u),
                u,
                86400. * 3. + i as f64 / 45.,
                -1.,
                0.75,
            );
            assert!(p.data() != prev.as_slice());
            for (j, c) in p.data().chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 0) {
                let x = (j % side as usize) as f32 / u;
                let y = (j / side as usize) as f32 / u;
                assert!((20.0..188.).contains(&x) && (20.0..188.).contains(&y));
                assert!(c[..3].iter().all(|v| *v <= c[3]));
            }
            prev.copy_from_slice(p.data());
        }
    }
}

#[test]
#[ignore]
fn desktop_material_preview() {
    crate::i18n::set("zh-CN");
    gfx::load_fonts();
    use crate::widget_cfg::Tile;
    unsafe {
        let _ =
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let mut tiles: Vec<_> =
        ["date", "battery", "clock", "system", "weather", "digital_clock"].into_iter().map(Tile::new).collect();
    tiles[4].text = "杭州".into();
    let mut w = fake(WidgetCfg { tiles, columns: 3, glass: "frosted".into(), ..WidgetCfg::default() });
    w.place();
    w.pos = (0, 30);
    w.build_glass();
    let wx = Weather {
        dusk: 0.,
        place: "杭州".into(),
        temp: 6.,
        code: 61,
        day: false,
        hi: 8.,
        lo: 4.,
        precip: 0.5,
        wind_x: 0.,
        rain_at: None,
    };
    let pm = w.draw_all(&data(6, Some(Ok(wx)))).unwrap();
    let mut bg = gfx::widget_wallpaper(w.pos, pm.width(), pm.height()).unwrap();
    bg.draw_pixmap(0, 0, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    assert!(gfx::save_png("target/material.png", bg.width(), bg.height(), bg.data()));
    let rect = w.rects[5];
    let mut light = Light::new((rect.0 + rect.2 * 0.8, rect.1 + rect.3 * 0.86));
    light.power = 1.;
    w.light = Some(light);
    let fg = w
        .draw_all(&data(
            6,
            Some(Ok(Weather {
                dusk: 0.,
                place: "杭州".into(),
                temp: 6.,
                code: 61,
                day: false,
                hi: 8.,
                lo: 4.,
                precip: 0.5,
                wind_x: 0.,
                rain_at: None,
            })),
        ))
        .unwrap();
    let mut light = w.light.take().unwrap();
    light.foreground = Some(fg);
    let mut frame = pm.clone();
    for (name, f) in [("left", 0.1), ("right", 0.85)] {
        light.point = (rect.0 + rect.2 * f, rect.1 + rect.3 * 0.72);
        light.paint(frame.data_mut(), w.glass.as_ref().unwrap(), rect, w.u());
        let mut bg = gfx::widget_wallpaper(w.pos, pm.width(), pm.height()).unwrap();
        bg.draw_pixmap(0, 0, frame.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        assert!(gfx::save_png(&format!("target/refraction-{name}.png"), bg.width(), bg.height(), bg.data()));
    }
}

#[test]
#[ignore]
fn tahoe_sample() {
    use crate::widget_cfg::{Size::*, Tile};
    crate::i18n::set("zh-CN");
    gfx::load_fonts();
    WX.with(|w| {
        *w.borrow_mut() = Some(Weather {
            dusk: 0.,
            place: "杭州".into(),
            temp: 6.,
            code: 61,
            day: true,
            hi: 8.,
            lo: 4.,
            precip: 0.12,
            wind_x: 0.,
            rain_at: None,
        })
    });
    shot(
        "tahoe",
        vec![
            Tile { size: Small, ..Tile::new("clock") },
            Tile { size: Small, ..Tile::new("date") },
            Tile { size: Wide, text: "杭州".into(), ..Tile::new("weather") },
        ],
        4,
        "frosted",
    );
    WX.with(|w| *w.borrow_mut() = None);
}

#[test]
#[ignore]
fn widgets_snapshot() {
    use crate::widget_cfg::{Size::*, Tile};
    let tile = |k: &str, s| Tile {
        size: s,
        text: if k == "weather" { "Tangerang".into() } else { String::new() },
        ..Tile::new(k)
    };
    shot(
        "small",
        [
            "clock",
            "digital_clock",
            "date",
            "month",
            "battery",
            "system",
            "countdown",
            "now_playing",
            "ai_usage",
            "notes",
            "tasks",
            "weather",
        ]
        .iter()
        .map(|k| tile(k, Small))
        .collect(),
        4,
        "frosted",
    );
    shot(
        "wide",
        [
            "clock",
            "digital_clock",
            "date",
            "battery",
            "system",
            "countdown",
            "now_playing",
            "ai_usage",
            "notes",
            "tasks",
            "weather",
            "month",
        ]
        .iter()
        .map(|k| tile(k, Wide))
        .collect(),
        4,
        "clear",
    );
    shot(
        "large",
        ["date", "month", "now_playing", "tasks", "notes", "ai_usage", "weather", "countdown"]
            .iter()
            .map(|k| tile(k, Large))
            .collect(),
        4,
        "dark",
    );
    shot(
        "vivid",
        [
            "clock",
            "digital_clock",
            "date",
            "month",
            "battery",
            "system",
            "countdown",
            "now_playing",
            "ai_usage",
            "notes",
            "tasks",
            "weather",
        ]
        .iter()
        .map(|k| tile(k, Small))
        .collect(),
        4,
        "vivid",
    );
    shot(
        "tinted",
        vec![
            tile("clock", Small),
            tile("countdown", Wide),
            tile("weather", Small),
            tile("tasks", Large),
            tile("notes", Wide),
        ],
        3,
        "tinted",
    );
}
