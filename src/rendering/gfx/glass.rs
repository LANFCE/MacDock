//! Dock 和面板的玻璃涂层、局部高光、图标倒影与边缘处理。
use tiny_skia::{Pixmap, PixmapMut};

use super::lens::dock_glass;
#[cfg(test)]
use super::pixels::shade_wash;
use super::{material, rrect};

// Read only the immutable, already refracted background. No screen capture or
// allocation per movement. Local coordinates in pixels, distinct from the DIB.
pub(crate) fn moving_lens(
    dst: &mut PixmapMut,
    src: &Pixmap,
    origin: (i32, i32),
    focus: (f32, f32),
    bounds: (f32, f32, f32, f32),
    dpi: f32,
    power: f32,
) {
    if power <= 0. {
        return;
    }
    let (left, top, w, h) = bounds;
    let (cx, cy) = focus;
    let (ox, oy) = origin;
    let width = dst.width() as i32;
    let height = dst.height() as i32;
    let stride = src.width() as i32;
    let rad = 112. * dpi;
    let lo = ((cx - rad).floor() as i32).max(0).max(ox);
    let hi = ((cx + rad).ceil() as i32).min(width).min(ox + stride);
    let data = src.data();
    let out = dst.data_mut();
    for y in (top.floor() as i32).max(oy).max(0)..((top + h).ceil() as i32).min(height).min(oy + src.height() as i32) {
        let v = (y as f32 + 0.5 - top) / h;
        let dy = y as f32 + 0.5 - cy;
        let edge = v.min(1. - v).max(0.);
        let rim = (1. - edge * 12.).max(0.).powi(2);
        for x in lo..hi {
            let dx = x as f32 + 0.5 - cx;
            let u = dx / rad;
            let fall = (1. - u * u - (dy / rad).powi(2)).max(0.).powi(2) * power;
            if fall < 0.001 {
                continue;
            }
            let i = ((y * width + x) * 4) as usize;
            if data[(((y - oy) * stride + x - ox) * 4 + 3) as usize] < 8 {
                continue;
            }
            let alpha = out[i + 3] as f32;
            if alpha < 8. {
                continue;
            }
            let sx = (x - ox) as f32 - dx * 0.12 * fall;
            let sy = (y - oy) as f32 - dy * 0.19 * fall;
            let (ix, iy) = (sx.floor() as i32, sy.floor() as i32);
            if ix < 0 || ix + 1 >= stride || iy < 0 || iy + 1 >= src.height() as i32 {
                continue;
            }
            let j = ((iy * stride + ix) * 4) as usize;
            let k = j + stride as usize * 4;
            let (fx, fy) = (sx - ix as f32, sy - iy as f32);
            // No painted stripe through the centre. Reflect only along the
            // two lips, with a common horizontal centre at every height.
            let gleam = rim * fall * (if v < 0.5 { 0.31 } else { 0.17 });
            let shade = (1. - (edge - 0.085).abs() * 16.).max(0.) * fall * 0.055;
            let ends = ((x as f32 - left).min(left + w - x as f32) / (h * 0.45)).clamp(0., 1.);
            for c in 0..3 {
                let mix = |a: usize| data[a + c] as f32 * (1. - fx) + data[a + c + 4] as f32 * fx;
                let sample = mix(j) * (1. - fy) + mix(k) * fy;
                let base = out[i + c] as f32;
                let bent = (base + (sample - base) * fall * ends) * (1. - shade);
                out[i + c] = (bent + (alpha - bent) * gleam * [1., 0.93, 0.81][c]).min(alpha).round() as u8;
            }
        }
    }
}

#[test]
fn flat_glass_has_no_sweeping_stripe() {
    let mut src = Pixmap::new(260, 60).unwrap();
    src.fill(tiny_skia::Color::from_rgba8(36, 61, 87, 220));
    let mut dst = src.clone();
    moving_lens(&mut dst.as_mut(), &src, (0, 0), (130., 26.), (0., 0., 260., 60.), 1., 1.);
    assert_eq!(&dst.data()[10 * 260 * 4..50 * 260 * 4], &src.data()[10 * 260 * 4..50 * 260 * 4]);
    assert_ne!(dst.data(), src.data());
}

#[test]
fn moving_lens_is_local_and_preserves_coverage() {
    let mut src = Pixmap::new(360, 54).unwrap();
    for (i, p) in src.data_mut().chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(&[(i % 137) as u8, 35, 62, 160]);
    }
    let mut dst = src.clone();
    moving_lens(&mut dst.as_mut(), &src, (0, 0), (170., 27.), (0., 0., 360., 54.), 1., 1.);
    assert_ne!(src.data(), dst.data());
    for (i, (a, b)) in src.data().chunks_exact(4).zip(dst.data().chunks_exact(4)).enumerate() {
        if !(58..282).contains(&(i % 360)) {
            assert_eq!(a, b);
        }
        assert_eq!(a[3], b[3]);
        assert!(b[..3].iter().all(|v| *v <= b[3]));
    }
}

pub(crate) fn glass_light(
    pm: &mut PixmapMut,
    tf: tiny_skia::Transform,
    rect: (f32, f32, f32, f32),
    r: f32,
    center: (f32, f32),
    radius: f32,
    color: (u8, u8, u8, u8),
    rim: u8,
) {
    use tiny_skia::{Color, FillRule, Paint, Transform};
    use tiny_skia::{GradientStop, Point, RadialGradient, SpreadMode, Stroke};
    let (x, y, w, h) = rect;
    let light = material()[4] as f32 / 50.;
    if light == 0. {
        return;
    }
    let color = (color.0, color.1, color.2, (color.3 as f32 * light) as u8);
    let rim = (rim as f32 * light) as u8;
    let (mx, my) = center;
    if mx < x - radius || mx > x + w + radius || my < y - radius || my > y + h + radius {
        return;
    }
    let Some(path) = rrect(x, y, w, h, r) else { return };
    let pt = Point::from_xy(mx, my);
    let (red, g, b, a) = color;
    for (edge, alpha) in [(false, a), (true, rim)] {
        if alpha == 0 {
            continue;
        }
        let stop = |t, k| GradientStop::new(t, Color::from_rgba8(b, g, red, k));
        let Some(shader) = RadialGradient::new(
            pt,
            pt,
            radius,
            vec![stop(0., alpha), stop(0.46, alpha / 2), stop(1., 0)],
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            continue;
        };
        let paint = Paint { shader, anti_alias: true, ..Default::default() };
        if edge {
            pm.stroke_path(&path, &paint, &Stroke { width: 1.15, ..Default::default() }, tf, None);
        } else {
            pm.fill_path(&path, &paint, FillRule::Winding, tf, None);
        }
    }
}

/// 按面板的圆角范围叠加对角线高光，位置与尺寸为设备像素。
pub(crate) fn panel_sheen(pm: &mut PixmapMut, gx: f32, gy: f32, gw: f32, gh: f32, r: f32) {
    use super::rgba;
    use tiny_skia::{GradientStop, LinearGradient, Paint, Point, SpreadMode, Transform};
    if let Some(path) = rrect(gx, gy, gw, gh, r) {
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(gx, gy),
            Point::from_xy(gx + gw, gy + gh),
            vec![
                GradientStop::new(0., rgba((221, 239, 255, 61))),
                GradientStop::new(0.38, rgba((128, 172, 239, 3))),
                GradientStop::new(0.77, rgba((12, 17, 34, 16))),
                GradientStop::new(1., rgba((202, 195, 255, 18))),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            pm.fill_path(
                &path,
                &Paint { shader, anti_alias: true, ..Default::default() },
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
}

pub(crate) fn panel_glass(
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    band: f32,
) -> Option<(Pixmap, i32, i32)> {
    let (mut p, px, py) = dock_glass(src, x, y, w, h, r, band, (0., 0.), (0., 0.))?;
    // Compress bright areas continuously across the rim too. A hard inset
    // leaves a visible rectangle over white windows.
    for c in p.data_mut().chunks_exact_mut(4) {
        let l = (c[0] as u32 + 6 * c[1] as u32 + 3 * c[2] as u32) / 10;
        // Keep chroma through the midtones while limiting white behind text.
        let gain = 256 * 112 / (100 + l);
        let a = c[3] as u32;
        for (ch, tint) in c[..3].iter_mut().zip([12, 8, 7]) {
            let vivid = ((*ch as i32 * 13 - l as i32 * 3) / 10).max(0) as u32;
            *ch = ((vivid * gain / 256 + tint * a / 255).min(a)) as u8;
        }
    }
    Some((p, px, py))
}

#[test]
fn panel_limits_bright_wallpaper_without_an_inset_seam() {
    let mut bg = Pixmap::new(200, 150).unwrap();
    bg.fill(tiny_skia::Color::WHITE);
    let (p, _, _) = panel_glass(&bg, 0., 0., 200., 150., 22., 12.).unwrap();
    let k = 4 * (75 * 200 + 100);
    assert!(p.data()[k + 1] < 90);
    assert_eq!(p.data()[k + 3], 255);
    assert!(p.data().chunks_exact(4).all(|v| v[..3].iter().all(|ch| *ch <= v[3])));
}

#[cfg(test)]
pub(crate) fn liquid_glass(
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
    let (mut panel, px, py) = dock_glass(src, x, y, w, h, r, band, origin, src_at)?;
    // Read the transmitted background, not the shadow or the surrounding monitor.
    // Fixed grid, independent of panel resolution. Protect white labels on snow/light walls.
    let mut light = 0u32;
    let mut count = 0;
    for j in 0..8 {
        for i in 0..12 {
            let row = panel.height() * (2 * j + 1) / 16;
            let col = panel.width() * (2 * i + 1) / 24;
            let at = ((row * panel.width() + col) * 4) as usize;
            let p = &panel.data()[at..at + 4];
            if p[3] < 240 {
                continue;
            }
            light += (p[0] as u32 + 6 * p[1] as u32 + 3 * p[2] as u32) / 10;
            count += 1;
        }
    }
    let l = light / count.max(1);
    // Keep dark areas transparent and guard labels against isolated bright patches.
    let shade = (29 + l.saturating_sub(54) * 3 / 4).min(163) as u8;
    shade_wash(&mut panel, y - py as f32, h, (20, 21, 27, shade), 18, 6);
    let stride = panel.width() as usize;
    let inset = band.ceil().max(2.) as usize;
    let rows = panel.height() as usize;
    if stride > 2 * inset && rows > 2 * inset {
        for row in panel.data_mut().chunks_exact_mut(stride * 4).skip(inset).take(rows - 2 * inset) {
            for px in row[4 * inset..4 * (stride - inset)].chunks_exact_mut(4) {
                let lum = (px[0] as u32 + 6 * px[1] as u32 + 3 * px[2] as u32) / 10;
                if lum > 107 {
                    let gain = 256 * (107 + (lum - 107) * 12 / (lum - 95)) / lum;
                    for c in &mut px[..3] {
                        *c = (*c as u32 * gain / 256) as u8;
                    }
                }
            }
        }
    }
    Some((panel, px, py))
}

/// Glancing highlights run along the long axis. The curved ends catch
/// stronger light than the centre. Draw once into the cached foreground.
pub(crate) fn dock_edge(
    pm: &mut PixmapMut,
    base: tiny_skia::Transform,
    rect: (f32, f32, f32, f32),
    radius: f32,
    dpi: f32,
) {
    plate_edge(pm, base, rect, radius, dpi, 1.)
}

pub(crate) fn plate_edge(
    pm: &mut PixmapMut,
    base: tiny_skia::Transform,
    (x, y, w, h): (f32, f32, f32, f32),
    radius: f32,
    dpi: f32,
    opacity: f32,
) {
    use tiny_skia::{Color, GradientStop, LinearGradient, Paint, Point, SpreadMode, Stroke, Transform};
    let inset = 0.58 / dpi;
    let Some(path) = rrect(x + inset, y + inset, w - 2. * inset, h - 2. * inset, radius - inset) else {
        return;
    };
    let (dx, dy) = if w >= h { (w, 0.) } else { (0., h) };
    // Cards have a reflective perimeter on all sides; avoid an opaque
    // outline on the short edges. A long Dock keeps the full glints.
    let intensity =
        if opacity < 0.5 { opacity } else { opacity * (0.48 + 0.52 * ((w.max(h) / w.min(h) - 2.) / 3.).clamp(0., 1.)) };
    let p = |t, b, g, r, a: u8| GradientStop::new(t, Color::from_rgba8(b, g, r, (a as f32 * intensity).round() as u8));
    let cap = (radius / w.max(h)).min(0.10);
    // Balance highlights around the rounded ends.
    let stops = if opacity < 0.5 {
        vec![
            p(0., 255, 242, 225, 30),
            p(cap * 0.83, 255, 254, 251, 246),
            p(cap * 1.7, 255, 242, 230, 58),
            p(0.23, 255, 251, 246, 4),
            p(0.45, 255, 246, 229, 48),
            p(0.62, 255, 249, 243, 8),
            p(0.79, 236, 245, 255, 37),
            p(1. - cap * 1.6, 255, 248, 241, 24),
            p(1. - cap * 0.72, 251, 255, 255, 225),
            p(1., 255, 251, 249, 18),
        ]
    } else {
        vec![
            p(0., 255, 211, 177, 80),
            p(cap * 0.68, 233, 249, 255, 238),
            p(cap * 1.6, 255, 218, 179, 73),
            p(0.21, 255, 189, 150, 22),
            p(0.37, 255, 227, 192, 123),
            p(0.48, 255, 218, 184, 49),
            p(0.54, 255, 244, 221, 181),
            p(0.68, 255, 170, 170, 35),
            p(0.80, 255, 181, 239, 125),
            p(1. - cap * 1.6, 255, 183, 194, 44),
            p(1. - cap * 0.68, 220, 247, 255, 230),
            p(1., 255, 157, 206, 120),
        ]
    };
    let skew = 0.;
    let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + dx, y + dy + skew),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint { anti_alias: true, shader, ..Default::default() };
    pm.stroke_path(&path, &paint, &Stroke { width: 1.06 / dpi, ..Default::default() }, base, None);
}

/// Weight coloured glyphs above their neutral tiles. The fixed sample
/// count keeps work independent of DPI and source icon resolution.
pub(crate) fn icon_reflection(icon: &Pixmap) -> [u8; 3] {
    let mut sum = [0u32; 3];
    let mut weight = 0;
    for j in 1..=5 {
        for i in 1..=5 {
            let index = ((icon.height() * j / 6) * icon.width() + icon.width() * i / 6) as usize * 4;
            let p = &icon.data()[index..index + 4];
            if p[3] < 160 {
                continue;
            }
            let chroma = p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]);
            let w = 1 + (chroma as u32 / 20).pow(2);
            for k in 0..3 {
                sum[k] += p[k] as u32 * w;
            }
            weight += w;
        }
    }
    sum.map(|v| (v / weight.max(1)) as u8)
}

#[test]
fn icon_glow_favours_the_mark() {
    let mut i = Pixmap::new(6, 6).unwrap();
    assert_eq!(icon_reflection(&i), [0; 3]);
    i.data_mut().fill(255);
    for p in i.data_mut().chunks_exact_mut(4).skip(14).take(3) {
        p.copy_from_slice(&[255, 64, 12, 255]);
    }
    let c = icon_reflection(&i);
    assert!(c[0] == 255 && c[2] < 50);
}

/// Two soft lobes provide a contact shadow and the tint of the icon
/// reflected in the lower glass. No masks, temporary bitmaps or blur passes.
pub(crate) fn icon_contact(pm: &mut tiny_skia::PixmapMut, center: (f32, f32), size: f32, rgb: [u8; 3], opacity: f32) {
    if size < 5. || opacity <= 0. {
        return;
    }
    let (x, y) = center;
    let (rx, ry) = (size * 0.60, size * 0.193);
    let saturation = (rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2])) as f32 / 255.;
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    let d = pm.data_mut();
    for j in (y - ry) as usize..((y + ry * 1.7).ceil() as usize).min(h) {
        let v = (j as f32 + 0.5 - y) / ry;
        let shade = (1. - v * v).max(0.) * 0.23;
        let light = (1. - (v - 0.79).powi(2)).max(0.) * (0.075 + 0.16 * saturation)
            + (1. - ((v - 1.37) * 3.6).powi(2)).max(0.) * 0.26 * saturation;
        for i in (x - rx) as usize..((x + rx).ceil() as usize).min(w) {
            let u = (i as f32 + 0.5 - x) / rx;
            let weight = (1. - u * u).max(0.).powi(2) * opacity;
            let a = ((shade + light) * weight * 255.) as u16;
            if a == 0 {
                continue;
            }
            let p = &mut d[(j * w + i) * 4..][..4];
            for k in 0..3 {
                let glow = ((rgb[k] as f32 * light * weight).round() as u16).min(a);
                p[k] = ((glow + (p[k] as u16 * (255 - a) + 127) / 255).min(255)) as u8;
            }
            p[3] = (a + (p[3] as u16 * (255 - a) + 127) / 255) as u8;
        }
    }
}

/// Add directional sky and floor reflections to the bevel. Work on
/// the cached glass only; no second surface and no reads from the icon layer.
pub(crate) fn dock_band(height: f32) -> f32 {
    (height * 0.17).clamp(5., 12.)
}

pub(crate) fn finish_dock(pm: &mut Pixmap, top: f32, h: f32) {
    let w = pm.width() as usize;
    let rows = pm.height() as usize;
    if w < 4 || rows < 4 {
        return;
    }
    // Read the undistorted middle scanline before icons are composited.
    // This also leaves a clear transmission band without allocating a copy.
    let mid = rows / 2;
    let (upper, tail) = pm.data_mut().split_at_mut(mid * w * 4);
    let (scene, lower) = tail.split_at_mut(w * 4);
    let band = h.min(w as f32).max(1.);
    let offset = (band * 0.32).round() as usize;
    let edge_shine = (material()[3] as f32 / 50.).clamp(0., 2.);
    if edge_shine <= 0.01 {
        return;
    }
    for (j, row) in upper
        .chunks_exact_mut(w * 4)
        .enumerate()
        .chain(lower.chunks_exact_mut(w * 4).enumerate().map(|(j, r)| (j + mid + 1, r)))
    {
        let v = ((j as f32 + 0.5 - top) / h.max(1.)).clamp(0., 1.);
        if (0.24..=0.76).contains(&v) {
            continue;
        }
        let sky = (1. - v / 0.24).max(0.);
        let floor = ((v - 0.76) / 0.24).max(0.).powi(2);
        let grazing = sky + floor;
        let reach = (offset as f32 * grazing).round() as usize;
        let u0 = 0.16;
        let u1 = 0.81;
        let inv = 1. / w as f32;
        for (i, px) in row.chunks_exact_mut(4).enumerate() {
            let a = px[3] as i32;
            if a == 0 {
                continue;
            }
            let u = (i as f32 + 0.5) * inv;
            // Two broad grazing lobes with opposite incidence on the lower lip.
            let key = (1. - ((u - u0) * 3.8).powi(2)).max(0.).powi(2);
            let fill = (1. - ((u - u1) * 4.5).powi(2)).max(0.).powi(2);
            let near = if v < 0.5 { i.saturating_sub(reach) } else { (i + reach).min(w - 1) };
            let env = &scene[near * 4..][..4];
            let luma = (env[0] as f32 + 2. * env[1] as f32 + env[2] as f32) / 1020.;
            let focus = (1. - ((v - 0.957 + 0.009 * fill) * 28.).powi(2)).max(0.);
            // A broad, slightly bowed sky reflection and a narrower lower
            // return give even flat wallpaper a visible change of curvature.
            let ridge = (1. - ((v - 0.126 - 0.032 * key + 0.016 * fill) * 8.).powi(2)).max(0.).powi(2);
            let caustic = (1. - ((v - 0.929 - 0.022 * fill + 0.018 * key) * 43.).powi(2)).max(0.).powi(2);
            let spec = sky * (6. + 42. * key + 13. * fill)
                + floor * (3. + 7. * fill)
                + focus * (15. + 25. * fill + 16. * key)
                + ridge * (1. + 3. * key)
                + caustic * (3. + 46. * fill + 19. * key);
            let light = (spec * edge_shine * (1.06 - 0.64 * luma)).round() as i32;
            let shade = ((floor * 39. * (1. - 0.85 * focus) + sky * 8. + ridge * 5.) * edge_shine * (0.42 + 1.32 * luma))
                .round() as i32;
            let reflect = ((grazing * 54. + focus * 59.) * edge_shine).round() as i32;
            for k in 0..3 {
                let c = px[k] as i32;
                let reflected = (env[k] as i32 * a - c * env[3] as i32) / 255;
                px[k] = (c + ((a - c) * light - c * shade + reflected * reflect) / 256).clamp(0, a) as u8;
            }
        }
    }
}

#[test]
fn contact_clips_to_surface_and_preserves_alpha() {
    let mut p = Pixmap::new(40, 38).unwrap();
    for x in [-20., 0., 12., 45., 82.] {
        icon_contact(&mut p.as_mut(), (x, 35.), 48., [255, 100, 35], 0.9);
    }
    assert!(p.data().iter().any(|&v| v > 0));
    assert!(p.data().chunks_exact(4).all(|p| p[..3].iter().all(|&v| v <= p[3])));
}

#[test]
fn dock_bevel_tracks_local_scene_and_direction() {
    let mut p = Pixmap::new(400, 60).unwrap();
    p.fill(tiny_skia::Color::from_rgba8(35, 35, 35, 255));
    for x in 170..190 {
        let i = 4 * (30 * 400 + x);
        p.data_mut()[i] = 220;
    }
    finish_dock(&mut p, 0., 60.);
    let at = |x: usize, y: usize| &p.data()[4 * (y * 400 + x)..][..3];
    // Compare the neutral channel so the red reflection cannot mask the light gradient.
    assert!(at(65, 2)[1] > at(200, 2)[1] + 20);
    assert!(at(200, 1)[0] > at(200, 1)[1]);
    assert_eq!(at(175, 30), &[220, 35, 35]);
}

#[test]
fn dock_finish_leaves_the_optical_center_clear() {
    let mut p = Pixmap::new(100, 60).unwrap();
    p.fill(tiny_skia::Color::from_rgba8(48, 98, 155, 255));
    finish_dock(&mut p, 0., 60.);
    assert_eq!(&p.data()[12000..12004], &[48, 98, 155, 255]);
    assert!(p.data()[0] > 48 && p.data()[56 * 400] > 48);
}

#[test]
fn dock_finish_preserves_transparency() {
    let mut p = Pixmap::new(67, 43).unwrap();
    for (i, c) in p.data_mut().chunks_exact_mut(4).enumerate() {
        c.copy_from_slice(&[(i % 256) as u8, 0, 0, (i % 256) as u8]);
    }
    finish_dock(&mut p, 1., 41.);
    for (i, c) in p.data().chunks_exact(4).enumerate() {
        assert_eq!(c[3], (i % 256) as u8);
        assert!(c[..3].iter().all(|v| *v <= c[3]));
    }
}

#[cfg(test)]
mod dock_lens_tests {
    use super::*;

    #[test]
    fn flat_backdrops_show_depth_at_normal_dock_size() {
        let mut src = Pixmap::new(480, 61).unwrap();
        for gray in [40, 132, 225] {
            src.fill(tiny_skia::Color::from_rgba8(gray, gray, gray, 255));
            let (mut p, _, _) = dock_glass(&src, 0., 0., 480., 61., 20., 17., (0., 0.), (0., 0.)).unwrap();
            finish_dock(&mut p, 0., 61.);
            let at = |x: usize, y: usize| p.data()[4 * (480 * y + x)];
            assert_eq!(at(240, 30), gray);
            // Compare the inner return and the shadow on both light and dark surfaces.
            assert!(at(240, 58) > at(240, 55) + 24);
            assert!(at(240, 0) > at(240, 4) + 16);
            assert!(at(0, 30) > at(5, 30) + 12);
        }
    }

    #[test]
    fn rim_keeps_contrast_and_preserves_the_center() {
        let mut src = Pixmap::new(240, 100).unwrap();
        src.fill(tiny_skia::Color::from_rgba8(225, 185, 150, 255));
        let (img, _, _) = dock_glass(&src, 0., 0., 220., 64., 24., 12., (0., 0.), (0., 0.)).unwrap();
        let at = |x: usize, y: usize| img.data()[(y * 220 + x) * 4];
        assert_eq!(at(110, 32), 225);
        assert!((226..255).contains(&at(110, 0)));
        assert!(at(110, 3) < 225);
        // Adjacent pixel centers on the arc and straight edge have slightly different coverage.
        assert!(at(23, 0).abs_diff(at(24, 0)) <= 2);
        assert_eq!(at(24, 0), at(110, 0));
        assert_eq!(img.data()[3], 0);
    }

    #[test]
    fn panel_adapts_without_clipping_or_losing_the_rim() {
        let mut src = Pixmap::new(180, 100).unwrap();
        for v in [0, 42, 128, 230, 255] {
            src.fill(tiny_skia::Color::from_rgba8(v, v, v, 255));
            let (p, _, _) = liquid_glass(&src, 0., 0., 180., 100., 22., 12., (0., 0.), (0., 0.)).unwrap();
            let center = p.data()[(50 * 180 + 90) * 4];
            assert!((6..=140).contains(&center));
            assert!(p.data()[90 * 4] > center);
            assert!(p.data().chunks_exact(4).all(|px| px[..3].iter().all(|&c| c <= px[3])));
        }
    }

    #[test]
    fn clipped_plate_remains_premultiplied() {
        let src = Pixmap::new(1, 1).unwrap();
        for scale in [1., 1.25, 1.5, 2.] {
            let (p, _, _) = dock_glass(
                &src,
                -5.2,
                0.4,
                36. * scale,
                210. * scale,
                24. * scale,
                12. * scale,
                (-1920., 0.),
                (0., 0.),
            )
            .unwrap();
            assert!(p.data().chunks_exact(4).all(|c| c[..3].iter().all(|&v| v <= c[3])));
        }
    }
}
