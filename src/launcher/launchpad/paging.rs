//! 翻页、触控板惯性与键盘选中项。一律从 Launchpad 的同一组状态推进。

use super::{Launchpad, PER_PAGE};

/// Wheel units of touchpad scrolling that move one whole page.
const SWIPE_UNITS: f32 = 700.0;
/// No touchpad input for this long means the fingers have lifted.
const SWIPE_END_MS: u128 = 90;

pub(super) struct Swipe {
    /// the page the swipe began on
    start: usize,
    /// where the fingers alone would put the pages, before the edges hold them back
    raw: f32,
    pub(super) at: std::time::Instant,
    /// pages per second, for a flick
    vel: f32,
}

impl Launchpad {
    /// Show page `p`, sliding over from the one shown now.
    pub(super) fn go(&mut self, p: usize) {
        let p = p.min(self.pages() - 1);
        if p == self.page {
            return;
        }
        self.page = p;
        if self.motion {
            self.last_tick = None;
        } else {
            self.pos = p as f32;
            self.page_velocity = 0.;
        }
    }

    /// Touchpad scroll (`d` in wheel units, positive = towards the next page): the pages follow it.
    pub(super) fn swipe_by(&mut self, d: f32) {
        let last = (self.pages() - 1) as f32;
        let now = std::time::Instant::now();
        let fresh = self.swipe.is_none();
        let sw = self.swipe.get_or_insert(Swipe { start: self.page, raw: self.pos, at: now, vel: 0.0 });
        let dt = (now - sw.at).as_secs_f32().max(0.004);
        sw.at = now;
        let step = d / SWIPE_UNITS;
        if !fresh {
            // pages per second, smoothed; the first step has no time before it to measure against
            if step * sw.vel < 0.0 {
                sw.vel = 0.0;
            }
            let alpha = 1.0 - (-dt / 0.036).exp();
            sw.vel += (step / dt - sw.vel) * alpha;
        }
        // one page per swipe, as on macOS: the fingers can pull up to the neighbour and no further
        let lo = (sw.start as f32 - 1.0).max(0.0);
        let hi = (sw.start as f32 + 1.0).min(last);
        sw.raw = (sw.raw + step).clamp(lo - 0.5, hi + 0.5);
        // past the first or last page it gives a little, like a rubber band
        let over = if sw.raw < lo {
            sw.raw - lo
        } else if sw.raw > hi {
            sw.raw - hi
        } else {
            0.0
        };
        // Continuous resistance, with unit slope as the fingers cross the edge.
        self.pos = sw.raw.clamp(lo, hi) + over / (1.0 + 4.8 * over.abs());
        self.last_tick = None;
    }

    /// The fingers stopped: settle on the page they pulled to, or the next one if they flicked.
    fn release(&mut self) {
        let Some(sw) = self.swipe.take() else { return };
        let last = self.pages() as i32 - 1;
        let moved = self.pos - sw.start as f32;
        // A reversal cancels a drag before it can accidentally turn the opposite page.
        let projected = moved + (sw.vel * 0.075).clamp(-0.18, 0.18);
        let dir = if projected > 0.12 && moved > 0.025 {
            1
        } else if projected < -0.12 && moved < -0.025 {
            -1
        } else {
            0
        };
        let p = (sw.start as i32 + dir).clamp(0, last) as usize;
        if p != self.page {
            self.sel = p * PER_PAGE;
        }
        self.page = p;
        // Preserve release velocity only toward the destination and bound
        // it by the critical damping envelope to avoid crossing a page.
        let distance = p as f32 - self.pos;
        self.page_velocity =
            (distance.signum() * (sw.vel * distance.signum()).clamp(0., (distance.abs() * 30.).min(7.))) as f64;
    }

    pub(super) fn turn(&mut self, d: i32) {
        let p = (self.page as i32 + d).clamp(0, self.pages() as i32 - 1) as usize;
        if p != self.page {
            self.go(p);
            self.sel = p * PER_PAGE;
        }
    }

    pub(super) fn move_sel(&mut self, d: i32) {
        if self.shown.is_empty() {
            return;
        }
        let s = (self.sel as i32 + d).clamp(0, self.shown.len() as i32 - 1) as usize;
        self.sel = s;
        self.go(s / PER_PAGE);
    }

    pub(super) fn tick_pages(&mut self, now: std::time::Instant) {
        // a touchpad sends nothing when the fingers lift, so a short silence ends the swipe
        if self.swipe.as_ref().is_some_and(|s| s.at.elapsed().as_millis() > SWIPE_END_MS) {
            self.release();
        }
        if self.swipe.is_some() {
            return;
        }
        let target = self.page as f32;
        if (self.pos - target).abs() <= 0.0005 {
            self.pos = target;
            self.page_velocity = 0.;
            self.last_tick = Some(now);
            return;
        }
        let dt = self.last_tick.map_or(0.016, |t| (now - t).as_secs_f32()).min(0.05);
        self.last_tick = Some(now);
        let dt = dt as f64;
        self.pos =
            crate::gfx::glide(self.pos as f64, target as f64, &mut self.page_velocity, (dt, 30., (-dt * 30.).exp()))
                as f32;
    }
}
