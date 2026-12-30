use super::cards::{log_label, make_card, paint_rgba, CORNER};
use super::layout::{angles, corners, pose_on_arc, transform, MAX_SPREAD, MAX_STEP};
use super::*;
use tiny_skia::{Color, PixmapPaint, Point, Rect, Transform};

#[test]
fn diagnostics_keep_title_length_without_private_text_or_extra_lines() {
    let class: Vec<_> = "Sample\r\nWindow".encode_utf16().collect();
    let title = "私密文档📄\nhttps://example.invalid/";
    let label = log_label(&class, title);
    assert_eq!(label, format!("Sample??Window [title_chars={}]", title.chars().count()));
    assert_eq!(label.lines().count(), 1);
    assert_eq!(log_label(&[], ""), " [title_chars=0]");
}

#[test]
fn nested_window_message_cannot_consume_an_unhandled_fan_command() {
    let hwnd = HWND(42 as *mut _);
    let _owner = WORKER.attach(hwnd);
    WORKER.simulate_show("pending");
    STATE.with(|state| {
        let _busy = state.borrow_mut();
        dispatch_request(hwnd);
    });
    assert!(matches!(WORKER.take(hwnd), Some(Command::Show(r)) if r.key == "pending"));
}

fn lifted_fan() -> Fan {
    let card = Card { hwnd: 0, pid: 0, img: Pixmap::new(8, 8).unwrap(), shadow: None, angle: 0.0, lift: 1.0 };
    Fan {
        hwnd: HWND::default(),
        cards: vec![card],
        s: 1.0,
        pos: (0, 0),
        size: (8, 8),
        pivot: (0.0, 0.0),
        anchor: RECT::default(),
        low: 0.0,
        open: 1.0,
        closing: false,
        motion: false,
        hovered: Some(0),
        top: Some(0),
        off_since: Some(Instant::now()),
        last: Instant::now(),
        dock: 0,
        side: 0,
        surface: None,
        drawn: true,
    }
}

fn assert_folded(f: &Fan) {
    assert!(f.cards.is_empty() && f.surface.is_none() && !f.drawn);
    assert!(f.hovered.is_none() && f.off_since.is_none() && !f.closing);
    assert_eq!(f.open, 0.0);
    assert_eq!(f.card_at(0.0, 0.0, 0.0), None);
}

#[test]
fn painting_and_hit_testing_visit_each_card_once_in_opposite_orders() {
    let mut f = lifted_fan();
    f.cards.clear();
    for n in 0..=cards::MAX_CARDS {
        for top in std::iter::once(None).chain((0..=n).map(Some)) {
            f.top = top;
            let mut expected: Vec<_> = (0..n).collect();
            if let Some(i) = top.filter(|&i| i < n) {
                expected.remove(i);
                expected.push(i);
            }
            assert_eq!(f.order().collect::<Vec<_>>(), expected);
            expected.reverse();
            assert_eq!(f.order().rev().collect::<Vec<_>>(), expected);
        }
        f.cards.push(lifted_fan().cards.pop().unwrap());
    }
}

#[test]
fn reduced_motion_close_retires_a_lifted_card_before_late_mouse_input() {
    let mut f = lifted_fan();
    f.close();
    assert_folded(&f);
    f.click(0.0, 0.0);
    assert_folded(&f);
}

#[test]
fn missing_surface_and_failed_layer_submission_both_fold_the_fan() {
    for surface in [None, Some(Surface::new(8, 8).unwrap())] {
        let mut f = lifted_fan();
        f.surface = surface;
        assert!(!f.render());
        assert_folded(&f);
    }
}

#[test]
fn angles_are_centred_and_capped() {
    assert_eq!(angles(1), vec![0.0]);
    assert_eq!(angles(3), vec![-MAX_STEP, 0.0, MAX_STEP]);
    let a = angles(9);
    assert!((a[8] - a[0] - MAX_SPREAD).abs() < 1e-3);
    assert!((a[0] + a[8]).abs() < 1e-3);
}

#[test]
fn a_lifted_card_moves_outwards() {
    let rest = pose_on_arc((0.0, 1000.0), 600.0, 10.0, 0.0, 30.0, 0);
    let up = pose_on_arc((0.0, 1000.0), 600.0, 10.0, 1.0, 30.0, 0);
    assert!(up.x > rest.x && up.y < rest.y);
    assert!(up.angle.abs() < rest.angle.abs());
}

/// Render a fan of five made-up windows over a plain backdrop to target/fan.png, the third card hovered
/// (cargo test fan_snapshot -- --ignored). FAN_PIC=<png> puts that picture on every card instead, to judge
/// how sharp real window text comes out; FAN_SCALE sets the DPI scale (default 1.25).
#[test]
#[ignore]
fn fan_snapshot() {
    let s: f32 = std::env::var("FAN_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1.25);
    let real = std::env::var("FAN_PIC").ok().and_then(|f| {
        let _com = crate::platform::com::mta();
        gfx::image_file(&f, 4096)
    });
    let colours = [(0x1E, 0x1E, 0x1E), (0x0C, 0x30, 0x60), (0xF2, 0xF2, 0xF2), (0x30, 0x10, 0x40), (0x12, 0x40, 0x22)];
    let cards: Vec<Card> = angles(5)
        .into_iter()
        .zip(colours)
        .enumerate()
        .map(|(i, (angle, (r, g, b)))| {
            let mut pic = Pixmap::new(1600, 1000).unwrap();
            pic.fill(Color::from_rgba8(b, g, r, 255));
            let bar = Rect::from_xywh(0.0, 0.0, 1600.0, 70.0).unwrap();
            pic.fill_rect(bar, &paint_rgba(0x55, 0x55, 0x60, 255), Transform::identity(), None);
            let pic = real.clone().unwrap_or(pic);
            let img = make_card(Some(pic), None, &format!("Window {} — some long title to cut short here", i + 1), s)
                .unwrap();
            let (w, h) = (img.width() as f32, img.height() as f32);
            let shadow = gfx::rrect_shadow(0.0, 6.0 * s, w, h, CORNER * s, 16.0 * s, (0, 0, 0, 0x80));
            Card { hwnd: 0, pid: 0, img, shadow, angle, lift: if i == 2 { 1.0 } else { 0.0 } }
        })
        .collect();
    let mut f = Fan {
        hwnd: HWND::default(),
        cards,
        s,
        pos: (0, 0),
        size: (1, 1),
        pivot: (0.0, 0.0),
        anchor: RECT { left: 1200, top: 1840, right: 1290, bottom: 1930 },
        low: 0.0,
        open: 1.0,
        closing: false,
        motion: true,
        hovered: Some(2),
        top: Some(2),
        off_since: None,
        last: Instant::now(),
        dock: 0,
        side: 0,
        surface: None,
        drawn: false,
    };
    f.layout(RECT { left: 0, top: 0, right: 2560, bottom: 2000 });
    f.open = 1.0;
    let mut out = Pixmap::new(f.size.0, f.size.1).unwrap();
    out.fill(Color::from_rgba8(0x90, 0x50, 0x40, 255));
    let mut layer = Pixmap::new(f.size.0, f.size.1).unwrap();
    f.paint(&mut layer.as_mut());
    out.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    eprintln!("fan size {:?} pos {:?} pivot {:?}", f.size, f.pos, f.pivot);
    let path = format!(r"{}/target/fan.png", env!("CARGO_MANIFEST_DIR"));
    assert!(gfx::save_png(&path, out.width(), out.height(), out.data()));
}

/// Two overlapping cards, the pointer on the lower edge of the right one, where its lift leaves it and
/// only the left one is drawn: the hover must stay put frame after frame instead of swapping.
#[test]
fn hover_does_not_swap_between_overlapping_cards() {
    let s = 1.0;
    let cards: Vec<Card> = angles(2)
        .into_iter()
        .map(|angle| {
            let img = Pixmap::new(232, 150).unwrap();
            Card { hwnd: 0, pid: 0, img, shadow: None, angle, lift: 0.0 }
        })
        .collect();
    let mut f = Fan {
        hwnd: HWND::default(),
        cards,
        s,
        pos: (0, 0),
        size: (1, 1),
        pivot: (0.0, 0.0),
        anchor: RECT { left: 1000, top: 1400, right: 1060, bottom: 1460 },
        low: 0.0,
        open: 1.0,
        closing: false,
        motion: true,
        hovered: None,
        top: None,
        off_since: None,
        last: Instant::now(),
        dock: 0,
        side: 0,
        surface: None,
        drawn: false,
    };
    f.layout(RECT { left: 0, top: 0, right: 2560, bottom: 1600 });
    f.open = 1.0;
    // a point inside the right card at rest, near its bottom, also inside the left card
    let r = f.rest_pose(1);
    let (w, h) = f.card_size(1);
    let mut pt = Point::from_xy(12.0, h - 6.0);
    transform(&r, w, h).map_point(&mut pt);
    let mut seen = Vec::new();
    for _ in 0..20 {
        let hov = f.hover_at(pt.x, pt.y);
        f.hovered = hov;
        if hov.is_some() {
            f.top = hov;
        }
        for (i, c) in f.cards.iter_mut().enumerate() {
            c.lift = if Some(i) == hov { 1.0 } else { 0.0 };
        }
        seen.push(hov);
    }
    assert!(seen.iter().all(|&s| s == seen[0]), "hover changed: {seen:?}");
    assert_eq!(seen[0], Some(1));
}

/// Beside a left or right dock the hand stands upright next to the icon, bows away from the dock, stays on
/// the monitor near its bottom, and every card is found under the pointer and lifts towards the screen.
#[test]
fn a_side_dock_fan_stands_upright_beside_the_icon() {
    let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    for (side, anchor) in [
        (1i8, RECT { left: 4, top: 500, right: 100, bottom: 596 }),
        (-1, RECT { left: 1820, top: 980, right: 1916, bottom: 1076 }),
    ] {
        let cards: Vec<Card> = angles(4)
            .into_iter()
            .map(|angle| Card { hwnd: 0, pid: 0, img: Pixmap::new(232, 140).unwrap(), shadow: None, angle, lift: 0.0 })
            .collect();
        let mut f = Fan {
            hwnd: HWND::default(),
            cards,
            s: 1.0,
            pos: (0, 0),
            size: (1, 1),
            pivot: (0.0, 0.0),
            anchor,
            low: 0.0,
            open: 1.0,
            closing: false,
            motion: true,
            hovered: None,
            top: None,
            off_since: None,
            last: Instant::now(),
            dock: 0,
            side,
            surface: None,
            drawn: false,
        };
        f.layout(mon);
        f.open = 1.0;
        assert!(
            f.pos.1 >= mon.top && f.pos.1 + f.size.1 as i32 <= mon.bottom,
            "side {side}: off the monitor {:?} {:?}",
            f.pos,
            f.size
        );
        for i in 0..4 {
            let r = f.rest_pose(i);
            assert!(r.angle.abs() < 12.0, "side {side}: card {i} leans {}", r.angle);
            let (w, h) = f.card_size(i);
            for c in corners(&r, w, h) {
                let x = c.x + f.pos.0 as f32;
                assert!(
                    if side > 0 { x > anchor.right as f32 } else { x < anchor.left as f32 },
                    "side {side}: card {i} over the icon at {x}"
                );
            }
            // the middle of the part of the card no later card covers
            let mut pt = Point::from_xy(w / 2.0, if i + 1 < 4 { h * 0.15 } else { h / 2.0 });
            transform(&r, w, h).map_point(&mut pt);
            assert_eq!(f.hover_at(pt.x, pt.y), Some(i), "side {side}: card {i}");
            f.cards[i].lift = 1.0;
            let up = f.pose(i);
            f.cards[i].lift = 0.0;
            assert!((up.x - r.x) * side as f32 > 20.0, "side {side}: card {i} lifts {} -> {}", r.x, up.x);
        }
    }
}

#[test]
fn resize_area_keeps_flat_colour_and_averages() {
    let mut p = Pixmap::new(300, 200).unwrap();
    p.fill(Color::from_rgba8(40, 80, 120, 255));
    let r = gfx::resize_area(&p, 117, 71).unwrap();
    assert_eq!((r.width(), r.height()), (117, 71));
    assert!(r.data().chunks(4).all(|c| c == [40, 80, 120, 255]));
    // black and white columns, 2:1 shrink: grey
    let mut p = Pixmap::new(4, 1).unwrap();
    p.data_mut().copy_from_slice(&[0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255]);
    let r = gfx::resize_area(&p, 2, 1).unwrap();
    assert_eq!(r.data(), &[128, 128, 128, 255, 128, 128, 128, 255]);
}

#[test]
fn shrink_halves_down_to_size() {
    let mut p = Pixmap::new(1000, 600).unwrap();
    p.fill(Color::WHITE);
    let s = gfx::shrink(p, 200);
    assert_eq!((s.width(), s.height()), (250, 150));
    assert_eq!(s.data()[0..4], [255, 255, 255, 255]);
}
