//! Replay a continuous scroll under identical simulated input times and
//! measure actual paint calls. No real-time pacing or claimed display FPS.
use super::*;

mod endurance;
mod zoom;

const INPUTS: &[(u32, i16)] = &[
    (0, -840),
    (76, 0),
    (132, -480),
    (201, 360),
    (246, 0),
    (269, -720),
    (340, 480),
    (403, 0),
    (481, -600),
    (610, -360),
    (655, 600),
    (710, 0),
    (734, -240),
    (828, -360),
    (895, 240),
    (982, 0),
    (1096, -600),
    (1248, 240),
    (1301, -120),
    (1360, 0),
    (1440, -120),
];

type Pose = [(Id, RECT, u32, RECT); LIMIT];

fn advance(rail: &mut Rail, dt: f32) {
    rail.reveal.step(true, dt * 0.86, false);
    rail.scroll.step(dt, false);
    rail.spread.step_spread(rail.expanded, dt, false);
    let index = rail.scroll.at.round() as usize;
    for (i, lift) in rail.lift.iter_mut().enumerate() {
        lift.step(rail.expanded && rail.page + i == index, dt * 0.87, false);
    }
}

fn replay(rail: &mut Rail, hz: usize, full: bool, round: usize) -> Vec<Pose> {
    card::FULL_HEIGHT.set(full);
    rail.open = true;
    rail.expanded = true;
    rail.reveal = Spring { v: 0.35, speed: 0. };
    rail.spread = Spring { v: 0.18, speed: 0. };
    rail.scroll = Scroll { at: 2., goal: 2., velocity: 0. };
    rail.paint();
    assert_eq!(rail.visible, LIMIT);
    assert_eq!(rail.thumbs.len(), LIMIT);
    let mut inputs = INPUTS.iter().copied().peekable();
    let mut now = 0.;
    let mut samples = Vec::with_capacity(2 * hz);
    let mut poses = Vec::with_capacity(2 * hz);
    let mut crossings = 0;
    let mut hits = 0;
    for frame in 1..=2 * hz {
        let end = frame as f64 / hz as f64;
        while let Some((ms, delta)) = inputs.next_if(|(ms, _)| *ms as f64 * 0.001 <= end) {
            let t = ms as f64 * 0.001;
            advance(rail, (t - now) as f32);
            now = t;
            if delta == 0 {
                rail.fold();
            } else {
                rail.expanded = true;
                rail.scroll.wheel(delta, rail.available());
            }
        }
        advance(rail, (end - now) as f32);
        now = end;
        let page = rail.page;
        let old_ids = rail.rows.ids;
        let old_lift = rail.lift.each_ref().map(|spring| (spring.v, spring.speed));
        let before = Instant::now();
        rail.paint();
        samples.push(before.elapsed());
        crossings += usize::from(page != rail.page);
        assert!(rail.rows.start.is_none());
        assert_eq!(rail.visible, LIMIT);
        poses.push(std::array::from_fn(|i| {
            let id = rail.rows.ids[i].unwrap();
            assert_eq!(rail.sources[i], id);
            assert_eq!(rail.groups[rail.first + rail.page + i][0].id, id);
            let expected = old_ids.iter().position(|&k| k == Some(id)).map_or((0., 0.), |j| old_lift[j]);
            assert_eq!((rail.lift[i].v, rail.lift[i].speed), expected);
            let s = rail.slot(i);
            let opacity = row_opacity(rail, i, id);
            let p = POINT { x: rail.area.left + (s.left + s.right) / 2, y: rail.area.top + (s.top + s.bottom) / 2 };
            if opacity >= 0.15 && contains(rail.area, p) {
                assert_eq!(rail.index(p), Some(i), "hz={hz} frame={frame}");
                hits += 1;
            }
            // Measure the same pose without the sampled hover, outside the timed paint.
            let saved = std::mem::take(&mut rail.lift[i]);
            let neutral = rail.slot(i);
            rail.lift[i] = saved;
            (id, s, opacity.to_bits(), neutral)
        }));
        pump(0);
    }
    assert!(inputs.next().is_none());
    assert!(crossings >= 4 && hits > samples.len());
    assert_eq!(rail.spread.v, 1.);
    assert_eq!(rail.scroll.at, rail.scroll.goal);
    assert_eq!(rail.scroll.velocity, 0.);
    assert!(rail.flight.is_none() && rail.pending().is_none());
    let mode = if full { "full" } else { "fast" };
    let over = samples.iter().filter(|t| t.as_secs_f64() > 1. / hz as f64).count();
    timing(&format!("flow round={round} hz={hz} mode={mode} pages={crossings} hits={hits} over={over}"), &mut samples);
    rail.block(true);
    assert!(rail.thumbs.is_empty() && rail.overlay.is_none() && rail.scratch.is_none());
    rail.block(false);
    cancel(rail.host, START);
    pump(10);
    poses
}

// Compare every timestamp exactly shared by a pair of rates. Rounding a
// hover target at a different frame boundary can move the edge slightly.
fn compare_clocks(a: &[Pose], b: &[Pose]) {
    let delta = |x: &RECT, y: &RECT| {
        x.left
            .abs_diff(y.left)
            .max(x.right.abs_diff(y.right))
            .max(x.top.abs_diff(y.top))
            .max(x.bottom.abs_diff(y.bottom))
    };
    let mut neutral = 0;
    let mut matched = 0;
    let mut edge = 0;
    let mut opacity = 0.0_f32;
    for n in 1..=a.len() {
        if n * b.len() % a.len() != 0 {
            continue;
        }
        let other = &b[n * b.len() / a.len() - 1];
        for ((id, x, p, u), (next, y, q, v)) in a[n - 1].iter().zip(other) {
            assert_eq!(id, next, "frame {n} of {} vs {}", a.len(), b.len());
            opacity = opacity.max((f32::from_bits(*p) - f32::from_bits(*q)).abs());
            edge = edge.max(delta(x, y));
            neutral = neutral.max(delta(u, v));
            matched += 1;
        }
    }
    println!(
        "same_time hz={}/{} cards={matched} edge_px={edge} neutral_px={neutral} opacity={opacity:.7}",
        a.len() / 2,
        b.len() / 2
    );
    assert!(neutral <= 1 && opacity < 1. / 255.);
}

#[test]
#[ignore = "release build on isolated Win32 desktop only"]
fn native_flow() {
    let (mut rail, clients) = fixture(12);
    assert!(rail.wide());
    let baseline = gui_counts();
    let mut pairs = 0;
    let mut traces = Vec::<Vec<Pose>>::new();
    for round in 0..2 {
        let mut rates = [60, 90, 120, 144, 165, 240];
        if round == 1 {
            rates.reverse();
        }
        for hz in rates {
            let full = round == 0;
            let a = replay(&mut rail, hz, full, round);
            let b = replay(&mut rail, hz, !full, round);
            for (n, (x, y)) in a.iter().zip(b.iter()).enumerate() {
                assert_eq!(x, y, "hz={hz} frame={n}");
            }
            pairs += a.len();
            if round == 0 {
                for trace in &traces {
                    compare_clocks(trace, &a);
                }
                traces.push(a);
            }
            let handles = gui_counts();
            assert!(handles.0 <= baseline.0 + 1 && handles.1 <= baseline.1 + 1);
        }
    }
    println!("matched_frames={pairs} inputs={} initial={baseline:?} after={:?}", INPUTS.len(), gui_counts());
    finish(rail, clients);
}
