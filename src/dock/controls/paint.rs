//! 底部程序坞控制条折射材质、专辑封面、状态栏文字与局部脏矩形绘制。

use tiny_skia::{
    Color, FillRule, FilterQuality, Paint, PathBuilder, Pattern, Pixmap, PixmapMut, PixmapPaint, Point, SpreadMode,
    Stroke, Transform,
};

use super::layout::Layout;
#[cfg(test)]
use super::palette;
use super::Button::{self, Desktop, Heart, Lock, Next, Overview, PlayPause, Previous, Snip, System};
use super::{Key, Panels, Tint};
use crate::gfx;

// Work on the cached BGRA glass only. Leave the rim dense and let the
// compositor transmit a fraction of the live scene through the middle.
pub(in crate::dock) fn transmit(p: &mut Pixmap) {
    let (w, h) = (p.width() as usize, p.height() as usize);
    for (j, row) in p.data_mut().chunks_exact_mut(w * 4).enumerate() {
        let v = (j.min(h - 1 - j) as f32 / h as f32 * 6.).min(1.);
        for (i, px) in row.chunks_exact_mut(4).enumerate() {
            if px[3] == 0 {
                continue;
            }
            let t = v.min((i.min(w - 1 - i) as f32 / h as f32 * 6.).min(1.));
            let gain = 246 - (36. * t * t * (3. - 2. * t)) as u16;
            for c in px {
                *c = ((*c as u16 * gain + 128) >> 8) as u8;
            }
        }
    }
}

// Refract the interior only. The capsule silhouette and its anti-aliased
// rim must remain aligned with the unwarped outline painted above it.
// Traversal starts outside, so interpolation never reads a displaced pixel.
pub(in crate::dock) fn shoulder(pm: &mut PixmapMut, rect: (i32, i32, i32, i32), right: bool, power: f32, radius: f32) {
    let (x, y, w, h) = rect;
    if power <= 0. || w < 8 || h < 8 {
        return;
    }
    let (sw, sh) = (pm.width() as i32, pm.height() as i32);
    let reach = (h * 2 / 3).min(w / 2);
    let sign = if right { -1 } else { 1 };
    let origin = if right { x + w - 1 } else { x };
    let data = pm.data_mut();
    for j in y.max(0)..(y + h).min(sh) {
        // Intersect this scanline with a concentric inset rounded rectangle.
        let row = (j - y) as f32 + 0.5;
        let edge = row.min(h as f32 - row);
        let pad = (h as f32 * 0.052).max(2.);
        if edge <= pad {
            continue;
        }
        let r = radius.min(h as f32 * 0.5).min(w as f32 * 0.5).max(pad);
        let dy = (r - edge).max(0.);
        let inset = r - ((r - pad).powi(2) - dy * dy).max(0.).sqrt();
        let v = row / h as f32;
        let lobe = (1. - ((v - 0.5) * 2.).powi(2)).max(0.);
        let bend = h as f32 * 0.23 * lobe * (1. - lobe) * power.clamp(0., 1.);
        if bend < 0.04 {
            continue;
        }
        for i in 0..reach {
            let dest = origin + sign * i;
            let u = ((i as f32 + 0.5 - inset) / (reach as f32 - inset).max(1.)).clamp(0., 1.);
            if u <= 0. {
                continue;
            }
            let shift = bend * (4. * u * (1. - u)).powi(2);
            let src = dest + sign * shift.floor() as i32;
            if !(0..sw).contains(&dest) || !(0..sw).contains(&src) || !(0..sw).contains(&(src + sign)) {
                continue;
            }
            let a = ((j * sw + dest) * 4) as usize;
            let b = ((j * sw + src) * 4) as usize;
            let c = ((j * sw + src + sign) * 4) as usize;
            let k = (shift.fract() * 256.) as u32;
            for n in 0..3 {
                data[a + n] =
                    (((data[b + n] as u32 * (256 - k) + data[c + n] as u32 * k + 128) >> 8) as u8).min(data[a + 3]);
            }
        }
    }
}

// Two reflected bands share the album hue. Recolour only covered pixels
// near the left end; no full-width gradients or extra render targets.
pub(in crate::dock) fn spill(pm: &mut PixmapMut, rect: (i32, i32, i32, i32), light: [u8; 4]) {
    let [red, green, blue, strength] = light;
    if strength == 0 {
        return;
    }
    let (x, y, w, h) = rect;
    if h < 1 || w < 1 {
        return;
    }
    let (sw, sh) = (pm.width() as i32, pm.height() as i32);
    let reach = (h * 5).min(w);
    let data = pm.data_mut();
    for j in y.max(0)..(y + h).min(sh) {
        let v = ((j - y) as f32 + 0.5) / h as f32;
        let rim = (1. - v.min(1. - v) * 6.).max(0.);
        let power = strength as f32 * (0.35 + 0.24 * v + 0.95 * rim * rim);
        for i in x.max(0)..(x + reach).min(sw) {
            let t = (i - x) as f32 / reach as f32;
            let k = ((power * (1. - t) * (1. - t)) as u32).min(256);
            let o = ((j * sw + i) * 4) as usize;
            let a = data[o + 3] as u32;
            for (c, src) in [blue, green, red].into_iter().enumerate() {
                let dst = data[o + c] as u32;
                data[o + c] = ((dst * (256 - k) + src as u32 * a / 255 * k + 128) >> 8) as u8;
            }
        }
    }
}

impl Panels {
    pub(super) fn prepare(
        &mut self,
        layout: Layout,
        base: Transform,
        dpi: f32,
        scene: Option<(&Pixmap, f32, f32)>,
        generation: u64,
        tint: Tint,
    ) {
        let h = layout.height as f32;
        for (idx, (start, _)) in layout.groups().into_iter().enumerate() {
            if idx == 0 && layout.solo {
                self.layers[0] = None;
                continue;
            }
            let pitch = layout.spacing(idx) as f32;
            let extra = if idx == 0 { layout.extra as f32 } else { 0. };
            let offset = if idx == 0 { layout.transport() as f32 } else { 0. };
            let rise = if idx == 0 { layout.rise as f32 } else { 0. };
            let mut at = Point::from_xy(start as f32 - offset, layout.cy as f32 - h * 0.5 - rise);
            let h = h + rise;
            base.map_point(&mut at);
            let w = layout.width(idx) as f32;
            if w < 1. {
                self.layers[idx] = None;
                continue;
            }
            let key = Key {
                x: at.x.round() as i32,
                y: at.y.round() as i32,
                w: (w * dpi).round() as u32,
                h: (h * dpi).round() as u32,
                dpi: dpi.to_bits(),
                extra: extra.to_bits(),
                scene: generation,
                track: if idx == 0 { self.track } else { 0 },
                tint,
            };
            if self.layers[idx].as_ref().is_none_or(|(old, _, _, _)| *old != key) {
                let radius = (h * 0.48).min(30.);
                let mut panel = scene.and_then(|(bg, ox, oy)| {
                    gfx::dock_glass(
                        bg,
                        0.,
                        0.,
                        key.w as f32,
                        key.h as f32,
                        radius * dpi,
                        gfx::dock_band(h) * dpi,
                        (at.x.round() + ox, at.y.round() + oy),
                        (0., 0.),
                    )
                    .map(|(p, _, _)| p)
                });
                let tf = Transform::from_scale(dpi, dpi);
                let Some(shape) = gfx::rrect(0., 0., w, h, radius) else { continue };
                let mut ink = Paint { anti_alias: true, ..Default::default() };
                if panel.is_none() {
                    panel = Pixmap::new(key.w, key.h);
                    if let Some(p) = panel.as_mut() {
                        ink.set_color(Color::from_rgba8(60, 48, 36, 165));
                        p.fill_path(&shape, &ink, FillRule::Winding, tf, None);
                    }
                }
                let Some(mut p) = panel else { continue };
                gfx::finish_dock(&mut p, 0., key.h as f32);
                if scene.is_some() {
                    transmit(&mut p);
                }
                if let Some((r, g, b, a)) = tint {
                    ink.set_color(Color::from_rgba8(b, g, r, a));
                    p.fill_path(&shape, &ink, FillRule::Winding, tf, None);
                }

                let edge_shine = gfx::material()[3] as f32 / 50.;
                if edge_shine > 0.01 {
                    gfx::plate_edge(&mut p.as_mut(), tf, (0., 0., w, h), radius, dpi, 0.31 * edge_shine);
                    // A narrow secondary caustic inside the lower rim.
                    gfx::glass_light(
                        &mut p.as_mut(),
                        tf,
                        (2., 2., w - 4., h - 4.),
                        radius - 2.,
                        (w * 0.72, h),
                        h * 1.35,
                        (203, 232, 255, (6. * edge_shine) as u8),
                        (41. * edge_shine) as u8,
                    );
                }
                let dark = |pos: f32| {
                    crate::dock::dot_dark_on(
                        p.data(),
                        key.w as i32,
                        key.h as i32,
                        (pos * dpi) as i32,
                        (h * 0.5 * dpi) as i32,
                        (8. * dpi) as i32,
                        false,
                    )
                    .unwrap_or(false)
                };
                let label_dark = dark(w * 0.5);
                let colors: [bool; 4] = std::array::from_fn(|i| dark(offset + 6. + (i as f32 + 0.5) * pitch));
                if idx == 0 {
                    let h = layout.height as f32;
                    let tag = (key.track, key.w, key.dpi, h.to_bits(), label_dark);
                    if self.caption_key != Some(tag) || self.media.as_ref().is_some_and(|m| m.art.is_none()) {
                        self.caption_key = Some(tag);
                        self.detail = None;
                        self.caption = self.media.as_ref().filter(|_| extra > 0.).and_then(|song| {
                            let mut text = Pixmap::new(key.w, (h * dpi).round() as u32)?;
                            metadata(
                                &mut text,
                                &mut p,
                                song,
                                w - if crate::widget_data::netease(&song.source) { h * 0.84 } else { 12. },
                                h,
                                dpi,
                                label_dark,
                            );
                            Some(text)
                        });
                    }
                }
                self.layers[idx] = Some((key, p, colors, label_dark));
            }
        }
    }

    pub fn refresh_controls(
        &mut self,
        layout: Layout,
        surface: &mut gfx::Surface,
        hwnd: windows::Win32::Foundation::HWND,
        dpi: f32,
        scene: Option<(&Pixmap, f32, f32)>,
        generation: u64,
        tint: Tint,
    ) -> bool {
        use windows::Win32::Foundation::RECT;
        if layout.solo && self.layers[0].is_some() {
            return false;
        }
        if !layout.solo
            && self.layers[0]
                .as_ref()
                .is_none_or(|v| v.0.h != ((layout.height + layout.rise) as f32 * dpi).round() as u32)
        {
            return false;
        }
        let mut dirty = [RECT::default(); 2];
        // Resize just the right glass. Clear the union so retracting never leaves a tail.
        let old_width = self.layers[1].as_ref().map_or(0, |layer| layer.0.w);
        let new_width = (layout.width(1) as f32 * dpi).round() as u32;
        if old_width != new_width {
            if scene.is_none() {
                return false;
            }
            self.prepare(layout, Transform::from_scale(dpi, dpi), dpi, scene, generation, tint);
            if !self.layers[1].as_ref().is_some_and(|l| l.0.w == new_width) {
                return false;
            }
        }
        let stride = surface.w as usize * 4;
        // Only the left group breathes. Pointer, press and reveal changes still
        // invalidate both groups, even when they fall on the same tick as a beat.
        let count = if new_width == 0
            || (!layout.solo && old_width == new_width && self.last_composite == Some(self.revision))
        {
            1
        } else {
            2
        };
        for (idx, slot) in self.layers.iter().take(count).enumerate() {
            if idx == 0 && layout.solo {
                continue;
            }
            let Some((k, _, _, _)) = slot else { return false };
            let width = if idx == 1 { old_width.max(k.w) } else { k.w };
            let r = RECT { left: k.x, top: k.y, right: k.x + width as i32, bottom: k.y + k.h as i32 };
            if r.left < 0
                || r.top < 0
                || r.right > surface.w as i32
                || r.bottom > surface.h as i32
                || k.dpi != dpi.to_bits()
            {
                return false;
            }
            dirty[idx] = r;
            let bytes = surface.bytes();
            for row in r.top..r.bottom {
                let start = row as usize * stride + r.left as usize * 4;
                bytes[start..start + width as usize * 4].fill(0);
            }
        }
        self.composite(layout, &mut surface.pixmap(), dpi, count);
        let ok = dirty
            .into_iter()
            .take(count)
            .filter(|r| r.right > r.left && r.bottom > r.top)
            .all(|r| surface.present_dirty(hwnd, r));
        self.last_composite = ok.then_some(self.revision);
        ok
    }

    pub(super) fn composite(&mut self, layout: Layout, pm: &mut PixmapMut, dpi: f32, count: usize) {
        let h = layout.height as f32;
        for (idx, (_, buttons)) in layout.groups().into_iter().take(count).enumerate() {
            if idx == 0 && layout.solo {
                continue;
            }
            let pitch = layout.spacing(idx) as f32;
            let extra = if idx == 0 { layout.extra as f32 } else { 0. };
            let offset = if idx == 0 { layout.transport() as f32 } else { 0. };
            let Some((k, p, colors, label_dark)) = &self.layers[idx] else { continue };

            gfx::blit_over(pm, p, k.x, k.y);
            let tf = Transform::from_row(dpi, 0., 0., dpi, k.x as f32, k.y as f32);
            let mut ink = Paint { anti_alias: true, ..Default::default() };
            let m = &self.motion;
            let w = k.w as f32 / dpi;
            let rise = if idx == 0 { layout.rise as f32 } else { 0. };
            let open = (rise / 58.).min(1.);
            let rect = (0.8, 0.8, w - 1.6, h + rise - 1.6);
            let radius = (h * 0.48).min(30.) - 0.8;
            let pull = self.edge[idx];

            let (x, y, intensity) = self.lights[idx];
            if intensity > 0. {
                let (ox, oy) = (k.x as f32, k.y as f32);
                gfx::moving_lens(
                    pm,
                    p,
                    (k.x, k.y),
                    (ox + x * dpi, oy + y * dpi),
                    (ox, oy, k.w as f32, k.h as f32),
                    dpi,
                    intensity * 0.45,
                );
                gfx::glass_light(
                    pm,
                    tf,
                    rect,
                    radius,
                    (x, y),
                    88.,
                    (213, 235, 255, (24. * intensity) as u8),
                    (118. * intensity) as u8,
                );
            }
            if pull > 0. {
                let x = if idx == 0 { w - 1. } else { 1. };
                gfx::glass_light(
                    pm,
                    tf,
                    rect,
                    radius,
                    (x, h * 0.44),
                    h * 1.64,
                    (186, 227, 255, (46. * pull) as u8),
                    (145. * pull) as u8,
                );
            }
            if extra > 0. && m.ambient > 0. {
                let [r, g, b, amount] = self.ambient();
                let pulse =
                    if layout.wave_visible() && self.beat > 0 { (self.beat as f32 * 0.092).sin() * m.play } else { 0. };
                let a = amount as f32;
                gfx::glass_light(
                    pm,
                    tf,
                    rect,
                    radius,
                    (h * 0.63 + 8. * pulse, h * 0.84),
                    h * 3.20,
                    (r, g, b, (a * (1.42 + 0.12 * pulse)) as u8),
                    amount,
                );
                gfx::glass_light(
                    pm,
                    tf,
                    rect,
                    radius,
                    (w - h * 0.22, h * 0.92),
                    h * 3.75,
                    (r, g, b, (a * 0.72) as u8),
                    amount,
                );
            }
            shoulder(pm, (k.x, k.y, k.w as i32, k.h as i32), idx == 0, pull, radius * dpi + 0.8 * dpi);
            // Keep clock and symbols out of the texture sampled by the moving lens.
            if idx == 1 && layout.status > 0. {
                let compact = layout.compact_status();
                let tag = (k.dpi, k.h, compact, *label_dark);
                if self.status_ink.as_ref().is_none_or(|v| v.0 != tag) {
                    self.status_ink = self.status.and_then(|(month, day, hour, min, bat, net)| {
                        let mut ink = Pixmap::new(((if compact { 64. } else { 214. }) * dpi).ceil() as u32, k.h)?;
                        draw_status(&mut ink, dpi, h, *label_dark, compact, (month, day, hour, min), bat, net);
                        Some((tag, ink))
                    });
                }
                if let Some((_, ink)) = &self.status_ink {
                    gfx::blit_over(pm, ink, k.x, k.y);
                }
            }
            if extra > 0. {
                if let Some(song) = &self.media {
                    let glow = m.controls;
                    let visible = (1. - glow * 1.35).max(0.) * (1. - open);
                    let dir = if m.direction < 0. { -1. } else { 1. };
                    let fade = self
                        .outgoing
                        .as_ref()
                        .filter(|old| old.width() == k.w && old.height() == (h * dpi).round() as u32)
                        .map_or(0., |_| m.reveal * m.reveal * (3. - 2. * m.reveal));
                    if let Some(text) = self.outgoing.as_ref().filter(|_| fade * visible > 0.) {
                        pm.draw_pixmap(
                            k.x - (dir * 10. * dpi * (1. - fade)) as i32,
                            k.y - (glow * 13. * dpi).round() as i32,
                            text.as_ref(),
                            &PixmapPaint { opacity: visible * fade, ..Default::default() },
                            Transform::identity(),
                            None,
                        );
                    }
                    if let Some(text) = self.caption.as_ref().filter(|_| visible > 0.) {
                        let paint = PixmapPaint { opacity: visible * (1. - fade), ..Default::default() };
                        pm.draw_pixmap(
                            k.x + (dir * 10. * dpi * fade) as i32,
                            k.y - (glow * 13. * dpi).round() as i32,
                            text.as_ref(),
                            &paint,
                            Transform::identity(),
                            None,
                        );
                    }
                    if glow > 0.08 && h >= 43. && open < 1. {
                        let progress = crate::widget_data::dock_progress(song);
                        let line = progress.as_ref().map_or(0, |v| v.2);
                        let reveal = ((glow - 0.08) / 0.92).clamp(0., 1.) * (1. - open);
                        let x = h + 6.;
                        let width = w - x - if crate::widget_data::netease(&song.source) { h * 0.86 } else { 16. };
                        if self.detail.as_ref().is_none_or(|v| v.0 != line) {
                            let text = progress
                                .as_ref()
                                .and_then(|v| v.1.get(line.checked_sub(1)?))
                                .map(|v| v.1.as_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&song.title);
                            if let Some(mut p) = Pixmap::new(k.w, k.h) {
                                label(
                                    &mut p,
                                    text,
                                    x * dpi,
                                    width * dpi,
                                    h * 0.225 * dpi,
                                    11.5 * dpi,
                                    600,
                                    *label_dark,
                                    true,
                                );
                                self.detail = Some((line, p));
                            }
                        }
                        if let Some((_, p)) = &self.detail {
                            pm.draw_pixmap(
                                k.x,
                                k.y,
                                p.as_ref(),
                                &PixmapPaint { opacity: reveal, ..Default::default() },
                                Transform::identity(),
                                None,
                            );
                        }
                        if let Some((pos, _, _)) = progress {
                            let c = if *label_dark { 16 } else { 255 };
                            for (n, alpha) in [(1., 48.), (pos, 228.)] {
                                if let Some(bar) = gfx::rrect(x, h - 7., (width * n).max(2.), 2.4, 1.2) {
                                    ink.set_color(Color::from_rgba8(c, c, c, (alpha * reveal) as u8));
                                    pm.fill_path(&bar, &ink, FillRule::Winding, tf, None);
                                }
                            }
                        }
                    }
                    let (x, size) = art_box(h, m.play, glow);
                    let (header, timeline) = layout.player_header();
                    let side = size + ((58. + 3. * m.play) * header - size) * open;
                    let art_x = x + (46. - x) * open - 2. * glow * (1. - open);
                    let center = h * 0.5 + (44. * header - h * 0.5) * open;
                    let r = m.reveal;
                    let mix = r * r * (3. - 2. * r);
                    if rise > 0. {
                        let (pos, end) = crate::widget_data::dock_times(song).unwrap_or_default();
                        let key = (self.track, k.w, k.dpi, *label_dark, pos / 1000, end / 1000, header.to_bits());
                        if self.mini.as_ref().is_none_or(|v| v.0 != key) {
                            if let Some(mut text) = Pixmap::new(k.w, (84. * dpi).ceil() as u32) {
                                let x = if song.art.is_some() { 89. } else { h + 6. };
                                let width = w - x - 16.;
                                let dark = *label_dark;
                                let dy = dpi * header;
                                label(
                                    &mut text,
                                    &song.title,
                                    x * dpi,
                                    width * dpi,
                                    30. * dy,
                                    15. * dy,
                                    650,
                                    dark,
                                    false,
                                );
                                label(
                                    &mut text,
                                    &song.artist,
                                    x * dpi,
                                    width * dpi,
                                    51. * dy,
                                    12. * dy,
                                    400,
                                    dark,
                                    false,
                                );
                                if end > 0 {
                                    let time = |t: u64| format!("{}:{:02}", t / 60000, t / 1000 % 60);
                                    label(
                                        &mut text,
                                        &format!("{}   /   {}", time(pos), time(end)),
                                        x * dpi,
                                        width * dpi,
                                        69. * dy,
                                        10. * dy,
                                        500,
                                        dark,
                                        false,
                                    );
                                }
                                self.mini = Some((key, text));
                            }
                        }
                        if let Some((_, text)) = &self.mini {
                            let t = (1. - r * 1.16).clamp(0., 1.);
                            pm.draw_pixmap(
                                k.x + (dir * 12. * dpi * (1. - t)) as i32,
                                k.y,
                                text.as_ref(),
                                &PixmapPaint { opacity: t * open * open, ..Default::default() },
                                Transform::identity(),
                                None,
                            );
                        }
                        if end == 0 && rise + h > 113. {
                            // Playback indicator only. Never invent duration or position.
                            let c = if *label_dark { 20 } else { 255 };
                            let alpha = ((rise + h - 113.) / 16.).clamp(0., 1.);
                            ink.set_color(Color::from_rgba8(c, c, c, (alpha * 149.) as u8));
                            let phase = (self.beat % 10000) as f32 * 0.29;
                            for i in 0..9 {
                                let a = i as f32 - 4.;
                                let v = (phase + a * 1.2).sin() * 0.5 + 0.5;
                                let len = 2. + m.play * (2. + v * 12.) * (1. - a.abs() * 0.15);
                                if let Some(bar) = gfx::rrect(44. + a * 4., rise + h * 0.5 - len * 0.5, 2.3, len, 1.15)
                                {
                                    pm.fill_path(&bar, &ink, FillRule::Winding, tf, None);
                                }
                            }
                        }
                        if let Some((bar_y, opacity)) = timeline.filter(|_| end > 0) {
                            let c = if *label_dark { 20 } else { 255 };
                            for (n, a) in [(1., 60.), (pos as f32 / end as f32, 224.)] {
                                if let Some(bar) = gfx::rrect(19., bar_y, ((w - 38.) * n).max(2.), 3., 1.5) {
                                    ink.set_color(Color::from_rgba8(c, c, c, (a * opacity) as u8));
                                    pm.fill_path(&bar, &ink, FillRule::Winding, tf, None);
                                }
                            }
                        }
                    }
                    if let Some(old) = &self.previous {
                        cover(
                            pm,
                            tf.pre_translate(art_x - dir * side * 0.22 * (1. - mix), center)
                                .pre_rotate(-dir * 9. * (1. - mix)),
                            old,
                            side * (0.66 + 0.34 * mix),
                            mix,
                        );
                    }
                    if let Some(art) = &song.art {
                        let bounce = (r * std::f32::consts::TAU).sin() * 0.034;
                        cover(
                            pm,
                            tf.pre_translate(art_x + dir * side * 0.24 * mix, center).pre_rotate(dir * 8. * mix),
                            art,
                            side * (1. - 0.29 * mix + bounce),
                            1. - mix,
                        );
                    }
                    let center = h * 0.5 + rise;
                    if crate::widget_data::netease(&song.source) {
                        let hot = m.hot[Heart as usize];
                        let press = m.press[Heart as usize];
                        let badge = 1. - glow;
                        let heart_x = w - h * 0.46;
                        let at = tf.pre_translate(heart_x, center - 1.6 * hot);
                        if let Some(path) = PathBuilder::from_circle(0., 0., h * (0.255 + 0.024 * hot)) {
                            let shade = if *label_dark { 255 } else { 0 };
                            ink.set_color(Color::from_rgba8(shade, shade, shade, (31. + 36. * hot) as u8));
                            pm.fill_path(&path, &ink, FillRule::Winding, at, None);
                        }
                        if m.love > 0. {
                            let pop = (m.love * std::f32::consts::PI).sin();
                            if let Some(ring) = PathBuilder::from_circle(0., 0., h * (0.13 + 0.25 * (1. - m.love))) {
                                ink.set_color(Color::from_rgba8(133, 93, 255, (174. * pop * m.love) as u8));
                                pm.stroke_path(&ring, &ink, &Stroke { width: 1.5, ..Default::default() }, at, None);
                            }
                            gfx::glass_light(
                                pm,
                                tf,
                                rect,
                                radius,
                                (heart_x, center),
                                side * 0.85,
                                (255, 42, 91, (100. * pop) as u8),
                                70,
                            );
                        }
                        let z = (h / 61.)
                            * (0.76 + 0.08 * glow)
                            * (1. + 0.10 * hot - 0.19 * press + 0.30 * (m.love * std::f32::consts::PI).sin());
                        let mut p = PathBuilder::new();
                        p.move_to(0., 9.);
                        p.cubic_to(-3., 6., -10., 2., -10., -3.);
                        p.cubic_to(-10., -9., -3., -11., 0., -6.);
                        p.cubic_to(3., -11., 10., -9., 10., -3.);
                        p.cubic_to(10., 2., 3., 6., 0., 9.);
                        p.close();
                        if let Some(path) = p.finish() {
                            let tf = at.pre_scale(z, z);
                            if song.liked == Some(true) {
                                ink.set_color(Color::from_rgba8(83, 48, 255, 255));
                                let fill = ((1. - m.love) * 4.).min(1.);
                                pm.fill_path(&path, &ink, FillRule::Winding, tf.pre_scale(fill, fill), None);
                            }
                            ink.set_color(match song.liked {
                                Some(true) => Color::from_rgba8(97, 70, 255, 255),
                                Some(false) if *label_dark => Color::from_rgba8(37, 29, 23, 242),
                                Some(false) => Color::from_rgba8(255, 255, 255, 250),
                                None => Color::from_rgba8(220, 220, 220, 142),
                            });
                            pm.stroke_path(
                                &path,
                                &ink,
                                &Stroke { width: 1.85 + badge * 0.65, ..Default::default() },
                                tf,
                                None,
                            );
                        }
                    }
                    if m.play > 0. && layout.wave_visible() && visible > 0. {
                        let at = tf.pre_translate(h + 5., h * 0.68 - glow * 13.);
                        let v = if *label_dark { 20 } else { 255 };
                        ink.set_color(Color::from_rgba8(v, v, v, (218. * visible * m.play) as u8));
                        for i in 0..5 {
                            let phase = (self.beat % 1_000_000) as f32 * 0.0625;
                            let x = i as f32;
                            let env = 1. - 0.19 * (x - 2.).abs();
                            let wave = (phase * (8. + x * 0.87) + x * 1.37).sin() * 0.34
                                + (phase * 5.1 - x * 0.89).cos() * 0.16
                                + 0.5;
                            let swell = 0.84 + 0.16 * (phase * 2.8 - x * 0.32).cos();
                            let len = 2. + env * (3. + wave * 13.) * m.play * swell;
                            if let Some(bar) = gfx::rrect(x * 3.25, -len * 0.5, 2., len, 1.) {
                                pm.fill_path(&bar, &ink, FillRule::Winding, at, None);
                            }
                        }
                    }
                }
            }
            let show = if extra > 0. { ((m.controls - 0.26) / 0.74).max(0.) } else { 1. };
            if show == 0. {
                continue;
            }
            for (j, &b) in buttons.iter().enumerate() {
                let show = if idx == 1 {
                    layout.spaces()[j]
                } else if extra > 0. {
                    let lag = j as f32 * 0.1;
                    ((show - lag) / (1. - lag)).max(0.)
                } else {
                    show
                };
                if show <= 0. {
                    continue;
                }
                if idx == 0 && self.media.as_ref().is_some_and(|s| !s.can(j as u8)) {
                    continue;
                }
                let hot = m.hot[b as usize];
                let down = m.press[b as usize];
                let cx = offset + 6. + (j as f32 + 0.5) * pitch;
                let cy = rise + if extra > 0. && h >= 43. { h * (0.60 - 0.10 * open) } else { h * 0.5 };
                let cx = if idx == 1 {
                    layout.status as f32 + 6. + pitch * (layout.spaces()[..j].iter().sum::<f32>() + show * 0.5)
                } else {
                    cx
                };
                let local = tf.pre_translate(cx, cy - 1.7 * hot + 2. * down + 4. * (1. - show));
                let v = if colors[j] { 23 } else { 255 };
                if b == Lock && m.hold > 0. {
                    let mut arc = PathBuilder::new();
                    for n in 0..=32 {
                        let a = std::f32::consts::TAU * (n as f32 / 32. * m.hold - 0.25);
                        let (x, y) = (a.cos() * pitch * 0.39, a.sin() * pitch * 0.39);
                        if n == 0 {
                            arc.move_to(x, y);
                        } else {
                            arc.line_to(x, y);
                        }
                    }
                    if let Some(path) = arc.finish() {
                        ink.set_color(Color::from_rgba8(v, v, v, 192));
                        pm.stroke_path(
                            &path,
                            &ink,
                            &Stroke { width: 1.5, line_cap: tiny_skia::LineCap::Round, ..Default::default() },
                            local,
                            None,
                        );
                    }
                }
                let alpha = if extra > 0. && h >= 46. { 0. } else { 22. * hot * show };
                if alpha > 0. {
                    if let Some(circle) =
                        PathBuilder::from_circle(0., 0., (pitch - 6.) * (0.5 + 0.06 * hot - 0.08 * down))
                    {
                        ink.set_color(Color::from_rgba8(v, v, v, ((alpha + 36. * down) * show) as u8));
                        pm.fill_path(&circle, &ink, FillRule::Winding, local, None);
                    }
                }
                if b == PlayPause && extra > 0. && h >= 46. {
                    let rad = h * 0.262;
                    if let Some(circle) = PathBuilder::from_circle(0., 0., rad) {
                        ink.set_color(Color::from_rgba8(255, 255, 255, ((64. + 46. * hot) * show) as u8));
                        pm.fill_path(&circle, &ink, FillRule::Winding, local, None);
                        ink.set_color(Color::from_rgba8(255, 255, 255, (110. * show) as u8));
                        pm.stroke_path(&circle, &ink, &Stroke { width: 0.7, ..Default::default() }, local, None);
                    }
                }
                let s = pitch / 44.
                    * (if b == PlayPause { 1.04 } else { 0.92 })
                    * (1. + 0.14 * hot - 0.20 * down)
                    * if idx == 1 {
                        show
                    } else if extra > 0. && h >= 46. {
                        (h / 65.).min(1.)
                    } else {
                        1.
                    };
                ink.set_color(Color::from_rgba8(v, v, v, (246. * show) as u8));
                if b == PlayPause {
                    let t = m.play;
                    for (x0, x1, y0, y1) in
                        [(-5.8, -1.6 * t, 7.5, 4. + 3.5 * t), (1.6 * t, 7. - 1.2 * t, 4. + 3.5 * t, 0.3 + 7.2 * t)]
                    {
                        let mut bar = PathBuilder::new();
                        bar.move_to(x0, -y0);
                        bar.line_to(x1, -y1);
                        bar.line_to(x1, y1);
                        bar.line_to(x0, y0);
                        bar.close();
                        if let Some(path) = bar.finish() {
                            let at = local.pre_scale(s, s);
                            pm.fill_path(&path, &ink, FillRule::Winding, at, None);
                            pm.stroke_path(
                                &path,
                                &ink,
                                &Stroke { width: 0.95, line_join: tiny_skia::LineJoin::Round, ..Default::default() },
                                at,
                                None,
                            );
                        }
                    }
                } else {
                    let shift = match b {
                        Previous => -2.2,
                        Next => 2.2,
                        _ => 0.,
                    } * hot;
                    glyph(pm, local.pre_translate(shift, 0.).pre_scale(s, s), b, &ink, hot);
                }
            }
        }
    }
}

fn draw_status(
    p: &mut Pixmap,
    d: f32,
    h: f32,
    dark: bool,
    compact: bool,
    time: (u16, u16, u16, u16),
    bat: Option<(u8, bool, bool)>,
    net: Option<crate::menubar::Net>,
) {
    use crate::menubar::{self, Net};
    let (mo, day, hr, min) = time;
    let mid = h * 0.5 * d;
    let mut strokes = PathBuilder::new();
    for offset in [-4., 0., 4.] {
        strokes.move_to(10. * d, mid + offset * d);
        strokes.line_to(20. * d, mid + offset * d);
    }
    let mut ink = Paint::default();
    let color = if dark { 18 } else { 255 };
    ink.set_color_rgba8(color, color, color, 245);
    if let Some(path) = strokes.finish() {
        p.stroke_path(
            &path,
            &ink,
            &Stroke { width: 1.55 * d, line_cap: tiny_skia::LineCap::Round, ..Default::default() },
            Transform::identity(),
            None,
        );
    }
    label(p, &format!("{hr:02}:{min:02}"), 24. * d, 40. * d, mid - 6. * d, 12.5 * d, 600, dark, true);
    label(p, &format!("{mo:02}/{day:02}"), 24. * d, 40. * d, mid + 7. * d, 10. * d, 430, dark, true);
    if compact {
        return;
    }
    let Some(mut layer) = Pixmap::new((214. * d).ceil() as u32, p.height()) else { return };
    let tf = Transform::from_scale(d, d);
    let cy = h * 0.5;
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 240);
    let mut b = PathBuilder::new();
    b.move_to(73., cy + 4.);
    b.line_to(85., cy + 4.);
    b.quad_to(84., cy + 2., 84., cy - 1.);
    b.cubic_to(84., cy - 9., 74., cy - 9., 74., cy - 1.);
    b.quad_to(74., cy + 2., 73., cy + 4.);
    b.move_to(77., cy + 6.);
    b.quad_to(79., cy + 8., 81., cy + 6.);
    b.move_to(103., cy + 3.);
    b.line_to(109., cy - 3.);
    b.line_to(115., cy + 3.);
    if let Some(path) = b.finish() {
        layer.stroke_path(
            &path,
            &paint,
            &Stroke {
                width: 1.65,
                line_cap: tiny_skia::LineCap::Round,
                line_join: tiny_skia::LineJoin::Round,
                ..Default::default()
            },
            tf,
            None,
        );
    }
    match net {
        Some(Net::Wifi(b)) => {
            menubar::draw_wifi(&mut layer.as_mut(), 130. * d, mid - 6. * d, 18. * d, 13. * d, b, false)
        }
        Some(Net::Wired) => menubar::draw_wired(&mut layer, 130. * d, mid, d),
        Some(Net::WifiLimited | Net::WiredLimited) => menubar::draw_bang(&mut layer, 136. * d, mid - 6. * d, 13. * d),
        _ => menubar::draw_wifi_slashed(&mut layer, 130. * d, mid - 6. * d, 18. * d, 13. * d),
    }
    if let Some((pct, ac, ch)) = bat {
        menubar::draw_battery(&mut layer.as_mut(), 157. * d, mid - 6. * d, 24. * d, 12. * d, pct, ac, ch);
    } else {
        label(&mut layer, "AC", 157. * d, 24. * d, mid, 11. * d, 600, false, true);
    }
    menubar::draw_cc(&mut layer, 190. * d, mid, d);
    if dark {
        for px in layer.data_mut().chunks_exact_mut(4) {
            let a = px[3] / 10;
            px[..3].fill(a);
        }
    }
    gfx::blit_over(&mut p.as_mut(), &layer, 0, 0);
}

fn art_box(h: f32, playing: f32, hover: f32) -> (f32, f32) {
    (h * 0.64, h * (0.68 + 0.02 * playing + 0.012 * hover))
}

fn cover(pm: &mut PixmapMut, tf: Transform, art: &Pixmap, side: f32, opacity: f32) {
    let (w, h) = (art.width() as f32, art.height() as f32);
    let k = side / w.max(h);
    let pattern = Transform::from_row(k, 0., 0., k, -w * k * 0.5, -h * k * 0.5);
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    if let Some(path) = gfx::rrect(-w * k * 0.5, -h * k * 0.5, w * k, h * k, w.min(h) * k * 0.13) {
        paint.set_color(Color::from_rgba8(0, 0, 0, (65. * opacity) as u8));
        pm.fill_path(&path, &paint, FillRule::Winding, tf.pre_translate(0., 1.3), None);
        paint.shader = Pattern::new(art.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, opacity, pattern);
        pm.fill_path(&path, &paint, FillRule::Winding, tf, None);
        paint.set_color(Color::from_rgba8(255, 255, 255, (55. * opacity) as u8));
        pm.stroke_path(&path, &paint, &Stroke { width: 0.72, ..Default::default() }, tf, None);
    }
}

fn metadata(
    dst: &mut Pixmap,
    plate: &mut Pixmap,
    m: &crate::widget_data::Media,
    extra: f32,
    h: f32,
    d: f32,
    dark: bool,
) {
    let (cx, art_side) = art_box(h, 0., 0.);
    let side = (art_side * d).round();
    let pad = ((h * d - side) * 0.5).round();
    let left = (cx * d - side * 0.5).round();
    if m.art.is_none() {
        if let Some(path) = gfx::rrect(left, pad, side, side, side * 0.13) {
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            paint.set_color(Color::from_rgba8(146, 67, 225, 235));
            plate.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            label(plate, "♪", left, side, pad + side * 0.5, side * 0.54, 600, false, true);
        }
    }
    let x = ((h + 5.) * d).round();
    let limit = (extra * d - x - 3. * d).max(1.);
    let two = h >= 43. && !m.artist.trim().is_empty();
    let title_size = if m.title.chars().count() > 27 && limit > 210. * d { 12.5 } else { 13.5 };
    label(dst, &m.title, x, limit, h * d * if two { 0.345 } else { 0.5 }, title_size * d, 600, dark, false);
    if two {
        let gap = if m.playing && extra >= 118. { 20. * d } else { 0. };
        label(dst, &m.artist, x + gap, limit - gap, h * d * 0.68, 11.5 * d, 400, dark, false);
    }
}

fn label(dst: &mut Pixmap, text: &str, x: f32, max: f32, cy: f32, size: f32, weight: i32, dark: bool, center: bool) {
    let f = gfx::Font { face: gfx::ui_face(), px: (size * 2.).round() as i32, weight };
    let value = if dark { 18 } else { 255 };
    let mut s: String = text.chars().filter(|c| !c.is_control()).take(80).collect();
    if s.is_empty() {
        return;
    }
    let Some(img) = gfx::panel_text(&s, f, (value, value, value)) else { return };
    let mut img = img;
    if img.width() as f32 > max {
        let mut hi = s.chars().count();
        let mut lo = 0;
        let original = std::mem::take(&mut s);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let test: String = original.chars().take(mid).chain(['…']).collect();
            if gfx::measure(&test, f).0 as f32 <= max * 2. - 4. {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        s = original.chars().take(lo).chain(['…']).collect();
        let Some(short) = gfx::panel_text(&s, f, (value, value, value)) else { return };
        img = short;
    }
    let xx = if center { x + 0.5 * (max - img.width() as f32) } else { x };
    let paint = PixmapPaint { opacity: if weight < 500 { 0.78 } else { 1. }, ..Default::default() };
    dst.draw_pixmap(
        xx.round() as i32,
        (cy - img.height() as f32 / 2.).round() as i32,
        img.as_ref(),
        &paint,
        Transform::identity(),
        None,
    );
}

fn glyph(pm: &mut PixmapMut, tf: Transform, b: Button, ink: &Paint, t: f32) {
    let rect = |pm: &mut PixmapMut, x, y, w, h, r, stroke| {
        if let Some(path) = gfx::rrect(x, y, w, h, r) {
            if stroke {
                pm.stroke_path(&path, ink, &Stroke { width: 1.65, ..Default::default() }, tf, None);
            } else {
                pm.fill_path(&path, ink, FillRule::Winding, tf, None);
            }
        }
    };
    match b {
        System => {}
        Desktop => {
            rect(pm, -9., -7., 18., 12., 2.6, true);
            for sign in [-1., 1.] {
                let x = sign * (3.4 + t * 6.);
                rect(pm, x - 2.65, -3.3 + sign * (1. + 3. * t), 5.3, 4.6, 1.2, false);
            }
            rect(pm, -4.6, 7., 9.2, 1.7, 0.85, false);
        }
        Overview => {
            let split = 1.8 - 3.5 * t;
            rect(pm, -9. - t, -7.5 - t, 8.9 - 2. * t, 6.6 + split, 1.7, true);
            rect(pm, 2.9 - 2. * t, -7.5 + t, 6.1 + 3. * t, 15. - 2. * t, 1.7, true);
            rect(pm, -9. - t, 2.1 + split - t, 8.9 - 2. * t, 5.4 - split + 2. * t, 1.4, false);
        }
        Snip => {
            for sx in [-1., 1.] {
                for sy in [-1., 1.] {
                    let x = sx * (9. - 1.7 * t);
                    let y = sy * (8. - 1.7 * t);
                    let mut path = PathBuilder::new();
                    path.move_to(x - 4.5 * sx, y);
                    path.quad_to(x, y, x, y - 4.5 * sy);
                    if let Some(p) = path.finish() {
                        pm.stroke_path(
                            &p,
                            ink,
                            &Stroke { width: 1.95, line_cap: tiny_skia::LineCap::Round, ..Default::default() },
                            tf,
                            None,
                        );
                    }
                }
            }
            rect(pm, -2.5, -2.5, 5., 5., 2.5, true);
        }
        Lock => {
            let mut hook = PathBuilder::new();
            hook.move_to(-4., -1.);
            hook.line_to(-4., -4. - t);
            hook.cubic_to(-4., -10. - t, 4., -10. - t, 4., -4. - t);
            hook.line_to(4., -1. - 3.5 * t);
            if let Some(p) = hook.finish() {
                pm.stroke_path(
                    &p,
                    ink,
                    &Stroke { width: 1.9, line_cap: tiny_skia::LineCap::Round, ..Default::default() },
                    tf,
                    None,
                );
            }
            rect(pm, -6.5, -1.5, 13., 10., 2.5, true);
            rect(pm, -1., 1.5, 2., 4., 1., false);
        }
        _ => {
            let dir = if b == Previous { -1. } else { 1. };
            let x = if b == PlayPause { -6. } else { -4.6 };
            let tip = if b == PlayPause { 8. } else { 4.2 };
            let h = if b == PlayPause { 8. } else { 6.5 };
            let mut p = PathBuilder::new();
            p.move_to(x * dir, -h + 1.5);
            p.quad_to(x * dir, -h - 0.4, (x + 1.7) * dir, -h + 0.6);
            p.line_to(tip * dir, -1.25);
            p.quad_to((tip + 2.) * dir, 0., tip * dir, 1.25);
            p.line_to((x + 1.7) * dir, h - 0.6);
            p.quad_to(x * dir, h + 0.4, x * dir, h - 1.5);
            p.close();
            if let Some(path) = p.finish() {
                let spread = if b == PlayPause { 0. } else { 4.5 };
                pm.fill_path(&path, ink, FillRule::Winding, tf.pre_translate(-spread, 0.), None);
                if spread > 0. {
                    pm.fill_path(&path, ink, FillRule::Winding, tf.pre_translate(spread, 0.), None);
                }
            }
        }
    }
}

#[test]
fn status_is_not_refracted() {
    let mut panels = Panels::default();
    panels.update_status();
    for dpi in [1.0f32, 1.25, 1.5, 2.] {
        for free in [360., 100.] {
            let l = Layout::for_dock(960., 40., 58., free, [1.; 4], true).unwrap();
            let mut frame = Pixmap::new((960. * dpi) as u32, (80. * dpi) as u32).unwrap();
            panels.draw(l, &mut frame.as_mut(), Transform::from_scale(dpi, dpi), dpi, None, 0, None);
            let ink = panels.status_ink.as_ref().unwrap().1.clone();
            let glass = panels.layers[1].as_ref().unwrap().1.clone();
            let mut plain = Panels::default();
            plain.prepare(l, Transform::from_scale(dpi, dpi), dpi, None, 0, None);
            assert_eq!(glass.data(), plain.layers[1].as_ref().unwrap().1.data());
            assert!(ink.data().iter().any(|v| *v != 0));
            panels.lights[1] = (74., 26., 1.);
            frame.fill(Color::TRANSPARENT);
            panels.composite(l, &mut frame.as_mut(), dpi, 2);
            assert_eq!(ink.data(), panels.status_ink.as_ref().unwrap().1.data());
        }
    }
}

#[test]
#[ignore]
fn system_strip_preview() {
    let mut image = Pixmap::new(900, 300).unwrap();
    image.fill(Color::from_rgba8(78, 53, 39, 255));
    let mut panels = Panels::default();
    panels.update_status();
    for (n, free) in [410., 220., 96.].into_iter().enumerate() {
        let mut l = Layout::for_dock(750., 34. + 66. * n as f64, 52., free, [1.; 4], true).unwrap();
        l.right = 22.;
        l.solo = true;
        panels.draw(l, &mut image.as_mut(), Transform::from_scale(1.5, 1.5), 1.5, None, 0, None);
    }
    assert!(gfx::save_png("target/status-preview.png", 900, 300, image.data()));
    image.fill(Color::from_rgba8(78, 53, 39, 255));
    for (n, x) in [None, Some(72.), Some(111.)].into_iter().enumerate() {
        let mut l = Layout::for_dock(750., 34. + 66. * n as f64, 52., 410., [1.; 4], true).unwrap();
        l.right = 22.;
        l.solo = true;
        panels.lights[1] = (x.unwrap_or(0.), 26., if x.is_some() { 1. } else { 0. });
        panels.draw(l, &mut image.as_mut(), Transform::from_scale(1.5, 1.5), 1.5, None, 0, None);
    }
    assert!(gfx::save_png("target/status-hover.png", 900, 300, image.data()));
}

#[test]
fn cover_stays_inside_capsule_during_track_change() {
    for h in [34., 43., 46., 61., 64.] {
        let (x, s) = art_box(h, 1., 1.);
        for i in 0..=20 {
            let t = i as f32 / 20.;
            for (cx, dy, side) in [
                (x - h * 0.07 * t, h * 0.04 * t, s * (1. - 0.27 * t)),
                (x + h * 0.07 * t, h * 0.04 * t, s * (1. - 0.22 * t)),
            ] {
                assert!((h * 0.5 - cx + side * 0.5).hypot(dy + side * 0.5) < h * 0.46);
                assert!(cx + side * 0.5 <= h);
            }
        }
    }
}

#[test]
fn beat_only_matches_full_controls() {
    let mut panels = Panels::default();
    let mut bg = Pixmap::new(840, 192).unwrap();
    bg.fill(Color::from_rgba8(40, 48, 60, 255));
    let mut layout = Layout::new(560., 32., 61., 330.).unwrap().expanded(true);
    layout.right = 420.;
    panels.media = Some(crate::widget_data::Media {
        buttons: 7,
        source: String::new(),
        title: "Test".into(),
        artist: "Artist".into(),
        playing: true,
        art: Some(std::sync::Arc::new(bg.clone())),
        liked: None,
    });
    panels.motion.play = 1.;
    let mut partial = Pixmap::new(840, 192).unwrap();
    panels.draw(layout, &mut partial.as_mut(), Transform::from_scale(1.5, 1.5), 1.5, Some((&bg, 0., 0.)), 0, None);
    let before = partial.clone();
    panels.beat = 17;
    let mut full = Pixmap::new(840, 192).unwrap();
    panels.composite(layout, &mut full.as_mut(), 1.5, 2);
    let (k, _, _, _) = panels.layers[0].as_ref().unwrap();
    for y in k.y..k.y + k.h as i32 {
        let offset = ((y * 840 + k.x) * 4) as usize;
        partial.data_mut()[offset..offset + k.w as usize * 4].fill(0);
    }
    panels.composite(layout, &mut partial.as_mut(), 1.5, 1);
    assert!(before.data() != partial.data());
    assert!(partial.data() == full.data());
}

#[test]
#[ignore]
fn music_panel_snapshot() {
    use windows::Win32::System::Com::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut panels = Panels::default();
    panels.media = crate::widget_data::test_song();
    if let Some(m) = &panels.media {
        println!(
            "native=true, playing={}, cover={}, netease={}",
            m.playing,
            m.art.is_some(),
            crate::widget_data::netease(&m.source)
        );
    } else {
        panels.media = Some(crate::widget_data::Media {
            buttons: 7,
            source: String::new(),
            title: "晚风与远山 · Live".into(),
            artist: "Studio".into(),
            playing: false,
            art: None,
            liked: None,
        });
    }
    let mut image = Pixmap::new(840, 192).unwrap();
    for pass in 0..2 {
        let mut bg = Pixmap::new(840, 192).unwrap();
        let shade = if pass == 0 { 44 } else { 211 };
        bg.fill(Color::from_rgba8(shade + 24, shade + 6, shade, 255));
        let start = pass * 840 * 96 * 4;
        image.data_mut()[start..start + 840 * 96 * 4].copy_from_slice(&bg.data()[..840 * 96 * 4]);
        let mut l = Layout::new(560., 32. + 64. * pass as f64, 61., 330.).unwrap().expanded(true);
        l.right = 350.;
        if pass == 1 {
            l = l.extend(1.);
        }
        panels.inside = pass == 1;
        if pass == 1 {
            panels.proximity(Some(l), l.right, l.cy);
        }
        panels.accent = palette(panels.media.as_ref().and_then(|m| m.art.as_deref()));
        panels.point(if pass == 1 { l.light_at(l.left + l.transport() + 6. + 1.5 * l.pitch, l.cy) } else { None });
        panels.media.as_mut().unwrap().playing = pass == 1;
        if pass == 1 {
            println!("timeline={}", crate::widget_data::dock_progress(panels.media.as_ref().unwrap()).is_some());
        }
        panels.media.as_mut().unwrap().liked = Some(pass == 1);
        for _ in 0..14 {
            panels.advance(0.016, if pass == 1 { Some(Heart) } else { None }, None, false);
        }
        panels.draw(
            l,
            &mut image.as_mut(),
            Transform::from_scale(1.5, 1.5),
            1.5,
            Some((&bg, 0., 0.)),
            pass as u64,
            None,
        );
    }
    assert!(gfx::save_png("target/music_panel.png", 840, 192, image.data()));
}

#[test]
fn glass_pull_keeps_original_rim() {
    for scale in [1, 2, 3] {
        let (w, h) = (120 * scale, 61 * scale);
        for radius in [20., 29.] {
            let mut p = Pixmap::new(w, h).unwrap();
            let r = radius * scale as f32;
            let path = gfx::rrect(0., 0., w as f32, h as f32, r).unwrap();
            let mut ink = Paint { anti_alias: true, ..Default::default() };
            ink.set_color(Color::from_rgba8(70, 50, 118, 219));
            p.fill_path(&path, &ink, FillRule::Winding, Transform::identity(), None);
            ink.set_color(Color::from_rgba8(220, 221, 255, 200));
            p.stroke_path(
                &path,
                &ink,
                &Stroke { width: 1.1 * scale as f32, ..Default::default() },
                Transform::identity(),
                None,
            );
            for (i, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
                if px[3] == 219 {
                    px[0] = (i % w as usize % 110) as u8;
                }
            }
            let old = p.clone();
            for right in [true, false] {
                shoulder(&mut p.as_mut(), (0, 0, w as i32, h as i32), right, 1., r);
            }
            for (a, b) in old.data().chunks_exact(4).zip(p.data().chunks_exact(4)) {
                assert_eq!(a[3], b[3]);
                if a[3] != 219 {
                    assert_eq!(a, b);
                }
            }
            assert!(p.data() != old.data());
        }
    }
}

#[test]
fn optical_layers_preserve_alpha_and_clip_offscreen() {
    let mut scene = Pixmap::new(400, 60).unwrap();
    scene.fill(Color::from_rgba8(120, 84, 69, 255));
    transmit(&mut scene);
    let base = scene.clone();
    spill(&mut scene.as_mut(), (0, 0, 400, 60), [24, 128, 255, 120]);
    assert!(scene.data()[0] > base.data()[0]);
    assert_eq!(&scene.data()[1200..1600], &base.data()[1200..1600]);
    for (a, b) in scene.data().chunks_exact(4).zip(base.data().chunks_exact(4)) {
        assert_eq!(a[3], b[3]);
    }
    for x in [-500, -25, 0, 370, 460] {
        let rect = (x, -10, 160, 80);
        spill(&mut scene.as_mut(), rect, [210, 154, 83, 150]);
        for right in [false, true] {
            shoulder(&mut scene.as_mut(), rect, right, 1., 30.);
        }
    }
    assert!(scene.data().chunks_exact(4).all(|p| p[..3].iter().all(|c| *c <= p[3])));
}

#[test]
fn wing_retraction_matches_full_pixels() {
    let mut p = Panels::default();
    let mut bg = Pixmap::new(1000, 90).unwrap();
    bg.fill(Color::from_rgba8(71, 51, 32, 255));
    let scene = Some((&bg, 0., 0.));
    let mut sf = gfx::Surface::new(1000, 90).unwrap();
    sf.bytes().fill(0);
    let layout = Layout::new(1000., 45., 61., 270.).unwrap();
    p.draw(layout, &mut sf.pixmap(), Transform::identity(), 1., scene, 1, None);
    for t in [0.26, 0.76, 1.014, 1., 0.35, 0.72, 0.] {
        let l = layout.extend(t);
        p.revision += 1;
        // A null window has no compositor. Compare the DIB before presentation.
        let _ = p.refresh_controls(l, &mut sf, windows::Win32::Foundation::HWND::default(), 1., scene, 1, None);
        let mut full = Pixmap::new(1000, 90).unwrap();
        Panels::default().draw(l, &mut full.as_mut(), Transform::identity(), 1., scene, 1, None);
        assert!(sf.bytes() == full.data(), "partial mismatch at {t}");
    }
}
