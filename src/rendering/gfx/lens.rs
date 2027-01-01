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

/// Crystal-clear arched Liquid Glass shader (V4) — fast CPU port of our validated HLSL optics.
/// Precomputes optical LUTs, uses exact trig identity for twin-peak glare (no atan2/sin),
/// and takes a zero-branch fast path across the calm interior plateau.
pub(crate) fn ice_liquid_glass(
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    origin: (f32, f32),
    src_at: (f32, f32),
    dpi: f32,
    refract: f32,
) -> Option<(Pixmap, i32, i32)> {
    let r = r.min(w.min(h) * 0.5).max(1.0);
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (pw, ph) = ((x + w).ceil() as i32 - x0, (y + h).ceil() as i32 - y0);
    if pw <= 0 || ph <= 0 {
        return None;
    }
    let mut out = Pixmap::new(pw as u32, ph as u32)?;
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let sd = src.data();
    let od = out.data_mut();

    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    let (bx, by) = (w * 0.5, h * 0.5);
    let (bx_r, by_r) = (bx - r, by - r);
    let ref_thickness = (18.0 * dpi).min(h.min(w) * 0.36).max(4.0);
    let lip_span = ref_thickness.max(22.0 * dpi);
    let ref_factor = 1.38 + 0.18 * refract;
    let disp_scale = 30.0 * dpi * refract;
    let disp_gain = 6.8 + 2.4 * refract;
    let sr_mul = 1.0 - (0.975 - 1.0) * disp_gain;
    let sb_mul = 1.0 - (1.025 - 1.0) * disp_gain;
    let offx = origin.0 - src_at.0;
    let offy = origin.1 - src_at.1;
    let offx_i = offx.round() as i32;
    let offy_i = offy.round() as i32;
    let aa = (0.75 * dpi).max(1.0);
    let inv_2aa = 1.0 / (2.0 * aa);
    let inv_ref = 1.0 / ref_thickness;
    let inv_dpi = 1.0 / dpi.max(0.5);
    let inv_lip = 1.0 / lip_span;

    const LUT_N: usize = 256;
    let mut edge_lut = [0.0f32; LUT_N];
    let mut hi_base_lut = [0.0f32; LUT_N];
    let mut glare_lut = [0.0f32; LUT_N];
    let mut rim_lut = [0.0f32; LUT_N];
    let mut dark_lut = [0.0f32; LUT_N];
    let mut inner_band_lut = [0.0f32; LUT_N];
    let smooth = |a: f32, b: f32, v: f32| -> f32 {
        let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    for k in 0..LUT_N {
        let nm = (k as f32 / (LUT_N - 1) as f32) * lip_span;
        let eh = (nm * inv_ref).clamp(0.0, 1.0);
        if nm < ref_thickness && refract > 0.001 {
            let xr = 1.0 - eh;
            let ti = (xr * xr).clamp(-0.9999, 0.9999).asin();
            let tt = (ti.sin() / ref_factor).clamp(-0.9999, 0.9999).asin();
            edge_lut[k] = -(tt - ti).tan();
        }
        let n_log = nm * inv_dpi;
        hi_base_lut[k] = (1.0 - n_log / 20.0).clamp(0.0, 1.0).powf(6.5) * 0.11;
        glare_lut[k] = (1.0 - n_log / 22.0).clamp(0.0, 1.0).powf(6.0) * 0.34;
        rim_lut[k] = smooth(1.4 * dpi, 0.0, nm);
        dark_lut[k] = smooth(1.6 * dpi, 0.0, nm) * 0.22;
        inner_band_lut[k] = smooth(0.0, 0.25, eh) * (1.0 - smooth(0.25, 0.65, eh)) * 0.06;
    }

    let sd_fast = |px: f32, py: f32| -> f32 {
        let ax = px.abs() - bx_r;
        let ay = py.abs() - by_r;
        if ax > 0.0 && ay > 0.0 {
            (ax * ax + ay * ay).sqrt() - r
        } else {
            ax.max(ay) - r
        }
    };
    let grad_fast = |px: f32, py: f32| -> (f32, f32) {
        let sx = if px >= 0.0 { 1.0 } else { -1.0 };
        let sy = if py >= 0.0 { 1.0 } else { -1.0 };
        let ax = px.abs() - bx_r;
        let ay = py.abs() - by_r;
        if ax > 0.0 && ay > 0.0 {
            let l = (ax * ax + ay * ay).sqrt().max(1e-5);
            (ax / l * sx, ay / l * sy)
        } else if ax > ay {
            (sx, 0.0)
        } else {
            (0.0, sy)
        }
    };

    let max_x = (sw - 1) as f32;
    let max_y = (sh - 1) as f32;
    let inv255 = 1.0 / 255.0;
    let sample_rgb = |sx: f32, sy: f32| -> [f32; 3] {
        let sx = sx.clamp(0.0, max_x);
        let sy = sy.clamp(0.0, max_y);
        let x0i = sx as i32;
        let y0i = sy as i32;
        let x1i = (x0i + 1).min(sw - 1);
        let y1i = (y0i + 1).min(sh - 1);
        let fx = sx - x0i as f32;
        let fy = sy - y0i as f32;
        let r0 = (y0i * sw) as usize;
        let r1 = (y1i * sw) as usize;
        let i00 = (r0 + x0i as usize) * 4;
        let i10 = (r0 + x1i as usize) * 4;
        let i01 = (r1 + x0i as usize) * 4;
        let i11 = (r1 + x1i as usize) * 4;
        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;
        let b = (sd[i00] as f32 * w00 + sd[i10] as f32 * w10 + sd[i01] as f32 * w01 + sd[i11] as f32 * w11) * inv255;
        let g = (sd[i00 + 1] as f32 * w00
            + sd[i10 + 1] as f32 * w10
            + sd[i01 + 1] as f32 * w01
            + sd[i11 + 1] as f32 * w11)
            * inv255;
        let r = (sd[i00 + 2] as f32 * w00
            + sd[i10 + 2] as f32 * w10
            + sd[i01 + 2] as f32 * w01
            + sd[i11 + 2] as f32 * w11)
            * inv255;
        [r, g, b]
    };

    let (ldx, ldy) = (-0.50257f32, -0.86452f32);
    let (ddx, ddy) = (0.34890f32, 0.93716f32);
    let fast_inner_x = (bx - lip_span - aa).max(0.0);

    for j in 0..ph {
        let py_win = y0 as f32 + j as f32 + 0.5;
        let py = py_win - cy;
        let yn = (py / by.max(1.0)).clamp(-1.0, 1.0);
        let arch_dome = 1.0 - yn * yn;
        let row_delta = smooth(0.30, -0.95, yn) * 0.032 * arch_dome - smooth(0.15, 1.00, yn) * 0.048;
        let row_off = (j * pw * 4) as usize;
        let sy_i = (offy_i + y0 + j).clamp(0, sh - 1);
        let src_row_base = (sy_i * sw) as usize;
        let row_is_interior = py.abs() <= (by - lip_span - aa);

        for i in 0..pw {
            let px_win = x0 as f32 + i as f32 + 0.5;
            let px = px_win - cx;
            let out_i = row_off + (i * 4) as usize;

            if row_is_interior && px.abs() <= fast_inner_x {
                let sx_i = (offx_i + x0 + i).clamp(0, sw - 1);
                let si = (src_row_base + sx_i as usize) * 4;
                let mut b_c = sd[si] as f32 * inv255;
                let mut g_c = sd[si + 1] as f32 * inv255;
                let mut r_c = sd[si + 2] as f32 * inv255;
                let luma = r_c * 0.2126 + g_c * 0.7152 + b_c * 0.0722;
                r_c = (luma + (r_c - luma) * 1.24).clamp(0.0, 1.0);
                g_c = (luma + (g_c - luma) * 1.24).clamp(0.0, 1.0);
                b_c = (luma + (b_c - luma) * 1.24).clamp(0.0, 1.0);
                r_c = (r_c + (0.91 - r_c) * 0.065 + row_delta).clamp(0.0, 1.0);
                g_c = (g_c + (0.97 - g_c) * 0.065 + row_delta).clamp(0.0, 1.0);
                b_c = (b_c + (1.00 - b_c) * 0.065 + row_delta).clamp(0.0, 1.0);
                od[out_i] = (b_c * 255.0) as u8;
                od[out_i + 1] = (g_c * 255.0) as u8;
                od[out_i + 2] = (r_c * 255.0) as u8;
                od[out_i + 3] = 255;
                continue;
            }

            let d = sd_fast(px, py);
            if d >= aa {
                continue;
            }
            let mt = ((aa - d) * inv_2aa).clamp(0.0, 1.0);
            let mask = mt * mt * (3.0 - 2.0 * mt);
            let nmerged = (-d).max(0.0);

            if nmerged >= lip_span {
                let sx_i = (offx_i + x0 + i).clamp(0, sw - 1);
                let si = (src_row_base + sx_i as usize) * 4;
                let mut b_c = sd[si] as f32 * inv255;
                let mut g_c = sd[si + 1] as f32 * inv255;
                let mut r_c = sd[si + 2] as f32 * inv255;
                let luma = r_c * 0.2126 + g_c * 0.7152 + b_c * 0.0722;
                r_c = (luma + (r_c - luma) * 1.24).clamp(0.0, 1.0);
                g_c = (luma + (g_c - luma) * 1.24).clamp(0.0, 1.0);
                b_c = (luma + (b_c - luma) * 1.24).clamp(0.0, 1.0);
                r_c = (r_c + (0.91 - r_c) * 0.065 + row_delta).clamp(0.0, 1.0);
                g_c = (g_c + (0.97 - g_c) * 0.065 + row_delta).clamp(0.0, 1.0);
                b_c = (b_c + (1.00 - b_c) * 0.065 + row_delta).clamp(0.0, 1.0);
                let m255 = mask * 255.0;
                od[out_i] = (b_c * m255) as u8;
                od[out_i + 1] = (g_c * m255) as u8;
                od[out_i + 2] = (r_c * m255) as u8;
                od[out_i + 3] = m255 as u8;
                continue;
            }

            let li = (((nmerged * inv_lip) * (LUT_N - 1) as f32).round() as usize).min(LUT_N - 1);
            let edge_factor = edge_lut[li];
            let (nx, ny) = grad_fast(px, py);

            let (mut r_c, mut g_c, mut b_c) = if edge_factor > 0.001 {
                let ox = -nx * edge_factor * disp_scale;
                let oy = -ny * edge_factor * disp_scale;
                let sx = offx + px_win;
                let sy = offy + py_win;
                (
                    sample_rgb(sx + ox * sr_mul, sy + oy * sr_mul)[0],
                    sample_rgb(sx + ox, sy + oy)[1],
                    sample_rgb(sx + ox * sb_mul, sy + oy * sb_mul)[2],
                )
            } else {
                let sx_i = (offx_i + x0 + i).clamp(0, sw - 1);
                let si = (src_row_base + sx_i as usize) * 4;
                (sd[si + 2] as f32 * inv255, sd[si + 1] as f32 * inv255, sd[si] as f32 * inv255)
            };

            let luma = r_c * 0.2126 + g_c * 0.7152 + b_c * 0.0722;
            r_c = (luma + (r_c - luma) * 1.24).clamp(0.0, 1.0);
            g_c = (luma + (g_c - luma) * 1.24).clamp(0.0, 1.0);
            b_c = (luma + (b_c - luma) * 1.24).clamp(0.0, 1.0);
            let delta = row_delta - inner_band_lut[li];
            r_c = (r_c + (0.91 - r_c) * 0.065 + delta).clamp(0.0, 1.0);
            g_c = (g_c + (0.97 - g_c) * 0.065 + delta).clamp(0.0, 1.0);
            b_c = (b_c + (1.00 - b_c) * 0.065 + delta).clamp(0.0, 1.0);

            // sin(2 * atan2(ny, nx) - pi/2) == ny^2 - nx^2 (zero atan2 / zero sin)
            let sin_ga = ny * ny - nx * nx;
            let far = if nx * ny < 0.0 { 1.15 } else { 0.65 };
            let s_base = (0.5 + 0.5 * sin_ga).clamp(0.0, 1.0);
            let s2 = s_base * s_base;
            let glare_lobe = s2 * s_base * far;

            let rim_line = rim_lut[li];
            let dot_top = (-nx * ldx - ny * ldy).clamp(0.0, 1.0);
            let dot_bot = (nx * ldx + ny * ldy).clamp(0.0, 1.0);
            let hi = (hi_base_lut[li] + glare_lobe * glare_lut[li] + rim_line * (0.28 + 0.56 * dot_top + 0.26 * dot_bot))
                .clamp(0.0, 1.0);
            r_c += (0.97 - r_c) * hi;
            g_c += (0.99 - g_c) * hi;
            b_c += (1.00 - b_c) * hi;

            let dark_side = (nx * ddx + ny * ddy).clamp(0.0, 1.0) * 0.65 + 0.20;
            let shade = 1.0 - dark_lut[li] * dark_side;
            let m255 = mask * 255.0 * shade;
            od[out_i] = (b_c * m255) as u8;
            od[out_i + 1] = (g_c * m255) as u8;
            od[out_i + 2] = (r_c * m255) as u8;
            od[out_i + 3] = (mask * 255.0) as u8;
        }
    }
    Some((out, x0, y0))
}

#[test]
fn ice_glass_is_fast_and_premultiplied() {
    let src = Pixmap::new(2200, 140).unwrap();
    let t0 = std::time::Instant::now();
    let (out, _, _) = ice_liquid_glass(&src, 0.0, 0.0, 2200.0, 140.0, 40.0, (0.0, 0.0), (0.0, 0.0), 2.0, 2.4).unwrap();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    eprintln!("ice_liquid_glass 2200x140 debug/opt frame: {ms:.2} ms");
    assert!(out.data().chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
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
                let (raw_gain, spec) = rim_light(depth, band, lit);
                let gain = 1.0 + (raw_gain - 1.0) * shine.clamp(0.0, 2.0);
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
            let (raw_gain, spec) = rim_light(depth, band, lit);
            let gain = 1.0 + (raw_gain - 1.0) * shine.clamp(0.0, 2.0);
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
    // Allow trans > 50 to reach airy ~20% opacity for a clean borderless macOS-style dock.
    if trans != 50 {
        let opacity = 256 - (trans.saturating_sub(50) as u16) * 4;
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
