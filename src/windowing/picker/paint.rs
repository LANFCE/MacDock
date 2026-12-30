//! 选择器玻璃底图、文本、关闭按钮、静态图和主图层提交。
use super::{ease_out, Hit, Picker, Picture, CELL_PAD, CLOSE_R, HEAD_H};
use crate::gfx::{self, Font};
use tiny_skia::{Color, FillRule, FilterQuality, Paint, Pixmap, PixmapMut, PixmapPaint, Stroke, Transform};

const RADIUS: f32 = 18.0;
const CELL_R: f32 = 12.0;
const RISE: f32 = 7.0; // it comes up this far as it fades in

fn paint_rgba(r: u8, g: u8, b: u8, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(b, g, r, a)); // BGRA surfaces
    p.anti_alias = true;
    p
}

/// Shadow and frosted dark glass for the panel: what was on screen there, blurred hard (`under`, the size of the
/// window), or plain dark glass without it.
pub(super) fn build_glass(
    under: Option<&Pixmap>,
    size: (u32, u32),
    s: f32,
    panel: (f32, f32, f32, f32),
) -> Option<Pixmap> {
    let (w, h) = size;
    let mut pm = Pixmap::new(w, h)?;
    let (x, y, pw, ph) = panel;
    let r = RADIUS * s;
    if let Some((sh, ox, oy)) = gfx::rrect_shadow(x, y + 7.0 * s, pw, ph, r, 16.0 * s, (0, 0, 0, 0x66)) {
        pm.draw_pixmap(ox as i32, oy as i32, sh.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    let flat;
    let under = match under.filter(|u| (u.width(), u.height()) == size) {
        Some(u) => u,
        None => {
            let mut p = Pixmap::new(w, h)?;
            p.fill(Color::from_rgba8(0x30, 0x30, 0x30, 0xFF));
            flat = p;
            &flat
        }
    };
    let (g, gx, gy) = gfx::panel_glass(under, x, y, pw, ph, r, 12. * s)?;
    // the shadow shows only around the panel: clear what is under the glass before putting it down
    if let Some(p) = gfx::rrect(x, y, pw, ph, r) {
        let mut clear = Paint::default();
        clear.anti_alias = true;
        clear.blend_mode = tiny_skia::BlendMode::Clear;
        pm.fill_path(&p, &clear, FillRule::Winding, Transform::identity(), None);
    }
    pm.draw_pixmap(gx, gy, g.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    gfx::panel_sheen(&mut pm.as_mut(), x, y, pw, ph, r);
    gfx::dock_edge(&mut pm.as_mut(), Transform::identity(), (x, y, pw, ph), r, 1.);
    Some(pm)
}

impl Picker {
    pub(super) fn render(&mut self) -> bool {
        let Some(mut sf) = self.surface.take() else {
            self.finish();
            return false;
        };
        if !self.drawn {
            self.titles();
            self.paint(&mut sf.pixmap());
        }
        // it rises into place as it fades in
        let dy = ((1.0 - ease_out(self.open)) * RISE * self.s).round() as i32;
        // 不允许把新布局的关闭按钮留在旧帧或不可见窗口上。
        if !sf.try_present(self.hwnd, self.pos.0, self.pos.1 + dy, self.alpha()) {
            self.finish();
            return false;
        }
        self.drawn = true;
        self.surface = Some(sf);
        true
    }

    /// Rasterize the titles that are missing or were cut for another cell width.
    pub(super) fn titles(&mut self) {
        let s = self.s;
        let font = Font { face: gfx::ui_face(), px: (12.0 * s).round() as i32, weight: 500 };
        let room = self.lay.cell_w - (2.0 * CELL_PAD + 2.0 * CLOSE_R + 8.0) * s;
        let key = self.lay.cell_w as u32;
        for c in &mut self.cells {
            if c.text.as_ref().is_some_and(|t| t.0 == key) {
                continue;
            }
            c.text =
                gfx::smooth_text(&crate::fan::fit(c.title.trim(), Font { px: font.px * 2, ..font }, room * 2.0), font)
                    .map(|p| (key, p));
        }
    }

    pub(super) fn paint(&self, pm: &mut PixmapMut) {
        let s = self.s;
        match self.glass.as_ref().filter(|g| (g.width(), g.height()) == (pm.width(), pm.height())) {
            Some(g) => pm.data_mut().copy_from_slice(g.data()),
            None => pm.fill(Color::TRANSPARENT),
        }
        let id = Transform::identity();
        for (i, c) in self.cells.iter().enumerate() {
            let (cx, cy) = self.cell_origin(i);
            let hovered = matches!(self.hover, Some(Hit::Cell(h)) | Some(Hit::Close(h)) if h == i);
            let fade = if c.closing.is_some() { 0.4 } else { 1.0 };
            if hovered {
                if let Some(p) =
                    gfx::rrect(cx + 1.0, cy + 1.0, self.lay.cell_w - 2.0, self.lay.cell_h - 2.0, CELL_R * s)
                {
                    pm.fill_path(&p, &paint_rgba(255, 255, 255, 0x2B), FillRule::Winding, id, None);
                }
            }
            if let Some((_, t)) = &c.text {
                let ty = cy + CELL_PAD * s + (HEAD_H * s - t.height() as f32) / 2.0;
                let pp = PixmapPaint { opacity: fade, ..Default::default() };
                pm.draw_pixmap(
                    (cx + (CELL_PAD + 3.0) * s).round() as i32,
                    ty.round() as i32,
                    t.as_ref(),
                    &pp,
                    id,
                    None,
                );
            }
            if hovered {
                // the close button: red under the pointer, as in a title bar
                let (bx, by) = self.close_centre(i);
                let on = self.hover == Some(Hit::Close(i));
                if let Some(circle) = tiny_skia::PathBuilder::from_circle(bx, by, CLOSE_R * s) {
                    let fill = if on { paint_rgba(0xFF, 0x45, 0x3A, 0xFF) } else { paint_rgba(255, 255, 255, 0x33) };
                    pm.fill_path(&circle, &fill, FillRule::Winding, id, None);
                }
                let d = 3.3 * s;
                let mut cross = tiny_skia::PathBuilder::new();
                cross.move_to(bx - d, by - d);
                cross.line_to(bx + d, by + d);
                cross.move_to(bx - d, by + d);
                cross.line_to(bx + d, by - d);
                if let Some(cross) = cross.finish() {
                    let st = Stroke { width: 1.4 * s, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
                    pm.stroke_path(&cross, &paint_rgba(255, 255, 255, if on { 0xFF } else { 0xE6 }), &st, id, None);
                }
            }
            // the picture box: DWM draws the live window over it; a minimized window's snapshot, or the app's
            // icon when there is neither, is drawn here
            let (tx, ty, tw, th) = self.lay.thumb;
            let (bx, by) = (cx + tx, cy + ty);
            if let Picture::Live(_, size) = &c.picture {
                let (x, y, w, h) = self.thumb_rect(i, *size);
                // a hairline frame the live picture sits in (it has square corners; this keeps its edge crisp)
                if let Some(p) = gfx::rrect(x - 1.0, y - 1.0, w + 2.0, h + 2.0, 2.0 * s) {
                    pm.fill_path(&p, &paint_rgba(0, 0, 0, 0x55), FillRule::Winding, id, None);
                }
                continue;
            }
            match &c.picture {
                Picture::Still(Some(p)) => {
                    let pp = PixmapPaint { opacity: 0.92 * fade, ..Default::default() };
                    pm.draw_pixmap(bx.round() as i32, by.round() as i32, p.as_ref(), &pp, id, None);
                }
                _ => {
                    if let Some(p) = gfx::rrect(bx, by, tw, th, 6.0 * s) {
                        pm.fill_path(&p, &paint_rgba(0, 0, 0, 0x4D), FillRule::Winding, id, None);
                    }
                    if let Some(ic) = &self.icon {
                        let side = th * 0.5;
                        let k = side / ic.width().max(ic.height()) as f32;
                        let t = Transform::from_row(
                            k,
                            0.0,
                            0.0,
                            k,
                            bx + (tw - ic.width() as f32 * k) / 2.0,
                            by + (th - ic.height() as f32 * k) / 2.0,
                        );
                        let pp = PixmapPaint { opacity: fade, quality: FilterQuality::Bicubic, ..Default::default() };
                        pm.draw_pixmap(0, 0, ic.as_ref(), &pp, t, None);
                    }
                }
            }
        }
    }
}
