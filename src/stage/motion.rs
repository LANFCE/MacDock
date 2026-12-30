//! One time domain for thumbnail flights and rail reflow. No window actions,
//! timers or allocations. Velocities are per second, independent of refresh rate.
use super::{height, rect, width, RECT, TRAVEL};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct Axis {
    pub value: f32,
    pub speed: f32,
}

impl Axis {
    pub fn at(value: f32) -> Self {
        Self { value, speed: 0.0 }
    }

    // The incoming tangent decays smoothly to zero, including on a reversal.
    // Shorten just its lever arm near a physical limit (size or opacity);
    // never discard its initial velocity or shorten the flight.
    pub fn towards(self, to: f32, duration: f32, t: f32, bounds: Option<(f32, f32)>) -> Self {
        if t <= 0.0 {
            return self;
        }
        if t >= 1.0 {
            return Self::at(to);
        }
        let m = 1.0 - t;
        let k = t * t * (6.0 - 8.0 * t + 3.0 * t * t);
        let derivative = 12.0 * t * m * m;
        let delta = to - self.value;
        let tangent = self.speed * duration;
        let mut damping = 1.5_f32;
        if let Some((min, max)) = bounds {
            let room = if tangent < 0.0 { self.value - min } else { max - self.value };
            // t/(1 + a*t)^2 <= 1/(4*a). Also 1-k = (1-t)^3*(1+3*t).
            damping = damping.max(tangent.abs() / (4.0 * room.max(0.0001)));
        }
        let q = 1.0 / (1.0 + damping * t);
        let extra = tangent * t * m * m * m * q * q;
        let slope = tangent * m * m * q * q * ((1.0 - 4.0 * t) - 2.0 * damping * t * m * q);
        let value = self.value + delta * k + extra;
        Self { value: bounds.map_or(value, |(l, h)| value.clamp(l, h)), speed: (delta * derivative + slope) / duration }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub bounds: RECT,
    pub velocity: [f32; 4],
    pub alpha: Axis,
}

impl Pose {
    pub fn new(bounds: RECT) -> Self {
        Self { bounds, velocity: [0.0; 4], alpha: Axis::at(1.0) }
    }

    // Sample the on-screen panel, including rail expansion, hover and scrolling.
    // Repaints inside the same frame must not create an artificial velocity spike.
    pub fn observed(r: RECT, alpha: f32, prev: Option<(Self, f32)>) -> Self {
        let mut pose = Self::new(r);
        pose.alpha = Axis::at(alpha);
        let Some((last, dt)) = prev else {
            return pose;
        };
        if dt > 0.08 {
            return pose;
        }
        if dt < 0.001 {
            pose.velocity = last.velocity;
            pose.alpha.speed = last.alpha.speed;
            return pose;
        }
        let b = last.bounds;
        // Discontinuous page, DPI or work area changes are not physical speed.
        let d = [r.left - b.left, r.top - b.top, width(r) - width(b), height(r) - height(b)];
        if d.iter().any(|n| n.unsigned_abs() as f32 > 12000. * dt + 1.) {
            return pose;
        }
        pose.velocity = d.map(|px| px as f32 / dt);
        pose.alpha.speed = ((alpha - last.alpha.value) / dt).clamp(-28., 28.);
        pose
    }

    pub fn sample(self, dest: RECT, t: f32, leaving: bool) -> Self {
        let mut velocity = [0.0; 4];
        let mut axis = |i: usize, a: i32, b: i32| {
            let origin = Axis { value: a as f32, speed: self.velocity[i] };
            let at = origin.towards(b as f32, TRAVEL, t, (i >= 2).then_some((1.0, f32::MAX)));
            velocity[i] = at.speed;
            at.value.round() as i32
        };
        let a = self.bounds;
        let bounds = rect(
            axis(0, a.left, dest.left),
            axis(1, a.top, dest.top),
            axis(2, width(a), width(dest)),
            axis(3, height(a), height(dest)),
        );
        // An untouched outgoing surface stays solid until it meets its card.
        // A partially faded one continues from its actual opacity and rate.
        let alpha = if leaving && self.alpha == Axis::at(1.0) {
            self.alpha.towards(0.0, TRAVEL * 0.32, (t - 0.68) / 0.32, Some((0.0, 1.0)))
        } else {
            self.alpha.towards(if leaving { 0.0 } else { 1.0 }, TRAVEL, t, Some((0.0, 1.0)))
        };
        Self { bounds, velocity, alpha }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_rendered_velocity_size_and_alpha_on_reversal() {
        let full = rect(-1610, -250, 1540, 978);
        let side = rect(-1900, 280, 166, 106);
        let p = Pose::new(full).sample(side, 0.775, true);
        assert!(p.alpha.speed < 0.0 && p.velocity[2] < 0.0);
        assert_eq!(p.sample(full, 0.0, false), p);
        let n = p.sample(full, 0.00001, false);
        assert!((p.velocity[2] - n.velocity[2]).abs() < 0.9);
        assert!((p.alpha.speed - n.alpha.speed).abs() < 0.02);
        assert_eq!(p.sample(full, 1.0, false), Pose::new(full));
    }

    #[test]
    fn moving_rail_takeoff_preserves_the_last_sample() {
        let start = rect(27, 112, 170, 116);
        let end = rect(25, 105, 176, 120);
        let first = Pose::observed(start, 0.5, None);
        let p = Pose::observed(end, 0.625, Some((first, 0.01)));
        assert_eq!(p.velocity, [-200., -700., 600., 400.]);
        assert_eq!(p.alpha, Axis { value: 0.625, speed: 12.5 });
        assert_eq!(p.sample(rect(233, 12, 950, 760), 0., false), p);
        assert_eq!(Pose::observed(end, 0.625, Some((p, 0.0001))), p);
        assert_eq!(Pose::observed(end, 1., Some((p, 0.25))), Pose::new(end));
    }

    #[test]
    fn continuous_redirection_at_fast_and_slow_refresh() {
        let mut reference = None;
        for hz in [60, 120, 144, 240] {
            let big = rect(-2550, -100, 2500, 1395);
            let small = rect(-2510, 470, 148, 80);
            let mut p = Pose::new(big);
            let mut high = 0.0_f32;
            for turn in 0..10_000 {
                let leaving = turn % 2 == 0;
                let dest = if leaving { small } else { big };
                assert_eq!(p.sample(dest, 0., leaving), p);
                let seconds = (1 + turn % 17) as f32 / hz as f32;
                p = p.sample(dest, seconds / TRAVEL, leaving);
                assert!(width(p.bounds) > 0 && height(p.bounds) > 0);
                assert!((0.0..=1.0).contains(&p.alpha.value));
                assert!(p.velocity.iter().all(|x| x.is_finite() && x.abs() < 40_000.));
                high = high.max(p.velocity[2].abs());
            }
            assert_eq!(p.sample(big, 1., false), Pose::new(big));
            // Sample the same 125 ms pose, with a jittery series of intermediate draws.
            let origin = Pose::new(big);
            for frame in 1..hz / 8 {
                let _ = origin.sample(small, frame as f32 / (hz as f32 * TRAVEL), true);
            }
            let same = origin.sample(small, 0.125 / TRAVEL, true);
            assert_eq!(*reference.get_or_insert(same), same);
            println!("{hz}Hz 10000 retargets, peak width speed {high:.1}px/s");
        }
    }
}
