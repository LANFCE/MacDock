//! Software backdrop behind each live DWM thumbnail. This never touches
//! the window contents, DComp transform, hit testing, or input timing.
use super::{height, width, RECT};
use tiny_skia::PixmapMut;

#[cfg(test)]
thread_local! {
    pub(super) static FULL_HEIGHT:std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Backdrop {
    pub(super) dest: RECT,
    pub(super) scale: f32,
    pub(super) tilt: f32,
    pub(super) depth: f32,
    pub(super) wide: bool,
    pub(super) active: bool,
    pub(super) lift: f32,
    pub(super) reveal: f32,
    pub(super) lean: f32,
    pub(super) count: usize,
}

impl Backdrop {
    pub(super) fn paint(self, pm: &mut PixmapMut) {
        let band = if self.wide { RepeatBand::find(pm, &self) } else { None };
        self.draw(pm, band);
    }

    fn draw(self, pm: &mut PixmapMut, band: Option<RepeatBand>) {
        let Self { dest, scale: u, tilt, depth, wide, active, lift: z, reveal, lean, count } = self;
        let (tw, th) = (width(dest), height(dest));
        let cut = th as f32 * 0.105 * lean;
        let a = |alpha: f32| (alpha * reveal) as u8;
        let skip = band.as_ref().map_or(0., |b| b.skip as f32);
        let mut edge = |dx: f32, dy: f32, b: f32, rgb: [u8; 3], alpha: f32| {
            let l = dest.left as f32 + dx * u - b * u;
            let right = dest.right as f32 + dx * u + b * u;
            let t = dest.top as f32 + dy * u - b * u;
            let bottom = dest.bottom as f32 + dy * u + b * u;
            let mut path = tiny_skia::PathBuilder::new();
            if wide {
                let k = tilt;
                let c = th as f32 * depth * 0.5;
                let rad = (th.min(tw) as f32 * 0.052).min(th as f32 * 0.18).min(tw as f32 * 0.2);
                path.move_to(l, t - k + rad);
                path.quad_to(l, t - k, l + rad, t - k);
                path.line_to(right - rad, t + k + c);
                path.quad_to(right, t + k + c, right, t + k + c + rad);
                // Subtract whole rows last to preserve the original corner rounding.
                path.line_to(right, bottom + k - c - rad - skip);
                path.quad_to(right, bottom + k - c - skip, right - rad, bottom + k - c - skip);
                path.line_to(l + rad, bottom - k - skip);
                path.quad_to(l, bottom - k - skip, l, bottom - k - rad - skip);
                path.close();
            } else {
                path.move_to(l, t + cut);
                path.line_to(right, t);
                path.line_to(right, bottom);
                path.line_to(l, bottom - cut);
                path.close();
            }
            if let Some(p) = path.finish() {
                let mut ink = tiny_skia::Paint { anti_alias: true, ..Default::default() };
                ink.set_color_rgba8(rgb[2], rgb[1], rgb[0], a(alpha));
                pm.fill_path(&p, &ink, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
            }
        };
        if wide {
            for n in (1..=3).rev() {
                edge(1., 5., n as f32 * 3., [12, 10, 26], 10. + (3 - n) as f32 * 9.);
            }
        } else {
            for n in (1..=6).rev() {
                edge(0., 3., n as f32 * 0.95, [0, 0, 8], 9. + (6 - n) as f32 * 3.);
            }
        }
        for n in (1..count.min(3)).rev() {
            let d = n as f32 * (5. + z * 1.5);
            edge(d, -d, 1., [230, 240, 255], 135.);
            edge(d, -d, 0., [61, 73, 94], 242.);
        }
        edge(0., 0., 0.95, [226, 234, 255], if active { 208. } else { 126. + 92. * z });
        edge(0., 0., 0., if wide { [154, 161, 174] } else { [31, 37, 50] }, 244.);
        if let Some(b) = band {
            b.restore(pm);
        }
    }
}

// The projected sides are vertical between the rounded corners. When the
// destination is identical down the column, draw one interior scanline.
struct RepeatBand {
    start: usize,
    width: usize,
    stride: usize,
    skip: usize,
    lower: usize,
}
impl RepeatBand {
    fn find(pm: &PixmapMut, card: &Backdrop) -> Option<Self> {
        #[cfg(test)]
        if FULL_HEIGHT.get() {
            return None;
        }
        let Backdrop { dest: r, scale: u, tilt, depth, count, .. } = *card;
        let stack = count > 1;
        // Three shadow radii up to 9u, offset (1u,5u). At most two
        // stacked cards reach 13u plus a 1u border. Leave an AA margin.
        let radius = width(r).min(height(r)) as f32 * 0.052;
        let curve = (radius + tilt.abs() + height(r) as f32 * depth * 0.5).ceil() as i32 + 3;
        let tail = (14. * u).ceil() as i32 + 2;
        // Keep both sets of rounded corners. Only vertical spans may
        // intersect the band, even for a tilted, stacked thumbnail.
        let middle = r.top + curve + (2. * u).ceil() as i32;
        let last = r.bottom - curve - if stack { tail } else { 0 };
        let end = r.bottom + tail + tilt.abs().ceil() as i32;
        if last - middle < 20 || middle <= 0 || end > pm.height() as i32 {
            return None;
        }
        // tiny-skia clips paths in floating point. Leave clipped cards to it.
        let left = r.left - (8. * u).ceil() as i32 - 2;
        let right = r.right + tail;
        if left < 0 || right > pm.width() as i32 || r.top < tail + tilt.abs().ceil() as i32 {
            return None;
        }
        let stride = pm.width() as usize * 4;
        let width = (right - left) as usize * 4;
        let start = middle as usize * stride + left as usize * 4;
        let data = pm.as_ref().data();
        // The click-through arc and prior cards may already occupy part
        // of the surface. Require identical input rows through the entire
        // tail that will be shifted, including both side margins.
        let line = &data[start..start + width];
        for y in 1..(end - middle) as usize {
            let at = start + stride * y;
            if &data[at..at + width] != line {
                return None;
            }
        }
        Some(Self { start, width, stride, skip: (last - middle) as usize, lower: (end - last) as usize })
    }
    fn restore(self, pm: &mut PixmapMut) {
        let Self { start, width, stride, skip, lower } = self;
        let bytes = pm.data_mut();
        // Move the lower curves first, back to front as the ranges overlap.
        for y in (1..lower).rev() {
            let from = start + stride * y;
            bytes.copy_within(from..from + width, from + skip * stride);
        }
        for y in 1..=skip {
            bytes.copy_within(start..start + width, start + y * stride);
        }
    }
}

#[cfg(test)]
mod tests;
