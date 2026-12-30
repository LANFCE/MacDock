//! Measure the rendered slot widths around a real scroll crossing. No system
//! display change, pointer movement, or artificial waits between samples.
use super::*;

const SCREENS: [(i32, i32, f32); 3] = [(1280, 720, 1.5), (1920, 1080, 1.), (3840, 2160, 2.)];

#[test]
fn stationary_sizes_and_flat_scale_at_turns() {
    for v in [0_f32, 1., 2., 2.5] {
        assert_eq!(arc_zoom(v), (1. - v * 0.245).max(0.46));
    }
    let mut last = arc_zoom(0.);
    for i in 1..=2500 {
        let v = i as f32 / 1000.;
        let next = arc_zoom(v);
        assert!((0.46..=last).contains(&next), "v={v}, {last} -> {next}");
        if matches!(i, 1 | 2000 | 2001 | 2500) {
            assert!((last - next).abs() < 0.000002, "v={v}");
        }
        last = next;
    }
}

fn crossings(rail: &mut Rail, hz: usize) {
    let dt = 1. / hz as f32;
    let mut samples: [Vec<i32>; 5] = std::array::from_fn(|_| Vec::new());
    for (w, h, scale) in SCREENS {
        rail.screen = rect(0, 0, w, h);
        rail.scale = scale;
        for z in [0., 1.] {
            for lift in &mut rail.lift {
                lift.v = z;
            }
            for dir in [-1i16, 1] {
                for rows in [2i16, 3, 4, 6] {
                    let start = if dir > 0 { 2 } else { 9 };
                    for phase in 0..12 {
                        rail.scroll = Scroll { at: start as f32, goal: start as f32, velocity: 0. };
                        rail.scroll.wheel(-dir * 120 * rows, rail.available());
                        rail.scroll.step(phase as f32 / 12. * dt, false);
                        let mut path = vec![rail.scroll.at];
                        for _ in 0..hz {
                            let moving = rail.scroll.step(dt, false);
                            path.push(rail.scroll.at);
                            if !moving {
                                break;
                            }
                        }
                        assert_eq!(*path.last().unwrap(), (start + dir * rows) as f32);
                        for mid in 1..rows {
                            let watched = (start + dir * mid) as usize;
                            let mut peak = [-1; 5];
                            // Record the largest change in displacement in the
                            // one-row neighborhood on either side of the center.
                            for t in path.windows(3) {
                                if (t[1] - watched as f32).abs() > 1. {
                                    continue;
                                }
                                let mut edges = [[0; 5]; 3];
                                for (j, &at) in t.iter().enumerate() {
                                    rail.scroll.at = at;
                                    rail.page = (at.round() as usize).saturating_sub(2).min(12 - LIMIT);
                                    let i = watched - rail.page;
                                    assert!(i < LIMIT);
                                    let r = rail.slot(i);
                                    edges[j] = [width(r), height(r), r.right, r.top, r.bottom];
                                }
                                for (j, val) in peak.iter_mut().enumerate() {
                                    *val = (*val).max((edges[2][j] + edges[0][j] - 2 * edges[1][j]).abs());
                                }
                            }
                            for (slot, value) in samples.iter_mut().zip(peak) {
                                assert!(value >= 0);
                                slot.push(value);
                            }
                        }
                    }
                }
            }
        }
    }
    for (name, mut values) in ["width", "height", "right", "top", "bottom"].into_iter().zip(samples) {
        values.sort_unstable();
        let n = values.len();
        assert_eq!(n, 1584);
        let p = |percent: usize| values[(n * percent + 99usize) / 100 - 1];
        println!("ZOOM,{hz},{name},{n},{},{},{},{}", p(50), p(95), p(99), p(100));
    }
}

#[test]
#[ignore = "private desktop only, via tools/overdrive/isolate.py"]
fn native_zoom() {
    let (mut rail, clients) = fixture(12);
    rail.open = true;
    rail.expanded = true;
    rail.reveal.v = 1.;
    rail.spread.v = 1.;
    rail.visible = LIMIT;
    for hz in [60, 90, 120, 144, 165, 240] {
        crossings(&mut rail, hz);
    }
    let (mut gap, mut worst) = (i32::MAX, 0);
    let (mut hits, mut anchors) = (0, 0);
    for (w, h, scale) in SCREENS {
        rail.screen = rect(0, 0, w, h);
        rail.scale = scale;
        rail.scroll = Scroll { at: 4., goal: 4., velocity: 0. };
        rail.paint();
        assert_eq!(rail.page, 2);
        assert!(rail.rows.start.is_none());
        let ids = rail.rows.ids;
        for z in [0., 0.5, 1.] {
            for lift in &mut rail.lift {
                lift.v = z;
            }
            rail.scroll.at = 4.;
            let center = rail.slot(2);
            for side in [-1., 1.] {
                rail.scroll.at = 4. + side / 16.;
                worst = worst.max((width(center) - width(rail.slot(2))).abs());
            }
            for tick in -100..=100 {
                rail.scroll.at = 4. + tick as f32 / 200.;
                let mut bottom = None;
                for (i, id) in ids.iter().enumerate() {
                    let a = rail.slot(i);
                    let d = rail.distance(i).abs();
                    if tick == 0 || d == 2.5 {
                        let f = (1. - d * 0.245).max(0.46);
                        let factor = rail.arc_scale();
                        assert_eq!(width(a), ((396. + 14. * z) * f * factor).round() as i32);
                        assert_eq!(height(a), ((227. + 8. * z) * f * factor).round() as i32);
                        anchors += 1;
                    }
                    if row_opacity(&rail, i, id.unwrap()) < 0.15 {
                        continue;
                    }
                    if let Some(prev) = bottom {
                        gap = gap.min(a.top - prev);
                    }
                    bottom = Some(a.bottom);
                    let p =
                        POINT { x: rail.area.left + (a.left + a.right) / 2, y: rail.area.top + (a.top + a.bottom) / 2 };
                    if contains(rail.area, p) {
                        assert_eq!(rail.index(p), Some(i));
                        hits += 1;
                    }
                }
            }
        }
    }
    println!("anchor_slots={anchors} center_hits={hits} min_gap={gap} delta_at_sixteenth={worst}");
    assert_eq!(anchors, 63);
    assert!(hits > 7500 && gap > 0);
    finish(rail, clients);
    assert!(worst <= 2, "rapid scale change at center: {worst} px");
}

// Classify actual overlay pixels using opaque square icons with a different
// source color per slot. Never enumerate, capture or activate a user window.
#[test]
#[ignore = "private desktop only, via tools/overdrive/isolate.py"]
fn native_badge_targets() {
    let (mut r, clients) = fixture(12);
    let mut total = [0; 5];
    for flat in [true, false] {
        for (w, h, scale) in [
            (1280, 720, 1.),
            (1280, 720, 1.5),
            (1280, 720, 2.5),
            (1920, 1080, 1.),
            (1920, 1080, 2.),
            (2560, 1440, 1.5),
            (3840, 2160, 2.),
            (5120, 2880, 2.5),
        ] {
            r.collapse();
            r.screen = rect(0, 0, w, h);
            r.scale = scale;
            r.flat = flat;
            r.open = true;
            r.expanded = true;
            r.spread.v = 1.;
            r.reveal.v = 1.;
            r.scroll = Scroll { at: 4., goal: 4., velocity: 0. };
            r.paint();
            let projected = r.thumbs.iter().filter(|t| t.plane.is_some()).count();
            assert!(r.overlay.is_some() && r.rows.start.is_none());
            assert_eq!(r.page, 2);
            let ids = r.rows.ids;
            let side = r.px((44. * r.unit()).clamp(36., 50.)) as u32;
            r.icons.clear();
            for (i, id) in ids.iter().enumerate() {
                let mut pix = tiny_skia::Pixmap::new(side, side).unwrap();
                pix.fill(tiny_skia::Color::from_rgba8(i as u8 + 1, 122, 77, 255));
                r.icons.push((id.unwrap(), Some(pix)));
            }
            let mut counts = [0; 5];
            for at in [-50, -45, -40, -30, -20, -10, 0, 10, 20, 30, 40, 45, 49] {
                r.scroll.at = 4. + at as f32 / 100.;
                for (a, b) in [(0., 0.), (0., 1.), (1., 0.), (0.5, 0.5)] {
                    r.lift[1].v = a;
                    r.lift[2].v = b;
                    r.paint();
                    assert_eq!(r.rows.ids, ids);
                    let badges = r.badge_buf.as_mut().unwrap();
                    let stride = badges.w as usize;
                    let mut origins = [None; LIMIT];
                    let mut sizes = [0; LIMIT];
                    for (j, p) in badges.bytes().chunks_exact(4).enumerate() {
                        if p[3] == 255 && (1..=5).contains(&p[0]) {
                            let i = p[0] as usize - 1;
                            origins[i].get_or_insert(((j % stride) as i32, (j / stride) as i32));
                            sizes[i] += 1;
                        }
                    }
                    for i in 1..4 {
                        let (x, y) = origins[i].expect("opaque middle icon");
                        assert_eq!(sizes[i], side * side, "clipped or overlapping icons");
                        let k = side as i32;
                        for dx in [k / 4, k / 2, k * 3 / 4] {
                            for dy in [0, k / 10, k / 4, k / 2, 3 * k / 4, 9 * k / 10, k - 1] {
                                let point = POINT { x: r.area.left + x + dx, y: r.area.top + y + dy };
                                let got = r.index(point);
                                counts[0] += 1;
                                if got == Some(i) {
                                    continue;
                                }
                                if counts[1] + counts[2] == 0 {
                                    println!("badge_example scale={scale} flat={flat} at={at} lift={a},{b} slot={i} got={got:?} dx={dx} dy={dy} side={side} local={},{}",x+dx,y+dy);
                                }
                                counts[if got.is_none() { 1 } else { 2 }] += 1;
                                if dy == k / 2 {
                                    counts[3] += 1;
                                }
                                if dy > 0 && dy < k - 1 {
                                    counts[4] += 1;
                                }
                            }
                        }
                    }
                }
            }
            println!("badge_input w={w} scale={scale} planes={projected} flat={flat} samples={} missed={} wrong={} mid={} inner={}",counts[0],counts[1],counts[2],counts[3],counts[4]);
            if flat && w == 1280 && scale == 1.5 {
                // At the same screen coordinate a transparent corner must
                // let the card below keep its original target.
                r.scroll.at = 3.5;
                r.lift[1].v = 0.;
                r.lift[2].v = 0.;
                r.paint();
                let (badge, opacity) = r.badge_bounds[1].unwrap();
                assert_eq!(opacity, 1.);
                let point = POINT { x: r.area.left + badge.left + side as i32 / 4, y: r.area.top + badge.bottom - 1 };
                assert_eq!(r.index(point), Some(1));
                r.icons[1].1.as_mut().unwrap().fill(tiny_skia::Color::from_rgba8(0, 0, 0, 0));
                r.paint();
                assert_eq!(r.index(point), Some(2));
                r.collapse();
                assert!(r.badge_bounds.iter().all(Option::is_none));
            }
            for (s, n) in total.iter_mut().zip(counts) {
                *s += n;
            }
        }
    }
    finish(r, clients);
    println!("badge_total={total:?}");
    assert_eq!(total, [52416, 0, 0, 0, 0]);
}
