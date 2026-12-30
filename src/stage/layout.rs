//! 侧栏几何、命中检测和滚动动力学。保持每个 HWND 的位置、速度和透明度连续。
use super::{contains, height, inset, rect, width, Axis, Id, Rail, LIMIT};
use std::time::Instant;
use windows::Win32::Foundation::{POINT, RECT};

// Distance is in rows, clamped to [0, 2.5] by slot. Keep the original
// landing sizes, with a smooth turn at the center and a flat slope at the edge.
pub(super) fn arc_zoom(v: f32) -> f32 {
    let smooth = |x: f32| x * x * (3. - 2. * x);
    if v <= 2. {
        1. - 0.49 * smooth(v * 0.5)
    } else {
        0.51 + (0.46 - 0.51) * smooth((v - 2.) * 2.)
    }
}

#[derive(Default)]
pub(super) struct Scroll {
    pub(super) at: f32,
    pub(super) goal: f32,
    pub(super) velocity: f32,
}
impl Scroll {
    pub(super) fn wheel(&mut self, delta: i16, count: usize) {
        self.goal = (self.goal - delta as f32 / 120.).clamp(0., count.saturating_sub(1) as f32);
    }
    pub(super) fn step(&mut self, dt: f32, snap: bool) -> bool {
        let x = self.at - self.goal;
        let j = self.velocity + 19. * x;
        let d = (-19. * dt).exp();
        self.at = self.goal + (x + j * dt) * d;
        self.velocity = (self.velocity - 19. * j * dt) * d;
        if snap || ((self.at - self.goal).abs() < 0.002 && self.velocity.abs() < 0.05) {
            self.at = self.goal;
            self.velocity = 0.;
            false
        } else {
            true
        }
    }
}

#[derive(Default)]
pub(super) struct Spring {
    pub(super) v: f32,
    pub(super) speed: f32,
}
impl Spring {
    pub(super) fn step_spread(&mut self, expanded: bool, dt: f32, snap: bool) -> bool {
        // Store velocity in real seconds across changes of direction.
        self.advance(expanded, dt, snap, if expanded { 0.88 } else { 0.79 })
    }
    pub(super) fn step(&mut self, on: bool, dt: f32, snap: bool) -> bool {
        self.advance(on, dt, snap, 1.)
    }
    fn advance(&mut self, on: bool, dt: f32, snap: bool, rate: f32) -> bool {
        let target = if on { 1. } else { 0. };
        let dx = self.v - target;
        let omega = 24. * rate;
        let j = self.speed + omega * dx;
        let a = (-omega * dt).exp();
        self.v = target + (dx + j * dt) * a;
        self.speed = (self.speed - omega * j * dt) * a;
        if snap || ((self.v - target).abs() < 0.003 && self.speed.abs() < 0.08 * rate) {
            self.v = target;
            self.speed = 0.;
            false
        } else {
            true
        }
    }
}

// Row coordinates are relative to the screen centre, so a count change
// doesn't move the surviving cards when the host is recentered.
#[derive(Clone, Copy, Default)]
pub(super) struct RowMotion {
    pub(super) ids: [Option<Id>; LIMIT],
    from: [Axis; LIMIT],
    pub(super) offset: [f32; LIMIT],
    pub(super) speed: [f32; LIMIT],
    pub(super) opacity: [f32; LIMIT],
    initial: [Axis; LIMIT],
    fade_speed: [f32; LIMIT],
    delay: [f32; LIMIT],
    pub(super) start: Option<Instant>,
}
impl RowMotion {
    pub(super) fn only_paging(&self, ids: &[Option<Id>; LIMIT], old: usize, new: usize) -> bool {
        // A moving five-card viewport is not a change in window order.
        self.start.is_none() && self.same_order(ids, old, new)
    }
    pub(super) fn same_order(&self, ids: &[Option<Id>; LIMIT], old: usize, new: usize) -> bool {
        let n = old.abs_diff(new).min(LIMIT);
        if n == 0 || self.ids[LIMIT - 1].is_none() || ids[LIMIT - 1].is_none() {
            return false;
        }
        let (earlier, later) = if old < new { (&self.ids, ids) } else { (ids, &self.ids) };
        earlier[n..] == later[..LIMIT - n]
    }
    pub(super) fn remap_hover(&self, ids: &[Option<Id>; LIMIT], lift: &mut [Spring; LIMIT]) {
        // During arc paging the hover pose and velocity follow the window.
        if ids == &self.ids {
            return;
        }
        let mut old = std::mem::take(lift);
        for (slot, id) in lift.iter_mut().zip(ids) {
            let Some(id) = id else {
                continue;
            };
            if let Some(j) = self.ids.iter().position(|v| *v == Some(*id)) {
                *slot = std::mem::take(&mut old[j]);
            }
        }
    }
    // Reindex a live reflow on a viewport move. Its origin time, tangents
    // and per-window delay stay fixed. Newly visible edges have no history.
    pub(super) fn reframe(&mut self, ids: [Option<Id>; LIMIT], lift: &mut [Spring; LIMIT]) {
        self.remap_hover(&ids, lift);
        let old = *self;
        *self =
            Self { ids, start: old.start, initial: [Axis::at(1.); LIMIT], opacity: [1.; LIMIT], ..Default::default() };
        if old.start.is_none() {
            return;
        }
        for (i, id) in ids.iter().enumerate() {
            if let Some(j) = old.ids.iter().position(|v| v.is_some() && v == id) {
                self.from[i] = old.from[j];
                self.initial[i] = old.initial[j];
                self.delay[i] = old.delay[j];
            }
        }
    }
    pub(super) fn update(&mut self, ids: [Option<Id>; LIMIT], now: Instant, animate: bool, lift: &mut [Spring; LIMIT]) {
        let n = ids.iter().flatten().count();
        if self.ids[0].is_some() && self.ids != ids {
            self.remap_hover(&ids, lift);
        }
        if !animate || n == 0 || self.ids[0].is_none() {
            *self = Self { ids, opacity: [1.; LIMIT], ..Default::default() };
            return;
        }
        if ids != self.ids {
            let prev = *self;
            let shift = (n as f32 - prev.ids.iter().flatten().count() as f32) * 0.5;
            *self = Self { ids, start: Some(now), ..Default::default() };
            for i in 0..n {
                if let Some(j) = prev.ids.iter().position(|v| *v == ids[i]) {
                    self.from[i] = Axis { value: j as f32 - i as f32 + shift + prev.offset[j], speed: prev.speed[j] };
                    self.initial[i] = Axis { value: prev.opacity[j], speed: prev.fade_speed[j] };
                } else {
                    self.from[i] = Axis::at(if i == 0 { -0.18 } else { 0.18 });
                }
                // Store the stagger once. Slot numbers can change mid-flight.
                if self.from[i].speed == 0. && self.initial[i].speed == 0. {
                    self.delay[i] = if self.from[i].value < 0. { (n - 1 - i) as f32 } else { i as f32 } * 0.014;
                }
            }
        }
        let Some(start) = self.start else {
            return;
        };
        let elapsed = now.saturating_duration_since(start).as_secs_f32();
        let mut moving = false;
        for i in 0..n {
            let t = ((elapsed - self.delay[i]) / 0.285).clamp(0., 1.);
            let y = self.from[i].towards(0., 0.285, t, None);
            let a = self.initial[i].towards(1., 0.285, t, Some((0., 1.)));
            self.offset[i] = y.value;
            self.speed[i] = y.speed;
            self.opacity[i] = a.value;
            self.fade_speed[i] = a.speed;
            moving |= t < 1.;
        }
        if !moving {
            self.start = None;
        }
    }
}

impl Rail {
    pub(super) fn px(&self, v: f32) -> i32 {
        (self.scale * v).round() as i32
    }
    // Keep the large host and its DWM surfaces until the return actually settles.
    pub(super) fn arc(&self) -> bool {
        self.wide() && (self.expanded || self.spread.v > 0.)
    }
    pub(super) fn compact_width(&self) -> i32 {
        if self.wide() {
            self.px(221. * self.unit())
        } else {
            self.px(156.)
        }
    }
    pub(super) fn wide(&self) -> bool {
        width(self.screen) > height(self.screen)
    }
    pub(super) fn unit(&self) -> f32 {
        (height(self.screen) as f32 / self.scale / 980.).clamp(0.77, 1.24)
    }
    pub(super) fn arc_scale(&self) -> f32 {
        (height(self.screen) as f32 / 1080.).min(width(self.screen) as f32 / 1480.).min(1.55)
    }
    pub(super) fn arc_h(&self) -> i32 {
        // The arc scale is capped, but compact cards still grow with DPI.
        // Reserve the compact footprint without resizing when a group closes.
        ((986. * self.arc_scale()).round() as i32).max(self.pitch() * self.compact_capacity())
    }
    pub(super) fn distance(&self, i: usize) -> f32 {
        self.page as f32 + i as f32 - self.scroll.at
    }
    pub(super) fn compact_capacity(&self) -> i32 {
        ((height(self.screen) - self.px(130.)) / self.pitch()).clamp(1, 4)
    }
    pub(super) fn compact_count(&self) -> usize {
        self.available().min(self.sidebar_capacity())
    }
    pub(super) fn sidebar_capacity(&self) -> usize {
        if self.wide() {
            self.compact_capacity() as usize
        } else {
            ((height(self.screen) - self.px(164.)) / self.pitch()).clamp(1, 4) as usize
        }
    }
    pub(super) fn pitch(&self) -> i32 {
        if self.wide() {
            self.px(150. * self.unit())
        } else {
            self.px(113.)
        }
    }
    pub(super) fn index_before_expand(&self, p: POINT) -> usize {
        self.hot.unwrap_or_else(|| ((p.y - self.area.top).max(0) / self.pitch()) as usize)
    }
    pub(super) fn row_reveal(&self, i: usize) -> f32 {
        if self.reveal.v == 1. {
            return 1.;
        }
        // Stagger against the continuous viewport, not the rounded page.
        // Keep the original delays at each end and outside the arc.
        let row = if self.arc() {
            let last = self.groups.len().saturating_sub(self.first + LIMIT) as f32;
            let origin = (self.scroll.at - 2.).clamp(0., last);
            ((self.page + i) as f32 - origin).clamp(0., (LIMIT - 1) as f32)
        } else {
            i as f32
        };
        (self.reveal.v * (1. + 0.07 * row) - 0.07 * row).clamp(0., 1.)
    }
    pub(super) fn card_visibility(&self, i: usize) -> f32 {
        let mut alpha = self.row_reveal(i) * self.rows.opacity[i];
        if self.arc() {
            let row = i + self.page;
            let d = self.distance(i);
            let end = ((2.5 - d.abs()) * 2.).clamp(0., 1.);
            // Fade a compact card out before its slot leaves the top of the
            // viewport. Reversing a fold samples exactly the same opacity.
            let start = if row >= self.compact_count() {
                0.
            } else if d < -2. && self.first + row + LIMIT < self.groups.len() {
                end
            } else {
                1.
            };
            alpha *= start + (end - start) * self.spread.v;
        }
        alpha
    }
    pub(super) fn index(&self, p: POINT) -> Option<usize> {
        if !contains(self.area, p) {
            return None;
        }
        let x = p.x - self.area.left;
        let y = p.y - self.area.top;
        // Icons are painted over the DWM previews. Reverse the actual draw
        // order and use the submitted badge opacity, even during a return.
        let local = POINT { x, y };
        if let Some(i) = (0..self.visible).rev().find_map(|i| {
            let (r, opacity) = self.badge_bounds[i]?;
            if !contains(r, local) {
                return None;
            }
            let id = self.rows.ids[i]?;
            let icon = self.icons.iter().find(|v| v.0 == id)?.1.as_ref()?;
            let pixel = icon.pixel((x - r.left) as u32, (y - r.top) as u32)?;
            (pixel.alpha() as f32 * opacity >= 255. * 0.15).then_some(i)
        }) {
            return Some(i);
        }
        (0..self.visible)
            .filter_map(|i| {
                let id = self.rows.ids[i]?;
                let r = self.slot(i);
                // The visible application badge accepts a reversal immediately,
                // even while the matching live surface is travelling back.
                let returning = self.flight.as_ref().is_some_and(|f| f.card_alpha(id) < 1.);
                if (self.card_visibility(i) < 0.15 && !(returning && self.reveal.v > 0.2))
                    || x < r.left - self.px(20.)
                    || x > r.right + self.px(5.)
                    || y < r.top - self.px(4.)
                    || y > r.bottom + self.px(18.)
                {
                    return None;
                }
                Some(((y - (r.top + r.bottom) / 2).abs(), i))
            })
            .min()
            .map(|(_, i)| i)
    }
    pub(super) fn slot(&self, i: usize) -> RECT {
        let z = self.lift[i].v;
        let at = self.row_reveal(i);
        if self.wide() {
            // Both hosts must agree on the same rounded compact rectangle.
            let unit = self.unit();
            let x0 = self.px((18. + 5. * z - (1. - at) * 210.) * unit);
            let w0 = self.px((165. + 17. * z) * unit);
            let h0 = self.px((112. + 13. * z) * unit);
            let pitch = self.pitch();
            let row = pitch as f32 * (i as f32 + self.rows.offset[i]);
            let pad = (pitch - h0) / 2;
            if !self.arc() {
                return rect(x0, row.round() as i32 + pad, w0, h0);
            }
            let k = self.arc_scale();
            let arc_h = self.arc_h();
            let d = self.distance(i);
            let v = d.abs().min(2.5);
            let f = arc_zoom(v);
            let w = (396. + 14. * z) * f * k;
            let h = (227. + 8. * z) * f * k;
            let center = arc_h as f32 * 0.5 + k * d.signum() * (244. * v - 24. * v * v + 90. * (v - 2.).max(0.));
            let left = (26. + 96. * (1. - (v * 0.5).powi(2)).max(0.) + 7. * z - (1. - at) * 554.) * k;
            let t = self.spread.v;
            // Center each host in screen coordinates before subtracting. Odd
            // host heights otherwise introduce another half-pixel at entry.
            let screen = height(self.screen);
            let compact_top = (screen - pitch * self.compact_count() as i32) / 2;
            let y0 = (compact_top - (screen - arc_h) / 2 + pitch * self.page as i32 + pad) as f32 + row;
            let mix = |a: f32, b: f32| (a + (b - a) * t).round() as i32;
            return rect(mix(x0 as f32, left), mix(y0, center - h * 0.5), mix(w0 as f32, w), mix(h0 as f32, h));
        }
        let w = 111. + z * 20.;
        rect(
            self.px(16. + 5. * z - (1. - at) * 96.),
            self.pitch() * i as i32 + self.px(16. - 6. * z),
            self.px(w),
            self.px(72. + 12. * z),
        )
    }
    pub(super) fn return_slot(&self) -> RECT {
        let k = if self.wide() { self.unit() } else { 1. };
        let h = self.px(if self.wide() { 112. * k } else { 72. });
        let center = height(self.screen) / 2 - self.pitch() * (self.compact_count().max(1) as i32 - 1) / 2;
        rect(
            inset(self.screen) + self.px(18. * k),
            center - h / 2,
            self.px(if self.wide() { 165. * k } else { 111. }),
            h,
        )
    }
}
