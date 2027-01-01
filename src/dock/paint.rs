//! 合成托板、图标、徽章和控件，维护帧缓存与提交失败恢复。
use super::*;

impl Dock {
    fn frame_key(
        &self,
        plate_top: f64,
        plate_bottom: f64,
        win_x: f64,
        win_y: f64,
        slide: f64,
        px: (u32, u32),
    ) -> Vec<u64> {
        let f = |v: f64| v.to_bits();
        let mut k = vec![
            px.0 as u64,
            px.1 as u64,
            f(win_x),
            f(win_y),
            f(slide),
            f(plate_top),
            f(plate_bottom),
            f(self.plate_left),
            self.glint.map_or(u64::MAX, f),
            f(self.glint_power),
            f(self.plate_w),
            f(self.seps.iter().sum::<f64>() + self.seps.len() as f64 * 1e5),
            f(self.label_alpha),
            f(self.label_at.0),
            f(self.label_at.1),
            self.hovered.map_or(u64::MAX, |h| h as u64),
            self.label.as_ref().map_or(0, |l| l.1.data().as_ptr() as u64),
            self.frost.as_ref().map_or(0, |p| p.data().as_ptr() as u64),
            self.dragging as u64 | (self.drag_out as u64) << 1,
            f(self.drag_x),
        ];
        for it in &self.items {
            let pressed = self.pressed.as_deref() == Some(it.key.as_str());
            k.extend([
                f(it.x),
                f(it.size),
                f(it.presence),
                f(it.dot),
                f(it.dots),
                f(it.bounce_t),
                it.attention_bounce as u64
                    | (pressed as u64) << 1
                    | (it.badge as u64) << 2
                    | ((it.attention_pending && self.cfg.badges) as u64) << 40,
                it.icon.as_ref().map_or(0, |i| Rc::as_ptr(i) as u64),
                it.badge_text.as_ref().map_or(0, |t| t.1.data().as_ptr() as u64),
            ]);
        }

        k.push(self.panels.track);

        k.push(self.fullscreen as u64);
        k.push((crate::snow::active(&self.cfg) || self.snow.melting) as u64);
        k.push(self.snow.gen);
        // A colour change or a transfer across a gap redraws glass, not icons.
        k.push(u32::from_le_bytes(self.panels.ambient()) as u64);
        k.extend(self.panels.edge_light().map(|v| (v * 128.).round() as u64));
        // Keep the beat separate from user interaction in the control cache.
        k.push(self.panels.revision.wrapping_mul(0x9E3779B97F4A7C15).wrapping_add(self.panels.beat));
        k.push(self.snow.flight);
        k.push(self.backdrop_gen); // Last six values do not affect the cached icons.
        k
    }

    pub(super) fn width(&self, scale: impl Fn(&Item) -> f64) -> f64 {
        let (b, gap) = (self.b(), self.gap());
        let mut w = 0.0;
        for it in &self.items {
            if it.sep_before {
                w += gap + 1.0;
            }
            w += (b * scale(it) * it.wide + gap) * it.presence;
        }
        (w - gap).max(0.0)
    }

    fn paint_failed(&mut self) {
        self.drawn.clear();
        self.over = None;
        self.retry_paint = Some(Instant::now() + Duration::from_millis(100));
        unsafe {
            SetTimer(self.hwnd, TIMER_REPAINT, 110, None);
        }
        self.park_if_retracted();
    }

    fn park_if_retracted(&mut self) {
        // A failed transparent frame leaves the last visible bitmap on screen.
        // Keep edge polling alive and restore only after an accepted frame.
        if self.hide >= 1. && !self.parked {
            self.parked = true;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            crate::snow::dock_rim(self.hwnd, None, None);
        }
    }

    pub(super) fn render(&mut self, plate_top: f64, plate_bottom: f64, first_reveal: Option<EdgeCapture>) {
        if self.retry_paint.is_some_and(|deadline| Instant::now() < deadline) {
            self.park_if_retracted();
            return;
        }
        let dpi = self.dpi;
        let (pw, ph) = ((self.win_w * dpi).round() as u32, (self.win_h * dpi).round() as u32);
        // Allocate the staging surface only if a changed frame needs painting.
        // Cache the filtered label while the same icon is hovered.
        if let Some(i) = self.hovered.filter(|_| self.label_hold == 0.) {
            let item = &self.items[i];
            let name = if item.key == "trash" || item.key == "downloads" || item.launch.as_deref() == Some(APPS_ITEM) {
                crate::i18n::t(&item.name)
            } else {
                &item.name
            };
            if self.label.as_ref().map(|l| l.0.as_str()) != Some(name) {
                let font = Font { face: gfx::ui_face(), px: (14.0 * dpi).round() as i32, weight: 400 };
                self.label = gfx::smooth_text(name, font).map(|p| (name.to_string(), p));
            }
        }
        // badge numbers, rasterized at the largest size they get drawn at
        let b = self.b();
        let badge_h = b * 0.38;
        let badge_px = (badge_h * 0.64 * dpi * self.profile.zoom.unwrap_or(self.cfg.magnify)).round() as i32;
        for it in &mut self.items {
            if it.badge > 0 && it.badge_text.as_ref().map(|t| t.0) != Some(it.badge) {
                let s = if it.badge > 999 { "999+".to_string() } else { it.badge.to_string() };
                it.badge_text =
                    gfx::text_ex(&s, Font { face: gfx::ui_face(), px: badge_px.max(6), weight: 600 }, (255, 255, 255))
                        .map(|p| (it.badge, p));
            }
        }

        let (win_x, win_y) = (self.win_x(), self.win_y());
        let slide = self.slide();
        let pressed_key = self.pressed.clone();

        // Re-rendering the plate costs ~10 ms of CPU on battery; when nothing it depends on has changed
        // (pointer resting on the dock, or the dock awake only because something else animates), skip it.
        let key = self.frame_key(plate_top, plate_bottom, win_x, win_y, slide, (pw, ph));
        if !self.drawn.is_empty() && key == self.drawn {
            return;
        }
        // only what is behind the plate changed: keep the icon layer, redraw just the glass under it
        let mut only_backdrop =
            self.over.is_some() && key.len() == self.drawn.len() && key[..key.len() - 6] == self.drawn[..key.len() - 6];
        if self.surface.as_ref().map(|s| (s.w, s.h)) != Some((pw, ph)) {
            self.surface = Surface::new(pw.max(1), ph.max(1));
            if self.surface.is_none() {
                self.paint_failed();
                return;
            }
        }
        let rev = key.len() - 3;
        if self.drawn.len() == key.len()
            && self.drawn[..rev] == key[..rev]
            && self.drawn[rev + 1..] == key[rev + 1..]
            && !crate::snow::active(&self.cfg)
            && !self.snow.melting
            && self.hide == 0.
            && self.hovered.is_none()
            && self.label_alpha == 0.
        {
            if let (Some(layout), Some(sf)) = (self.controls(), self.surface.as_mut()) {
                let scene = self.behind.as_ref().map(|c| {
                    (
                        &c.3,
                        (win_x * dpi).round() as f32 - c.0.left as f32,
                        (win_y * dpi).round() as f32 - c.0.top as f32,
                    )
                });
                if self.panels.refresh_controls(
                    layout,
                    sf,
                    self.hwnd,
                    dpi as f32,
                    scene,
                    self.backdrop_gen,
                    self.cfg.dock_tint_rgba(self.system_dark),
                ) {
                    self.drawn = key;
                    return;
                }
            }
        }
        self.last_paint = Instant::now();
        let edge = self.edge();
        let vertical = edge.vertical();
        let (sox, soy) = self.slide_offset();
        let (plx, ply, plw, plh) = self.plate_box();
        let icon_at = |along: f64, size: f64, bounce: f64| {
            let outer = match edge {
                DockEdge::Bottom => ply + plh,
                DockEdge::Left => plx,
                DockEdge::Right => plx + plw,
            };
            let cross = crate::config::icon_cross(edge, outer, icon_pad(edge), size, bounce);
            match edge {
                DockEdge::Bottom => (along, cross),
                DockEdge::Left | DockEdge::Right => (cross, along),
            }
        };
        let controls = self.controls();
        let Some(surface) = self.surface.as_mut() else { return };
        let mut pm = surface.pixmap();
        pm.fill(Color::TRANSPARENT);

        let base = Transform::from_scale(dpi as f32, dpi as f32).pre_translate(sox as f32, soy as f32);
        let (pl, pt, pwid, phgt) = (plx as f32, ply as f32, plw as f32, plh as f32);
        let radius = plate_radius(edge) as f32;
        let plate = gfx::rrect(pl, pt, pwid, phgt, radius);
        // colours are (b, g, r, a): the surface is BGRA
        let white = |a: u8| Color::from_rgba8(255, 255, 255, a);

        if let Some(plate) = &plate {
            // soft drop shadow: stacked, growing, faint pills (cheap stand-in for a blur, redrawn every frame).
            // Only the ring outside the plate is filled: the glass covers the rest.
            for i in 1..=6 {
                let g = i as f32 * if vertical { 0.95 } else { 1.18 };
                let ring = gfx::rrect(pl - g, pt - g + 1.5, pwid + g * 2.0, phgt + g * 2.0, radius + g).map(|outer| {
                    let mut pb = PathBuilder::new();
                    pb.push_path(&outer);
                    pb.push_path(plate);
                    pb.finish()
                });
                if let Some(p) = ring.flatten() {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    paint.set_color(Color::from_rgba8(
                        0,
                        0,
                        0,
                        ((8 - i) as f32 * if vertical { 1. } else { 1.65 }).round() as u8,
                    ));
                    pm.fill_path(&p, &paint, FillRule::EvenOdd, base, None);
                }
            }
            // what is behind the plate, in screen px: the wallpaper, then every app window there, live
            let (rl, rt, rr, rb) = match edge {
                DockEdge::Bottom => (
                    win_x,
                    win_y + if self.panels.lift() > 0. { 0. } else { ply },
                    win_x + self.win_w,
                    win_y + ply + plh,
                ),
                DockEdge::Left | DockEdge::Right => (win_x + plx, win_y + ply, win_x + plx + plw, win_y + ply + plh),
            };
            let region = windows::Win32::Foundation::RECT {
                left: (rl * dpi).floor() as i32,
                top: (rt * dpi).floor() as i32,
                right: (rr * dpi).ceil() as i32,
                bottom: (rb * dpi).ceil() as i32,
            };
            let glass_id = self.glass.as_ref().map_or(0, |g| g.data().as_ptr() as usize);
            let cached =
                self.behind.as_ref().is_some_and(|c| c.0 == region && c.1 == self.backdrop_gen && c.2 == glass_id)
                    && self.backdrop.as_ref().filter(|_| self.cfg.live_glass).is_none_or(|b| b.region() == region);
            if !cached {
                self.behind = None;
                self.bd_seed_until = None;
            }
            let fresh = if cached {
                None
            } else {
                self.glass.as_ref().and_then(|g| {
                    if self.wall_strip.as_ref().is_none_or(|w| w.0 != region || w.1 != glass_id) {
                        let mut strip = Pixmap::new(
                            (region.right - region.left).max(1) as u32,
                            (region.bottom - region.top).max(1) as u32,
                        )?;
                        let (sx, sy, ox, oy) = self.glass_map;
                        strip.draw_pixmap(
                            0,
                            0,
                            g.as_ref(),
                            &PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() },
                            Transform::from_scale(sx, sy).post_translate(
                                (self.display.rect.left - region.left) as f32 + ox,
                                (self.display.rect.top - region.top) as f32 + oy,
                            ),
                            None,
                        );
                        self.wall_strip = Some((region, glass_id, strip));
                    }
                    let mut seed = None;
                    if let Some(b) = self.backdrop.as_mut().filter(|_| self.cfg.live_glass) {
                        if self.hidden || self.hide >= 1.0 {
                            b.clear();
                        } else {
                            if region != b.region() {
                                if crate::desktop_slide::active() && !b.has_pixels() {
                                    unsafe {
                                        SetTimer(self.hwnd, TIMER_BACKDROP_RECHECK, 180, None);
                                    }
                                } else {
                                    b.update(region);
                                    // Before presenting the first slide-in frame the plate is
                                    // still offscreen. Bridge device creation with just this band,
                                    // never a previous window, and never sample the Dock itself.
                                    if let Some(capture) = first_reveal.filter(|_| !b.has_pixels()) {
                                        let (w, h) = (region.right - region.left, region.bottom - region.top);
                                        if w > 0 && h > 0 {
                                            seed = capture(region.left, region.top, w as u32, h as u32);
                                        }
                                        if seed.is_some() {
                                            // Even an inaccessible source must not freeze this image.
                                            let ttl = 450;
                                            self.bd_seed_until = Some(Instant::now() + Duration::from_millis(ttl));
                                            unsafe {
                                                SetTimer(self.hwnd, TIMER_BACKDROP_RECHECK, ttl as u32, None);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let mut comp = match seed {
                        Some(pm) => pm,
                        None => self.wall_strip.as_ref()?.2.clone(),
                    };
                    if let Some(b) = self.backdrop.as_ref().filter(|_| self.cfg.live_glass) {
                        b.draw(region, &mut comp);
                    }
                    // Use one stable low-pass filter across wallpaper and window layers (keep crisp for ice glass).
                    if !self.cfg.dock_ice_glass {
                        gfx::blur(&mut comp, gfx::frost((5.0 * dpi as f32).clamp(4., 10.)));
                    }
                    Some(comp)
                })
            };
            if let Some(c) = fresh {
                self.behind = Some((region, self.backdrop_gen, glass_id, c));
            }
            let d = dpi as f32;
            let gkey = [
                glass_key_px((pl + sox as f32) * d),
                glass_key_px((pt + soy as f32) * d),
                glass_key_px(pwid * d),
                glass_key_px(phgt * d),
                glass_key_px(win_x as f32 * d) ^ glass_key_px(win_y as f32 * d).rotate_left(16),
                (self.backdrop_gen as u32)
                    ^ (glass_id as u32)
                    ^ (self.cfg.dock_ice_glass as u32)
                    ^ ((self.cfg.dock_ice_refract as u32) << 1),
            ];
            if !cached || !fresh_used(&self.glass_layer, &gkey) {
                self.glass_layer = if self.cfg.dock_ice_glass {
                    self.behind
                        .as_ref()
                        .map(|c| &c.3)
                        .and_then(|g| {
                            gfx::ice_liquid_glass(
                                g,
                                (pl + sox as f32) * d,
                                (pt + soy as f32) * d,
                                pwid * d,
                                phgt * d,
                                radius * d,
                                ((win_x * dpi) as f32, (win_y * dpi) as f32),
                                (region.left as f32, region.top as f32),
                                d,
                                self.cfg.dock_ice_refract as f32 / 100.0,
                            )
                        })
                        .map(|(p, x, y)| (gkey, p, x, y))
                } else {
                    self.behind
                        .as_ref()
                        .map(|c| &c.3)
                        .and_then(|g| {
                            gfx::dock_glass(
                                g,
                                (pl + sox as f32) * d,
                                (pt + soy as f32) * d,
                                pwid * d,
                                phgt * d,
                                radius * d,
                                gfx::dock_band(phgt.min(pwid)) * d,
                                ((win_x * dpi) as f32, (win_y * dpi) as f32),
                                (region.left as f32, region.top as f32),
                            )
                        })
                        .map(|(mut p, x, y)| {
                            gfx::finish_dock(&mut p, (pt + soy as f32) * d - y as f32, phgt * d);
                            if !vertical {
                                controls::transmit(&mut p);
                            }
                            (gkey, p, x, y)
                        })
                };
            }
            let glass = self.glass_layer.as_ref();
            if let Some((_, layer, gx, gy)) = glass {
                gfx::blit_over(&mut pm, layer, *gx, *gy);
                if let Some(x) = self.glint.filter(|_| !vertical && !self.cfg.reduce_motion && !self.cfg.dock_ice_glass)
                {
                    gfx::moving_lens(
                        &mut pm,
                        layer,
                        (*gx, *gy),
                        (((x + sox) * dpi) as f32, (pt + soy as f32 + phgt * 0.43) * d),
                        ((pl + sox as f32) * d, (pt + soy as f32) * d, pwid * d, phgt * d),
                        d,
                        self.glint_power as f32,
                    );
                }
            } else if let Some(fr) = &self.frost {
                let (fx, fy) =
                    ((self.screen_w / fr.width() as f64) as f32, (self.screen_h / fr.height() as f64) as f32);
                let mut paint = Paint::default();
                paint.anti_alias = true;
                paint.shader = Pattern::new(
                    fr.as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    1.0,
                    Transform::from_scale(fx, fy).post_translate(
                        (self.display.rect.left as f64 / dpi - win_x - sox) as f32,
                        (self.display.rect.top as f64 / dpi - win_y - soy) as f32,
                    ),
                );
                pm.fill_path(plate, &paint, FillRule::Winding, base, None);
            }
            // the tint the user picked (Settings → Dock → Glass tint); none by default: clear glass as in 0.7.0
            if let Some((r, g, b, a)) = self.cfg.dock_tint_rgba(self.system_dark) {
                let mut paint = Paint::default();
                paint.anti_alias = true;
                paint.set_color(Color::from_rgba8(b, g, r, a)); // the surface is BGRA
                pm.fill_path(plate, &paint, FillRule::Winding, base, None);
            } else if gfx::material()[3] == 0 {
                // Borderless macOS look: whisper-soft translucent milky veil so the Dock pill
                // stays gently visible over dark wallpapers/apps without drawing a hard outer ring.
                let vis = (100u8.saturating_sub(gfx::material()[0])) as f32;
                let a = (vis * 0.72).round().clamp(0.0, 56.0) as u8;
                if a > 0 {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    paint.set_color(Color::from_rgba8(255, 255, 255, a));
                    pm.fill_path(plate, &paint, FillRule::Winding, base, None);
                }
            }
        }
        // The cached lens already contains its sky reflection. Only frost needs this pass.
        if let Some(shape) = plate.as_ref().filter(|_| self.glass_layer.is_none()) {
            if let Some(shader) = tiny_skia::LinearGradient::new(
                tiny_skia::Point::from_xy(pl, pt),
                tiny_skia::Point::from_xy(pl, pt + phgt),
                vec![
                    tiny_skia::GradientStop::new(0., Color::from_rgba8(255, 255, 255, 51)),
                    tiny_skia::GradientStop::new(0.22, Color::from_rgba8(255, 251, 240, 18)),
                    tiny_skia::GradientStop::new(0.74, Color::TRANSPARENT),
                    tiny_skia::GradientStop::new(1., Color::from_rgba8(237, 223, 215, 28)),
                ],
                tiny_skia::SpreadMode::Pad,
                Transform::identity(),
            ) {
                pm.fill_path(
                    shape,
                    &Paint { shader, anti_alias: true, ..Default::default() },
                    FillRule::Winding,
                    base,
                    None,
                );
            }
        }
        // Avoid a second reflection over the refracted bottom lens.
        if !self.cfg.reduce_motion && (vertical || self.glass_layer.is_none()) {
            let mut weight = 0.;
            let mut center = 0.;
            for item in &self.items {
                let w = (item.scale - 1.).powi(2) * item.presence;
                weight += w;
                center += (item.x + item.size * 0.5) * w;
            }
            if let Some(cursor) = self.glint {
                let bias = (0.28 + weight * 0.42) * self.glint_power;
                center += cursor * bias;
                weight += bias;
            }
            if weight > 0.0001 {
                let (along, start, span, rim) = match edge {
                    DockEdge::Bottom => (sox, plx, plw, ply + soy),
                    DockEdge::Left => (soy, ply, plh, plx + sox + plw),
                    DockEdge::Right => (soy, ply, plh, plx + sox),
                };
                let cx = ((center / weight + along) * dpi) as f32;
                let y = (rim * dpi) as f32;
                let s = dpi as f32;
                let left = ((start + along + radius as f64) * dpi) as f32;
                let right = ((start + along + span - radius as f64) * dpi) as f32;
                let strength = (weight as f32 * 2.5).min(1.) * 0.34;
                let (width, height) = (pm.width() as i32, pm.height() as i32);
                let pixels = pm.data_mut();
                let (length, cross) = if vertical { (height, width) } else { (width, height) };
                for step in 0..(7. * s).ceil() as i32 {
                    let j = if matches!(edge, DockEdge::Left) {
                        y.ceil() as i32 - 1 - step
                    } else {
                        y.floor() as i32 + step
                    };
                    if !(0..cross).contains(&j) {
                        continue;
                    }
                    let fall = (1. - ((j as f32 + 0.5 - y).abs() / (7. * s))).max(0.).powi(2);
                    for i in ((cx - 95. * s).max(left) as i32).max(0)..((cx + 95. * s).min(right) as i32).min(length) {
                        let taper = ((i as f32 - left).min(right - i as f32) / (15. * s)).clamp(0., 1.);
                        let u = (i as f32 - cx) / (95. * s);
                        let shine = strength * fall * taper * (1. - u * u).max(0.).powi(2);
                        let focus = (1. - (u * 2.3).powi(2)).max(0.).powi(2);
                        let off = (if vertical { i * width + j } else { j * width + i }) as usize * 4;
                        let a = pixels[off + 3] as f32;
                        // Let the rim reflection bend the live background very slightly.
                        let inward = if matches!(edge, DockEdge::Left) { -1 } else { 1 };
                        let sample = j + inward * ((2. + 4. * focus) * s).ceil() as i32;
                        if !(0..cross).contains(&sample) {
                            continue;
                        }
                        let src = (if vertical { i * width + sample } else { sample * width + i }) as usize * 4;
                        for k in 0..3 {
                            let c = pixels[off + k] as f32;
                            let bent = c + (pixels[src + k] as f32 - c) * shine * 1.6
                                - c * shine * (0.18 + 0.38 * (1. - focus));
                            let gleam = shine * (0.68 + focus * [1.08, 0.94, 0.79][k]);
                            pixels[off + k] = (bent + (a - bent) * gleam).clamp(0., a) as u8;
                        }
                    }
                }
            }
        }
        // The running dot is light on dark glass and dark on light glass, as on macOS. Decide it per icon from
        // the glass just drawn right under the dot: one guess from the whole wallpaper strip missed a light patch
        // behind the plate (issue #8), and could not follow windows moving behind the live glass.
        {
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let px = pm.data_mut();
            let r = (3.0 * dpi).round().max(1.0) as i32;
            for it in self.items.iter_mut().filter(|i| i.size >= 0.5) {
                let (dcx, dcy) = match edge {
                    DockEdge::Bottom => (it.x + it.size / 2.0, ply + plh - 5.0),
                    DockEdge::Left => (plx + 3.5, it.x + it.size / 2.0),
                    DockEdge::Right => (plx + plw - 3.5, it.x + it.size / 2.0),
                };
                let cx = ((dcx + sox) * dpi).round() as i32;
                let cy = ((dcy + soy) * dpi).round() as i32;
                let dark = dot_dark_on(px, w, h, cx, cy, r, it.dot_dark).unwrap_or(!self.system_dark);
                if dark != it.dot_dark {
                    it.dot_dark = dark;
                    only_backdrop = false;
                }
            }
        }
        if let Some(layout) = controls {
            let scene = self.behind.as_ref().map(|c| {
                (&c.3, (win_x * dpi).round() as f32 - c.0.left as f32, (win_y * dpi).round() as f32 - c.0.top as f32)
            });
            let bounds = (
                ((pl + sox as f32) * dpi as f32).round() as i32,
                ((pt + soy as f32) * dpi as f32).round() as i32,
                (pwid * dpi as f32).round() as i32,
                (phgt * dpi as f32).round() as i32,
            );
            controls::spill(&mut pm, bounds, self.panels.ambient());
            for (i, a) in self.panels.edge_light().into_iter().enumerate() {
                if a > 0. {
                    let x = if i == 0 { pl + 2. } else { pl + pwid - 2. };
                    gfx::glass_light(
                        &mut pm,
                        base,
                        (pl, pt, pwid, phgt),
                        radius,
                        (x, pt + phgt * 0.44),
                        phgt * 1.6,
                        (186, 227, 255, (46. * a) as u8),
                        (145. * a) as u8,
                    );
                    controls::shoulder(&mut pm, bounds, i == 1, a, radius * dpi as f32);
                }
            }
            self.panels.draw(
                layout,
                &mut pm,
                base,
                dpi as f32,
                scene,
                self.backdrop_gen,
                self.cfg.dock_tint_rgba(self.system_dark),
            );
        } else {
            self.panels.clear();
        }
        // everything over the glass goes on its own layer, kept for frames where only the backdrop changed
        let mut over = self
            .over
            .take()
            .filter(|o| (o.width(), o.height()) == (pw, ph))
            .or_else(|| Pixmap::new(pw.max(1), ph.max(1)));
        if let (false, Some(over)) = (only_backdrop, over.as_mut()) {
            over.fill(Color::TRANSPARENT);
            let backdrop_sample = pm.data_mut();
            let mut pm = over.as_mut();

            if plate.is_some() {
                let edge_shine = gfx::material()[3] as f32 / 50.;
                if edge_shine > 0.01 && !self.cfg.dock_ice_glass {
                    gfx::plate_edge(
                        &mut pm,
                        base,
                        (pl, pt, pwid, phgt),
                        radius,
                        dpi as f32,
                        (if vertical { 1. } else { 0.42 }) * edge_shine,
                    );
                }
                if (crate::snow::active(&self.cfg) || self.snow.melting) && !vertical {
                    // Christmas: snow lying along the top of the dock (the pointer brushes it off)
                    self.snow.draw(
                        &mut pm,
                        base,
                        crate::dock_snow::Plate { left: pl, top: pt, width: pwid, radius },
                        !self.system_dark,
                    );
                }
            }
            for &sx in &self.seps {
                // The system theme can be light while the actual wallpaper is dark.
                let (ax, ay) = if vertical { (pl + pwid * 0.5, sx as f32) } else { (sx as f32, pt + phgt * 0.5) };
                let mut at = Point::from_xy(ax, ay);
                base.map_point(&mut at);
                let dark_ink = dot_dark_on(
                    backdrop_sample,
                    pw as i32,
                    ph as i32,
                    at.x as i32,
                    at.y as i32,
                    (dpi * 2.).ceil() as i32,
                    !self.system_dark,
                )
                .unwrap_or(!self.system_dark);
                let pad = if vertical { phgt.min(pwid) * 0.24 } else { (phgt * 0.16).round() };
                let r = if vertical {
                    Rect::from_xywh(pl + pad, sx as f32 - 0.5, pwid - 2. * pad, 1.0)
                } else {
                    Rect::from_xywh(sx as f32 - 0.5, pt + pad, 1.0, phgt - 2. * pad)
                };
                if let Some(r) = r {
                    let mut paint = Paint::default();
                    paint.set_color(if dark_ink { Color::from_rgba8(32, 32, 32, 0x66) } else { white(0x74) });
                    // Fractional one-pixel separators can have no full interior pixel.
                    pm.fill_path(
                        &tiny_skia::PathBuilder::from_rect(r),
                        &paint,
                        tiny_skia::FillRule::Winding,
                        base,
                        None,
                    );
                }
            }

            // the dragged icon is drawn last so it floats over its neighbours
            let last = pressed_key.as_ref().and_then(|k| self.items.iter().position(|i| &i.key == k));
            let order = (0..self.items.len()).filter(|&i| Some(i) != last).chain(last);
            let mut badges_to_draw = Vec::new();
            // Explicit festive mode retains coloured lights; automatic weather
            // uses the same contrast-aware running indicators all year.
            let festive = self.cfg.seasonal == "on";
            for idx in order {
                let it = &mut self.items[idx];
                if it.size < 0.5 {
                    continue;
                }
                let is_pressed = pressed_key.as_deref() == Some(it.key.as_str());
                let bounce = {
                    // same as bounce_of, inlined: self is partly borrowed
                    if it.attention_bounce {
                        let cur = it.bounce_t % ATTENTION_CYCLE;
                        if cur < ATTENTION_HOP {
                            b * 0.9 * (std::f64::consts::PI * cur / ATTENTION_HOP).sin()
                        } else {
                            0.0
                        }
                    } else if it.bounce_t > 0.0 {
                        b * launch_height(it.bounce_t)
                    } else {
                        0.0
                    }
                };
                let along = if is_pressed && self.dragging { self.drag_x - it.size / 2.0 } else { it.x };
                let (ix, iy) = icon_at(along, it.size, bounce);
                let opacity = if is_pressed {
                    if self.dragging {
                        if self.drag_out {
                            0.45
                        } else {
                            0.9
                        }
                    } else {
                        0.6
                    }
                } else {
                    (it.presence * 1.3).min(1.0)
                };
                if let Some(ic) = &it.icon {
                    let (dw, dh) = (ic.width() as f64, ic.height() as f64);
                    // a wide chip that has not been rebuilt yet still has to sit inside one square slot
                    let (s, dx, dy) = if vertical && dw > dh + 0.5 {
                        let s = it.size / dw.max(dh);
                        (s as f32, ((it.size - dw * s) / 2.0) as f32, ((it.size - dh * s) / 2.0) as f32)
                    } else {
                        ((it.size / dh) as f32, 0.0, 0.0)
                    };
                    if !vertical && it.wide <= 1. && !(is_pressed && self.dragging) && it.size >= 8. {
                        let color = gfx::icon_reflection(ic);
                        let mut foot = Point::from_xy(
                            (ix + it.size * 0.5) as f32,
                            (ply + plh - icon_pad(edge) - it.size * 0.045) as f32,
                        );
                        base.map_point(&mut foot);
                        gfx::icon_contact(
                            &mut pm,
                            (foot.x, foot.y),
                            (it.size * dpi) as f32,
                            color,
                            opacity as f32
                                * (0.77 + 0.21 * (it.scale - 1.).clamp(0., 1.) as f32)
                                * (1. - (bounce / b * 1.45).clamp(0., 1.) as f32),
                        );
                    }
                    let tf = base.pre_translate(ix as f32 + dx, iy as f32 + dy).pre_scale(s, s);
                    let pp =
                        PixmapPaint { opacity: opacity as f32, quality: FilterQuality::Bilinear, ..Default::default() };
                    let mut at = Point::from_xy(ix as f32, iy as f32);
                    base.map_point(&mut at);
                    let aligned = bounce == 0.
                        && self.hide == 0.
                        && it.wide == 1.
                        && !self.dragging
                        && (it.x - it.slot_x).abs() < 0.01
                        && (it.size - b).abs() < 0.01;
                    let (sx, sy) = if aligned { (at.x.round(), at.y.round()) } else { (at.x, at.y) };
                    let sampled = it.wide == 1.
                        && dw == dh
                        && opacity == 1.
                        && !self.dragging
                        && IconSample::draw(&mut it.sample, &mut pm, ic, sx, sy, (it.size * dpi) as f32);
                    if !sampled {
                        pm.draw_pixmap(0, 0, ic.as_ref().as_ref(), &pp, tf, None);
                    }
                }
                let a = it.dot * it.presence;
                if a > 0.01 {
                    // macOS: a small light dot on dark glass, a dark one on light glass. One per window up to three:
                    // as a window opens the dots move apart and the new one fades in beside them (it.dots is eased)
                    let count = it.dots.max(1.0);
                    let radius = 1.95 - 0.23 * (count - 1.0).min(1.0);
                    for k in 0..count.ceil() as usize {
                        let ak = a * (count - k as f64).clamp(0.0, 1.0);
                        let dx = (k as f64 - (count - 1.0) / 2.0) * DOT_STEP;
                        let (dcx, dcy) = match edge {
                            DockEdge::Bottom => (ix + it.size / 2.0 + dx, ply + plh - 5.0),
                            DockEdge::Left => (plx + 3.5, iy + it.size / 2.0 + dx),
                            DockEdge::Right => (plx + plw - 3.5, iy + it.size / 2.0 + dx),
                        };
                        let Some(c) = PathBuilder::from_circle(dcx as f32, dcy as f32, radius as f32) else { continue };
                        let mut paint = Paint::default();
                        paint.anti_alias = true;
                        if festive {
                            // Christmas: fairy lights in red, green and gold along the dock (BGRA)
                            let (b, g, r) = [(0x3A, 0x3A, 0xE8), (0x58, 0xB8, 0x2E), (0x40, 0xC4, 0xF5)][(idx + k) % 3];
                            paint.set_color(Color::from_rgba8(b, g, r, (0xF0 as f64 * ak) as u8));
                        } else if it.dot_dark {
                            paint.set_color(Color::from_rgba8(0x22, 0x1C, 0x1C, (0xDE as f64 * ak) as u8));
                        } else {
                            paint.set_color(Color::from_rgba8(0xF2, 0xF2, 0xF2, (0xE0 as f64 * ak) as u8));
                        }
                        pm.fill_path(&c, &paint, FillRule::Winding, base, None);
                    }
                }
                if it.badge > 0 || (it.attention_pending && self.cfg.badges) {
                    badges_to_draw.push((idx, ix, iy, opacity));
                }
            }

            // badges over every icon (a neighbour's corner overlaps them), under the label
            for (idx, ix, iy, op) in badges_to_draw {
                let it = &self.items[idx];
                if it.badge == 0 {
                    let radius = (it.size as f32 * 0.11).clamp(3., 7.);
                    let (cx, cy) = ((ix + it.size * 0.89) as f32, (iy + it.size * 0.115) as f32);
                    for (r, c) in [(radius + 1.0, (255, 255, 255, 219)), (radius, (53, 56, 246, 255))] {
                        if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
                            let mut paint = Paint { anti_alias: true, ..Default::default() };
                            paint.set_color(Color::from_rgba8(c.0, c.1, c.2, (c.3 as f64 * op) as u8));
                            pm.fill_path(&path, &paint, FillRule::Winding, base, None);
                        }
                    }
                    continue;
                }
                let Some((_, txt)) = &it.badge_text else { continue };
                let s = it.size / b; // scaled with the icon
                let h = badge_h * s;
                let text_scale = s / self.profile.zoom.unwrap_or(self.cfg.magnify); // text was rasterized for the fully magnified size
                let (tw, th) = (txt.width() as f64 / dpi * text_scale, txt.height() as f64 / dpi * text_scale);
                let bw = (tw + 2.0 * 0.26 * h).max(h);
                let bx = ix + it.size * 0.94 - bw * 0.72;
                let by = iy + it.size * 0.05 - h * 0.32;
                if let Some(pill) = gfx::rrect(bx as f32, by as f32, bw as f32, h as f32, (h / 2.0) as f32) {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    // soft shadow: a slightly bigger, faint dark pill one pixel down
                    if let Some(sh) = gfx::rrect(
                        (bx - 0.5) as f32,
                        (by + 0.5) as f32,
                        (bw + 1.0) as f32,
                        (h + 1.0) as f32,
                        (h / 2.0 + 0.5) as f32,
                    ) {
                        paint.set_color(Color::from_rgba8(0, 0, 0, (0x30 as f64 * op) as u8));
                        pm.fill_path(&sh, &paint, FillRule::Winding, base, None);
                    }
                    paint.set_color(Color::from_rgba8(0x30, 0x3B, 0xFF, (255.0 * op) as u8)); // macOS system red
                    pm.fill_path(&pill, &paint, FillRule::Winding, base, None);
                }
                let tx = bx + (bw - tw) / 2.0;
                let ty = by + (h - th) / 2.0 - h * 0.02;
                let k = (text_scale / dpi) as f32; // pixmap pixels → DIPs, then to the badge's scale
                let tf = base.pre_translate(tx as f32, ty as f32).pre_scale(k, k);
                let pp = PixmapPaint { opacity: op as f32, quality: FilterQuality::Bilinear, ..Default::default() };
                pm.draw_pixmap(0, 0, txt.as_ref(), &pp, tf, None);
            }

            // tooltip label above the hovered icon; fades out where it was
            if let (Some(i), Some((_, txt))) = (self.hovered.filter(|_| self.label_hold == 0.), &self.label) {
                let it = &self.items[i];
                let (lw, lh) = (txt.width() as f64 / dpi + 22.0, txt.height() as f64 / dpi + 10.0);
                let (ix, iy) = icon_at(it.x, it.size, 0.0);
                self.label_at = match edge {
                    DockEdge::Bottom => {
                        let lx =
                            (it.x + it.size * it.wide / 2.0 - lw / 2.0).clamp(4.0, (self.win_w - lw - 4.0).max(4.0));
                        (lx, iy - lh - 10.0, lw, lh)
                    }
                    DockEdge::Left => {
                        let ly = (it.x + it.size / 2.0 - lh / 2.0).clamp(4.0, (self.win_h - lh - 4.0).max(4.0));
                        ((ix + it.size + 10.0).min((self.win_w - lw - 4.0).max(4.0)), ly, lw, lh)
                    }
                    DockEdge::Right => {
                        let ly = (it.x + it.size / 2.0 - lh / 2.0).clamp(4.0, (self.win_h - lh - 4.0).max(4.0));
                        ((ix - lw - 10.0).max(4.0), ly, lw, lh)
                    }
                };
            }
            if self.label_alpha > 0.01 {
                if let Some((_, txt)) = &self.label {
                    let (lx, ly, lw, lh) = self.label_at;
                    let la = self.label_alpha;
                    if let Some(bg) = gfx::rrect(lx as f32, ly as f32, lw as f32, lh as f32, 7.0) {
                        let mut paint = Paint::default();
                        paint.anti_alias = true;
                        paint.set_color(Color::from_rgba8(0x2A, 0x26, 0x26, (0xD8 as f64 * la) as u8));
                        pm.fill_path(&bg, &paint, FillRule::Winding, base, None);
                        paint.set_color(white((0x40 as f64 * la) as u8));
                        pm.stroke_path(&bg, &paint, &Stroke { width: 0.8, ..Default::default() }, base, None);
                    }
                    let tf = Transform::from_translate(
                        ((lx + 11.0 + sox) * dpi).round() as f32,
                        ((ly + 5.0 + soy) * dpi).round() as f32,
                    );
                    pm.draw_pixmap(
                        0,
                        0,
                        txt.as_ref(),
                        &PixmapPaint { opacity: la as f32, ..Default::default() },
                        tf,
                        None,
                    );
                }
            }
        }
        if let Some(o) = &over {
            gfx::over_sparse(pm.data_mut(), o.data());
        }
        self.over = over;
        if crate::snow::active(&self.cfg) && !vertical {
            self.snow.draw_flakes(&mut pm, base, self.win_h as f32, !self.system_dark);
        }
        let (x, y) = ((win_x * dpi).round() as i32, (win_y * dpi).round() as i32);
        if !surface.try_present(self.hwnd, x, y, 255) {
            self.paint_failed();
            return;
        }
        self.drawn = key;
        self.retry_paint = None;
        if self.parked && !self.hidden {
            self.parked = false;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        crate::snow::dock_rim(
            self.hwnd,
            (!vertical && self.hide < 1.).then_some(crate::snow::Rim {
                left: x + (plx * dpi).round() as i32,
                top: y + ((ply + soy) * dpi).round() as i32,
                width: (plw * dpi).round() as i32,
                height: (plh * dpi).round() as i32,
                scale: dpi as f32,
                alpha: (255. * (1. - self.hide)) as u8,
            }),
            Some((surface, x, y)),
        );
    }
}
