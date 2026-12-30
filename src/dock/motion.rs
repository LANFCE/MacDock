//! 放大波形、拖动回弹和启动跳跃。输入时间以秒计，距离使用逻辑像素。
use super::LAUNCH_PERIOD;
use crate::gfx::glide;

// Compact bell with zero slope and curvature at the cutoff. Keep the radius
// in slot widths, so changing icon spacing doesn't remove a neighbour.
// Exact critically damped response to a pointer moving linearly between
// samples. One moving center keeps the wave coherent even on uneven frames.
pub(super) fn track_center(x: f64, velocity: &mut f64, prev: f64, goal: f64, dt: f64, omega: f64) -> f64 {
    if dt <= 0.00001 {
        return x;
    }
    let decay = (-omega * dt).exp();
    if prev == goal {
        return glide(x, goal, velocity, (dt, omega, decay));
    }
    let speed = (goal - prev) / dt;
    let lag = 2. * speed / omega;
    let offset = x - prev + lag;
    let joint = *velocity - speed + omega * offset;
    *velocity = speed + (*velocity - speed - omega * joint * dt) * decay;
    goal - lag + (offset + joint * dt) * decay
}

#[test]
fn shared_wave_keeps_speed_on_uneven_frames() {
    for speed in [-1600., -480., 480., 960., 1600.] {
        let (mut v, mut x, mut p) = (0., 0., 0.);
        for i in 0..120 {
            let dt = if i % 2 == 0 { 0.006 } else { 0.021 };
            let next = p + speed * dt;
            let y = track_center(x, &mut v, p, next, dt, 86.);
            if i > 20 {
                assert!(((y - x) / dt - speed).abs() < 0.01);
            }
            p = next;
            x = y;
        }
        for _ in 0..40 {
            x = track_center(x, &mut v, p, p, 0.01, 86.);
        }
        assert_eq!(x, p);
    }
}

pub(super) fn wave(d: f64, radius: f64) -> f64 {
    let q = (d / radius).clamp(-1., 1.);
    if q.abs() >= 1. {
        return 0.;
    }
    (q * std::f64::consts::FRAC_PI_2).cos().powi(4)
}

// Subdivide only moving frames. Sample the same physical pointer path
// across refresh rates; render and hit-test once at the final position.
pub(super) fn follow_wave(
    value: f64,
    speed: &mut f64,
    d: f64,
    delta: f64,
    r: f64,
    zoom: f64,
    steps: usize,
    step: (f64, f64, f64),
) -> f64 {
    let mut scale = value;
    let segment = delta / steps as f64;
    for i in (0..steps).rev() {
        let mid = d + segment * (i as f64 + 0.5);
        let weight = if segment.abs() > r * 0.14 { swept_wave(mid - segment * 0.5, segment, r) } else { wave(mid, r) };
        scale = glide(scale, 1. + zoom * weight, speed, step);
    }
    scale
}

#[test]
fn moving_wave_tracks_refresh_rate() {
    let sample = |hz: usize| {
        let mut x = 1.;
        let mut v = 0.;
        let n = 240usize.div_ceil(hz);
        let dt = 1. / (hz * n) as f64;
        let step = (dt, 61., (-61. * dt).exp());
        for i in 1..=hz / 2 {
            let delta = 480. / hz as f64;
            x = follow_wave(x, &mut v, 240. - delta * i as f64, delta, 148., 0.54, n, step);
        }
        x
    };
    for hz in [30, 60, 120, 144, 240] {
        assert!((sample(hz) - sample(240)).abs() < 0.002);
    }
}

// Integrate the cursor path for a fast swipe, weighted toward the current position.
fn swept_wave(d: f64, delta: f64, r: f64) -> f64 {
    let tip = wave(d, r);
    if delta == 0. {
        return tip;
    }
    // Ease into path integration so a slow approach cannot jump at the threshold.
    let blend = (delta.abs() / (0.16 * r)).min(1.);
    let path = (5. * tip
        + 3. * wave(d + delta * 0.25, r)
        + 5. * wave(d + delta * 0.5, r)
        + 2. * wave(d + delta * 0.75, r)
        + wave(d + delta, r))
        / 16.;
    tip + (path - tip) * blend * blend * (3. - 2. * blend)
}

#[test]
fn fast_swipes_cross_intermediate_slots() {
    let a = swept_wave(38., 4.999, 100.);
    let b = swept_wave(38., 5.001, 100.);
    assert!((a - b).abs() < 0.0001);
    assert!(swept_wave(120., -240., 100.) > 0.3);
    assert_eq!(swept_wave(120., -240., 100.), swept_wave(-120., 240., 100.));
    assert_eq!(swept_wave(0., 0., 100.), 1.);
}

#[test]
fn wave_tapers_symmetrically() {
    assert_eq!(wave(0., 3.), 1.);
    assert_eq!(wave(3.01, 3.), 0.);
    for i in 1..=300 {
        let x = i as f64 / 100.;
        assert_eq!(wave(x, 3.), wave(-x, 3.));
        assert!(wave(x, 3.) < wave(x - 0.01, 3.));
    }
}

pub(super) fn focus_offset(distance: f64, size: f64, pitch: f64, scale: f64, presence: f64) -> f64 {
    // Share expansion across the gap too. Compensate the small residual
    // ripple of the three-pitch cosine wave without moving either slot boundary.
    let t = (distance / pitch.max(1.)).clamp(-0.5, 0.5);
    let balance = t * (1. - 0.096 * (1. - 4. * t * t));
    (scale - 1.) * presence * size * balance
}

#[test]
fn wave_preserves_total_expansion_and_peak() {
    for j in 0..100 {
        let p = j as f64 / 100.;
        let expanded: f64 = (-3..=4).map(|i| wave(i as f64 - p, 3.)).sum();
        assert!((expanded - 2.25).abs() < 1e-9);
    }
    assert_eq!(wave(0., 3.), 1.);
    assert!(wave(2., 3.) < 0.07);
}

#[test]
fn slow_sweep_keeps_the_plate_stationary_between_regular_slots() {
    for b in [24.0_f64, 38., 48., 64.] {
        let pitch = b + (b * 0.24).floor();
        for j in 0..=256 {
            let p = pitch * j as f64 / 256.;
            let correction: f64 = (-4..=5)
                .map(|i| {
                    let d = i as f64 * pitch - p;
                    focus_offset(d, b, pitch, 1. + 0.55 * wave(d, 3. * pitch), 1.)
                })
                .sum();
            assert!(correction.abs() < 0.03, "shift={correction} at {p}");
        }
    }
}

#[test]
fn focus_tracks_centres_at_the_edges_and_middle() {
    for n in [1, 2, 5, 20] {
        for focus in 0..n {
            let (mut before, mut total, mut correction) = (0., 0., 0.);
            for i in 0..n {
                let d = f64::from(i - focus) * 50.;
                let scale = 1.0 + 0.5 * wave(d, 150.);
                let extra = 44. * (scale - 1.);
                correction += focus_offset(d, 44., 50., scale, 1.);
                total += extra;
                if i < focus {
                    before += extra;
                }
                if i == focus {
                    before += extra / 2.;
                }
            }
            assert!((before - total / 2. + correction).abs() < 1e-8);
        }
    }
}

// Exact underdamped step, around 1.5% overshoot even on slow displays.
pub(super) fn spring_slot(x: f64, goal: f64, velocity: &mut f64, dt: f64) -> f64 {
    let (s, c) = (dt * 26.).sin_cos();
    let decay = (-34. * dt).exp();
    let a = x - goal;
    let b = (*velocity + 34. * a) / 26.;
    let offset = decay * (a * c + b * s);
    *velocity = decay * 26. * (b * c - a * s) - 34. * offset;
    if offset.abs() < 0.025 && velocity.abs() < 1. {
        *velocity = 0.;
        goal
    } else {
        goal + offset
    }
}

#[test]
fn reorder_settles_at_all_rates() {
    for hz in [30, 60, 120, 165] {
        let (mut x, mut v) = (0., 0.);
        for _ in 0..hz {
            x = spring_slot(x, 50., &mut v, 1. / hz as f64);
            assert!((0.0..51.).contains(&x));
        }
        assert_eq!((x, v), (50., 0.));
    }
}

pub(super) fn launch_height(t: f64) -> f64 {
    let u = (t % LAUNCH_PERIOD) / LAUNCH_PERIOD;
    let amplitude = 0.28 + 0.27 * 0.52_f64.powi((t / LAUNCH_PERIOD) as i32);
    // A quick push off, longer descent and soft contact before the next bounce.
    // Short contact pause: velocity dies away before the next push.
    let u = (u / 0.95).min(1.);
    let phase = u + 0.29 * u * (1. - u);
    amplitude * (4. * phase * (1. - phase)).max(0.).powf(1.26)
}

#[test]
fn hover_reverses_and_settles_at_different_refresh_rates() {
    for hz in [30., 60., 120., 144.] {
        let dt: f64 = 1. / hz;
        let step = (dt, 58., (-58. * dt).exp());
        let mut v = 0.;
        let mut x = glide(1., 1.5, &mut v, step);
        assert!(x > 1. && v > 0.);
        for _ in 0..hz as usize {
            x = glide(x, 1., &mut v, step);
            assert!((1.0..=1.5).contains(&x));
        }
        assert_eq!((x, v), (1., 0.));
        assert_eq!(glide(1., 1.5, &mut v, (dt, 58., 0.)), 1.5);
    }
    assert_eq!(launch_height(LAUNCH_PERIOD), 0.);
    assert!(launch_height(LAUNCH_PERIOD * 0.5) > launch_height(LAUNCH_PERIOD * 1.5));
}

pub(super) fn approach(v: f64, target: f64, k: f64) -> f64 {
    let v = v + (target - v) * k;
    if (target - v).abs() < 0.002 {
        target
    } else {
        v
    }
}
