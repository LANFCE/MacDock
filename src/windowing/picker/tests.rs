use super::layout::{fit_box, CELL_W, EDGE, GAP, MIN_SHRINK, THUMB_H};
use super::picture::{still_for, Thumbnail};
use super::*;
use tiny_skia::{Color, PixmapPaint, Transform};

#[test]
fn a_picker_thread_that_ends_leaves_no_stale_handle() {
    // the thread fails while the picker is up (tests unwind; a release build aborts the whole dock instead)
    let t = std::thread::spawn(|| {
        let _running = WORKER.attach(HWND(0x5150 as *mut _));
        WORKER.simulate_show("chrome");
        assert!(running() && is_open() && open_for("chrome"));
        panic!("expected: the picker thread failing, under test");
    });
    assert!(t.join().is_err());
    assert!(!running() && !is_open() && !open_for("chrome"));

    // an ordinary end clears it too, and an older thread's end leaves a newer thread's handle alone
    let old = WORKER.attach(HWND(0x10 as *mut _));
    let new = WORKER.attach(HWND(0x20 as *mut _));
    drop(old);
    assert!(running());
    WORKER.simulate_show("new");
    STATE.with(|state| {
        let _busy = state.borrow_mut();
        dispatch_request(HWND(0x20 as *mut _));
    });
    assert!(WORKER.take(HWND(0x10 as *mut _)).is_none());
    assert!(matches!(WORKER.take(HWND(0x20 as *mut _)), Some(Command::Show(r)) if r.key == "new"));
    drop(new);
    assert!(!running());
}

/// #43：在同一进程真正走预览面板的抓底图、排版、缩略图登记、切换和释放。
/// 私有桌面只有本测试创建的窗口，绝不采集当前用户的桌面。
#[test]
#[ignore = "isolated desktop only, repeated live picker previews"]
fn picker_repeated_hosts_live() {
    crate::platform::require_fixture_desktop();
    use windows::Win32::Graphics::Dwm::DwmFlush;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetGuiResources, GetProcessHandleCount, GR_GDIOBJECTS, GR_USEROBJECTS,
    };

    struct Host(HWND);
    impl Drop for Host {
        fn drop(&mut self) {
            // SAFETY: 全部窗口由本测试线程创建，在最后一个预览面板释放后销毁。
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
    fn host(x: i32) -> Host {
        // SAFETY: STATIC 为系统类，无回调、无外部窗口，未传递任何借用数据。
        unsafe {
            let h = Host(
                CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("Picker test"),
                    WS_POPUP,
                    x,
                    50,
                    360,
                    200,
                    HWND::default(),
                    HMENU::default(),
                    GetModuleHandleW(None).unwrap(),
                    None,
                )
                .unwrap(),
            );
            let mut layer = Surface::new(360, 200).unwrap();
            layer.pixmap().fill(Color::from_rgba8(73, 120, 155, 255));
            assert!(layer.try_present(h.0, x, 50, 255));
            let _ = ShowWindow(h.0, SW_SHOWNOACTIVATE);
            h
        }
    }
    fn resources() -> [u32; 3] {
        // SAFETY: 只读本进程计数，伪句柄不跨线程传递，也不需要关闭。
        unsafe {
            DwmFlush().unwrap();
            let p = GetCurrentProcess();
            let mut handles = 0;
            GetProcessHandleCount(p, &mut handles).unwrap();
            [handles, GetGuiResources(p, GR_GDIOBJECTS), GetGuiResources(p, GR_USEROBJECTS)]
        }
    }
    let (one, two, panel) = (host(30), host(420), host(60));
    let mut view = picker(2, 1.);
    view.hwnd = panel.0;
    view.finish();
    let per_round = if cfg!(debug_assertions) { 6 } else { 64 };
    let mut warm = [0; 3];
    for round in 0..8 {
        for step in 0..per_round {
            let order = if step % 2 == 0 { [one.0, two.0] } else { [two.0, one.0] };
            view.start(Request {
                key: "test".into(),
                wins: order.into_iter().map(|h| (h.0 as isize, std::process::id(), "Preview".into())).collect(),
                icon: None,
                anchor: icon_at(900),
                monitor: MON,
                scale: 1.,
                motion: false,
                dock: 0,
                side: 0,
            });
            assert_eq!(view.cells.len(), 2);
            assert!(view.cells.iter().all(|c| matches!(c.picture, Picture::Live(..))));
            assert!(view.drawn && view.surface.is_some() && view.thumbs_at.is_some());
            // 交替覆盖“未关闭就切换应用”和“完整关闭后重新打开”。
            if step % 2 == 1 {
                view.close();
                assert!(view.cells.is_empty() && view.thumbs_at.is_none());
                assert!(view.surface.is_none() && view.glass.is_none() && view.under.is_none());
            }
        }
        let now = resources();
        println!("PICKER cycles={} handles={} gdi={} user={}", (round + 1) * per_round, now[0], now[1], now[2]);
        if round == 0 {
            warm = now;
        } else {
            assert!(
                now[0] <= warm[0] + 8 && now[1] <= warm[1] + 2 && now[2] <= warm[2] + 2,
                "resource growth across rounds {warm:?} -> {now:?}"
            );
        }
    }
}

const MON: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1200 };

fn icon_at(x: i32) -> RECT {
    RECT { left: x, top: 1000, right: x + 96, bottom: 1096 }
}

#[test]
fn the_panel_sits_above_the_icon_centred_on_it() {
    let s = 1.5;
    let (n, pos, size, lay) = layout(3, s, icon_at(900), MON, 0);
    assert_eq!(n, 3);
    let (px, py, pw, ph) = lay.panel;
    // centred on the icon's middle, its bottom GAP above the icon's top
    let centre = pos.0 as f32 + px + pw / 2.0;
    assert!((centre - 948.0).abs() <= 1.0, "centre {centre}");
    let bottom = pos.1 as f32 + py + ph;
    assert!((bottom - (1000.0 - GAP * s)).abs() <= 1.0, "bottom {bottom}");
    // the window holds the panel with the shadow's margin all round
    assert!(px >= MARGIN * s && py >= MARGIN * s);
    assert!(px + pw + MARGIN * s <= size.0 as f32 + 1.0 && py + ph + MARGIN * s <= size.1 as f32 + 1.0);
    assert_eq!(lay.cell_w, (CELL_W * s).floor());
}

#[test]
fn it_stays_on_the_screen_beside_an_icon_at_the_edge() {
    let s = 1.5;
    for x in [0, 1824] {
        let (_, pos, _, lay) = layout(4, s, icon_at(x), MON, 0);
        let left = pos.0 as f32 + lay.panel.0;
        assert!(left >= EDGE * s - 1.0, "left {left}");
        assert!(left + lay.panel.2 <= 1920.0 - EDGE * s + 1.0, "right {}", left + lay.panel.2);
    }
}

#[test]
fn many_windows_shrink_the_cells_and_then_drop_out() {
    let s = 1.5;
    // nine cells do not fit 1920 px at full size (9 x 312): they shrink, all nine stay
    let (n, pos, _, lay) = layout(9, s, icon_at(900), MON, 0);
    assert_eq!(n, 9);
    assert!(lay.cell_w < CELL_W * s && lay.cell_w >= CELL_W * s * MIN_SHRINK);
    assert!(pos.0 as f32 + lay.panel.0 + lay.panel.2 <= 1920.0);
    // the picture box shrinks with the cell
    assert!(lay.thumb.3 < THUMB_H * s);
    // far too many: the cells stop at half size and the rest are left out
    let (n, _, _, lay) = layout(40, s, icon_at(900), MON, 0);
    assert!(n < 40 && n >= 10, "n {n}");
    assert!(lay.cell_w >= (CELL_W * s * MIN_SHRINK).floor());
}

#[test]
fn a_shorter_row_stays_inside_the_window_it_opened_in() {
    // closing windows one by one: the narrower panel always lies within the first window, so the glass keeps
    // the screen capture it was made from (relayout relies on this)
    let s = 1.25;
    for x in [0, 300, 900, 1824] {
        let (_, pos, size, _) = layout(5, s, icon_at(x), MON, 0);
        let m = (MARGIN * s).ceil();
        for n in (1..5).rev() {
            let (_, _, _, lay) = layout(n, s, icon_at(x), MON, 0);
            let ((wx, wy), _) = place(lay.panel.2, lay.panel.3, m, s, icon_at(x), MON, 0);
            let (px, py) = ((wx - pos.0) as f32 + m, (wy - pos.1) as f32 + m);
            assert!(px >= 0.0 && py >= 0.0, "icon {x}, {n} cells: {px},{py}");
            assert!(px + lay.panel.2 <= size.0 as f32 && py + lay.panel.3 <= size.1 as f32, "icon {x}, {n} cells");
        }
    }
}

#[test]
fn pictures_fit_their_box_and_are_never_enlarged() {
    // a wide window: full width, centred vertically
    assert_eq!(fit_box(10.0, 20.0, 200.0, 100.0, 2000.0, 500.0), (10.0, 45.0, 200.0, 50.0));
    // a tall one: full height, centred horizontally
    assert_eq!(fit_box(0.0, 0.0, 200.0, 100.0, 500.0, 1000.0), (75.0, 0.0, 50.0, 100.0));
    // smaller than the box: its own size, in the middle
    assert_eq!(fit_box(0.0, 0.0, 200.0, 100.0, 80.0, 40.0), (60.0, 30.0, 80.0, 40.0));
    // no size known: the whole box
    assert_eq!(fit_box(1.0, 2.0, 200.0, 100.0, 0.0, 0.0), (1.0, 2.0, 200.0, 100.0));
}

#[test]
fn title_refresh_keeps_cached_text_for_equal_empty_and_lossy_utf16() {
    let mut p = picker(1, 1.0);
    let cell = &mut p.cells[0];
    for units in ["文档📄 — test".encode_utf16().collect::<Vec<_>>(), vec![0xd800, 0x41, 0xdc00], vec![0x61; 511]]
    {
        let expected = String::from_utf16_lossy(&units);
        assert!(cell.refresh_title(&units));
        assert_eq!(cell.title, expected);
        assert!(cell.text.is_none());
        cell.text = Some((88, Pixmap::new(8, 8).unwrap()));
        let ptr = cell.title.as_ptr();
        for _ in 0..500 {
            assert!(!cell.refresh_title(&units));
        }
        assert!(!cell.refresh_title(&[]));
        assert_eq!(cell.title, expected);
        assert_eq!(cell.title.as_ptr(), ptr);
        assert_eq!(cell.text.as_ref().unwrap().0, 88);
    }
}

#[test]
fn stale_cell_is_not_closed_or_activated_by_any_mouse_button() {
    let mut p = picker(2, 1.0);
    p.cells[0].pid = 80;
    let (x, y) = p.close_centre(0);
    p.click(x, y, false);
    let (x, y) = p.cell_origin(0);
    p.click(x + 10.0, y + 10.0, true);
    p.click(x + 10.0, y + 10.0, false);
    assert!(p.cells[0].closing.is_none() && !p.closing);
}

#[test]
fn failed_live_cell_shows_its_icon_without_disturbing_live_neighbours() {
    let mut p = picker(2, 1.0);
    let mut icon = Pixmap::new(8, 8).unwrap();
    icon.fill(Color::WHITE);
    p.icon = Some(icon);
    p.drawn = true;
    for c in &mut p.cells {
        c.picture = Picture::Live(Thumbnail(0), (640, 400));
    }
    let mut updates = 0;
    p.sync_thumbs(|_, _| {
        updates += 1;
        updates == 2
    });
    assert_eq!(updates, 2);
    assert!(matches!(p.cells[0].picture, Picture::Icon));
    assert!(matches!(p.cells[1].picture, Picture::Live(..)));
    assert!(!p.drawn);
    let mut pm = Pixmap::new(p.size.0, p.size.1).unwrap();
    p.paint(&mut pm.as_mut());
    let (x, y) = p.cell_origin(0);
    let (tx, ty, tw, th) = p.lay.thumb;
    let centre = pm.pixel((x + tx + tw / 2.0) as u32, (y + ty + th / 2.0) as u32).unwrap();
    assert_eq!(centre.alpha(), 255);
    p.sync_thumbs(|_, _| panic!("unchanged surviving cell was resubmitted"));
}

#[test]
fn unavailable_live_preview_retries_once_until_window_state_changes() {
    let mut p = picker(1, 1.0);
    assert!(Picture::register(HWND::default(), HWND::default()).is_none());
    assert!(!p.picture(0, false)); // 来源窗口无效，原图标无需重绘
    assert!(p.cells[0].needs_picture(false));
    assert!(!p.picture(0, false));
    for _ in 0..500 {
        assert!(!p.cells[0].needs_picture(false));
    }
    assert!(p.cells[0].needs_picture(true));
    p.cells[0].picture = Picture::Still(None);
    assert!(!p.cells[0].needs_picture(true));
    assert!(p.cells[0].needs_picture(false));
    assert!(p.picture(0, false));
    assert!(p.cells[0].needs_picture(false));
    assert!(!p.cells[0].needs_picture(false));
}

#[test]
fn a_failed_retry_cannot_start_a_new_retry_cycle() {
    let mut p = picker(1, 1.0);
    assert!(p.cells[0].needs_picture(false));
    p.cells[0].picture = Picture::Live(Thumbnail(0), (640, 400));
    p.sync_thumbs(|_, _| false);
    assert!(matches!(p.cells[0].picture, Picture::Icon));
    assert!(!p.cells[0].needs_picture(false));

    p.thumbs_at = None;
    p.cells[0].picture = Picture::Live(Thumbnail(0), (640, 400));
    p.sync_thumbs(|_, _| true);
    assert!(!p.cells[0].needs_picture(false));
    p.open = 0.5;
    p.sync_thumbs(|_, _| false);
    assert!(p.cells[0].needs_picture(false), "healthy live frame must rearm one retry");
}

#[test]
fn a_missing_or_failed_layer_retires_cells_and_close_targets() {
    for surface in [None, Some(Surface::new(8, 8).unwrap())] {
        let mut p = picker(2, 1.0);
        let (x, y) = p.close_centre(0);
        assert_eq!(p.hit(x, y), Some(Hit::Close(0)));
        p.hover = Some(Hit::Close(0));
        p.keep = Some(p.lay.panel);
        p.drawn = true;
        p.surface = surface;
        p.thumbs_at = Some((255, p.lay, 0));
        p.icon = Pixmap::new(8, 8);
        assert!(!p.render());
        assert_eq!(p.hit(x, y), None);
        assert!(p.cells.is_empty() && p.surface.is_none() && p.icon.is_none());
        assert!(p.keep.is_none() && p.hover.is_none() && p.thumbs_at.is_none());
        assert!(!p.drawn && !p.closing && p.open == 0.0);
    }
}

fn picker(n: usize, s: f32) -> Picker {
    picker_at(n, s, icon_at(900), 0)
}

fn picker_at(n: usize, s: f32, anchor: RECT, side: i8) -> Picker {
    let (_, pos, size, lay) = layout(n, s, anchor, MON, side);
    let now = Instant::now();
    let cells = (0..n)
        .map(|i| Cell {
            hwnd: 0,
            pid: 0,
            title: format!("Window {} - a rather long title to cut short", i + 1),
            text: None,
            picture: Picture::Icon,
            retry: true,
            closing: None,
        })
        .collect();
    Picker {
        hwnd: HWND::default(),
        cells,
        icon: None,
        s,
        pos,
        size,
        lay,
        anchor,
        monitor: MON,
        side,
        under: None,
        glass: None,
        open: 1.0,
        closing: false,
        motion: true,
        hover: None,
        off_since: None,
        last: now,
        checked: now,
        dock: 0,
        surface: None,
        drawn: false,
        thumbs_at: None,
        keep: None,
    }
}

#[test]
fn the_way_from_a_side_dock_icon_to_its_previews_keeps_them_open() {
    // a left dock: the panel opens to the right of the icon, the pointer crosses the gap sideways
    for (side, icon) in [
        (1i8, RECT { left: 4, top: 500, right: 100, bottom: 596 }),
        (-1, RECT { left: 1820, top: 500, right: 1916, bottom: 596 }),
    ] {
        let p = picker_at(3, 1.5, icon, side);
        let (px, py, pw, ph) = p.lay.panel;
        let (px, py) = (px + p.pos.0 as f32, py + p.pos.1 as f32);
        let mid_y = (icon.top + icon.bottom) / 2;
        let (from, to) = if side > 0 { (icon.right as f32, px) } else { (px + pw, icon.left as f32) };
        assert!(to > from, "side {side}: the panel overlaps the icon");
        for k in 0..=10 {
            let x = from + (to - from) * k as f32 / 10.0;
            assert!(p.pointer_near(POINT { x: x as i32, y: mid_y }), "side {side}: closes at x {x} on the way");
        }
        // a diagonal towards the panel's far corner stays inside too
        let corner_y = (py + ph - 4.0) as i32;
        assert!(
            p.pointer_near(POINT { x: ((from + to) / 2.0) as i32, y: corner_y.min(mid_y + 150) }),
            "side {side}: diagonal"
        );
        // far above the icon, off the panel, is away
        assert!(
            !p.pointer_near(POINT { x: ((from + to) / 2.0) as i32, y: (py - 200.0) as i32 }),
            "side {side}: far away"
        );
    }
}

#[test]
fn closing_the_last_preview_does_not_close_the_picker_under_the_pointer() {
    let mut p = picker(3, 1.5);
    // the pointer on the third preview's close button
    let (bx, by) = p.close_centre(2);
    let at = POINT { x: p.pos.0 + bx as i32, y: p.pos.1 + by as i32 };
    assert!(p.pointer_near(at));
    // that window closes: the row closes up to two, centred on the icon, and is no longer under the pointer
    p.cells.pop();
    p.relayout();
    assert_eq!(p.cells.len(), 2);
    let (px, _, pw, _) = p.lay.panel;
    assert!((at.x as f32) > p.pos.0 as f32 + px + pw + 14.0 * p.s, "the panel still reaches the pointer");
    assert!(p.pointer_near(at), "the picker would close under a resting pointer");
    // elsewhere outside the new panel is still away
    assert!(!p.pointer_near(POINT { x: 300, y: 1050 }));
}

#[test]
fn the_close_button_is_hit_apart_from_its_cell() {
    let p = picker(3, 1.5);
    for i in 0..3 {
        let (cx, cy) = p.cell_origin(i);
        assert_eq!(p.hit(cx + 20.0, cy + p.lay.cell_h / 2.0), Some(Hit::Cell(i)));
        let (bx, by) = p.close_centre(i);
        assert_eq!(p.hit(bx, by), Some(Hit::Close(i)));
        // the title beside the button still picks the window
        assert_eq!(p.hit(bx - 40.0, by), Some(Hit::Cell(i)));
    }
    // the panel's own padding, and the shadow's margin, are nobody's
    let (px, py, _, _) = p.lay.panel;
    assert_eq!(p.hit(px + 2.0, py + 2.0), None);
    assert_eq!(p.hit(2.0, 2.0), None);
}

#[test]
fn the_way_down_to_the_dock_keeps_it_open() {
    let p = picker(3, 1.5);
    let (px, py, pw, ph) = p.lay.panel;
    let on_panel = POINT { x: p.pos.0 + (px + pw / 2.0) as i32, y: p.pos.1 + (py + ph / 2.0) as i32 };
    assert!(p.pointer_near(on_panel));
    // straight down from the panel to the icon, and on the icon
    assert!(p.pointer_near(POINT { x: 948, y: 995 }));
    assert!(p.pointer_near(POINT { x: 948, y: 1050 }));
    // off to the side at the dock's height, or far above the panel: away
    assert!(!p.pointer_near(POINT { x: 300, y: 1050 }));
    assert!(!p.pointer_near(POINT { x: 948, y: p.pos.1 - 60 }));
}

/// Render a picker of three made-up windows over a plain backdrop to target/picker.png, the second hovered on
/// its close button and the third a minimized window's snapshot (cargo test picker_snapshot -- --ignored).
/// The live pictures are DWM's and are not in the file: their boxes show where they go.
#[test]
#[ignore]
fn picker_snapshot() {
    let s: f32 = std::env::var("PICKER_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1.5);
    let mut p = picker(3, s);
    let mut back = Pixmap::new(p.size.0, p.size.1).unwrap();
    back.fill(Color::from_rgba8(0x90, 0x50, 0x40, 255));
    gfx::blur(&mut back, 30.0 * s);
    p.under = Some(back.clone());
    p.glass = build_glass(p.under.as_ref(), p.size, s, p.lay.panel);
    let (_, _, bw, bh) = p.lay.thumb;
    let mut pic = Pixmap::new(1600, 1000).unwrap();
    pic.fill(Color::from_rgba8(0xF2, 0xF2, 0xF2, 255));
    p.cells[2].picture = Picture::Still(still_for(pic, bw as u32, bh as u32, 5.0 * s));
    p.cells[0].picture = Picture::Live(Thumbnail(0), (1600, 1000));
    p.hover = Some(Hit::Close(1));
    p.titles();
    let mut layer = Pixmap::new(p.size.0, p.size.1).unwrap();
    p.paint(&mut layer.as_mut());
    let mut out = Pixmap::new(p.size.0, p.size.1).unwrap();
    out.fill(Color::from_rgba8(0x90, 0x50, 0x40, 255));
    out.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    let path = format!(r"{}/target/picker.png", env!("CARGO_MANIFEST_DIR"));
    assert!(gfx::save_png(&path, out.width(), out.height(), out.data()));
}
