//! 降水粒子、玻璃水珠、融雪与 Dock 边缘飘雪渲染。

use super::physics::{hash, rain_lane};
use super::*;

fn melt_beads(pm: &mut tiny_skia::PixmapMut, r: Rim, edge: f32, seed: u32) {
    let remaining = THAW_END.load(Ordering::Relaxed).saturating_sub(clock_ms());
    if remaining == 0 {
        return;
    }
    draw_melt(pm, r, edge, seed, 9. - remaining as f32 / 1000.);
}

fn draw_melt(pm: &mut tiny_skia::PixmapMut, r: Rim, edge: f32, seed: u32, age: f32) {
    let s = r.scale;
    for i in 0..(r.width as f32 / (34. * s)) as u32 {
        let k = seed ^ i.wrapping_mul(196613);
        let t = (age - 5.8 * hash(k)) / 3.1;
        if !(0.0..1.0).contains(&t) {
            continue;
        }
        let x = (24. + 34. * i as f32 + 14. * hash(k ^ 33)) * s;
        if x > r.width as f32 - 22. * s {
            continue;
        }
        let y = edge + s * (0.6 + 18. * t.powi(3));
        let a = (t * std::f32::consts::PI).sin();
        particle(pm, (x, y), (0., -4. * t * t * s), 1.32 * s, [77, 53, 35], a * 92.);
        particle(pm, (x - 0.35 * s, y), (0., -s * t), 0.8 * s, [255, 242, 219], a * 217.);
    }
}

pub(super) fn draw_strips(raining: bool, seconds: f64) {
    STRIPS.with(|state| {
        let mut strips = state.borrow_mut();
        // UpdateLayeredWindow copies the presented area synchronously. Reuse
        // one scratch bitmap across displays, including mixed DPI layouts.
        let mut buffer = RAIN_BUFFER.take();
        if !raining && !snowing() {
            strips.clear();
            return;
        }
        let mut rims = SNAPSHOT.take();
        rims.clone_from(&RIMS.lock().unwrap_or_else(|e| e.into_inner()));
        strips.retain(|s| rims.iter().any(|(id, _, _)| *id == s.dock));
        let Some(width_max) = rims.iter().map(|(_, r, _)| r.width as u32).max() else { return };
        let extra = |r: &Rim| if raining { r.height.max(2) as u32 } else { 4 };
        let height_max = rims.iter().map(|(_, r, _)| (72. * r.scale).ceil() as u32 + extra(r)).max().unwrap();
        let cap = width_max.next_multiple_of(128);
        if buffer
            .as_ref()
            .is_none_or(|s| s.w < width_max || s.h < height_max || s.w > cap + 512 || s.h > height_max + 64)
        {
            if let Some(next) = Surface::new(cap, height_max) {
                buffer = Some(next);
            }
        }
        for &(id, r, ref texture) in &rims {
            let edge = (72.0 * r.scale).ceil() as i32;
            let h = edge as u32 + extra(&r);
            let width = r.width as u32;
            let Some(sf) = buffer.as_mut().filter(|s| s.w >= width && s.h >= h) else { continue };
            let strip = match strips.iter_mut().find(|s| s.dock == id) {
                Some(s) => s,
                None => {
                    let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
                    let Ok(hwnd) = (unsafe {
                        CreateWindowExW(
                            ex,
                            w!("STATIC"),
                            w!("Dock rain"),
                            WS_POPUP,
                            0,
                            0,
                            1,
                            1,
                            HWND::default(),
                            HMENU::default(),
                            None,
                            None,
                        )
                    }) else {
                        continue;
                    };
                    strips.push(RainStrip { dock: id, hwnd });
                    strips.last_mut().unwrap()
                }
            };
            let pitch = sf.w as usize * 4;
            let used = pitch * h as usize;
            if width * 4 < sf.w * 3 {
                for row in sf.bytes()[..used].chunks_exact_mut(pitch) {
                    row[..width as usize * 4].fill(0);
                }
            } else {
                sf.bytes()[..used].fill(0);
            }
            if raining {
                glass_water(&mut sf.pixmap(), r, edge as f32, seconds, id as u32, texture);
                draw_rain(&mut sf.pixmap(), r, edge as f32, seconds, id as u32);
                melt_beads(&mut sf.pixmap(), r, edge as f32, id as u32);
                if STORM.load(Ordering::Relaxed) {
                    let flash = lightning();
                    if flash > 0. {
                        let w = r.width as f32;
                        particle(
                            &mut sf.pixmap(),
                            (0.27 * w, edge as f32),
                            (0.46 * w, 0.),
                            3. * r.scale,
                            [255, 219, 193],
                            36. * flash,
                        );
                    }
                }
            } else {
                dock_flurries(&mut sf.pixmap(), r, edge as f32, seconds, id as u32, wind());
            }
            // Keep an explicit destination and size: on some compositor paths
            // a successful pixel-only update can leave the previous frame visible.
            sf.present_part_alpha(strip.hwnd, (r.left, r.top - edge), (0, 0), r.width, h as i32, r.alpha);
            unsafe {
                if !IsWindowVisible(strip.hwnd).as_bool() {
                    let _ = ShowWindow(strip.hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
        rims.clear();
        RAIN_BUFFER.set(buffer);
        SNAPSHOT.set(rims);
    });
}

// Analytic trajectories anchored to screen DIPs. Hovering changes the clip,
// never the speed or the spacing. A short fade settles each flake into the drift.
fn dock_flurries(pm: &mut tiny_skia::PixmapMut, r: Rim, edge: f32, seconds: f64, seed: u32, breeze: f32) {
    let s = r.scale;
    let left = r.left as f32 / s;
    let width = r.width as f32 / s;
    // A spatial wind field shared by nearby flakes, independent of Dock width.
    let pitch = 24. / density();
    let light = LIGHT.load(Ordering::Relaxed) as f32 / 100.;
    let wind_phase = (seconds * 0.93).rem_euclid(std::f64::consts::TAU) as f32;
    let slow = (seconds * 0.52).rem_euclid(std::f64::consts::TAU) as f32;
    let padding = (85. / pitch).ceil() as i32;
    for lane in (left / pitch).floor() as i32 - padding..=((left + width) / pitch).ceil() as i32 + padding {
        let key = seed ^ (lane as u32).wrapping_mul(31337);
        let depth = hash(key ^ 0x735a).powf(1.45);
        let period = 5.1 - 3.65 * depth + hash(key ^ 5) * 0.82;
        let clock = seconds / period as f64 + hash(key ^ 17) as f64;
        let event = key ^ (clock.floor() as u32).wrapping_mul(127);
        let u = clock.fract() as f32;
        let phase = hash(event ^ 23) * std::f32::consts::TAU + u * (4. + 6. * hash(key ^ 61));
        let anchor = (lane as f32 + hash(event) * 1.55 - 0.275) * pitch;
        let gust = (wind_phase + anchor * 0.009).sin() * 5.2 + (slow - anchor * 0.016).cos() * 3.4;
        let drift = (gust + (2.6 + depth * 4.1) * phase.sin()) * (1. - u * u);
        let x = anchor - left + breeze * 53. * (u - 1.) + drift;
        let margin = x.min(width - x);
        if margin <= 19. {
            continue;
        }
        let fade = ((margin - 19.) / 12.).min(1.) * (u * 5.).min(1.) * ((1. - u) * 12.).min(1.);
        let y = edge + s * (-69. + 66. * u + phase.cos() * 3.2 * u * (1. - u));
        let pos = (x * s, y);
        let opacity = light * fade * (0.38 + 0.42 * depth) * (0.84 + 0.16 * phase.cos());
        if depth > 0.83 {
            // Broad defocused foreground, never a hard six-point star.
            let r = (2.1 + hash(event ^ 92) * 1.45) * s;
            stroke_layers(
                pm,
                pos,
                (0., 0.4 * s),
                [
                    (r * 1.2, [255, 240, 225], opacity * 19.),
                    (r * 0.82, [255, 246, 235], opacity * 46.),
                    (r * 0.49, [255, 252, 248], opacity * 87.),
                    (r * 0.24, [255; 3], opacity * 62.),
                ],
            );
        } else {
            let radius = (0.72 + 1.36 * depth) * s;
            snow_crystal(pm, pos, radius, opacity, phase);
        }
    }
}

pub(crate) fn snow_crystal(pm: &mut tiny_skia::PixmapMut, pos: (f32, f32), radius: f32, alpha: f32, phase: f32) {
    let a = alpha * (0.91 + 0.09 * (phase * 1.71).cos());
    // Three diameters share a single rotation. Resolve the facets only
    // where the display actually has enough pixels for them.
    let facets = ((radius - 1.35) / 1.7).clamp(0., 1.) * 0.65;
    stroke_layers(
        pm,
        pos,
        (0., 0.),
        [
            (radius * 1.2, [255, 241, 228], a * 30.),
            (radius * (0.92 - 0.36 * facets), [255, 249, 242], a * 143.),
            (radius * 0.37, [255; 3], a * 224.),
        ],
    );
    if facets > 0. {
        let (dy, dx) = (phase * 0.41).sin_cos();
        let (u, v) = (dx * 0.8660254, dy * 0.8660254);
        for (x, y) in [(dx, dy), (0.5 * dx - v, 0.5 * dy + u), (0.5 * dx + v, 0.5 * dy - u)] {
            let (x, y) = (x * radius * 1.23, y * radius * 1.23);
            particle(pm, (pos.0 - x, pos.1 - y), (2. * x, 2. * y), radius * 0.135, [255; 3], a * 225. * facets);
        }
    }
}

fn draw_rain(pm: &mut tiny_skia::PixmapMut, r: Rim, edge: f32, seconds: f64, seed: u32) {
    let scale = r.scale;
    let stride = pm.width() as i32;
    let light = LIGHT.load(Ordering::Relaxed) as f32 / 100.;
    let slope = 0.21 * wind() + 0.018 * (seconds * 0.93).sin() as f32;
    let height = pm.height() as i32;
    let pixels = pm.data_mut();
    // Subpixel coverage keeps fine streaks moving smoothly at fractional DPI.
    let mut dot = |x: f32, y: f32, radius: f32, alpha: f32| {
        if alpha < 1. {
            return;
        }
        let (x, y, rad) = (x * scale, edge + y * scale, radius * scale + 0.5);
        for py in ((y - rad).floor() as i32).max(0)..((y + rad).ceil() as i32).min(height) {
            for px in ((x - rad).floor() as i32).max(0)..((x + rad).ceil() as i32).min(r.width) {
                let d = ((px as f32 + 0.5 - x).powi(2) + (py as f32 + 0.5 - y).powi(2)).sqrt();
                let a = (light * alpha * (rad - d).clamp(0., 1.)) as u8;
                let i = ((py * stride + px) * 4) as usize;
                if pixels[i + 3] < a {
                    pixels[i..i + 4].copy_from_slice(&[
                        a,
                        (a as u16 * 236 / 255) as u8,
                        (a as u16 * 204 / 255) as u8,
                        a,
                    ]);
                }
            }
        }
    };
    // Anchor lanes to screen coordinates. Magnification reveals more rain without stretching it.
    let left = r.left as f32 / scale;
    let width = r.width as f32 / scale;
    let pitch = PITCH.load(Ordering::Relaxed) as f32;
    for lane in (left / pitch).floor() as i32..=((left + width) / pitch).ceil() as i32 {
        let (key, period, time, speed) = rain_lane(lane, seed, seconds);
        let depth = hash(key);
        let age = time.fract() as f32 * period;
        let event = key ^ (time as u32).wrapping_mul(71);
        let x = (lane as f32 + hash(event)) * pitch - left;
        let slope = slope * (0.8 + 0.38 * depth) + (hash(event ^ 83) - 0.5) * 0.025;
        if x < 22. || x > width - 22. {
            continue;
        }
        let t = age - 70. / speed;
        let light = (58. + depth * 108.) * (0.75 + 0.25 * hash(event ^ 97));
        if t < 0. {
            let y = t * speed;
            let length = 6. + depth * 10.;
            let count = (length * scale).ceil() as i32;
            for j in 0..count {
                let f = j as f32 / count as f32;
                let yy = y - f * length;
                dot(x + yy * slope, yy, 0.48 + depth * 0.25, light * (1. - f) * ((yy + 70.) / 22.).clamp(0., 1.));
            }
        } else if t < 0.21 {
            let u = t / 0.21;
            dot(x, -0.3, 1.55 - u, light * (1. - u));
            for side in [-1., 1.] {
                let k = event ^ if side < 0. { 141 } else { 237 };
                let impulse = (0.48 + 0.52 * hash(k)) * (0.65 + 0.35 * depth);
                let v = (u / impulse).min(1.);
                let rise = 30. * impulse * impulse * v * (1. - v);
                let dx = side * (0.45 + v * (3. + 8. * hash(k ^ 9))) + slope * v * 5.;
                dot(x + dx, -rise, 0.56 + 0.28 * depth, light * (1. - v));
                if impulse > 0.68 {
                    dot(x + dx * 0.56, -rise * 0.44, 0.54, light * (1. - v) * 0.78);
                }
            }
        }
    }
}

// Reconstruct recent impacts from the same lanes as the falling drops.
// No particle history to grow, reset on resize, or catch up after sleep.
fn glass_water(pm: &mut tiny_skia::PixmapMut, r: Rim, edge: f32, seconds: f64, seed: u32, texture: &[u8]) {
    let scale = r.scale;
    let width = r.width as f32 / scale;
    let left = r.left as f32 / scale;
    let stride = pm.width() as usize;
    let bottom = (edge as i32 + r.height).min(pm.height() as i32);
    let pixels = pm.data_mut();
    let pitch = PITCH.load(Ordering::Relaxed) as f32;
    for lane in (left / pitch).floor() as i32..=((left + width) / pitch).ceil() as i32 {
        let (key, period, clock, speed) = rain_lane(lane, seed, seconds);
        let contact = 70. / speed;
        for back in 0..6 {
            let event = (clock.floor() as i64 - back) as u32;
            let k = key ^ event.wrapping_mul(71);
            let size = hash(k ^ 91);
            let life = 1.25 + 1.26 * hash(k ^ 31);
            let t = (clock.fract() as f32 + back as f32) * period - contact;
            if t >= 2.51 {
                break;
            }
            if t <= 0. || t >= life {
                continue;
            }
            let mut x = (lane as f32 + hash(k)) * pitch - left;
            if x < 24. || x > width - 24. {
                continue;
            }
            let u = t / life;
            let run = ((u - 0.23) / 0.77).max(0.);
            // Reconstruct a second impact in this lane. Nearby beads drift
            // together before the heavier drop breaks free of the rim.
            let next = (lane as f32 + hash(key ^ event.wrapping_add(1).wrapping_mul(71))) * pitch - left;
            let merge = ((t - period) / 0.24).clamp(0., 1.) * (1. - (next - x).abs() / 8.).max(0.);
            x += (next - x) * merge * 0.5;
            let slide = ((size + merge * 0.18 - 0.68) / 0.32).clamp(0., 1.);
            let travel = slide * r.height as f32 / scale;
            let y = 1.4 + size + 3. * u + travel * (0.55 * run * run + 0.45 * bead_travel(run));
            let radius = (0.74 + size * 1.35 + merge * 0.48) * (0.63 + 0.37 * (t * 4.).min(1.));
            let tail = (y - 1.).min(29. * slide * run);
            // A portion of the moving bead pins to the glass at a fixed
            // height. Its neck narrows as the heavier front runs away.
            let pin = 3. + travel * (0.12 + hash(k ^ 243) * 0.26);
            let split = ((y - pin) / 5.).clamp(0., 1.) * slide;
            let wet_start = if split > 0. { (y - tail).min(pin) } else { y - tail };
            let fade = (t * 10.).min(1.) * ((1. - u) * 4.).min(1.);
            let drift = hash(k ^ 7) * 0.22 - 0.11;
            let start = (edge + (wet_start - radius * 1.6) * scale).floor() as i32;
            let end = (edge + (y + radius + 0.6) * scale).ceil() as i32;
            for py in start.max(edge as i32)..end.min(bottom - 1) {
                let row = (py as f32 + 0.5 - edge) / scale;
                let dy = row - y;
                let center = (x + drift * row * (1. - 0.012 * row)) * scale;
                let extent = radius * scale + 0.5;
                let residual = split * (1. - ((row - pin) / (radius * 0.66)).powi(2)).max(0.);
                let v = dy / (radius * if dy < 0. { 1. + 0.6 * slide } else { 1. });
                for px in ((center - extent).floor() as i32).max(0)..((center + extent).ceil() as i32).min(r.width) {
                    let h = (px as f32 + 0.5 - center) / (radius * scale);
                    let d = (h * h + v * v).sqrt();
                    let body = ((1. - d) * radius * scale + 0.5).clamp(0., 1.);
                    let trail = if dy < 0. && tail > 0. {
                        (1. + dy / tail).max(0.) * (1. - h.abs() * 1.45).max(0.)
                    } else {
                        0.
                    };
                    // A dark meniscus, a tiny sky reflection and a bright lower lip.
                    let glint = (1. - ((h + 0.32).powi(2) + (v + 0.42).powi(2)) * 4.).max(0.);
                    let bead = residual * (1. - (h * 1.9).powi(2)).max(0.);
                    let light = body * (glint * 172. + (v - 0.21).max(0.) * 150.) + trail * 24. + bead * 113.;
                    let shade = body * (26. + 58. * d);
                    let a = (fade * light.max(shade)) as u8;
                    let i = (py as usize * stride + px as usize) * 4;
                    if a > pixels[i + 3] {
                        let b = a as u16;
                        let mut color = if light > shade {
                            [a, (b * 243 / 255) as u8, (b * 222 / 255) as u8, a]
                        } else {
                            [(b / 4) as u8, (b / 8) as u8, (b / 16) as u8, a]
                        };
                        if d < 0.93 && !texture.is_empty() {
                            let sx =
                                (center + (px as f32 + 0.5 - center) * 0.52).clamp(0., (r.width - 1) as f32) as usize;
                            let sy = ((y + dy * 0.52) * scale).clamp(0., (r.height - 1) as f32) as usize;
                            let sample = (sy * r.width as usize + sx) * 4;
                            if let Some(texel) = texture.get(sample..sample + 4) {
                                let strength = (fade * body * (1. - d) * 155.) as u16;
                                for c in 0..4 {
                                    color[c] =
                                        (color[c] as u16 + texel[c] as u16 * strength / 255 * (255 - b) / 255) as u8;
                                }
                            }
                        }
                        pixels[i..i + 4].copy_from_slice(&color);
                    }
                }
            }
        }
    }
}

// Analytic coverage for tiny rain streaks and flakes. BGRA source-over, no path allocations.
pub(crate) fn particle(
    pm: &mut tiny_skia::PixmapMut,
    at: (f32, f32),
    delta: (f32, f32),
    radius: f32,
    color: [u8; 3],
    alpha: f32,
) {
    stroke_layers(pm, at, delta, [(radius, color, alpha)]);
}

// A streak's shadow and highlight have identical centerlines. Calculate
// subpixel distance once, preserving the original source-over order.
fn stroke_layers<const N: usize>(
    pm: &mut tiny_skia::PixmapMut,
    at: (f32, f32),
    delta: (f32, f32),
    layers: [(f32, [u8; 3], f32); N],
) {
    let (x, y) = at;
    let (dx, dy) = delta;
    let r = layers[0].0 + 0.5;
    let inv = 1. / (dx * dx + dy * dy).max(0.0001);
    let w = pm.width() as i32;
    let h = pm.height() as i32;
    let data = pm.data_mut();
    let left = ((x + dx.min(0.) - r).floor() as i32).max(0);
    let right = ((x + dx.max(0.) + r).ceil() as i32).min(w);
    for j in ((y + dy.min(0.) - r).floor() as i32).max(0)..((y + dy.max(0.) + r).ceil() as i32).min(h) {
        let v = j as f32 + 0.5 - y;
        for i in left..right {
            let u = i as f32 + 0.5 - x;
            let t = ((u * dx + v * dy) * inv).clamp(0., 1.);
            let d = ((u - t * dx).powi(2) + (v - t * dy).powi(2)).sqrt();
            if d >= r {
                continue;
            }
            let off = ((j * w + i) * 4) as usize;
            let p = &mut data[off..off + 4];
            for (radius, color, alpha) in layers {
                let a = (alpha * (radius + 0.5 - d).clamp(0., 1.)) as u8 as u16;
                if a == 0 {
                    continue;
                }
                for k in 0..3 {
                    p[k] = ((color[k] as u16 * a + p[k] as u16 * (255 - a) + 127) / 255) as u8;
                }
                p[3] = (a + (p[3] as u16 * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}

impl Snow {
    pub(super) fn draw(&self, pm: &mut tiny_skia::PixmapMut, t: f32) {
        let s = self.s;
        let rain = MODE.load(Ordering::Relaxed) == 1;
        let light = LIGHT.load(Ordering::Relaxed) as f32 / 100.;
        for f in &self.flakes {
            let phase = t * (0.46 + f.r * 0.19) + f.phase;
            let x = f.x + phase.sin() * f.sway + (t * 0.81 + f.phase * 0.31).sin() * 1.65;
            // full strength in the bar, fading out below it
            let fade = if f.y <= BAR { 1.0 } else { (1.0 - (f.y - BAR) / FADE).max(0.0) };
            let a = (f.alpha * fade * light).min(1.);
            if a < 0.02 {
                continue;
            }
            if rain {
                let len = (3.5 + f.r * 2.4) * s;
                let line = (-len * 0.32 * wind(), -len);
                stroke_layers(
                    pm,
                    (x * s, f.y * s),
                    line,
                    [(0.85 * s, [60, 40, 20], a * 90.), (0.475 * s, [255, 220, 174], a * 215.)],
                );
            } else {
                particle(pm, (x * s, (f.y + 0.5) * s), (0., 0.), (f.r * 0.83 + 0.4) * s, [50, 33, 18], a * 48.);
                if f.r > 2.28 {
                    stroke_layers(
                        pm,
                        (x * s, f.y * s),
                        (0., 0.36 * s),
                        [
                            (f.r * s * 1.3, [255, 240, 228], a * 24.),
                            (f.r * s * 0.81, [255, 248, 239], a * 54.),
                            (f.r * s * 0.44, [255; 3], a * 123.),
                        ],
                    );
                } else {
                    snow_crystal(pm, (x * s, f.y * s), f.r * s, a, phase);
                }
            }
        }
    }
}

#[test]
fn light_and_precipitation_limits() {
    let r = Rim { left: 0, top: 680, width: 900, height: 48, scale: 1., alpha: 255 };
    let mut pm = tiny_skia::Pixmap::new(900, 120).unwrap();
    draw_melt(&mut pm.as_mut(), r, 72., 45, 3.5);
    assert!(pm.data().chunks_exact(4).any(|c| c[3] > 80));
    assert!(pm.data()[92 * 900 * 4..].iter().all(|&p| p == 0));
    pm.data_mut().fill(0);
    draw_melt(&mut pm.as_mut(), r, 72., 45, 9.);
    assert!(pm.data().iter().all(|&p| p == 0));
    assert!(snow_density(71, 0.) < snow_density(73, 0.5));
    assert!(snow_density(73, 0.5) < snow_density(75, 1.));
    assert!(ambient(false, 0.) < ambient(true, 0.));
    assert_eq!(super::physics::pulse(0.), 0.);
    assert!((super::physics::pulse(12.52) - 1.).abs() < 0.001);
    assert_eq!(super::physics::pulse(13.1), 0.);
}

#[test]
fn flurries_follow_time_and_stay_above_icons() {
    for scale in [1., 1.25, 2.] {
        let rim = Rim { left: -1800, top: 700, width: 1200, height: 60, scale, alpha: 255 };
        let mut p = tiny_skia::Pixmap::new(1200, 170).unwrap();
        let edge = 72. * scale;
        dock_flurries(&mut p.as_mut(), rim, edge, 86400., 44, 0.32);
        let one = p.clone();
        p.data_mut().fill(0);
        dock_flurries(&mut p.as_mut(), rim, edge, 86400.016, 44, 0.32);
        assert!(one.data() != p.data());
        assert!(p.data()[(edge as usize + 4) * 4800..].iter().all(|&v| v == 0));
        assert!(p.data().chunks_exact(4).all(|p| p[..3].iter().all(|&v| v <= p[3])));
    }
}

#[test]
fn rain_stops_on_the_rim_and_changes_over_time() {
    for scale in [1., 1.25, 1.5, 2.] {
        let r = Rim { left: -1210, top: 650, width: 1100, height: (46. * scale) as i32, scale, alpha: 255 };
        let mut pm = tiny_skia::Pixmap::new(1280, 180).unwrap();
        let edge = 72. * scale;
        draw_rain(&mut pm.as_mut(), r, edge, 0.1, 42);
        assert!(pm.data().iter().any(|&v| v > 0));
        assert!(pm.data()[((edge + 4.) as usize) * 1280 * 4..].iter().all(|&v| v == 0));
        let before = pm.clone();
        pm.data_mut().fill(0);
        draw_rain(&mut pm.as_mut(), r, edge, 0.116, 42);
        assert!(pm.data() != before.data());
        let mut last = 0;
        for frame in [0., 0.1, 0.6, 360000.] {
            pm.data_mut().fill(0);
            glass_water(&mut pm.as_mut(), r, edge, frame, 42, &vec![255; r.width as usize * r.height as usize * 4]);
            let mut sum = 0u64;
            for (i, p) in pm.data().chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 0) {
                assert!(i % 1280 < r.width as usize);
                assert!((edge as usize..edge as usize + r.height as usize).contains(&(i / 1280)));
                assert!(p[..3].iter().all(|&c| c <= p[3]));
                sum += i as u64 * p[3] as u64;
            }
            assert!(sum > 0 && sum != last);
            last = sum;
        }
    }
}

#[test]
fn streak_layers_match_separate_passes() {
    let mut a = tiny_skia::Pixmap::new(64, 64).unwrap();
    let mut b = a.clone();
    for s in [1., 1.25, 1.5, 2.] {
        for n in -3..70 {
            let at = (n as f32 + 0.25, n as f32 + 0.875);
            let line = (-2. * s, -13. * s);
            let layers = [(0.85 * s, [60, 40, 20], 85.), (0.475 * s, [255, 220, 174], 209.)];
            stroke_layers(&mut a.as_mut(), at, line, layers);
            for (r, c, alpha) in layers {
                particle(&mut b.as_mut(), at, line, r, c, alpha);
            }
        }
        assert_eq!(a.data(), b.data());
    }
}

#[test]
fn clipped_particles_blend_over_clear_and_opaque_pixels() {
    let mut image = tiny_skia::Pixmap::new(21, 21).unwrap();
    for bg in [0, 255] {
        image.data_mut().fill(bg);
        for i in -1..23 {
            particle(&mut image.as_mut(), (i as f32, 12.), (2., -17.), 0.9, [255, 220, 174], 188.);
            particle(&mut image.as_mut(), (i as f32, 20.), (0., 0.), 1.4, [255; 3], 133.);
        }
        assert!(image.data().chunks_exact(4).all(|p| p[3] >= bg && p[..3].iter().all(|&c| c <= p[3])));
        assert!(image.data().iter().any(|&c| c != bg));
    }
}

/// Snow over a dark and a pale strip, 3x, to target/snow.png (cargo test snow_snapshot -- --ignored).
#[test]
#[ignore]
fn snow_snapshot() {
    use tiny_skia::{Color, Transform};
    let mut s = Snow {
        hwnd: HWND::default(),
        surface: None,
        w: 600,
        s: 3.0,
        flakes: Vec::new(),
        rng: 99,
        last: Instant::now(),
        born: Instant::now(),
        running: false,
    };
    for _ in 0..30 {
        let f = s.new_flake(true);
        s.flakes.push(f);
    }
    let h = ((BAR + FADE) * 3.0) as u32;
    let mut out = tiny_skia::Pixmap::new(600, h * 2).unwrap();
    out.fill_rect(
        tiny_skia::Rect::from_xywh(0.0, 0.0, 600.0, h as f32).unwrap(),
        &tiny_skia::Paint {
            shader: tiny_skia::Shader::SolidColor(Color::from_rgba8(0x50, 0x38, 0x2A, 255)),
            ..Default::default()
        },
        Transform::identity(),
        None,
    );
    out.fill_rect(
        tiny_skia::Rect::from_xywh(0.0, h as f32, 600.0, h as f32).unwrap(),
        &tiny_skia::Paint {
            shader: tiny_skia::Shader::SolidColor(Color::from_rgba8(0xE8, 0xE4, 0xE0, 255)),
            ..Default::default()
        },
        Transform::identity(),
        None,
    );
    for half in 0..2 {
        let mut layer = tiny_skia::Pixmap::new(600, h).unwrap();
        s.draw(&mut layer.as_mut(), half as f32 * 3.0);
        out.draw_pixmap(
            0,
            (half * h) as i32,
            layer.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    let _ =
        unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
    let path = format!(r"{}/target/snow.png", env!("CARGO_MANIFEST_DIR"));
    assert!(crate::gfx::save_png(&path, out.width(), out.height(), out.data()));
}

#[test]
#[ignore = "manual deterministic renderer comparison"]
fn winter_strip_preview() {
    use crate::{
        dock_snow::{Pile, Plate},
        gfx,
    };
    use std::io::Write;
    use tiny_skia::{Color, FillRule, Paint, Pixmap, Rect, Transform};
    let mut out =
        std::env::var_os("MACDOCK_WINTER_FRAMES").map(|_| std::fs::File::create("target/winter.bgra").unwrap());
    let mut scene = Pixmap::new(960, 168).unwrap();
    for (i, p) in scene.data_mut().chunks_exact_mut(4).enumerate() {
        let x = (i % 960) as f32;
        let y = (i / 960) as f32;
        let a = (-((x - 250. + 1.65 * y) / 135.).powi(2)).exp();
        let b = (-((x - 720. - 0.58 * y) / 170.).powi(2)).exp();
        let c = (-((x - 485. + 0.88 * y) / 36.).powi(2)).exp();
        p.copy_from_slice(&[
            (47. + 85. * a + 74. * b + 46. * c) as u8,
            (27. + 62. * a + 16. * b + 34. * c) as u8,
            (17. + 14. * a + 45. * b + 24. * c) as u8,
            255,
        ]);
    }
    let r = Rim { left: 40, top: 90, width: 880, height: 62, scale: 1., alpha: 255 };
    let plate = Plate { left: 40., top: 90., width: 880., radius: 24. };
    let pile = Pile::new();
    let (mut layer, x, y) = gfx::dock_glass(&scene, 40., 90., 880., 62., 24., 12., (0., 0.), (0., 0.)).unwrap();
    gfx::finish_dock(&mut layer, 90. - y as f32, 62.);
    gfx::blit_over(&mut scene.as_mut(), &layer, x, y);
    let mut paint = Paint::default();
    gfx::dock_edge(&mut scene.as_mut(), Transform::identity(), (40., 90., 880., 62.), 24., 1.);
    pile.draw(&mut scene.as_mut(), Transform::identity(), plate, false);
    for i in 0..19 {
        let x = 480. + (i as f32 - 9.) * 45.;
        let (b, g, r) =
            [(245, 166, 50), (236, 243, 250), (105, 194, 52), (59, 132, 246), (232, 86, 132), (58, 48, 42)][i % 6];
        gfx::icon_contact(&mut scene.as_mut(), (x, 137.), 40., [b, g, r], 1.);
        paint.set_color(Color::from_rgba8(b, g, r, 255));
        scene.fill_path(
            &gfx::rrect(x - 17., 103., 34., 34., 8.).unwrap(),
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        paint.set_color_rgba8(255, 255, 255, 230);
        if i % 6 == 1 {
            paint.set_color_rgba8(90, 80, 75, 255);
        }
        for j in 0..3 {
            scene.fill_rect(
                Rect::from_xywh(x - 9., 113. + j as f32 * 6., 18. - (j * j) as f32, 2.).unwrap(),
                &paint,
                Transform::identity(),
                None,
            );
        }
    }
    let mut strip = Pixmap::new(880, 76).unwrap();
    for i in 0..if out.is_some() { 300 } else { 1 } {
        strip.fill(Color::TRANSPARENT);
        dock_flurries(&mut strip.as_mut(), r, 72., 91. + i as f64 / 60., 42, 0.17);
        let mut frame = scene.clone();
        gfx::blit_over(&mut frame.as_mut(), &strip, 40, 18);
        if i == 0 {
            assert!(gfx::save_png("target/winter.png", 960, 168, frame.data()));
        }
        if let Some(file) = &mut out {
            file.write_all(frame.data()).unwrap();
        }
    }
}
