//! 玻璃折射取样。中间区域直接复制，边缘计算折射、色散和高光。
use tiny_skia::Pixmap;

use super::material;

pub(crate) fn dock_glass(
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    band: f32,
    origin: (f32, f32),
    src_at: (f32, f32),
) -> Option<(Pixmap, i32, i32)> {
    lens(src, x, y, w, h, r.min(w.min(h) * 0.5), band, origin, src_at)
}

// Match the straight spans to the curved ends. Blend toward white so highlights
// retain detail. A narrow shadow on the inside remains visible on pale backgrounds.
fn dispersion(e: f32, band: f32) -> f32 {
    let t = e.clamp(0., 1.);
    (band * 0.022).min(0.36) * t * t * (3. - 2. * t)
}

#[test]
fn chromatic_rim_keeps_neutral_center() {
    let mut src = Pixmap::new(144, 80).unwrap();
    for (i, p) in src.data_mut().chunks_exact_mut(4).enumerate() {
        let v = ((i / 144) * 3) as u8;
        p.copy_from_slice(&[v, v, v, 255]);
    }
    let (p, _, _) = dock_glass(&src, 0., 0., 144., 80., 18., 12., (0., 0.), (0., 0.)).unwrap();
    let center = 4 * (40 * 144 + 72);
    assert_eq!(&p.data()[center..center + 4], &[120, 120, 120, 255]);
    assert!((0..10).any(|j| {
        let i = 4 * (j * 144 + 72);
        p.data()[i] != p.data()[i + 2]
    }));
}

fn lens_pull(band: f32, e: f32) -> f32 {
    // A slope below one across the rim avoids folded reflections.
    band * e * e * (0.98 - 0.325 * e)
}

#[test]
fn dock_refraction_preserves_sample_order() {
    for i in 0..100 {
        let e = i as f32 / 100.;
        assert!((0.0..1.0).contains(&(lens_pull(100., e + 0.01) - lens_pull(100., e))));
    }
}

// Preserve highlights on dark glass and give near-white wallpaper a visible
// inner edge. Identical arithmetic on the fast spans and the rounded ends.
#[inline]
fn bevel(value: f32, gain: f32, spec: f32, coverage: f32) -> u8 {
    let v = value * gain + spec;
    let shoulder = (value - 180.).max(0.) * (1. - gain).max(0.) * 0.27;
    ((v - shoulder).clamp(0., 255.) * coverage) as u8
}

#[test]
fn bevel_keeps_highlight_headroom() {
    assert!(bevel(255., 0.5, 127.5, 1.) < 255);
    assert_eq!(bevel(255., 1., 0., 1.), 255);
    assert_eq!(bevel(0., 0.5, 88., 1.), 88);
}

fn rim_light(depth: f32, band: f32, lit: f32) -> (f32, f32) {
    // The rolled edge uses the same signed distance on the straight runs
    // and around the corners. Separate the glint from the inner return.
    let t = (depth / band).clamp(0., 1.);
    let crown = (1. - t * 4.1).max(0.).powi(2);
    let trough = (1. - ((t - 0.27) * 4.4).powi(2)).max(0.).powi(2);
    let lip = (1. - ((t - 0.14) * 7.1).powi(2)).max(0.).powi(2);
    let roll = (1. - ((t - 0.49) * 2.15).powi(2)).max(0.).powi(2);
    let shine = crown * (0.065 + 0.51 * lit);
    let return_light = lip * 0.26 * (1. - lit) + roll * (0.015 + 0.055 * lit);
    let extinction = trough * (0.25 - 0.09 * lit) + crown * 0.15 * (1. - lit);
    (1. - shine - return_light - extinction, shine * 255. + return_light * 242.)
}

// 在屏幕坐标系内对齐采样源与输出图层。中央连续区域直接拷贝，边缘逐像素采样。
fn lens(
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    band: f32,
    origin: (f32, f32),
    src_at: (f32, f32),
) -> Option<(Pixmap, i32, i32)> {
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (pw, ph) = ((x + w).ceil() as i32 - x0, (y + h).ceil() as i32 - y0);
    if pw <= 0 || ph <= 0 {
        return None;
    }
    let mut out = Pixmap::new(pw as u32, ph as u32)?;
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let sd = src.data();
    let (cx, cy, hx, hy) = (x + w / 2.0, y + h / 2.0, w / 2.0 - r, h / 2.0 - r);
    let od = out.data_mut();
    let px_at = |sx: i32, sy: i32| -> [f32; 4] {
        let i = ((sy.clamp(0, sh - 1) * sw + sx.clamp(0, sw - 1)) * 4) as usize;
        [sd[i] as f32, sd[i + 1] as f32, sd[i + 2] as f32, sd[i + 3] as f32]
    };
    // well inside the rim the lens does nothing: those spans are a straight copy of the source
    let [trans, _, bend, shine, ..] = material();
    let bend = bend as f32 / 50.;
    let shine = shine as f32 / 50.;
    let inner = band.max(r);
    let (ix0, ix1) =
        (((x + inner) - x0 as f32).ceil().max(0.0) as i32, ((x + w - inner) - x0 as f32).floor().min(pw as f32) as i32);
    let (iy0, iy1) = ((y + band - y0 as f32).ceil() as i32, (y + h - band - y0 as f32).floor() as i32);
    let (offx, offy) = ((origin.0 - src_at.0).round() as i32 + x0, (origin.1 - src_at.1).round() as i32 + y0);
    for j in 0..ph {
        let copy_row = j >= iy0 && j < iy1 && ix1 > ix0;
        if copy_row {
            let (sy, sx0) = (offy + j, offx + ix0);
            if sy >= 0 && sy < sh && sx0 >= 0 && sx0 + (ix1 - ix0) <= sw {
                let s = ((sy * sw + sx0) * 4) as usize;
                let d = ((j * pw + ix0) * 4) as usize;
                let n = ((ix1 - ix0) * 4) as usize;
                od[d..d + n].copy_from_slice(&sd[s..s + n]);
            } else {
                for i in ix0..ix1 {
                    let p = px_at(offx + i, sy);
                    let d = ((j * pw + i) * 4) as usize;
                    for k in 0..4 {
                        od[d + k] = p[k] as u8;
                    }
                }
            }
        }
        // straight top and bottom edges: the lens only moves rows, the same for the whole span, so blend two source rows
        let band_row = !copy_row && ix1 > ix0 && (j < iy0 || j >= iy1);
        if band_row {
            let py = y0 as f32 + j as f32 + 0.5;
            let top = py - y < y + h - py;
            let depth = if top { py - y } else { y + h - py };
            let cov = (0.5 + depth).clamp(0.0, 1.0);
            if cov > 0.0 {
                let ny: f32 = if top { -1.0 } else { 1.0 };
                let e = (1.0 - depth / band).max(0.0);
                let pull = lens_pull(band, e) * bend;
                let scy = origin.1 + py - ny * pull - src_at.1 - 0.5;
                let split = dispersion(e, band) * bend;
                // A shifted channel can cross a texel boundary. Interpolate
                // its own neighbours instead of extrapolating the green pair.
                let rows = [scy - ny * split, scy, scy + ny * split].map(|v| {
                    let f = v.floor();
                    let row = |y: i32| (y.clamp(0, sh - 1) * sw) as usize * 4;
                    (row(f as i32), row(f as i32 + 1), v - f)
                });
                let lit = (0.35 + 0.65 * (-ny * 0.85).max(0.0)).min(1.0);
                let (gain, spec) = rim_light(depth, band, lit);
                let spec = spec * shine;

                for i in ix0..ix1 {
                    let sx = (offx + i).clamp(0, sw - 1) as usize * 4;
                    let o = ((j * pw + i) * 4) as usize;
                    for k in 0..3 {
                        let (r0, r1, weight) = rows[k];
                        let (a, b) = (sd[r0 + sx + k] as f32, sd[r1 + sx + k] as f32);
                        od[o + k] = bevel(a + (b - a) * weight, gain, spec, cov);
                    }
                    od[o + 3] = (255.0 * cov) as u8;
                }
            }
        }
        for i in 0..pw {
            if (copy_row || band_row) && i >= ix0 && i < ix1 {
                continue;
            }
            let (px, py) = (x0 as f32 + i as f32 + 0.5, y0 as f32 + j as f32 + 0.5);
            // signed distance to the rounded rect, and the outward normal
            let (dx, dy) = (px - cx, py - cy);
            let (qx, qy) = (dx.abs() - hx, dy.abs() - hy);
            let (mx, my) = (qx.max(0.0), qy.max(0.0));
            let outer = (mx * mx + my * my).sqrt();
            let d = outer + qx.max(qy).min(0.0) - r;
            if d > 0.5 {
                continue;
            }
            let (mut nx, mut ny) = if outer > 0.0 {
                (mx / outer, my / outer)
            } else if qx > qy {
                (1.0, 0.0)
            } else {
                (0.0, 1.0)
            };
            nx *= dx.signum();
            ny *= dy.signum();
            let depth = -d; // px inside the rim
                            // lens: near the rim, look further in (the wallpaper is pulled toward the edge and stretched)
            let e = (1.0 - depth / band).max(0.0);
            let pull = lens_pull(band, e) * bend;
            let (scx, scy) = (origin.0 + px - nx * pull - src_at.0 - 0.5, origin.1 + py - ny * pull - src_at.1 - 0.5);
            let (fx, fy) = (scx.floor(), scy.floor());
            let (tx, ty) = (scx - fx, scy - fy);
            let (ix, iy) = (fx as i32, fy as i32);
            let (a, b, c, dd) = (px_at(ix, iy), px_at(ix + 1, iy), px_at(ix, iy + 1), px_at(ix + 1, iy + 1));
            let mut col = [0f32; 4];
            let split = dispersion(e, band) * bend;
            for k in 0..3 {
                let delta = (k as f32 - 1.) * split;
                let (tx, ty) = (tx + nx * delta, ty + ny * delta);
                let (a, b, c, d, tx, ty) = if (0.0..=1.0).contains(&tx) && (0.0..=1.0).contains(&ty) {
                    (a[k], b[k], c[k], dd[k], tx, ty)
                } else {
                    let (dx, dy) = (tx.floor(), ty.floor());
                    let (x, y) = (ix + dx as i32, iy + dy as i32);
                    (px_at(x, y)[k], px_at(x + 1, y)[k], px_at(x, y + 1)[k], px_at(x + 1, y + 1)[k], tx - dx, ty - dy)
                };
                col[k] = (a + (b - a) * tx) * (1. - ty) + (c + (d - c) * tx) * ty;
            }
            // specular rim: light from above, a little from the left
            let key = (-ny * 0.85 - nx * 0.15).max(0.);
            let glint = (2. * nx * ny).max(0.).powi(4);
            let lit = (0.35 + 0.65 * key + 0.57 * glint).min(1.);
            let (gain, spec) = rim_light(depth, band, lit);
            let spec = spec * shine;
            let cov = (0.5 - d).clamp(0.0, 1.0); // anti-aliased edge
            let o = ((j * pw + i) * 4) as usize;
            for k in 0..3 {
                od[o + k] = bevel(col[k], gain, spec, cov);
            }
            od[o + 3] = (255.0 * cov) as u8;
        }
    }
    // Scale premultiplied pixels together. The native material skips this pass.
    if trans != 50 {
        let opacity = 256 - (trans.saturating_sub(50) as u16) * 2;
        let veil = 50u16.saturating_sub(trans as u16) * 4;
        for p in od.chunks_exact_mut(4) {
            let a = p[3] as u16;
            if veil != 0 {
                for c in &mut p[..3] {
                    *c = ((*c as u16 * (256 - veil) + (a / 6) * veil) >> 8) as u8;
                }
            } else {
                for c in p {
                    *c = ((*c as u16 * opacity) >> 8) as u8;
                }
            }
        }
    }
    Some((out, x0, y0))
}
