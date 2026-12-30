//! 浮层面板即时模式绘制上下文、命中区域与图标缩放缓存。

use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

use super::{zoom, ACCENT, GLASS_R};
use crate::gfx::{self, rgba, Font};

pub fn white(a: u8) -> (u8, u8, u8, u8) {
    (255, 255, 255, a)
}

thread_local! {
    /// Images already scaled to a size, keyed by the source's address, a sample of its pixels and the size:
    /// a full-screen Launchpad draws 35 icons a frame and scaling them each time was most of a frame.
    static SCALED: std::cell::RefCell<std::collections::HashMap<(usize, u64, u32, u32), std::rc::Rc<Pixmap>>> = Default::default();
}

#[test]
fn tray_pixels_changed_in_the_same_buffer_invalidate_the_cache() {
    let mut p = Pixmap::new(32, 32).unwrap();
    let a = scaled(&p, 20, 20).unwrap();
    for y in 8..24 {
        p.data_mut()[(y * 32 + 8) * 4..(y * 32 + 24) * 4].fill(255);
    }
    let b = scaled(&p, 20, 20).unwrap();
    assert!(!std::rc::Rc::ptr_eq(&a, &b));
    assert_eq!(a.data()[4 * 210 + 3], 0);
    assert_eq!(b.data()[4 * 210 + 3], 255);
    assert!(std::rc::Rc::ptr_eq(&b, &scaled(&p, 20, 20).unwrap()));
}

fn scaled(img: &Pixmap, dw: u32, dh: u32) -> Option<std::rc::Rc<Pixmap>> {
    let d = img.data();
    // the address alone could be reused by another image after this one is dropped
    let mut sample = (img.width() as u64) << 32 | img.height() as u64;
    // For a 32x32 icon the previous stride sampled only its transparent
    // left column. Small dynamic icons need all their pixels in the key.
    if d.len() <= 96 * 96 * 4 {
        use std::hash::{DefaultHasher, Hasher};
        let mut hash = DefaultHasher::new();
        hash.write(d);
        sample ^= hash.finish();
    } else {
        // Keep large covers cheap. An odd pixel stride visits different columns.
        let step = ((d.len() / 4 / 32) | 1) * 4;
        for i in (0..d.len().saturating_sub(3)).step_by(step) {
            sample = sample.rotate_left(7) ^ u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as u64;
        }
    }
    let key = (d.as_ptr() as usize, sample, dw, dh);
    if let Some(p) = SCALED.with(|m| m.borrow().get(&key).cloned()) {
        return Some(p);
    }
    let mut small = Pixmap::new(dw, dh)?;
    if dw == dh && img.width() == img.height() && (dw..=96).contains(&img.width()) {
        gfx::sample_icon(img, &mut small, 0., 0., dw as f32);
    } else {
        let tf = Transform::from_scale(dw as f32 / img.width() as f32, dh as f32 / img.height() as f32);
        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        small.draw_pixmap(0, 0, img.as_ref(), &paint, tf, None);
    }
    let small = std::rc::Rc::new(small);
    SCALED.with(|m| {
        let mut m = m.borrow_mut();
        let bytes = small.data().len();
        if bytes > 512 * 1024 {
            return;
        }
        if m.len() >= 200 || bytes + m.values().map(|p| p.data().len()).sum::<usize>() > 3 * 1024 * 1024 {
            m.clear();
        }
        m.insert(key, small.clone());
    });
    Some(small)
}

pub(super) fn clear_scaled() {
    SCALED.with(|m| m.borrow_mut().clear());
}

/// Drawing context, in DIPs relative to the panel's content box.
pub struct Ui<'a> {
    pub(super) pm: tiny_skia::PixmapMut<'a>,
    pub(super) s: f32,
    pub(super) ox: f32,
    pub(super) oy: f32,
    pub(super) mouse: Option<(f32, f32)>,
    pub pressed: Option<u32>,
    pub(super) spots: &'a mut Vec<Spot>,
    pub w: f32, // content width
    /// scale for text: the same as `s`, except while the Launchpad zooms in (text keeps its size, only moves)
    pub(super) fs: f32,
    /// nothing is moving: scaled images may be remembered and reused
    pub(super) still: bool,
}

#[derive(Clone, Copy)]
pub struct Spot {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Ui<'_> {
    pub fn flow_offset(&mut self, dx: f32) {
        self.ox += dx;
    }
    // One pointer in content coordinates lights adjacent surfaces, including across gaps.
    pub fn light(
        &mut self,
        rect: (f32, f32, f32, f32),
        r: f32,
        center: (f32, f32),
        radius: f32,
        color: (u8, u8, u8, u8),
        rim: u8,
    ) {
        let tf = self.tf();
        gfx::glass_light(&mut self.pm, tf, rect, r, center, radius, color, rim);
    }

    pub(super) fn panel_light(&mut self, px: f32, py: f32, h: f32) {
        if let Some(p) = self.mouse {
            self.light(
                (-px + 1., -py + 1., self.w + 2. * px - 2., h + 2. * py - 2.),
                GLASS_R - 1.,
                p,
                122.,
                (188, 219, 255, if self.pressed.is_some() { 39 } else { 25 }),
                108,
            );
        }
    }

    /// Shared inset material. One gradient and a physical-pixel rim, no
    /// backdrop capture or offscreen surface for individual controls.
    pub fn inset(&mut self, x: f32, y: f32, w: f32, h: f32, light: bool, hot: bool) {
        use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};
        let r = (h * 0.5).min(19.);
        let Some(p) = gfx::rrect(x, y, w, h, r) else { return };
        let (a, b) = match (light, hot) {
            (true, true) => (192, 121),
            (true, false) => (149, 74),
            (false, true) => (65, 33),
            (false, false) => (38, 14),
        };
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x + w * 0.11, y + h),
            vec![GradientStop::new(0., rgba(white(a))), GradientStop::new(1., rgba((211, 229, 255, b)))],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let tf = self.tf();
            self.pm.fill_path(
                &p,
                &Paint { shader, anti_alias: true, ..Default::default() },
                FillRule::Winding,
                tf,
                None,
            );
        }
        if let Some(p) = self.mouse {
            self.light((x, y, w, h), r, p, 83., (226, 241, 255, if self.pressed.is_some() { 54 } else { 36 }), 174);
        }
        let stroke = 1. / self.s.max(1.);
        self.outline(
            x,
            y,
            w,
            h,
            (r - stroke * 0.5).max(0.),
            stroke,
            white(if light {
                151
            } else if hot {
                82
            } else {
                43
            }),
        );
    }

    pub fn symbol_button(&mut self, id: u32, cx: f32, cy: f32, glyph: char) {
        let over = self.hit(id, cx - 17., cy - 17., 34., 34.);
        self.inset(cx - 16., cy - 16., 32., 32., false, over);
        self.glyph(cx, cy, glyph, if self.pressed == Some(id) { 13. } else { 15. }, white(245));
    }
    fn tf(&self) -> Transform {
        Transform::from_row(self.s, 0.0, 0.0, self.s, self.ox * self.s, self.oy * self.s)
    }

    // Only a card being swiped needs its own clipped layer.
    pub fn swipe_card(&mut self, y: f32, h: f32, dx: f32, paint: impl FnOnce(&mut Ui)) {
        if dx <= 0. {
            paint(self);
            return;
        }
        self.layer(0., y, self.w, h, 1., 1., [0.; 4], |ui| {
            ui.ox -= dx;
            paint(ui);
        });
    }

    /// Draw `f` into a layer clipped to (`x`, `y`, `w`, `h`), then put it down at `opacity`, scaled by `zoom`
    /// about its middle, its edges fading out over `fade` DIPs (top, bottom, left, right: a scroll view's soft
    /// edges). Spots outside the rect are dropped, and the mouse only counts inside it.
    #[allow(clippy::too_many_arguments)]
    pub fn layer(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        zoom: f32,
        fade: [f32; 4],
        f: impl FnOnce(&mut Ui),
    ) {
        let s = self.s;
        let (dx0, dy0) = (((self.ox + x) * s).floor(), ((self.oy + y) * s).floor());
        let (dw, dh) = ((w * s).ceil() as u32 + 1, (h * s).ceil() as u32 + 1);
        let Some(mut pm) = Pixmap::new(dw, dh) else { return };
        let n0 = self.spots.len();
        let inside = |p: &(f32, f32)| p.0 >= x && p.0 < x + w && p.1 >= y && p.1 < y + h;
        {
            let mut ui = Ui {
                pm: pm.as_mut(),
                s,
                ox: self.ox - dx0 / s,
                oy: self.oy - dy0 / s,
                mouse: self.mouse.filter(inside),
                pressed: self.pressed,
                spots: &mut *self.spots,
                w: self.w,
                fs: self.fs,
                still: self.still,
            };
            f(&mut ui);
        }
        let added: Vec<Spot> = self.spots.drain(n0..).collect();
        for sp in added {
            let (l, t, r, b) = (sp.x.max(x), sp.y.max(y), (sp.x + sp.w).min(x + w), (sp.y + sp.h).min(y + h));
            if r > l && b > t {
                self.spots.push(Spot { id: sp.id, x: l, y: t, w: r - l, h: b - t });
            }
        }
        if opacity <= 0.0 {
            return;
        }
        // soft edges: scale whole rows and columns down (the data is premultiplied, so all four bytes)
        let smooth = |v: f32| v * v * (3.0 - 2.0 * v);
        let (fw, fh) = (dw as usize, dh as usize);
        let data = pm.data_mut();
        for (k, &f) in fade.iter().enumerate() {
            let n = (f * s).ceil() as usize;
            if n == 0 {
                continue;
            }
            for i in 0..n.min(if k < 2 { fh } else { fw }) {
                let a = smooth((i as f32 + 0.5) / n as f32);
                let m = (a * 256.0) as u32;
                if k < 2 {
                    let row = if k == 0 { i } else { fh - 1 - i };
                    for b in &mut data[row * fw * 4..(row + 1) * fw * 4] {
                        *b = ((*b as u32 * m) >> 8) as u8;
                    }
                } else {
                    let col = if k == 2 { i } else { fw - 1 - i };
                    for row in 0..fh {
                        let o = (row * fw + col) * 4;
                        for b in &mut data[o..o + 4] {
                            *b = ((*b as u32 * m) >> 8) as u8;
                        }
                    }
                }
            }
        }
        let quality = if (zoom - 1.0).abs() > 0.0005 {
            tiny_skia::FilterQuality::Bilinear
        } else {
            tiny_skia::FilterQuality::Nearest
        };
        let paint = PixmapPaint { opacity: opacity.min(1.0), quality, ..Default::default() };
        let (cx, cy) = (dw as f32 / 2.0, dh as f32 / 2.0);
        let tf = Transform::from_row(zoom, 0.0, 0.0, zoom, dx0 + cx - cx * zoom, dy0 + cy - cy * zoom);
        self.pm.draw_pixmap(0, 0, pm.as_ref(), &paint, tf, None);
    }

    pub fn pointer(&self) -> Option<(f32, f32)> {
        self.mouse
    }

    /// Name a clickable spot; returns whether the mouse is over it.
    pub fn hit(&mut self, id: u32, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.spots.push(Spot { id, x, y, w, h });
        self.mouse.is_some_and(|(mx, my)| mx >= x && mx < x + w && my >= y && my < y + h)
    }

    pub fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: (u8, u8, u8, u8)) {
        if c.3 == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(p) = gfx::rrect(x, y, w, h, r) {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
        }
    }

    pub fn gradient(
        &mut self,
        path: &tiny_skia::Path,
        from: (f32, f32),
        to: (f32, f32),
        colors: &[(f32, (u8, u8, u8, u8))],
    ) {
        use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};
        let stops = colors.iter().map(|&(v, c)| GradientStop::new(v, rgba(c))).collect();
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(from.0, from.1),
            Point::from_xy(to.0, to.1),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let tf = self.tf();
            self.pm.fill_path(
                path,
                &Paint { shader, anti_alias: true, ..Default::default() },
                FillRule::Winding,
                tf,
                None,
            );
        }
    }

    pub fn outline(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: (u8, u8, u8, u8)) {
        if let Some(p) = gfx::rrect(x + width / 2.0, y + width / 2.0, w - width, h - width, r) {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.stroke_path(&p, &paint, &Stroke { width, ..Default::default() }, tf, None);
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: (u8, u8, u8, u8)) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
        }
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: (u8, u8, u8, u8)) {
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        if let Some(p) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(rgba(c));
            paint.anti_alias = true;
            let tf = self.tf();
            self.pm.stroke_path(
                &p,
                &paint,
                &Stroke { width, line_cap: LineCap::Round, ..Default::default() },
                tf,
                None,
            );
        }
    }

    fn font(&self, size: f32, weight: i32, icons: bool) -> Font {
        Font { face: if icons { gfx::ICONS } else { gfx::ui_face() }, px: (size * self.fs).round() as i32, weight }
    }

    pub fn text_w(&self, s: &str, size: f32, weight: i32) -> f32 {
        gfx::measure(s, self.font(size, weight, false)).0 as f32 / self.fs
    }

    /// Text with its line box's top at y; returns its width. `max_w` > 0 cuts it with an ellipsis.
    pub fn text(&mut self, x: f32, y: f32, s: &str, size: f32, weight: i32, c: (u8, u8, u8, u8), max_w: f32) -> f32 {
        let f = self.font(size, weight, false);
        if max_w > 0.0 && gfx::measure(s, f).0 as f32 / self.fs > max_w {
            let mut s = s.to_string();
            while !s.is_empty() && gfx::measure(&format!("{s}…"), f).0 as f32 / self.fs > max_w {
                s.pop();
            }
            s.push('…');
            return self.draw_text(x, y, &s, f, c);
        }
        self.draw_text(x, y, s, f, c)
    }

    /// Rasterize small app labels at double resolution, then average each 2x2 block.
    pub fn app_label(&mut self, cx: f32, y: f32, label: &str, size: f32, color: (u8, u8, u8, u8), max_w: f32) {
        self.smooth_label(label, size, 400, color, Some(max_w), |w, _| (cx - w / 2.0, y));
    }

    pub fn smooth_label_width(&self, label: &str, size: f32) -> f32 {
        gfx::measure(label, self.font(size * 2.0, 400, false)).0 as f32 / (2.0 * self.s)
    }

    pub fn smooth_label_mid(
        &mut self,
        x: f32,
        cy: f32,
        label: &str,
        size: f32,
        color: (u8, u8, u8, u8),
        max_w: Option<f32>,
    ) -> f32 {
        self.smooth_label(label, size, 400, color, max_w, |_, h| (x, cy - h / 2.0))
    }

    pub fn heading(&mut self, x: f32, cy: f32, label: &str, size: f32, max_w: Option<f32>) -> f32 {
        self.smooth_label(label, size, 600, white(252), max_w, |_, h| (x, cy - h / 2.))
    }

    fn smooth_label(
        &mut self,
        label: &str,
        size: f32,
        weight: i32,
        color: (u8, u8, u8, u8),
        max_w: Option<f32>,
        position: impl FnOnce(f32, f32) -> (f32, f32),
    ) -> f32 {
        let font = self.font(size * 2.0, weight, false);
        let mut text = std::borrow::Cow::Borrowed(label);
        if let Some(max_w) = max_w {
            let limit = (max_w * self.s * 2.0) as i32;
            if gfx::measure(label, font).0 > limit {
                if gfx::measure("…", font).0 > limit {
                    return 0.0;
                }
                let shortened = text.to_mut();
                while shortened.pop().is_some() {
                    shortened.push('…');
                    if gfx::measure(shortened, font).0 <= limit {
                        break;
                    }
                    shortened.pop();
                }
            }
        }
        let Some(img) = gfx::panel_text(&text, font, (color.0, color.1, color.2)) else { return 0. };
        let width = gfx::measure(&text, font).0 as f32 / (2. * self.s);
        let (x, y) = position(width, img.height() as f32 / self.s);
        let px = ((self.ox + x) * self.s).round() as i32;
        let py = ((self.oy + y) * self.s).round() as i32;
        let paint = PixmapPaint { opacity: color.3 as f32 / 255., ..Default::default() };
        self.pm.draw_pixmap(px, py, img.as_ref(), &paint, Transform::identity(), None);
        width
    }

    /// Text vertically centred on cy.
    pub fn text_mid(
        &mut self,
        x: f32,
        cy: f32,
        s: &str,
        size: f32,
        weight: i32,
        c: (u8, u8, u8, u8),
        max_w: f32,
    ) -> f32 {
        let h = gfx::measure("Ag", self.font(size, weight, false)).1 as f32 / self.fs;
        self.text(x, cy - h / 2.0, s, size, weight, c, max_w)
    }

    /// Vector coordinates are in the same DIPs as the rest of the panel.
    pub fn mark(&mut self, path: tiny_skia::PathBuilder, c: (u8, u8, u8, u8), width: f32) {
        if let Some(p) = path.finish() {
            let mut ink = Paint::default();
            ink.anti_alias = true;
            ink.set_color(rgba(c));
            let tf = self.tf();
            if width > 0. {
                self.pm.stroke_path(
                    &p,
                    &ink,
                    &Stroke {
                        width,
                        line_cap: LineCap::Round,
                        line_join: tiny_skia::LineJoin::Round,
                        ..Default::default()
                    },
                    tf,
                    None,
                );
            } else {
                self.pm.fill_path(&p, &ink, FillRule::Winding, tf, None);
            }
        }
    }

    /// A Segoe Fluent Icons glyph centred on (cx, cy).
    pub fn glyph(&mut self, cx: f32, cy: f32, g: char, size: f32, c: (u8, u8, u8, u8)) {
        let f = self.font(size, 400, true);
        let s = g.to_string();
        let (w, h) = gfx::measure(&s, f);
        self.draw_text(cx - w as f32 / self.fs / 2.0, cy - h as f32 / self.fs / 2.0, &s, f, c);
    }

    fn draw_text(&mut self, x: f32, y: f32, s: &str, f: Font, c: (u8, u8, u8, u8)) -> f32 {
        let Some(t) = gfx::text_ex(s, f, (c.0, c.1, c.2)) else { return 0.0 };
        let w = (t.width() as f32 - 2.0) / self.fs;
        let paint = PixmapPaint { opacity: c.3 as f32 / 255.0, ..Default::default() };
        let px = ((self.ox + x) * self.s).round() as i32;
        let py = ((self.oy + y) * self.s).round() as i32;
        self.pm.draw_pixmap(px, py, t.as_ref(), &paint, Transform::identity(), None);
        w
    }

    /// An image (premultiplied BGRA) scaled into the box.
    pub fn grid_icon(&mut self, img: &Pixmap, x: f32, y: f32, side: f32) {
        let (px, py) = ((self.ox + x) * self.s, (self.oy + y) * self.s);
        if self.still || !zoom::zoom_icon(&mut self.pm, img, px, py, side * self.s) {
            self.image(img, x, y, side, side);
        }
    }

    pub fn image(&mut self, img: &Pixmap, x: f32, y: f32, w: f32, h: f32) {
        let (dw, dh) = ((w * self.s).round() as u32, (h * self.s).round() as u32);
        if self.still && dw > 0 && dh > 0 && dw <= 512 && dh <= 512 {
            if let Some(small) = scaled(img, dw, dh) {
                let px = ((self.ox + x) * self.s).round() as i32;
                let py = ((self.oy + y) * self.s).round() as i32;
                self.pm.draw_pixmap(px, py, (*small).as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                return;
            }
        }
        let sx = w * self.s / img.width() as f32;
        let sy = h * self.s / img.height() as f32;
        let tf = Transform::from_row(sx, 0.0, 0.0, sy, (self.ox + x) * self.s, (self.oy + y) * self.s);
        let quality = if self.still { tiny_skia::FilterQuality::Bicubic } else { tiny_skia::FilterQuality::Bilinear };
        let paint = PixmapPaint { quality, ..Default::default() };
        self.pm.draw_pixmap(0, 0, img.as_ref(), &paint, tf, None);
    }

    /// A row that lights up under the mouse (macOS menu bar extra item); returns whether it is hovered.
    pub fn row(&mut self, id: u32, x: f32, y: f32, w: f32, h: f32) -> bool {
        let hov = self.hit(id, x, y, w, h);
        if hov {
            self.fill(x, y, w, h, 8.0, white(0x1C));
        }
        hov
    }

    /// An image drawn into (x, y, w, h), clipped to the rounded box `clip` (x, y, w, h) with radius r.
    pub fn image_rounded(&mut self, img: &Pixmap, x: f32, y: f32, w: f32, h: f32, clip: (f32, f32, f32, f32), r: f32) {
        let s = self.s;
        let Some(mut mask) = tiny_skia::Mask::new(self.pm.width(), self.pm.height()) else { return };
        if let Some(p) = gfx::rrect((self.ox + clip.0) * s, (self.oy + clip.1) * s, clip.2 * s, clip.3 * s, r * s) {
            mask.fill_path(&p, FillRule::Winding, true, Transform::identity());
        }
        let sx = w * s / img.width() as f32;
        let sy = h * s / img.height() as f32;
        let tf = Transform::from_row(sx, 0.0, 0.0, sy, (self.ox + x) * s, (self.oy + y) * s);
        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        self.pm.draw_pixmap(0, 0, img.as_ref(), &paint, tf, Some(&mask));
    }

    pub fn divider(&mut self, y: f32) {
        let w = self.w;
        self.fill(0.0, y, w, 1.0, 0.0, white(0x1A));
    }

    /// macOS switch, 36x20 at (x, y).
    pub fn switch(&mut self, id: u32, x: f32, y: f32, on: bool) {
        self.hit(id, x, y, 36.0, 20.0);
        let track = if on { (ACCENT.0, ACCENT.1, ACCENT.2, 255) } else { white(0x40) };
        self.fill(x, y, 36.0, 20.0, 10.0, track);
        let kx = if on { x + 36.0 - 18.0 } else { x + 2.0 };
        self.circle(kx + 8.0, y + 11.0, 8.0, (0, 0, 0, 0x30));
        self.circle(kx + 8.0, y + 10.0, 8.0, white(255));
    }

    /// Wi-Fi bars as a dot and two arcs, dimmed past `bars`.
    pub fn battery(&mut self, x: f32, y: f32, w: f32, h: f32, pct: u8, plugged: bool, charging: bool) {
        let s = self.s;
        crate::menubar::draw_battery(
            &mut self.pm,
            (self.ox + x) * s,
            (self.oy + y) * s,
            w * s,
            h * s,
            pct,
            plugged,
            charging,
        );
    }

    /// Height of one text line at this size.
    pub fn line_h(&self, size: f32, weight: i32) -> f32 {
        gfx::measure("Ag", self.font(size, weight, false)).1 as f32 / self.fs
    }

    pub fn wrapped_lines(&self, s: &str, size: f32, weight: i32, max_w: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut cur = String::new();
        for word in s.split_whitespace() {
            let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if self.text_w(&next, size, weight) <= max_w {
                cur = next;
                continue;
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            // Chinese sentences can span several lines without a space.
            for ch in word.chars() {
                let prev = cur.len();
                cur.push(ch);
                if prev > 0 && self.text_w(&cur, size, weight) > max_w {
                    cur.truncate(prev);
                    lines.push(std::mem::take(&mut cur));
                    cur.push(ch);
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        lines
    }

    /// Word-wrapped text; returns the height used.
    pub fn text_wrap(
        &mut self,
        x: f32,
        y: f32,
        s: &str,
        size: f32,
        weight: i32,
        c: (u8, u8, u8, u8),
        max_w: f32,
    ) -> f32 {
        let lh = self.line_h(size, weight);
        let lines = self.wrapped_lines(s, size, weight, max_w);
        for (i, l) in lines.iter().enumerate() {
            self.text(x, y + i as f32 * lh, l, size, weight, c, 0.0);
        }
        lines.len() as f32 * lh
    }

    pub fn wifi(&mut self, x: f32, y: f32, w: f32, h: f32, bars: u8, off: bool) {
        let s = self.s;
        crate::menubar::draw_wifi(&mut self.pm, (self.ox + x) * s, (self.oy + y) * s, w * s, h * s, bars, off);
    }
}
