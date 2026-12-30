use tiny_skia::{Pixmap, PixmapMut};

// Moving square icons use a separable, subpixel bilinear filter. Evaluate
// the x coefficients once per column. No second bitmap or SIMD requirement.
// Non-grid images and settled icons use the normal high-quality path.
pub(super) fn zoom_icon(dst: &mut PixmapMut<'_>, src: &Pixmap, x: f32, y: f32, size: f32) -> bool {
    if src.width() != src.height() || !(1.0..=255.0).contains(&size) {
        return false;
    }
    let (w, h) = (dst.width() as usize, dst.height() as usize);
    let (left, top) = (x.floor() as usize, y.floor() as usize);
    let (right, bottom) = (((x + size).ceil() as usize).min(w), ((y + size).ceil() as usize).min(h));
    if left >= right || top >= bottom {
        return true;
    }
    if right - left > 256 {
        return false;
    }
    let n = src.width() as usize;
    let scale = n as f32 / size;
    let weights = |start: f32, d: usize| {
        let u = d as f32 - start;
        let sample = ((u + 0.5) * scale - 0.5).clamp(0., (n - 1) as f32);
        let i = sample as usize;
        let fraction = ((sample - i as f32) * 256.).round() as u64;
        let coverage = ((size.min(u + 1.) - u.max(0.)).clamp(0., 1.) * 256.).round() as u64;
        (i, (i + 1).min(n - 1), fraction, coverage)
    };
    // One 16-bit lane per premultiplied channel. Rounded lerp cannot
    // overflow a lane (255*256+128), including the alpha component.
    const MASK: u64 = 0x00ff_00ff_00ff_00ff;
    let lanes = |p: [u8; 4]| {
        let v = u32::from_le_bytes(p) as u64;
        (v | v << 24) & MASK
    };
    let mix = |a: u64, b: u64, f: u64| ((a * (256 - f) + b * f + 0x0080_0080_0080_0080) >> 8) & MASK;
    let mut cols = [(0usize, 0usize, 0u64, 0u64); 256];
    let cols = &mut cols[..right - left];
    for (dx, c) in cols.iter_mut().enumerate() {
        *c = weights(x, left + dx);
    }
    let pixels = src.data().as_chunks::<4>().0;
    let target = dst.data_mut().as_chunks_mut::<4>().0;
    for dy in top..bottom {
        let (lo, hi, fy, cy) = weights(y, dy);
        let row = &mut target[dy * w + left..dy * w + right];
        let a = &pixels[lo * n..(lo + 1) * n];
        let b = &pixels[hi * n..(hi + 1) * n];
        for (&(i, j, fx, cx), p) in cols.iter().zip(row) {
            let mut v = mix(mix(lanes(a[i]), lanes(a[j]), fx), mix(lanes(b[i]), lanes(b[j]), fx), fy);
            if cx * cy != 65536 {
                v = mix(0, v, (cx * cy + 128) >> 8);
            }
            let alpha = v >> 48;
            if alpha == 0 {
                continue;
            }
            if alpha < 255 {
                // 8-bit alpha -> [0,256], rounded. Keep the destination
                // fully opaque when it already is.
                let k = 255 - alpha;
                v += mix(0, lanes(*p), k + (k >> 7));
            }
            *p = ((v | v >> 24) as u32).to_le_bytes();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_subpixel_zoom_to_float_reference_with_partial_coverage() {
        for n in [1, 7, 32, 160] {
            let mut src = Pixmap::new(n, n).unwrap();
            for (i, p) in src.data_mut().chunks_exact_mut(4).enumerate() {
                let a = ((i * 173 + 69) % 256) as u8;
                p.copy_from_slice(&[a, a / 2, ((i * 17) % (a as usize + 1)) as u8, a]);
            }
            for (x, y, side) in [
                (-3.125, 2.1, 16.),
                (4.5, 3.7, 1.),
                (2.01, -12.8, 25.7),
                (3.25, 4.5, 34.25),
                (0., 0., 19.),
                (-320., 0., 255.),
                (28.5, 21.25, 18.375),
            ] {
                for background in [[7, 93, 2, 177], [0, 0, 0, 0], [225, 10, 138, 255]] {
                    let mut dst = Pixmap::new(37, 29).unwrap();
                    for p in dst.data_mut().chunks_exact_mut(4) {
                        p.copy_from_slice(&background);
                    }
                    assert!(zoom_icon(&mut dst.as_mut(), &src, x, y, side));
                    for (index, p) in dst.data().chunks_exact(4).enumerate() {
                        let axis = |u: f32| {
                            let cover = ((u + 1.).min(side) - u.max(0.)).clamp(0., 1.);
                            let v = ((u + 0.5) * (n as f32 / side) - 0.5).clamp(0., n as f32 - 1.);
                            (v as u32, (v as u32 + 1).min(n - 1), v.fract(), cover)
                        };
                        let (x0, x1, u, cx) = axis((index % 37) as f32 - x);
                        let (y0, y1, v, cy) = axis((index / 37) as f32 - y);
                        let sample = |i: usize| {
                            let px = |x: u32, y: u32| src.data()[4 * (x + y * n) as usize + i] as f32;
                            let a = px(x0, y0) * (1. - u) + px(x1, y0) * u;
                            let b = px(x0, y1) * (1. - u) + px(x1, y1) * u;
                            (a * (1. - v) + b * v) * cx * cy
                        };
                        for c in 0..4 {
                            let expected = sample(c) + background[c] as f32 * (1. - sample(3) / 255.);
                            assert!(p[c] <= p[3]);
                            assert!(
                                (p[c] as f32 - expected).abs() <= 3.0,
                                "n={n} x={x} y={y} i={index} ch={c} actual={} expected={expected}",
                                p[c]
                            );
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn fallback_is_non_destructive() {
        let mut dst = Pixmap::new(32, 32).unwrap();
        let square = Pixmap::new(80, 80).unwrap();
        for size in [f32::NAN, -1., 0., 257.] {
            assert!(!zoom_icon(&mut dst.as_mut(), &square, 0., 0., size));
        }
        assert!(!zoom_icon(&mut dst.as_mut(), &Pixmap::new(80, 60).unwrap(), 3., 2., 38.));
        assert!(dst.data().iter().all(|v| *v == 0));
    }
}
