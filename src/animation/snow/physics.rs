//! 降水物理参数、天气模式映射、节流间隔、哈希轨迹与粒子生成。

use super::*;

pub(super) fn interval(idle_ms: u32) -> u32 {
    if idle_ms >= 120_000 {
        80
    } else if idle_ms >= 45_000 {
        50
    } else if idle_ms >= 12_000 {
        32
    } else {
        FRAME_MS
    }
}

pub(crate) fn density() -> f32 {
    DENSITY.load(Ordering::Relaxed) as f32 / 100.
}

pub(crate) fn snow_density(code: u32, mm: f64) -> f32 {
    let base = match code {
        71 | 77 | 85 => 0.68,
        75 | 86 => 1.32,
        _ => 0.94,
    };
    base + 0.18 * (mm as f32).clamp(0., 1.)
}

pub(crate) fn ambient(day: bool, dusk: f32) -> f32 {
    (if day { 1. } else { 0.76 }) + 0.09 * dusk.clamp(0., 1.)
}

// A single broad pulse on the local cloud and rim. No extra timers or screen overlay.
pub(super) fn pulse(seconds: f64) -> f32 {
    let t = ((seconds + 7.).rem_euclid(19.) as f32 - 0.52) / 0.52;
    (1. - t * t).max(0.).powi(3)
}

pub(crate) fn lightning() -> f32 {
    pulse(clock_ms() as f64 / 1000.)
}

pub(super) fn rain_spacing(mm: f64) -> u8 {
    if mm < 0.15 {
        31
    } else if mm < 0.75 {
        24
    } else if mm < 2. {
        20
    } else {
        17
    }
}

pub(super) fn effect(mode: &str, code: Option<u32>) -> u8 {
    match mode {
        "rain" => 1,
        "snow" => 2,
        "weather" => match code.map(crate::widget_data::describe) {
            Some((_, 4 | 6)) => 1,
            Some((_, 5)) => 2,
            _ => 0,
        },
        _ => 0,
    }
}

pub(super) fn hash(v: u32) -> f32 {
    let v = (v ^ (v >> 16)).wrapping_mul(0x7feb352d);
    let v = (v ^ (v >> 15)).wrapping_mul(0x846ca68b);
    ((v ^ (v >> 16)) >> 8) as f32 / 16777216.
}

pub(super) fn rain_lane(lane: i32, seed: u32, seconds: f64) -> (u32, f32, f64, f32) {
    let key = (lane as u32).wrapping_mul(31337) ^ seed;
    let depth = hash(key);
    let period = 0.56 + 0.49 * hash(key ^ 11);
    let time = seconds / period as f64 + hash(key ^ 23) as f64;
    (key, period, time, 170. + depth * 145.)
}

// Two smooth movements separated by a short contact-line pause.
pub(crate) fn bead_travel(run: f32) -> f32 {
    let slip = |a: f32| {
        let t = a.clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    0.27 * slip(run / 0.38) + 0.73 * slip((run - 0.43) / 0.57)
}

impl Snow {
    fn rand(&mut self) -> f32 {
        // xorshift64*: plenty for snow
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }

    pub(super) fn new_flake(&mut self, anywhere: bool) -> Flake {
        let wd = self.w as f32 / self.s;
        let r = 0.82 + self.rand().powf(1.4) * 1.85;
        Flake {
            x: self.rand() * wd,
            y: if anywhere { self.rand() * (BAR + FADE) } else { -r - self.rand() * 10.0 },
            r,
            // bigger flakes are nearer, so they fall a little faster
            speed: 6.0 + r * r * 3.9 + self.rand() * 4.0,
            sway: 2.0 + self.rand() * 5.0,
            phase: self.rand() * std::f32::consts::TAU,
            alpha: 0.55 + self.rand() * 0.4,
        }
    }
}

#[test]
fn precipitation_throttle_recovers() {
    assert_eq!([0, 11999, 12000, 45000, 120000, 1].map(interval), [16, 16, 32, 50, 80, 16]);
}

#[test]
fn follows_weather_or_manual_override() {
    assert_eq!([0., 0.3, 1., 4.].map(rain_spacing), [31, 24, 20, 17]);
    for c in [0, 2, 3, 45, 48] {
        assert_eq!(effect("weather", Some(c)), 0);
    }
    for c in [51, 61, 65, 80, 95] {
        assert_eq!(effect("weather", Some(c)), 1);
    }
    for c in [71, 75, 85, 86] {
        assert_eq!(effect("weather", Some(c)), 2);
    }
    assert_eq!(effect("weather", None), 0);
    assert_eq!(effect("rain", None), 1);
    assert_eq!(effect("snow", Some(65)), 2);
    assert_eq!(effect("off", Some(71)), 0);
}

#[test]
fn beads_never_flow_backwards() {
    assert_eq!(bead_travel(0.), 0.);
    assert_eq!(bead_travel(1.), 1.);
    for i in 1..=1000 {
        assert!(bead_travel(i as f32 / 1000.) >= bead_travel((i - 1) as f32 / 1000.));
    }
}

/// Flakes stay inside the strip and come back from the top once they fade out at the bottom.
#[test]
fn flakes_recycle() {
    let mut s = Snow {
        hwnd: HWND::default(),
        surface: None,
        w: 2560,
        s: 1.25,
        flakes: Vec::new(),
        rng: 12345,
        last: Instant::now(),
        born: Instant::now(),
        running: false,
    };
    for _ in 0..200 {
        let f = s.new_flake(true);
        assert!(f.y >= 0.0 && f.y <= BAR + FADE);
        assert!(f.x >= 0.0 && f.x <= 2560.0 / 1.25);
        let g = s.new_flake(false);
        assert!(g.y < 0.0);
    }
}
