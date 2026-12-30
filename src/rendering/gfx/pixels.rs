//! 预乘 BGRA 的像素操作、阴影与模糊缩放。圆角阴影缓存为当前绘制线程独有。
use tiny_skia::{Path, Pixmap, PixmapMut};

use super::rrect;

/// Soft shadow of a path: the shape filled in `rgba` (straight r, g, b, a), blurred by `radius` px.
/// Returns the shadow pixmap and its top-left in the path's coordinate space (both in pixels).
pub(crate) fn shadow(path: &Path, radius: f32, rgba: (u8, u8, u8, u8)) -> Option<(Pixmap, f32, f32)> {
    let b = path.bounds();
    let pad = (radius * 2.0).ceil() + 2.0;
    let (ox, oy) = (b.left() - pad, b.top() - pad);
    let (w, h) = ((b.width() + pad * 2.0).ceil() as u32, (b.height() + pad * 2.0).ceil() as u32);
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    let mut paint = tiny_skia::Paint::default();
    paint.anti_alias = true;
    paint.set_color(tiny_skia::Color::from_rgba8(rgba.2, rgba.1, rgba.0, rgba.3));
    pm.fill_path(path, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::from_translate(-ox, -oy), None);
    blur(&mut pm, radius);
    Some((pm, ox, oy))
}

type ShadowKey = (u32, u32, u32, (u8, u8, u8, u8));
thread_local! {
    static RR_SHADOW: std::cell::RefCell<Option<(ShadowKey, Pixmap, f32, f32)>> = const { std::cell::RefCell::new(None) };
}

/// A rounded rect's soft shadow at any height, cheaply: a short one is blurred once per width and corner, and a
/// taller one is its top half, its middle row repeated, then its bottom half (rows clear of the corners and the
/// blur are all alike). Spotlight's glass grows every frame; blurring the whole shadow each time took ~20 ms.
pub(crate) fn rrect_shadow(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    radius: f32,
    rgba: (u8, u8, u8, u8),
) -> Option<(Pixmap, f32, f32)> {
    let pad = (radius * 2.0).ceil() + 2.0;
    let h0 = (2.0 * (r + pad) + 4.0).ceil();
    if h <= h0 {
        return shadow(&rrect(x, y, w, h, r)?, radius, rgba);
    }
    let key = (w.to_bits(), r.to_bits(), radius.to_bits(), rgba);
    RR_SHADOW.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref().is_none_or(|e| e.0 != key) {
            let (pm, ox, oy) = shadow(&rrect(0.0, 0.0, w, h0, r)?, radius, rgba)?;
            *c = Some((key, pm, ox, oy));
        }
        let (_, base, ox, oy) = c.as_ref()?;
        let extra = (h - h0).round() as usize;
        let (bw, bh) = (base.width() as usize, base.height() as usize);
        let mut out = Pixmap::new(bw as u32, (bh + extra) as u32)?;
        let (src, dst) = (base.data(), out.data_mut());
        let row = bw * 4;
        let m = bh / 2;
        dst[..m * row].copy_from_slice(&src[..m * row]);
        for k in 0..extra {
            dst[(m + k) * row..(m + k + 1) * row].copy_from_slice(&src[m * row..(m + 1) * row]);
        }
        dst[(m + extra) * row..].copy_from_slice(&src[m * row..]);
        Some((out, x + ox, y + oy))
    })
}

/// Three box blurs ≈ a gaussian with sigma ≈ radius / 2. Works on premultiplied data, all four channels.
/// `src` over `dst` at (x, y), premultiplied; opaque pixels are copied straight.
pub(crate) fn blit_over(dst: &mut tiny_skia::PixmapMut, src: &Pixmap, x: i32, y: i32) {
    let (dw, dh, sw, sh) = (dst.width() as i32, dst.height() as i32, src.width() as i32, src.height() as i32);
    let (x0, x1) = (x.max(0), (x + sw).min(dw));
    if x0 >= x1 {
        return;
    }
    let sd = src.data();
    let dd = dst.data_mut();
    for sy in 0..sh {
        let ty = y + sy;
        if ty < 0 || ty >= dh {
            continue;
        }
        let s = &sd[((sy * sw + (x0 - x)) * 4) as usize..((sy * sw + (x1 - x)) * 4) as usize];
        let d = &mut dd[((ty * dw + x0) * 4) as usize..((ty * dw + x1) * 4) as usize];
        over_sparse(d, s);
    }
}

/// A white wash over `pm`, fading from alpha `a0` at device row `top` to `a1` at `top + h` (rows relative to
/// the pixmap), only where `pm` is already covered, so the shape's edge stays put.
#[cfg(test)]
pub(crate) fn white_wash(pm: &mut Pixmap, top: f32, h: f32, a0: u8, a1: u8) {
    let w = pm.width() as usize;
    for (row, line) in pm.data_mut().chunks_exact_mut(w * 4).enumerate() {
        let u = ((row as f32 + 0.5 - top) / h.max(1.0)).clamp(0.0, 1.0);
        let a = (a0 as f32 + (a1 as f32 - a0 as f32) * u).round() as u32;
        if a == 0 {
            continue;
        }
        for px in line.chunks_exact_mut(4) {
            let cov = px[3] as u32;
            if cov == 0 {
                continue;
            }
            let s = a * cov / 255; // white at alpha a, clipped to this pixel's coverage
            let k = 255 - s;
            for c in &mut px[..3] {
                *c = (s + (*c as u32 * k + 127) / 255).min(cov) as u8;
            }
        }
    }
}

/// `white_wash` with a shade laid down first (`shade` = colour and alpha), in the same single pass: a glass
/// window's tint and wash, which as two tiny-skia fills cost a few ms a frame while Spotlight grows.
#[cfg(test)]
pub(super) fn shade_wash(pm: &mut Pixmap, top: f32, h: f32, shade: (u8, u8, u8, u8), a0: u8, a1: u8) {
    let w = pm.width() as usize;
    let sa = shade.3 as u32;
    for (row, line) in pm.data_mut().chunks_exact_mut(w * 4).enumerate() {
        let u = ((row as f32 + 0.5 - top) / h.max(1.0)).clamp(0.0, 1.0);
        let a = (a0 as f32 + (a1 as f32 - a0 as f32) * u).round() as u32;
        let row_shade = (sa as f32 * (0.48 + 0.52 * (u * h / 2.5).min(1.))) as u32;
        for px in line.chunks_exact_mut(4) {
            let cov = px[3] as u32;
            if cov == 0 {
                continue;
            }
            let t = row_shade * cov / 255;
            let s = a * cov / 255;
            // pixels are BGRA: the shade's blue goes first
            for (c, sc) in px[..3].iter_mut().zip([shade.2, shade.1, shade.0]) {
                let v = (sc as u32 * t + *c as u32 * (255 - t) + 127) / 255;
                *c = (s + (v * (255 - s) + 127) / 255).min(cov) as u8;
            }
        }
    }
}

/// `src` over `dst` (same size, premultiplied): fast when `src` is mostly empty, like the layer of icons over the dock glass.
pub(crate) fn over_sparse(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let a = s[3] as u32;
        if a == 0 {
            continue;
        }
        if a == 255 {
            d.copy_from_slice(s);
            continue;
        }
        let k = 255 - a;
        for i in 0..4 {
            d[i] = (s[i] as u32 + (d[i] as u32 * k + 127) / 255) as u8;
        }
    }
}

/// A box blur run three times each way (close to a gaussian of about `radius`). Outside the picture counts as
/// transparent. The vertical passes walk whole rows with one sum per byte, so they read memory in order and
/// vectorize; the sums are divided by a multiply. About 4x faster than one window per column (6 Dec 2026).
pub(crate) fn blur(pm: &mut Pixmap, radius: f32) {
    if radius <= 0. {
        return;
    }
    let r = ((radius / 2.0) * 0.9).round().max(1.0) as usize;
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let data = pm.data_mut();
    let mut tmp = vec![0u8; data.len()];
    for _ in 0..3 {
        box_h(data, &mut tmp, w, h, r);
        box_v(&tmp, data, w, h, r);
    }
}

/// `a / div` as `(a * inv) >> 24`, exact for every sum of at most 255 * div when div < 256 (div^2 * 255 < 2^24).
fn box_div(div: u32) -> Option<u32> {
    (div < 256).then(|| (1u32 << 24).div_ceil(div))
}

fn box_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    let inv = box_div(div);
    let q = |a: u32| match inv {
        Some(k) => ((a * k) >> 24) as u8,
        None => (a / div) as u8,
    };
    for (row, out) in src.chunks_exact(w * 4).zip(dst.chunks_exact_mut(w * 4)).take(h) {
        let px = |i: usize| -> [u32; 4] {
            [row[i * 4] as u32, row[i * 4 + 1] as u32, row[i * 4 + 2] as u32, row[i * 4 + 3] as u32]
        };
        let mut acc = [0u32; 4];
        for i in 0..=r.min(w - 1) {
            let p = px(i);
            for c in 0..4 {
                acc[c] += p[c];
            }
        }
        for i in 0..w {
            for c in 0..4 {
                out[i * 4 + c] = q(acc[c]);
            }
            if i + r + 1 < w {
                let p = px(i + r + 1);
                for c in 0..4 {
                    acc[c] += p[c];
                }
            }
            if i >= r {
                let p = px(i - r);
                for c in 0..4 {
                    acc[c] -= p[c];
                }
            }
        }
    }
}

fn box_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let stride = w * 4;
    let div = (2 * r + 1) as u32;
    let mut acc = vec![0u32; stride];
    let add = |acc: &mut [u32], y: usize| {
        for (a, &s) in acc.iter_mut().zip(&src[y * stride..][..stride]) {
            *a += s as u32;
        }
    };
    let sub = |acc: &mut [u32], y: usize| {
        for (a, &s) in acc.iter_mut().zip(&src[y * stride..][..stride]) {
            *a -= s as u32;
        }
    };
    for y in 0..=r.min(h - 1) {
        add(&mut acc, y);
    }
    for y in 0..h {
        let out = &mut dst[y * stride..][..stride];
        match box_div(div) {
            Some(k) => {
                for (o, &a) in out.iter_mut().zip(&acc) {
                    *o = ((a * k) >> 24) as u8;
                }
            }
            None => {
                for (o, &a) in out.iter_mut().zip(&acc) {
                    *o = (a / div) as u8;
                }
            }
        }
        if y + r + 1 < h {
            add(&mut acc, y + r + 1);
        }
        if y >= r {
            sub(&mut acc, y - r);
        }
    }
}

/// Halve a picture with a box filter while it is at least 2w px wide, so it ends between w and 2w (a last
/// bicubic step after it does not skip pixels and shimmer).
pub(crate) fn shrink(mut img: Pixmap, w: u32) -> Pixmap {
    while img.width() >= w * 2 && img.height() >= 4 {
        let (sw, nw, nh) = (img.width() as usize, img.width() / 2, img.height() / 2);
        let Some(mut out) = Pixmap::new(nw, nh) else { break };
        let (src, dst) = (img.data(), out.data_mut());
        for y in 0..nh as usize {
            for x in 0..nw as usize {
                let i = |dx: usize, dy: usize| ((2 * y + dy) * sw + 2 * x + dx) * 4;
                for c in 0..4 {
                    let s = src[i(0, 0) + c] as u32
                        + src[i(1, 0) + c] as u32
                        + src[i(0, 1) + c] as u32
                        + src[i(1, 1) + c] as u32;
                    dst[(y * nw as usize + x) * 4 + c] = ((s + 2) / 4) as u8;
                }
            }
        }
        img = out;
    }
    img
}

pub(super) fn release_idle_shadow() {
    RR_SHADOW.with(|slot| {
        slot.borrow_mut().take();
    });
}

/// `img` resized to `w` x `h` by area averaging: every output pixel is the weighted mean of the source pixels it
/// covers. For shrinking, where Bilinear / Bicubic sample only a few source pixels each and small text breaks up
/// into jagged dots. Separable, premultiplied, all four channels.
pub(crate) fn resize_area(img: &Pixmap, w: u32, h: u32) -> Option<Pixmap> {
    let (sw, sh) = (img.width() as usize, img.height() as usize);
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    // for each output index, the source indices it covers with their weights (summing to 1)
    fn spans(src: usize, dst: usize) -> Vec<Vec<(usize, f32)>> {
        let k = src as f32 / dst as f32;
        (0..dst)
            .map(|o| {
                let (a, b) = (o as f32 * k, (o as f32 + 1.0) * k);
                let mut v = Vec::new();
                let mut i = a.floor() as usize;
                while (i as f32) < b && i < src {
                    let cover = (b.min(i as f32 + 1.0) - a.max(i as f32)).max(0.0);
                    if cover > 0.0 {
                        v.push((i, cover / k));
                    }
                    i += 1;
                }
                if v.is_empty() {
                    v.push(((a as usize).min(src - 1), 1.0));
                }
                v
            })
            .collect()
    }
    let (xs, ys) = (spans(sw, w), spans(sh, h));
    let src = img.data();
    // rows first: sh x w, as f32
    let mut mid = vec![0f32; sh * w * 4];
    for y in 0..sh {
        let row = &src[y * sw * 4..(y + 1) * sw * 4];
        for (ox, sp) in xs.iter().enumerate() {
            let mut acc = [0f32; 4];
            for &(i, wt) in sp {
                for c in 0..4 {
                    acc[c] += row[i * 4 + c] as f32 * wt;
                }
            }
            mid[(y * w + ox) * 4..(y * w + ox) * 4 + 4].copy_from_slice(&acc);
        }
    }
    let mut out = Pixmap::new(w as u32, h as u32)?;
    let dst = out.data_mut();
    for (oy, sp) in ys.iter().enumerate() {
        for x in 0..w {
            let mut acc = [0f32; 4];
            for &(j, wt) in sp {
                for c in 0..4 {
                    acc[c] += mid[(j * w + x) * 4 + c] * wt;
                }
            }
            let a = acc[3].round().clamp(0.0, 255.0);
            for c in 0..4 {
                // premultiplied: a colour can never exceed its alpha
                dst[(oy * w + x) * 4 + c] = acc[c].round().clamp(0.0, a) as u8;
            }
        }
    }
    Some(out)
}

/// `src` drawn through `t` like `draw_pixmap`, but with anti-aliased edges: tiny-skia's draw_pixmap fills its
/// rectangle without anti-aliasing, which leaves a turned picture with stair-stepped sides.
pub(crate) fn draw_pixmap_aa(
    dst: &mut PixmapMut,
    src: &Pixmap,
    opacity: f32,
    quality: tiny_skia::FilterQuality,
    t: tiny_skia::Transform,
) {
    let Some(rect) = tiny_skia::Rect::from_xywh(0.0, 0.0, src.width() as f32, src.height() as f32) else { return };
    let shader = tiny_skia::Pattern::new(
        src.as_ref(),
        tiny_skia::SpreadMode::Pad,
        quality,
        opacity,
        tiny_skia::Transform::identity(),
    );
    let paint = tiny_skia::Paint { shader, anti_alias: true, ..Default::default() };
    dst.fill_rect(rect, &paint, t, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first blur, one window per column, kept to check the faster one against.
    fn blur_reference(pm: &mut Pixmap, radius: f32) {
        let r = ((radius / 2.0) * 0.9).round().max(1.0) as usize;
        let (w, h) = (pm.width() as usize, pm.height() as usize);
        let data = pm.data_mut();
        let mut tmp = vec![0u8; data.len()];
        for _ in 0..3 {
            box_pass(data, &mut tmp, w, h, r, true);
            box_pass(&tmp, data, w, h, r, false);
        }
    }

    fn box_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
        let (n, lines) = if horizontal { (w, h) } else { (h, w) };
        let idx = |line: usize, i: usize| if horizontal { (line * w + i) * 4 } else { (i * w + line) * 4 };
        let div = (2 * r + 1) as u32;
        for line in 0..lines {
            let mut acc = [0u32; 4];
            // window [-r, r] around 0, clamped (outside counts as transparent)
            for i in 0..=r.min(n - 1) {
                let p = idx(line, i);
                for c in 0..4 {
                    acc[c] += src[p + c] as u32;
                }
            }
            for i in 0..n {
                let p = idx(line, i);
                for c in 0..4 {
                    dst[p + c] = (acc[c] / div) as u8;
                }
                let add = i + r + 1;
                if add < n {
                    let q = idx(line, add);
                    for c in 0..4 {
                        acc[c] += src[q + c] as u32;
                    }
                }
                if i >= r {
                    let q = idx(line, i - r);
                    for c in 0..4 {
                        acc[c] -= src[q + c] as u32;
                    }
                }
            }
        }
    }

    #[test]
    fn blur_gives_the_same_pixels_as_the_simple_box_blur() {
        let mut seed = 12345u32;
        for &(w, h, radius) in
            &[(1, 1, 9.0), (3, 7, 30.0), (64, 33, 9.0), (200, 120, 45.0), (17, 300, 2.0), (40, 40, 600.0)]
        {
            let mut a = Pixmap::new(w, h).unwrap();
            for b in a.data_mut() {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *b = (seed >> 16) as u8;
            }
            let mut b = a.clone();
            blur(&mut a, radius);
            blur_reference(&mut b, radius);
            assert!(a.data() == b.data(), "{w}x{h} radius {radius}");
        }
    }
}
