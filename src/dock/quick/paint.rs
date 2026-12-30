//! 快捷应用轮盘 DWM 预览缩略图、毛玻璃背景与轮盘渲染绘制。

use std::f32::consts::FRAC_PI_4;
use std::time::Instant;

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Transform};
use windows::Win32::Foundation::{HWND, RECT};

use super::gesture::{gfx_motion, valid_window, Gesture, Target};
use super::layout::Layout;
use super::{tr, Item};
use crate::gfx;

pub(super) struct Preview(pub(super) isize);
impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail(self.0);
        }
    }
}
impl Preview {
    pub(super) fn show(host: HWND, target: Target, pos: Layout) -> Option<Self> {
        use windows::Win32::Graphics::Dwm::*;
        if !valid_window(target.0, target.1) {
            return None;
        }
        unsafe {
            let t = Self(DwmRegisterThumbnail(host, target.0).ok()?);
            let size = DwmQueryThumbnailSourceSize(t.0).ok()?;
            if size.cx <= 0 || size.cy <= 0 {
                return None;
            }
            let scale = pos.s * (84. / size.cx as f32).min(46. / size.cy as f32);
            let (x, y) = ((size.cx as f32 * scale / 2.).round() as i32, (size.cy as f32 * scale / 2.).round() as i32);
            let c = pos.size as i32 / 2;
            DwmUpdateThumbnailProperties(
                t.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: 1 | 4 | 8,
                    rcDestination: RECT { left: c - x, top: c - y, right: c + x, bottom: c + y },
                    opacity: 255,
                    fVisible: true.into(),
                    ..Default::default()
                },
            )
            .ok()?;
            Some(t)
        }
    }
}

fn disc(pm: &mut tiny_skia::PixmapMut, x: f32, y: f32, r: f32, rgba: [u8; 4]) {
    if let Some(path) = PathBuilder::from_circle(x, y, r) {
        let mut paint = Paint::default();
        // Surface holds BGRA pixels for UpdateLayeredWindow.
        paint.set_color_rgba8(rgba[2], rgba[1], rgba[0], rgba[3]);
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}
pub(super) fn action_label(count: usize, index: usize, closed: bool) -> String {
    match count {
        0 if closed => tr("Window closed", "窗口已关闭").into(),
        0 => tr("Launch app", "启动应用").into(),
        1 => tr("Switch window", "切换窗口").into(),
        _ => format!("{} / {} {}", index.min(count - 1) + 1, count, tr("windows", "个窗口")),
    }
}
pub(super) fn backdrop(pos: Layout, capture: bool) -> Option<Pixmap> {
    let n = pos.size;
    let c = n as f32 / 2.;
    let r = 140. * pos.s;
    let edge = c - r;
    let mut pm = Pixmap::new(n, n)?;
    let mut under = if let Some(mut p) = capture.then(|| gfx::capture_screen(pos.x, pos.y, n, n)).flatten() {
        gfx::blur(&mut p, 22. * pos.s);
        p
    } else {
        Pixmap::new(n, n)?
    };
    if !capture {
        under.fill(tiny_skia::Color::from_rgba8(90, 58, 42, 255));
    }
    let (pane, x, y) = gfx::panel_glass(&under, edge, edge, r * 2., r * 2., r, 10. * pos.s)?;
    pm.draw_pixmap(x, y, pane.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    disc(&mut pm.as_mut(), c, c, r, [16, 23, 42, 110]);
    gfx::panel_sheen(&mut pm.as_mut(), edge, edge, r * 2., r * 2., r);
    gfx::plate_edge(&mut pm.as_mut(), Transform::identity(), (edge, edge, r * 2., r * 2.), r, 1., 0.24);
    disc(&mut pm.as_mut(), c, c, 62. * pos.s, [255, 255, 255, 23]);
    disc(&mut pm.as_mut(), c, c, 61. * pos.s, [12, 18, 35, 182]);
    Some(pm)
}
fn image(pm: &mut tiny_skia::PixmapMut, p: &Pixmap, x: f32, y: f32, k: f32, opacity: f32) {
    pm.draw_pixmap(
        0,
        0,
        p.as_ref(),
        &PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, opacity, ..Default::default() },
        Transform::from_row(k, 0., 0., k, x - p.width() as f32 * k * 0.5, y - p.height() as f32 * k * 0.5),
        None,
    )
}
impl Gesture {
    pub(super) fn paint(&mut self, pins: &[Item], slots: &[Option<usize>; 8], h: HWND, now: Instant) {
        let s = self.pos.s;
        let c = self.pos.size as f32 / 2.;
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        let t = if !gfx_motion() {
            1.
        } else if let Some(end) = self.fade {
            self.browse.opened * (1. - now.duration_since(end).as_secs_f32() / 0.065).clamp(0., 1.)
        } else {
            1. - (1. - now.duration_since(self.start).as_secs_f32() / 0.105).clamp(0., 1.).powi(3)
        };
        if self.fade.is_none() {
            self.browse.opened = t;
        }
        let mut pm = self.surface.pixmap();
        if self.glass.is_none() {
            self.glass = backdrop(self.pos, true);
        }
        let Some(glass) = &self.glass else { return };
        pm.data_mut().copy_from_slice(glass.data());
        let light = self.browse.light;
        let strength = light.0.hypot(light.1).min(1.);
        if strength > 0.02 {
            use tiny_skia::{Color, GradientStop, Point, RadialGradient, SpreadMode};
            let x = c + light.0 / strength * 101. * s;
            let y = c + light.1 / strength * 101. * s;
            let at = Point::from_xy(x, y);
            if let (Some(path), Some(shader)) = (
                PathBuilder::from_circle(c, c, 139. * s),
                RadialGradient::new(
                    at,
                    at,
                    67. * s,
                    vec![
                        GradientStop::new(0., Color::from_rgba8(240, 250, 255, (92. * strength) as u8)),
                        GradientStop::new(0.38, Color::from_rgba8(218, 239, 255, (67. * strength) as u8)),
                        GradientStop::new(0.70, Color::from_rgba8(167, 213, 255, (19. * strength) as u8)),
                        GradientStop::new(1., Color::from_rgba8(150, 200, 255, 0)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ),
            ) {
                let mut paint = Paint::default();
                paint.shader = shader;
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        let amt = if gfx_motion() { 1. - (-dt * 34.).exp() } else { 1. };
        for (i, k) in self.weights.iter_mut().enumerate() {
            *k += ((if self.selected == Some(i) { 1. } else { 0. }) - *k) * amt;
        }
        for (i, slot) in slots.iter().enumerate() {
            let selected = self.selected == Some(i);
            let k = self.weights[i];
            let shift = (self.weights[(i + 7) % 8] - self.weights[(i + 1) % 8]) * 0.058;
            let (sin, cos) = (i as f32 * FRAC_PI_4 + shift).sin_cos();
            let radius = (20. + (81. + 6. * k) * t) * s;
            let (x, y) = (c + radius * sin, c - radius * cos);
            let Some(j) = slot else {
                for (w, h) in [(5., 1.), (1., 5.)] {
                    if let Some(rect) = tiny_skia::Rect::from_xywh(x - w * s, y - h * s, 2. * w * s, 2. * h * s) {
                        let mut pen = Paint::default();
                        pen.set_color_rgba8(255, 255, 255, (95. + 100. * k) as u8);
                        pm.fill_rect(rect, &pen, Transform::identity(), None);
                    }
                }
                continue;
            };
            let it = &pins[*j];
            if k > 0.01 {
                disc(&mut pm, x, y, 31. * s, [235, 249, 255, (32. * k) as u8]);
                disc(&mut pm, x, y, 30.3 * s, [22, 32, 55, (46. * k) as u8]);
            }
            if let Some(icon) = &it.icon {
                let scale = (40. + 12. * k) * s * (0.52 + t * 0.48) / icon.width().max(icon.height()) as f32;
                image(
                    &mut pm,
                    icon,
                    x,
                    y,
                    scale,
                    if !self.browse.windows[i].is_empty() || selected { 1. } else { 0.68 },
                );
            } else {
                disc(&mut pm, x, y, 15. * s, [140, 162, 195, 180]);
            }
            if !self.browse.windows[i].is_empty() {
                disc(&mut pm, x, y + (25. + 5. * k) * s, 2.1 * s, [255, 255, 255, 244]);
            }
            if selected {
                let font = gfx::Font { face: gfx::ui_face(), px: (14. * s).round() as i32, weight: 600 };
                if self.labels[i].is_none() {
                    let mut font = font;
                    while font.px > (10. * s) as i32 && gfx::smooth_text_width(&it.name, font) > 108. * s as f64 {
                        font.px -= 1;
                    }
                    let (label, _) = crate::switcher::fit_name(&it.name, font, 146. * s);
                    self.labels[i] = gfx::smooth_text(&label, font);
                }
                let b = &mut self.browse;
                let has = b.preview.is_some();
                if let Some(text) = &self.labels[i] {
                    image(
                        &mut pm,
                        text,
                        c,
                        c - if has { 35. } else { 9. } * s,
                        ((if has { 82. } else { 104. }) * s / text.width() as f32).min(1.),
                        1.,
                    );
                }
                if b.detail.is_none() {
                    let count = b.windows[i].len();
                    let status = action_label(count, b.index, self.running[i]);
                    b.detail = gfx::smooth_text(
                        &status,
                        gfx::Font { face: gfx::ui_face(), px: (11. * s).round() as i32, weight: 500 },
                    );
                }
                if let Some(text) = &b.detail {
                    image(
                        &mut pm,
                        text,
                        c,
                        c + if has { 35. } else { 12. } * s,
                        ((if has { 82. } else { 104. }) * s / text.width() as f32).min(1.),
                        0.9,
                    );
                }
            }
        }
        if self.selected.and_then(|i| slots[i]).is_none() {
            let b = &mut self.browse;
            if b.detail.is_none() {
                b.detail = gfx::smooth_text(
                    tr("Cancel", "取消操作"),
                    gfx::Font { face: gfx::ui_face(), px: (13. * s).round() as i32, weight: 500 },
                );
            }
            if let Some(text) = &b.detail {
                image(&mut pm, text, c, c, 1., 0.90);
            }
        }
        self.surface.present_alpha(h, self.pos.x, self.pos.y, (255. * t) as u8);
    }
}
