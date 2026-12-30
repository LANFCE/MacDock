use super::super::rect;
use super::*;

#[test]
fn clipped_and_overlapping_cards_fall_back() {
    let mut surface = tiny_skia::Pixmap::new(489, 482).unwrap();
    // This clipped case changed three bytes when the path was shortened.
    let mut card = Backdrop {
        dest: rect(-124, 101, 346, 285),
        scale: 1.13,
        tilt: -8.121258,
        depth: 0.13811028,
        wide: true,
        active: false,
        lift: 0.0451,
        reveal: 0.515,
        lean: 0.973842,
        count: 1,
    };
    assert!(RepeatBand::find(&surface.as_mut(), &card).is_none());
    card.dest = rect(55, 101, 346, 285);
    let band = RepeatBand::find(&surface.as_mut(), &card).unwrap();
    let last = band.start + band.stride * (band.skip + band.lower - 1) + band.width - 1;
    surface.data_mut()[last] = 1;
    assert!(RepeatBand::find(&surface.as_mut(), &card).is_none());
}

#[test]
fn corners_shadows_and_stacks_match_full_height() {
    compare(24, 777, false);
}

#[test]
#[ignore = "large deterministic CPU pixel comparison"]
fn many_backdrops() {
    compare(32000, 777, false);
    compare(2400, 923141, true);
}

fn compare(size: usize, mut seed: u32, large: bool) {
    let mut rand = |n: u32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed as u64 * n as u64) >> 32) as i32
    };
    let mut accelerated = 0;
    let mut saved = 0;
    for i in 0..size {
        let scale = [0.75, 1., 1.25, 1.5, 1.75, 2., 2.25, 2.5, 3., 4.][rand(10) as usize];
        let u = if i % 4 == 0 { (85 + rand(250)) as f32 / 100. } else { scale };
        let (w, h) = if large { (44 + rand(858), 135 + rand(648)) } else { (44 + rand(500), 8 + rand(280)) };
        let (sw, sh) = (w + 112 + rand(41), h + 158 + rand(46));
        let left = if i % 11 == 0 {
            -rand(340)
        } else if i % 17 == 0 {
            sw - 18
        } else {
            10 + rand(59)
        };
        let top = if i % 13 == 0 {
            -rand(60)
        } else if i % 23 == 0 {
            sh - h - 7
        } else {
            10 + rand(100)
        };
        let (left, top, sw, sh) = if large {
            let upper = rand(3300);
            (80, upper + 160, sw + 160, sh + upper + 160)
        } else {
            (left, top, sw, sh)
        };
        let mut surface = tiny_skia::Pixmap::new(sw as u32, sh as u32).unwrap();
        let dest = rect(left, top, w, h);
        let z = rand(10001) as f32 / 10000.;
        let wide = i % 29 != 0;
        let lean = 1. - if wide { 0.58 * z } else { 0.88 * z };
        let tilt = if i % 5 == 0 { 0. } else { (rand(4001) - 2000) as f32 / 100. * lean * u };
        let depth = if tilt == 0. { 0. } else { (0.115 + 0.09 * rand(1000) as f32 / 1000.) * lean };
        let reveal = if i % 3 == 0 { 1. } else { rand(10001) as f32 / 10000. };
        let count = if i % 2 == 0 { 1 } else { 1 + rand(3) as usize };
        let card = Backdrop { dest, scale: u, tilt, depth, wide, active: i % 9 == 0, lift: z, reveal, lean, count };
        match if large { i % 3 } else { i % 7 } {
            0 => surface.data_mut().fill(1),
            1 => surface.fill(tiny_skia::Color::from_rgba8(33, 80, 142, 126)),
            2 => {
                let stride = sw as usize * 4;
                for (x, k) in surface.data_mut().iter_mut().take(stride).enumerate() {
                    *k = if x % 4 == 3 { 255 } else { (x % 137) as u8 };
                }
                for y in 1..sh as usize {
                    surface.data_mut().copy_within(0..stride, y * stride);
                }
            }
            3 => {
                let at = 4 * (rand(sw as u32) + (h / 2 + top).clamp(0, sh - 1) * sw) as usize;
                surface.data_mut()[at + 3] = 255;
            }
            4 => {
                for (j, row) in surface.data_mut().chunks_exact_mut(sw as usize * 4).enumerate() {
                    row[..(sw as usize - j % sw as usize) * 4].fill(1);
                }
            }
            _ => {}
        }

        let mut reference = surface.clone();
        card.draw(&mut reference.as_mut(), None);
        let band = if wide { RepeatBand::find(&surface.as_mut(), &card) } else { None };
        if let Some(b) = &band {
            accelerated += 1;
            saved += b.skip;
        }
        card.draw(&mut surface.as_mut(), band);
        if let Some(byte) = surface.data().iter().zip(reference.data()).position(|(x, y)| x != y) {
            panic!("case {i}, byte {byte}, shortcut={} full={} {card:?}", surface.data()[byte], reference.data()[byte]);
        }
    }
    println!("n={size} large={large} accelerated={accelerated} compressed_rows={saved} diff_bytes=0");
    assert!(accelerated > size / 8);
}
