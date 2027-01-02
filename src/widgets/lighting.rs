//! 桌面组件指针折射光效、磨砂玻璃材质重建与天气雨雪动画。

use std::f32::consts::PI;

use tiny_skia::{
    BlendMode, FillRule, GradientStop, LinearGradient, Paint, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::paint::{col, paint, WHITE};
use super::{Widgets, EDITING, RADIUS, REDUCED, TIMER_SKY};
use crate::gfx::{self, Surface};
use crate::platform::capture::owns_capture;

// A layered card also lets the sharp desktop show through. Keep enough of
// the filtered image, especially on dark wallpapers. Leave Clear unchanged.
pub(crate) const FROST_RADIUS: f32 = 26.;
fn glass_opacity(luma: u32, frost: bool) -> u32 {
    let (floor, ceiling) = if frost { (203, 249) } else { (112, 204) };
    floor + (luma.saturating_sub(46) * 2).min(ceiling - floor)
}

#[test]
fn frosted_filters_more_detail_without_dimming_the_card() {
    for luma in 0u32..=255 {
        let clear = 112 + (luma.saturating_sub(46) * 2).min(92);
        assert_eq!(glass_opacity(luma, false), clear);
        assert!(glass_opacity(luma, true) > clear && glass_opacity(luma, true) < 255);
    }
    let contrast = |radius| {
        let mut tile = Pixmap::new(360, 144).unwrap();
        for (i, p) in tile.data_mut().chunks_exact_mut(4).enumerate() {
            let v = if (i % 360) / 24 % 2 == 0 { 42 } else { 221 };
            p.copy_from_slice(&[v, v, v, 255]);
        }
        gfx::blur(&mut tile, radius);
        let scan = &tile.data()[4 * (72 * 360 + 60)..4 * (72 * 360 + 300)];
        let pixels = scan.chunks_exact(4).map(|p| p[0]);
        let mean = pixels.clone().map(u32::from).sum::<u32>() / 240;
        assert!((116..=139).contains(&mean), "mean {mean}");
        pixels.clone().max().unwrap() - pixels.min().unwrap()
    };
    let before = contrast(8.);
    let after = contrast(FROST_RADIUS);
    assert!(after < before, "contrast {before} -> {after}");
}

pub(super) const TIMER_LIGHT: usize = 6;
pub(super) const WM_LEAVE_CARD: u32 = 0x02A3;

// Rounded dielectric edge. The slope falls smoothly to zero at the
// inside of the bevel. Store distance in DIPs and reflected energy.
fn edge_optics(depth: f32) -> (f32, f32) {
    if depth >= 12. {
        return (0., 0.);
    }
    static TABLE: std::sync::OnceLock<[(f32, f32); 97]> = std::sync::OnceLock::new();
    let lut = TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let slope = (1. - i as f32 / 96.).powi(2);
            let sin_i = 0.962 * slope;
            let cos_i = (1. - sin_i * sin_i).sqrt();
            let sin_t = sin_i / 1.46;
            let cos_t = (1. - sin_t * sin_t).sqrt();
            let tangent = (sin_i * cos_t - cos_i * sin_t) / (cos_i * cos_t + sin_i * sin_t);
            let reflection = 0.035 + 0.965 * (1. - cos_i).powi(5);
            (13. * tangent, reflection * slope)
        })
    });
    let p = depth.max(0.) * 8.;
    let i = (p as usize).min(95);
    let t = p - i as f32;
    let (a, b) = lut[i];
    let (c, d) = lut[i + 1];
    (a + (c - a) * t, b + (d - b) * t)
}

#[test]
fn curved_bevel_joins_the_flat_glass() {
    let mut prev = 20.;
    for i in 0..=1200 {
        let (distance, reflection) = edge_optics(i as f32 / 100.);
        assert!(distance <= prev && distance >= 0.);
        assert!((0.0..0.3).contains(&reflection));
        prev = distance;
    }
    assert_eq!(edge_optics(12.), (0., 0.));
}

pub(super) struct Light {
    pub(super) point: (f32, f32),
    pub(super) target: (f32, f32),
    pub(super) power: f32,
    pub(super) leaving: bool,
    pub(super) ticking: bool,
    pub(super) last: std::time::Instant,
    pub(super) foreground: Option<Pixmap>,
}

impl Light {
    pub(super) fn new(point: (f32, f32)) -> Self {
        Self {
            point,
            target: point,
            power: 0.,
            leaving: false,
            ticking: false,
            last: std::time::Instant::now(),
            foreground: None,
        }
    }

    // Integrate in wall time. Reversals start at the current highlight.
    pub(super) fn advance(&mut self, dt: f32) -> bool {
        let k = 1. - (-dt * 31.).exp();
        let goal = if self.leaving { 0. } else { 1. };
        self.power += (goal - self.power) * k;
        self.point.0 += (self.target.0 - self.point.0) * k;
        self.point.1 += (self.target.1 - self.point.1) * k;
        if (self.power - goal).abs() < 0.008
            && (self.leaving || (self.target.0 - self.point.0).abs() + (self.target.1 - self.point.1).abs() < 0.35)
        {
            self.point = self.target;
            self.power = goal;
            return false;
        }
        true
    }

    // Only the cached plate is refracted. The card's contents are composited
    // afterwards, so even single-pixel glyphs stay fixed under the pointer.
    pub(super) fn paint(&self, dst: &mut [u8], plate: &Pixmap, rect: (f32, f32, f32, f32), u: f32) {
        let (x, y, w, h) = rect;
        let (cx, cy) = self.point;
        let src = plate.data();
        let stride = plate.width() as usize;
        let rows = plate.height() as usize;
        if dst.len() != src.len() {
            return;
        }
        dst.copy_from_slice(src);
        let strength = gfx::material()[4] as f32 / 50.;
        if self.power > 0. && strength > 0. {
            let radius = 104. * u;
            let inv = 1. / (radius * radius);
            let r = RADIUS * u;
            let start = (cx - radius).max(x).floor().max(0.) as usize;
            let end = ((cx + radius).min(x + w).ceil() as usize).min(stride);
            for j in (cy - radius).max(y).floor().max(0.) as usize..((cy + radius).min(y + h).ceil() as usize).min(rows)
            {
                let py = j as f32 + 0.5;
                let dy = py - cy;
                let qy = py - py.clamp(y + r, y + h - r);
                for i in start..end {
                    let px = i as f32 + 0.5;
                    let dx = px - cx;
                    let fall = 1. - (dx * dx + dy * dy) * inv;
                    if fall <= 0. {
                        continue;
                    }
                    let qx = px - px.clamp(x + r, x + w - r);
                    let len = (qx * qx + qy * qy).sqrt();
                    if len > r {
                        continue;
                    }
                    let offset = (j * stride + i) * 4;
                    let depth = (r - len) / u;
                    let bevel = (1. - depth / 13.).max(0.);
                    let t = (fall * fall * self.power * strength).min(1.);
                    let (nx, ny) = (qx / len.max(1.), qy / len.max(1.));
                    // Light entering the curved edge bends further than light
                    // through the flat centre. Fade the displacement at the lip.
                    let (travel, fresnel) = edge_optics(depth);
                    // Anchor the lip so the pointer cannot drag the card silhouette.
                    let bend = t * travel * u * 0.87 * (depth / 2.8).min(1.);
                    let shift = t * 0.105 * (depth / 9.).min(1.);
                    let sx = (i as f32 - dx * shift - nx * bend).clamp(0., (stride - 1) as f32);
                    let sy = (j as f32 - dy * shift - ny * bend).clamp(0., (rows - 1) as f32);
                    let (xi, yi) = (sx as usize, sy as usize);
                    let (fx, fy) = (sx - xi as f32, sy - yi as f32);
                    let a = (yi * stride + xi) * 4;
                    let b = a + if xi + 1 < stride { 4 } else { 0 };
                    let step = if yi + 1 < rows { stride * 4 } else { 0 };
                    let glint = (1. - (depth - 1.1).abs() / 2.4).max(0.);
                    let align = ((nx * dx + ny * dy) / (44. * u)).clamp(0., 1.);
                    let shine = t * (0.044 + glint * glint * (0.18 + 0.33 * align) + 0.062 * bevel + fresnel * align);
                    let focus = (1. - (depth - 2.1).abs() / 1.9).max(0.).powi(2) * align * t;
                    // Warp coverage and colour together so a transparent rim
                    // never picks up a dark fringe from a neighbouring sample.
                    for c in 0..4 {
                        let top = src[a + c] as f32 * (1. - fx) + src[b + c] as f32 * fx;
                        let bot = src[a + step + c] as f32 * (1. - fx) + src[b + step + c] as f32 * fx;
                        let v = top + (bot - top) * fy;
                        let v = src[offset + c] as f32 * 0.32 + v * 0.68;
                        let glint = shine + focus * [0.12, 0.082, 0.052, 0.12][c];
                        dst[offset + c] = (v + (255. - v) * glint.min(1.)).round() as u8;
                    }
                }
            }
        }
        if let Some(fg) = &self.foreground {
            gfx::over_sparse(dst, fg.data());
        }
    }
}

// A drop's cycle is evaluated from elapsed time, never from a frame count.
// No particle pool, catch-up after sleep, or allocation on the animation path.
pub(super) fn rain_noise(mut v: u32) -> f32 {
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb352d);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846ca68b);
    ((v ^ (v >> 16)) >> 8) as f32 / 16777216.
}

pub(super) fn rain_strength(code: u32, mm: f64) -> f32 {
    let baseline: f32 = match code {
        51..=57 => 0.08,
        61 | 66 | 80 => 0.25,
        63 | 81 => 0.55,
        65 | 82 => 0.87,
        95..=99 => 0.7,
        _ => 0.22,
    };
    baseline.max((mm.max(0.) as f32 / 5.).sqrt().min(1.))
}

pub(super) fn sky_period(pic: u8, visible: bool) -> u32 {
    if !visible {
        300
    } else {
        match pic {
            4 | 5 | 6 => 22,
            _ => 160,
        }
    }
}

// All coordinates in this pass are local to the card, in DIPs.
pub(super) fn card_rain(
    pm: &mut tiny_skia::PixmapMut,
    rect: (f32, f32, f32, f32),
    u: f32,
    seconds: f64,
    wind: f32,
    strength: f32,
) {
    let (left, top, pw, ph) = rect;
    let (w, h) = (pw / u, ph / u);
    let stride = pm.width() as usize;
    let rows = pm.height() as usize;
    let pixels = pm.data_mut();
    let breeze = wind * 0.21 + (seconds * 0.93).sin() as f32 * 0.019 + (seconds * 2.13).sin() as f32 * 0.009;
    // A tapered exposure with a soft luminous head. Far droplets are
    // defocused and dimmer. The existing glyph coverage protects white type.
    let mut streak = |x: f32, y: f32, slant: f32, length: f32, radius: f32, opacity: f32, lip: f32| {
        let cy = top + y * u;
        let cx = left + x * u;
        let len = (length * u).max(0.5);
        let rad = radius * u + 0.5;
        let bottom = (top + lip * u).min(cy + rad);
        let start = (cy - len - rad).max(top) as usize;
        for j in start..(bottom.ceil() as usize).min(rows) {
            let py = j as f32 + 0.5;
            let dy = cy - py;
            let tail = (dy / len).clamp(0., 1.);
            let mid = cx - dy * slant;
            let local_y = (py - top) / u;
            let edge = (RADIUS - local_y.min(h - local_y)).max(0.);
            let inset = if edge > 0. { RADIUS - (RADIUS * RADIUS - edge * edge).max(0.).sqrt() } else { 0. };
            let fade = ((local_y - 1.) / 13.).clamp(0., 1.);
            let power = opacity * fade * (1. - tail).powi(2);
            if power < 0.8 {
                continue;
            }
            for i in (mid - rad).max(left + inset * u) as usize
                ..((mid + rad).min(left + pw - inset * u).ceil() as usize).min(stride)
            {
                let dx = (i as f32 + 0.5 - mid) / rad;
                let coverage = (1. - dx * dx - (dy.min(0.) / rad).powi(2)).max(0.);
                let off = (j * stride + i) * 4;
                let p = &mut pixels[off..off + 4];
                let a = power * coverage * coverage * (1. - p[1] as f32 / 255.);
                if a < 1. {
                    continue;
                }
                for (v, light) in p.iter_mut().zip([255., 239., 214., 255.]) {
                    *v = (*v as f32 + (light - *v as f32) * (a / 255.)).round() as u8;
                }
            }
        }
    };
    let count = ((w / 164.) * (h / 164.).sqrt() * (20. + strength * 34.)).round().min(136.) as u32;
    for lane in 0..count {
        let seed = (lane + 1).wrapping_mul(0x9e3779b9);
        let z = rain_noise(seed).powi(2);
        let speed = (142. + 258. * z) * (0.94 + 0.24 * strength);
        let flight = (h + 20.) / speed;
        let period = flight + 0.18 + rain_noise(seed ^ 31) * 0.41;
        let clock = seconds / period as f64 + rain_noise(seed ^ 17) as f64;
        let key = seed ^ (clock.floor() as u32).wrapping_mul(0x85ebca6b);
        let age = clock.fract() as f32 * period;
        let impact_x = 7. + (w - 14.) * rain_noise(key ^ 83);
        let corner = (RADIUS - impact_x.min(w - impact_x)).max(0.);
        let lip = h - 3. - (RADIUS - (RADIUS * RADIUS - corner * corner).sqrt());
        let slope = breeze * (0.82 + 0.35 * z) + (rain_noise(key ^ 44) - 0.5) * 0.022;
        let dt = age - (lip + 10.) / speed;
        let alpha = (32. + 117. * z) * (0.72 + 0.28 * rain_noise(key ^ 76));
        if dt < 0. {
            let y = lip + speed * dt;
            let x = impact_x + slope * (y - lip);
            let length = speed * (0.035 + 0.022 * z);
            streak(x, y, slope, length, 0.42 + 0.29 * z + 0.48 * (1. - z).powi(4), alpha, lip);
            if z > 0.65 {
                streak(x, y, slope, length * 0.85, 1.35, alpha * 0.13, lip);
            }
        } else if dt < 0.19 && z > 0.36 {
            // The impact shares its exact position and clock with the streak.
            // Secondary droplets rise, decelerate and fall back onto the bevel.
            let t = dt / 0.19;
            streak(impact_x, lip - 0.4, 0., 1.3, 1.4 + t, alpha * (1. - t).powi(3), lip);
            for side in [-1., 1.] {
                let k = key ^ if side < 0. { 24 } else { 109 };
                let impulse = 0.54 + 0.46 * rain_noise(k);
                let phase = (t / impulse).min(1.);
                let rise = 4. * phase * (1. - phase) * (1.4 + 3.3 * z) * impulse * impulse;
                let dx = phase * (2. + 7. * rain_noise(k ^ 61) + side * slope * 4.);
                streak(impact_x + side * dx, lip - rise, 0., 1.2, 0.57, alpha * (1. - phase), lip);
            }
        }
    }
    // A few drops adhere to the outer glass. A pinned bead grows first,
    // then slips down and leaves a tapering wet trace. Keep the text clear.
    let beads = (4. + strength * 5.) as u32;
    for n in 0..beads {
        let seed = (n + 31).wrapping_mul(1566083941);
        let clock = seconds / (3.4 + 2.6 * rain_noise(seed) as f64) + rain_noise(seed ^ 8) as f64;
        let p = clock.fract() as f32;
        if p > 0.85 {
            continue;
        }
        let key = seed ^ (clock as u32).wrapping_mul(3571);
        let fade = (p * 7.).min(1.) * ((0.85 - p) * 7.).min(1.);
        let run = ((p - 0.36) / 0.49).max(0.);
        // Capillary pinning followed by two slips as the bead gains mass.
        let slip = |a: f32| {
            let t = a.clamp(0., 1.);
            t * t * (3. - 2. * t)
        };
        let join = slip((run - 0.29) / 0.16);
        let slide = crate::snow::bead_travel(run) * (17. + 35. * rain_noise(key ^ 72));
        let side = 6. + rain_noise(key ^ 48) * 8.;
        let x = if n % 2 == 0 { side } else { w - side };
        let y = 25. + (h - 105.) * rain_noise(key ^ 80) + slide;
        let rad = (0.7 + 1.12 * rain_noise(key ^ 12)) * (0.6 + 0.4 * fade) * (1. + 0.18 * join);
        let tail = (run * (10. + 12. * strength)).min(slide);
        let cy = top + y * u;
        let range = rad * u + 0.6;
        for j in (cy - range - tail * u) as usize..((cy + range * 1.25).ceil() as usize).min(rows) {
            let dy = (j as f32 + 0.5 - cy) / u;
            // Anchor the trail to the path already taken instead of moving it with the head.
            let cx = left + u * (x + 0.64 * (0.14 * (slide + dy.min(0.)) + side).sin());
            for i in (cx - range) as usize..((cx + range).ceil() as usize).min(stride) {
                let dx = (i as f32 + 0.5 - cx) / u;
                let (a, b) = (dx / rad, dy / (rad * 1.16));
                let d = (a * a + b * b).sqrt();
                let body = ((1. - d) * rad * u + 0.5).clamp(0., 1.);
                let trail =
                    if dy < 0. && tail > 0. { (1. + dy / tail).max(0.) * (1. - a.abs() * 1.7).max(0.) } else { 0. };
                let spec = (1. - ((a + 0.28).powi(2) + (b + 0.42).powi(2)) * 4.).max(0.);
                let glow = body * (0.66 * spec + 0.46 * (b - 0.15).max(0.)) + trail * 0.12;
                let dark = body * 0.31 * d;
                let off = (j * stride + i) * 4;
                let pixel = &mut pixels[off..off + 4];
                let alpha = pixel[3] as f32;
                for v in &mut pixel[..3] {
                    let col = *v as f32;
                    *v = (col + fade * ((alpha - col) * glow - col * dark)).clamp(0., alpha) as u8;
                }
            }
        }
    }
}

// Keep the wallpaper's hue in the shadows. The shoulder is monotonic,
// so a brighter patch of wallpaper never produces a darker card.
fn transmitted(bgr: [u8; 3], frost: bool) -> [u8; 3] {
    let l = (bgr[0] as f32 + 6. * bgr[1] as f32 + 3. * bgr[2] as f32) * 0.1;
    let (base, limit, sat) = if frost { (14., 121., 1.25) } else { (6., 145., 1.12) };
    let gain = limit / (limit + l);
    bgr.map(|v| (base + (l + (v as f32 - l) * sat) * gain).clamp(0., 255.) as u8)
}

#[test]
fn transmitted_light_keeps_color_and_text_contrast() {
    for frost in [true, false] {
        let mut prev = 0;
        for n in 0..=255 {
            let c = transmitted([n; 3], frost);
            assert!(c[0] >= prev && c[0] <= 100);
            assert_eq!(c, [c[0]; 3]);
            prev = c[0];
        }
        let [b, g, r] = transmitted([135, 89, 45], frost);
        assert!(b > g && g > r);
    }
}

impl Widgets {
    pub(super) fn stop_light(&mut self) {
        if self.light.take().is_none() {
            return;
        }
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_LIGHT);
        }
        if self.sky.is_none() && self.deck.len() < 2 {
            self.surface = None;
        }
    }

    pub(super) fn pointer_light(&mut self, point: Option<(f32, f32)>) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
        if self.paused
            || self.dragging
            || self.blend.is_some()
            || self.rects.is_empty()
            || REDUCED.with(|v| v.get())
            || EDITING.with(|v| v.get())
            || self.cfg.glass == "vivid"
        {
            return;
        }
        let point = point.filter(|&(x, y)| self.tile_at(x, y).is_some());
        if self.light.as_ref().is_some_and(|l| !l.leaving && point == Some(l.target)) {
            return;
        }
        if self.light.is_none() || (point.is_some() && self.light.as_ref().is_some_and(|l| l.leaving)) {
            let Some(p) = point else { return };
            let mut event = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            if unsafe { TrackMouseEvent(&mut event) }.is_err() {
                return;
            }
            if self.light.is_none() {
                self.light = Some(Light::new(p));
                self.shown.clear();
                self.render();
                if self.surface.is_none() || self.light.as_ref().is_none_or(|l| l.foreground.is_none()) {
                    self.stop_light();
                    return;
                }
            }
        }
        let Some(light) = self.light.as_mut() else { return };
        if let Some(p) = point {
            light.target = p;
        }
        light.leaving = point.is_none();
        if !light.ticking {
            light.last = std::time::Instant::now();
            light.ticking = unsafe { SetTimer(self.hwnd, TIMER_LIGHT, 16, None) != 0 };
            if !light.ticking {
                self.finish_light();
            }
        }
    }

    pub(super) fn finish_light(&mut self) {
        if let Some(light) = self.light.as_mut() {
            light.power = 0.;
        } else {
            return;
        }
        self.paint_light();
        self.stop_light();
    }

    pub(super) fn paint_light(&mut self) {
        if self.sky.is_some() {
            self.animate_sky(true);
            return;
        }
        if self.surface.is_none() {
            self.surface = Surface::new(self.size.0, self.size.1);
        }
        let u = self.u();
        let (Some(light), Some(sf), Some(plate), Some(&rect)) =
            (&self.light, &mut self.surface, &self.glass, self.rects.first())
        else {
            return;
        };
        if light.foreground.is_none() {
            return;
        }
        light.paint(sf.bytes(), plate, rect, u);
        sf.present(self.hwnd, self.pos.0, self.pos.1);
    }

    pub(super) fn light_tick(&mut self) {
        let Some(light) = self.light.as_mut().filter(|l| l.ticking) else { return };
        let now = std::time::Instant::now();
        let dt = now.duration_since(light.last).as_secs_f32();
        light.last = now;
        light.ticking = light.advance(dt);
        let finished = !light.ticking && light.leaving;
        if !light.ticking {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_LIGHT);
            }
        }
        self.paint_light();
        if finished {
            self.stop_light();
        }
    }

    /// Build the shadow and glass tile backings once.
    pub(super) fn build_glass(&mut self) {
        self.update_glass(false);
    }

    pub(super) fn update_glass(&mut self, wallpaper_only: bool) -> bool {
        use std::hash::{DefaultHasher, Hasher};
        let (n, m) = self.size;
        let Some(mut under) = gfx::widget_wallpaper(self.pos, n, m) else { return false };
        let mut hash = DefaultHasher::new();
        hash.write(under.data());
        let fingerprint = hash.finish();
        if wallpaper_only && self.glass.is_some() && self.wall_hash == fingerprint {
            return false;
        }
        let Some(mut pm) = Pixmap::new(n, m) else { return false };
        let u = self.u();
        let style = self.cfg.glass.as_str();

        // Tint the transmitted light before refraction. Applying the veil
        // after the lens also darkens the specular reflection.
        // 「液态玻璃」(ice) 与 Dock 栏同源；不透明度(0..100%) 控制轻度磨砂柔化与深色柔雾压暗，
        // 在保留边缘折射色散与亮边高光的同时让白色文字清晰易读。
        let frost = style == "frosted";
        let is_ice = style == "ice";
        let op = super::effective_glass_opacity(self.cfg.glass_opacity) as f32 / 100.0;
        if is_ice {
            if op > 0.01 {
                gfx::blur(&mut under, gfx::frost((op * 5.2).max(0.6) * u));
                let va = (op * 145.0).round().clamp(0.0, 150.0) as u32;
                for p in under.data_mut().chunks_exact_mut(4) {
                    p[0] = ((p[0] as u32 * (255 - va) + 26 * va) / 255) as u8;
                    p[1] = ((p[1] as u32 * (255 - va) + 21 * va) / 255) as u8;
                    p[2] = ((p[2] as u32 * (255 - va) + 20 * va) / 255) as u8;
                }
            }
        } else {
            let extra_blur = if style == "clear" { op * 8.0 } else { 0.0 };
            gfx::blur(
                &mut under,
                gfx::frost(
                    (match style {
                        "clear" => 4. + extra_blur,
                        "frosted" => FROST_RADIUS,
                        _ => 17.,
                    }) * u,
                ),
            );
            if frost || style == "clear" {
                let va = (op * 95.0).round().clamp(0.0, 100.0) as u32;
                for p in under.data_mut().chunks_exact_mut(4) {
                    // Re-normalize transparent samples at the blur boundary.
                    if frost && p[3] != 255 {
                        let a = p[3].max(1) as u32;
                        for ch in &mut p[..3] {
                            *ch = (*ch as u32 * 255 / a).min(255) as u8;
                        }
                    }
                    let mut rgb = transmitted([p[0], p[1], p[2]], frost);
                    if va > 0 {
                        rgb[0] = ((rgb[0] as u32 * (255 - va) + 24 * va) / 255) as u8;
                        rgb[1] = ((rgb[1] as u32 * (255 - va) + 20 * va) / 255) as u8;
                        rgb[2] = ((rgb[2] as u32 * (255 - va) + 19 * va) / 255) as u8;
                    }
                    p.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
                }
            }
        }
        let r = RADIUS * u;
        for (i, &(x, y, w, h)) in self.rects.iter().enumerate() {
            if let Some(path) = gfx::rrect(x, y + 4. * u, w, h, r) {
                if let Some((shadow, ox, oy)) = gfx::shadow(
                    &path,
                    16. * u,
                    (0, 0, 0, if is_ice { 64 } else if style == "clear" { 50 } else { 75 }),
                ) {
                    pm.draw_pixmap(
                        ox as i32,
                        oy as i32,
                        shadow.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        None,
                    );
                }
            }
            if is_ice {
                let Some((g, gx, gy)) =
                    gfx::ice_liquid_glass(&under, x, y, w, h, r, (0., 0.), (0., 0.), u, super::ice_refract())
                else {
                    return false;
                };
                pm.draw_pixmap(gx, gy, g.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                continue;
            }
            let Some((mut g, gx, gy)) = gfx::dock_glass(&under, x, y, w, h, r, 8. * u, (0., 0.), (0., 0.)) else {
                return false;
            };
            if !frost && style != "clear" {
                let (vc, va) = if style == "tinted" {
                    (Self::shade(self.cfg.tiles[i].color(), -0.53), 172u32)
                } else {
                    ((21, 22, 28), 210u32)
                };
                let tint = [vc.2, vc.1, vc.0];
                for p in g.data_mut().chunks_exact_mut(4) {
                    for c in 0..3 {
                        p[c] = ((p[c] as u32 * (255 - va) + tint[c] as u32 * va * p[3] as u32 / 255) / 255) as u8;
                    }
                }
            }
            if frost || style == "clear" {
                gfx::finish_dock(&mut g, y - gy as f32, h);
                // A narrow transmitted reflection of the wallpaper just outside
                // the card. Only walk the perimeter, once per wallpaper/layout.
                let stride = under.width() as usize;
                let src = under.data();
                let gw = g.width() as usize;
                let gh = g.height() as usize;
                let dest = g.data_mut();
                let band = 12. * u;
                let cut = (r + 1.).ceil() as usize;
                for j in 0..gh {
                    let span = if j < cut || j + cut >= gh { gw } else { cut.min(gw / 2) };
                    for a in 0..if span == gw { gw } else { 2 * span } {
                        let b = if a < span { a } else { gw - 1 - (a - span) };
                        let px = gx as f32 + b as f32 + 0.5;
                        let py = gy as f32 + j as f32 + 0.5;
                        let dx = px - px.clamp(x + r, x + w - r);
                        let dy = py - py.clamp(y + r, y + h - r);
                        let len = (dx * dx + dy * dy).sqrt();
                        let depth = r - len;
                        if depth < 0. || depth > band || len <= 0. {
                            continue;
                        }
                        let (nx, ny) = (dx / len, dy / len);
                        let (travel, fresnel) = edge_optics(depth / u);
                        let sx = (px - 0.5 + nx * travel * u).clamp(0., (stride - 1) as f32);
                        let sy = (py - 0.5 + ny * travel * u).clamp(0., (under.height() - 1) as f32);
                        let (ix, iy) = (sx as usize, sy as usize);
                        let (fx, fy) = (sx - ix as f32, sy - iy as f32);
                        let left = (iy * stride + ix) * 4;
                        let right = left + if ix + 1 < stride { 4 } else { 0 };
                        let row = if iy + 1 < under.height() as usize { stride * 4 } else { 0 };
                        let o = (j * gw + b) * 4;
                        let rim = (1. - depth / band).powi(2);
                        let glint = (nx * 0.58 + ny * 0.815).abs().powi(6);
                        let focus = (1. - (depth / u - 2.2).abs() / 2.1).max(0.).powi(2);
                        let shine = fresnel * (0.22 + glint * 0.78) + focus * glint * 0.13;
                        let alpha = dest[o + 3] as f32;
                        for c in 0..3 {
                            let top = src[left + c] as f32 * (1. - fx) + src[right + c] as f32 * fx;
                            let bot = src[left + row + c] as f32 * (1. - fx) + src[right + row + c] as f32 * fx;
                            let ray = (top + (bot - top) * fy) * alpha / 255.;
                            let v = dest[o + c] as f32;
                            let body = v + (ray - v) * 0.70 * rim;
                            dest[o + c] = (body + (alpha - body) * shine).round().min(alpha) as u8;
                        }
                    }
                }
            }
            if frost || style == "clear" {
                // Leave room for the actual desktop in the layered window.
                // Remove the shadow under the glass first, keeping its outside falloff.
                if let Some(shape) = gfx::rrect(x, y, w, h, r) {
                    let cut = Paint { blend_mode: BlendMode::Clear, anti_alias: true, ..Default::default() };
                    pm.fill_path(&shape, &cut, FillRule::Winding, Transform::identity(), None);
                }
                for p in g.data_mut().chunks_exact_mut(4) {
                    let l = (p[0] as u32 + 6 * p[1] as u32 + 3 * p[2] as u32) / 10;
                    let opacity = glass_opacity(l, frost);
                    for v in p {
                        *v = ((*v as u32 * opacity + 127) / 255) as u8;
                    }
                }
            }
            pm.draw_pixmap(gx, gy, g.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            if let Some(body) = gfx::rrect(x, y, w, h, r) {
                // A soft sky reflection, with two opposing glints on the bevel.
                let mut wash = paint(WHITE, 0);
                if let Some(shader) = LinearGradient::new(
                    Point::from_xy(x, y),
                    Point::from_xy(x + w * 0.20, y + h),
                    vec![
                        GradientStop::new(0., col(WHITE, if frost { 24 } else { 16 })),
                        GradientStop::new(0.48, col(WHITE, 3)),
                        GradientStop::new(1., col((9, 14, 25), 24)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    wash.shader = shader;
                    pm.fill_path(&body, &wash, FillRule::Winding, Transform::identity(), None);
                }
                if frost || style == "clear" {
                    // Same grazing reflections as the Dock, cached with the
                    // wallpaper so weather and hover never rebuild the path.
                    gfx::dock_edge(&mut pm.as_mut(), Transform::identity(), (x, y, w, h), r, 1.);
                    continue;
                }
                let mut rim = paint(WHITE, 32);
                if let Some(shader) = LinearGradient::new(
                    Point::from_xy(x, y),
                    Point::from_xy(x + w, y + h),
                    vec![
                        GradientStop::new(0., col(WHITE, 164)),
                        GradientStop::new(0.30, col(WHITE, 23)),
                        GradientStop::new(0.53, col(WHITE, 5)),
                        GradientStop::new(0.78, col(WHITE, 26)),
                        GradientStop::new(1., col((224, 239, 255), 138)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    rim.shader = shader;
                }
                pm.stroke_path(
                    &body,
                    &rim,
                    &Stroke { width: (0.86 * u).max(1.), ..Default::default() },
                    Transform::identity(),
                    None,
                );
            }
        }
        self.glass = Some(pm);
        self.wall_hash = fingerprint;
        true
    }

    pub(super) fn sky_visible(&mut self) -> bool {
        let r = self.card();
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let edge = (3. * self.u()).ceil() as i32;
        let corner = (12. * self.u()).ceil() as i32;
        // The centre can be behind a narrow window. Try the last visible
        // point first so steady partial exposure costs one hit test per frame.
        let points = [
            (cx, cy),
            (r.left + edge, cy),
            (r.right - edge, cy),
            (cx, r.top + edge),
            (cx, r.bottom - edge),
            (r.left + corner, r.top + corner),
            (r.right - corner, r.top + corner),
            (r.left + corner, r.bottom - corner),
            (r.right - corner, r.bottom - corner),
        ];
        for n in 0..points.len() {
            let i = (n + self.sky_probe) % points.len();
            let (x, y) = points[i];
            if self.window_at(POINT { x, y }) == self.hwnd {
                self.sky_probe = i;
                return true;
            }
        }
        false
    }

    // Called from the existing Dock refresh, independently of the card timer.
    pub(super) fn check_sky(&mut self) {
        if self.paused || self.sky.is_none() || self.sky_check.elapsed().as_millis() < 1200 {
            return;
        }
        if self.dragging {
            if owns_capture(self.hwnd) {
                return;
            }
            self.end_drag();
        }
        if self.blend.is_some() {
            self.transition(true);
        }
        if self.light.as_ref().is_some_and(|l| l.ticking) {
            self.finish_light();
        }
        // Hidden cards intentionally shed their staging surface. Avoid a
        // full text/glass render when a delayed timer wakes that state.
        if self.surface.as_ref().is_some_and(|s| (s.w, s.h) != self.size) {
            self.shown.clear();
            self.render();
            return;
        }
        self.animate_sky(false);
        if let Some((_, pic, _, visible)) = &self.sky {
            let period = sky_period(*pic, *visible);
            unsafe {
                SetTimer(self.hwnd, TIMER_SKY, period, None);
            }
        }
    }

    // Reuse the rendered card, including text and shadows. No network, font or blur work per frame.
    pub(super) fn animate_sky(&mut self, pointer_frame: bool) {
        if self.paused || self.blend.is_some() || self.sky.is_none() || self.dragging {
            return;
        }
        self.sky_check = std::time::Instant::now();
        let visible = pointer_frame || self.sky_visible();
        if let Some((_, pic, _, was_visible)) = &mut self.sky {
            if visible != *was_visible {
                unsafe {
                    SetTimer(self.hwnd, TIMER_SKY, sky_period(*pic, visible), None);
                }
                *was_visible = visible;
            }
        }
        if !visible {
            // Keep the composited image and the original sky clock. The DIB is
            // only a staging copy, except when a stack needs a transition source.
            if self.deck.len() < 2 && self.light.is_none() {
                self.surface = None;
            }
            return;
        }
        if self.surface.is_none() {
            self.surface = Surface::new(self.size.0, self.size.1);
        }
        let u = self.u();
        let (x, y, w, h) = self.rects[0];
        let Some((image, pic, start, _)) = &self.sky else { return };
        let Some(sf) = self.surface.as_mut() else { return };
        if sf.bytes().len() != image.data().len() {
            return;
        }
        if let (Some(light), Some(plate)) = (&self.light, &self.glass) {
            light.paint(sf.bytes(), plate, (x, y, w, h), u);
        } else {
            sf.bytes().copy_from_slice(image.data());
        }
        let mut pm = sf.pixmap();
        let snow = *pic == 5;
        let seconds = start.elapsed().as_secs_f64();
        let time = seconds as f32;

        // Drift soft banks through the sky. Only four small gradients, no per-frame blur.
        if *pic != 5 {
            for i in 0..4 {
                let phase = i as f32 * 1.9 + time * (0.08 + 0.04 * i as f32) * (0.55 + self.wind.abs());
                let dx = phase.sin() * 0.14 * if self.wind < 0. { -1. } else { 1. };
                let cx = x + w * (0.5 + 0.16 * (i as f32 - 1.5) + dx);
                let cy = y + h * (if *pic == 3 { 0.56 } else { 0.29 }) + h * 0.06 * phase.cos();
                let rx = w * 0.26;
                let ry = h * 0.105;
                let stride = pm.width() as usize;
                let height = pm.height() as usize;
                let data = pm.data_mut();
                let a = self.ambient * (if *pic == 3 { 0.095 } else { 0.048 })
                    + if *pic == 6 && i == 1 { 0.19 * crate::snow::lightning() } else { 0. };
                for j in (cy - ry) as usize..((cy + ry) as usize).min(height) {
                    let row = 1. - ((j as f32 - cy) / ry).powi(2);
                    for k in ((cx - rx).max(x + 8. * u) as usize)..((cx + rx).min(x + w - 8. * u) as usize).min(stride)
                    {
                        let f = (row - ((k as f32 - cx) / rx).powi(2)).max(0.).powi(2) * a;
                        let offset = (j * stride + k) * 4;
                        let alpha = data[offset + 3] as f32;
                        for c in &mut data[offset..offset + 3] {
                            *c += ((alpha - *c as f32) * f) as u8;
                        }
                    }
                }
            }
        }
        if snow {
            for i in 0..((w / u / 8. * self.snowfall).round() as u32).min(80) {
                let key = (i + 1).wrapping_mul(1566083941);
                let depth = rain_noise(key).powi(2);
                let clock = seconds * (0.095 + depth as f64 * 0.14) + rain_noise(key ^ 17) as f64;
                let cycle = key ^ (clock.floor() as u32).wrapping_mul(3571);
                let t = clock.fract() as f32;
                let phase = rain_noise(cycle ^ 9) * 2. * PI + t * (4. + rain_noise(key ^ 33) * 6.);
                // Nearby flakes share slow gusts, but settle at different speeds.
                let gust = (seconds * 0.86 + rain_noise(cycle ^ 43) as f64 * 1.4).sin() as f32;
                let drift = phase.sin() * (2. + 3. * depth)
                    + (t - 0.5) * self.wind * 20.
                    + gust * (1.4 + 2.7 * depth) * (t * PI).sin();
                let xx = x + 24. * u + (w - 48. * u) * rain_noise(cycle ^ 43) + drift * u;
                let yy = y + 12. * u + (h - 24. * u) * t;
                let opacity = self.ambient * (t * PI).sin() * (0.30 + depth * 0.51);
                crate::snow::snow_crystal(&mut pm, (xx, yy), (0.76 + depth * 1.26) * u, opacity, phase);
            }
        } else if matches!(*pic, 4 | 6) {
            card_rain(&mut pm, (x, y, w, h), u, seconds, self.wind, self.rain);
        }
        sf.present(self.hwnd, self.pos.0, self.pos.1);
    }
}
