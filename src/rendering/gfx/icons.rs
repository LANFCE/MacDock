//! 只处理借用的 HICON 和已解码的图像。图标查找、固定和项目缓存由调用方管理。
use std::mem::size_of;

use tiny_skia::{IntSize, Pixmap};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL, HICON};

use super::{rrect, text_ex, ui_face, Font, Surface};

/// Integrate the original premultiplied pixels over the destination grid.
/// Each source texel spans at most two columns and two rows. No per-frame
/// allocations or intermediate rounding; outside the artwork is transparent.
pub(crate) fn sample_icon(src: &Pixmap, dst: &mut Pixmap, x: f32, y: f32, side: f32) {
    let n = src.width() as usize;
    let stride = dst.width() as usize;
    debug_assert!(n <= 192 && src.height() == src.width() && side <= n as f32);
    debug_assert!(stride >= (x + side).ceil() as usize && dst.height() >= (y + side).ceil() as u32);
    let scale = side / n as f32;
    let split = |start: f32, i: usize| {
        let pos = start + i as f32 * scale;
        let j = pos.floor() as usize;
        let end = start + (i + 1) as f32 * scale;
        let edge = j as f32 + 1.;
        (j, end.min(edge) - pos, (end - edge).max(0.))
    };
    let mut cols = [(0usize, 0f32, 0f32); 192];
    for (i, col) in cols[..n].iter_mut().enumerate() {
        *col = split(x, i);
    }
    let mut line = [[0f32; 4]; 193];
    let mut sum = [[0f32; 4]; 193];
    let out = dst.data_mut();
    out.fill(0);
    let count = (x + side).ceil() as usize;
    let emit = |out: &mut [u8], row: usize, buf: &[[f32; 4]]| {
        for (p, v) in out[row * stride * 4..].chunks_exact_mut(4).zip(&buf[..count]) {
            for k in 0..4 {
                p[k] = (v[k] + 0.5) as u8;
            }
        }
    };
    let mut row = 0;
    for (i, pixels) in src.data().chunks_exact(n * 4).enumerate() {
        line[..count].fill([0.; 4]);
        for (p, &(j, a, b)) in pixels.chunks_exact(4).zip(&cols[..n]) {
            for k in 0..4 {
                line[j][k] += p[k] as f32 * a;
                line[j + 1][k] += p[k] as f32 * b;
            }
        }
        let (j, a, b) = split(y, i);
        if row != j {
            emit(out, row, &sum);
            sum[..count].fill([0.; 4]);
            row = j;
        }
        for t in 0..count {
            for k in 0..4 {
                sum[t][k] += line[t][k] * a;
            }
        }
        if b > 0. {
            emit(out, row, &sum);
            row += 1;
            for t in 0..count {
                for k in 0..4 {
                    sum[t][k] = line[t][k] * b;
                }
            }
        }
    }
    emit(out, row, &sum);
}

#[test]
fn tight_icon_cache_matches_full_sample() {
    let mut src = Pixmap::new(128, 128).unwrap();
    for (i, p) in src.data_mut().chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(&[i as u8, (i / 128) as u8, 120, 255]);
    }
    for size in [32.0f32, 46.75, 63., 79.5, 96., 127.75] {
        let mut full = Pixmap::new(129, 129).unwrap();
        let n = size.ceil() as u32 + 1;
        let mut small = Pixmap::new(n, n).unwrap();
        for x in [0., 0.125, 0.984375] {
            sample_icon(&src, &mut full, x, x, size);
            sample_icon(&src, &mut small, x, x, size);
            for (a, b) in full.data().chunks_exact(129 * 4).zip(small.data().chunks_exact(n as usize * 4)) {
                assert_eq!(&a[..b.len()], b);
                assert!(a[b.len()..].iter().all(|&p| p == 0));
            }
        }
    }
}

#[test]
fn icon_returns_to_rest_without_pixel_snap() {
    let mut src = Pixmap::new(59, 59).unwrap();
    src.fill(tiny_skia::Color::from_rgba8(35, 200, 90, 255));
    let mut dst = Pixmap::new(60, 60).unwrap();
    for i in 0..=64 {
        let x = i as f32 / 64.;
        let side = 38. + (x - 0.5).abs() * 0.125;
        sample_icon(&src, &mut dst, x, 0.25, side);
        let (mut mass, mut moment) = (0f64, 0f64);
        for (j, p) in dst.data().chunks_exact(4).enumerate() {
            assert!(p[..3].iter().all(|v| *v <= p[3]));
            mass += p[3] as f64;
            moment += p[3] as f64 * ((j % 60) as f64 + 0.5);
        }
        assert!((mass / 255. - (side * side) as f64).abs() < 0.5);
        assert!((moment / mass - (x + side * 0.5) as f64).abs() < 0.01);
    }
}

/// Capture the actual notification icon once. Forcing a 16px icon through
/// DrawIconEx at 32px before UI scaling also stretches badge pixels.
pub(crate) fn tray_icon(icon: HICON) -> Option<Pixmap> {
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};
    if icon.0.is_null() {
        return None;
    }
    let mut info = ICONINFO::default();
    let mut px = 32;
    unsafe {
        if GetIconInfo(icon, &mut info).is_ok() {
            // GetIconInfo gives us two owned copies, never ownership of icon.
            // A monochrome mask stacks the AND and XOR planes vertically.
            let mono = info.hbmColor.0.is_null();
            let bitmap = if mono { info.hbmMask } else { info.hbmColor };
            let mut bm = BITMAP::default();
            if !bitmap.0.is_null()
                && GetObjectW(bitmap, size_of::<BITMAP>() as i32, Some((&mut bm as *mut BITMAP).cast())) != 0
                && bm.bmWidth > 0
                && bm.bmWidth.checked_mul(if mono { 2 } else { 1 }) == Some(bm.bmHeight)
            {
                px = (bm.bmWidth as u32).min(128);
            }
            for copy in [info.hbmColor, info.hbmMask] {
                if !copy.0.is_null() {
                    let _ = DeleteObject(copy);
                }
            }
        }
    }
    icon_pixmap(icon, px)
}

/// An HICON as premultiplied BGRA: drawn on black and on white, alpha from the difference (works for 32-bit
/// icons and for old masked ones alike).
pub(crate) fn icon_pixmap(h: HICON, px: u32) -> Option<Pixmap> {
    if h.0.is_null() || px == 0 {
        return None;
    }
    // A closed source can invalidate its icon between WM_GETICON and this
    // draw. Use the same checked RAII surface as the rest of the renderer.
    if px > 4096 {
        return None;
    }
    let mut surface = Surface::new(px, px)?;
    let mut draw = |bg: u8| -> Option<Vec<u8>> {
        surface.bytes().fill(bg);
        unsafe {
            // SAFETY: 仅借用 HICON，持有 DIB 到 GDI 刷新结束。窗口关闭导致绘制失败时直接返回。
            DrawIconEx(surface.dc(), 0, 0, h, px as i32, px as i32, 0, HBRUSH::default(), DI_NORMAL).ok()?;
            if !GdiFlush().as_bool() {
                return None;
            }
        }
        Some(surface.bytes().to_vec())
    };
    let (b, wh) = (draw(0)?, draw(255)?);
    let mut out = vec![0u8; b.len()];
    for i in (0..b.len()).step_by(4) {
        // on black: c·a ; on white: c·a + (1 - a)·255  →  a = 255 - (white - black)
        let d = (0..3).map(|k| wh[i + k] as i32 - b[i + k] as i32).max().unwrap_or(0);
        let a = (255 - d).clamp(0, 255) as u8;
        for k in 0..3 {
            out[i + k] = b[i + k].min(a);
        }
        out[i + 3] = a;
    }
    Pixmap::from_vec(out, IntSize::from_wh(px, px)?)
}

/// Give apps with no shell icon a stable visual identity. Call once per
/// cached item, never launch a shell extension to render a fallback.
pub(crate) fn monogram(name: &str, px: u32) -> Option<Pixmap> {
    use tiny_skia::{Color, FillRule, Paint, PixmapPaint, Transform};
    let paint = |rgb: (u8, u8, u8), a| {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(rgb.2, rgb.1, rgb.0, a));
        p
    };
    let mut pm = Pixmap::new(px, px)?;
    let side = px as f32;
    let path = rrect(side * 0.045, side * 0.045, side * 0.91, side * 0.91, side * 0.218)?;
    let initial = name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?');
    let colors = [(77, 114, 210), (66, 133, 143), (201, 101, 93), (118, 95, 200)];
    pm.fill_path(
        &path,
        &paint(colors[initial as usize % colors.len()], 245),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    pm.stroke_path(
        &path,
        &paint((255, 255, 255), 70),
        &tiny_skia::Stroke { width: side * 0.015, ..Default::default() },
        Transform::identity(),
        None,
    );
    let f = Font { face: ui_face(), px: (side * 0.49).round() as i32, weight: 650 };
    if let Some(letter) = text_ex(&initial.to_ascii_uppercase().to_string(), f, (255, 255, 255)) {
        let (x, y) = ((px as i32 - letter.width() as i32) / 2, (px as i32 - letter.height() as i32) / 2);
        pm.draw_pixmap(x, y, letter.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    Some(pm)
}

#[test]
fn fallback_icon_uses_a_readable_initial() {
    for name in ["MacDock", "计算器", "🎨 图像", "123", "🤷", ""] {
        let pm = monogram(name, 48).unwrap();
        assert!(pm.data().chunks_exact(4).any(|p| p[3] > 220 && p[0] > 210 && p[1] > 210 && p[2] > 210));
        assert_eq!(pm.data()[3], 0);
    }
}
