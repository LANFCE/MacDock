//! 在内存中测试动画渲染与截图的边界，不读取用户桌面。
use super::*;

fn flat_rows(w: usize, h: usize) -> [(f64, f64, f64); ROWS + 1] {
    std::array::from_fn(|i| (0., w as f64, (h * i) as f64 / ROWS as f64))
}

#[test]
fn raster_rejects_overlaps_truncation_and_overflow_before_writing() {
    let tex = Pixmap::new(2, 2).unwrap();
    let rows = flat_rows(2, 2);
    let mut storage = [0xa5; 16];
    for (stride, w, h, len, count) in [
        (1, 2, 2, 16, ROWS + 1),
        (2, 2, 2, 15, ROWS + 1),
        (2, 2, 2, 16, ROWS),
        (2, 2, 2, 16, 0),
        (2, 0, 2, 16, ROWS + 1),
        (2, 2, 0, 16, ROWS + 1),
        (usize::MAX, 1, 2, 16, ROWS + 1),
        (usize::MAX, 1, 3, 16, ROWS + 1),
        (2, 2, usize::MAX, 16, ROWS + 1),
    ] {
        assert!(!raster(&mut storage[..len], stride, 0., 0., w, h, &rows[..count], &tex));
        assert_eq!(storage, [0xa5; 16]);
    }
}

#[test]
fn raster_keeps_unaligned_row_padding_and_accepts_a_short_final_stride() {
    let (w, h, stride) = (7, 49, 13);
    let rows = flat_rows(w, h);
    let mut tex = Pixmap::new(w as u32, h as u32).unwrap();
    for (i, pixel) in tex.data_mut().chunks_exact_mut(4).enumerate() {
        pixel.copy_from_slice(&[(i % 251) as u8, (i / w) as u8, 39, 255]);
    }
    // 奇数高度经定点双线性采样可有 1 级舍入误差，与 identity_matches_texture 一致。
    // 非对齐和紧凑缓冲区的渲染结果仍应逐字节完全相同。
    let mut reference = vec![0u8; w * h * 4];
    assert!(raster(&mut reference, w, 0., 0., w, h, &rows, &tex));
    assert!(reference.iter().zip(tex.data()).all(|(a, b)| a.abs_diff(*b) <= 1));
    let len = ((h - 1) * stride + w) * 4;
    let mut storage = vec![0xa5; len + 6];
    let start = (1..=4).find(|&i| !storage[i..].as_ptr().cast::<u32>().is_aligned()).unwrap();
    let end = start + len;
    assert!(raster(&mut storage[start..end], stride, 0., 0., w, h, &rows, &tex));
    assert!(storage[..start].iter().chain(&storage[end..]).all(|&p| p == 0xa5));
    for row in 0..h {
        let out = start + row * stride * 4;
        let src = row * w * 4;
        assert_eq!(&storage[out..out + w * 4], &reference[src..src + w * 4]);
        if row + 1 < h {
            assert!(storage[out + w * 4..out + stride * 4].iter().all(|&p| p == 0xa5));
        }
    }
}

#[test]
fn side_raster_scratch_checks_margin_and_byte_overflow() {
    let (w, h, data) = raster_scratch(11.2, 4.).unwrap();
    assert_eq!((w, h, data.len()), (14, 6, 14 * 6 * 4));
    for (w, h) in [(f64::INFINITY, 4.), (1., f64::NAN), (-1., 4.), (f64::MAX, 4.), (3e9, 3e9)] {
        assert!(raster_scratch(w, h).is_none());
    }
}

fn frame(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT { left, top, right, bottom }
}

#[test]
fn capture_preserves_native_fan_width_and_periodic_snapshot_limits() {
    let screens = frame(-3840, -180, 3840, 1980);
    let native = PrintCrop::new(screens, screens, PrintSize::Original(FAN_MAX_W)).unwrap();
    assert_eq!(native.output_w, 7680);
    assert!(PrintCrop::new(screens, screens, PrintSize::Original(SNAP_W)).is_none());
    assert!(PrintCrop::new(screens, screens, PrintSize::Scaled(SNAP_W)).is_none());
    let window = frame(-1920, -180, 0, 900);
    let periodic = PrintCrop::new(window, window, PrintSize::Scaled(800)).unwrap();
    assert_eq!(periodic.output_w, 800);
    assert!(PrintCrop::new(window, window, PrintSize::Scaled(0)).is_none());
}

#[test]
fn capture_rejects_invalid_or_overflowing_rectangles_before_allocating() {
    let outer = frame(-20, -10, 40, 30);
    for invalid in [
        frame(-21, -10, 40, 30),
        frame(-20, -11, 40, 30),
        frame(-20, -10, 41, 30),
        frame(-20, -10, 40, 31),
        frame(0, 0, 0, 1),
        frame(0, 2, 2, 1),
    ] {
        assert!(PrintCrop::new(outer, invalid, PrintSize::Original(80)).is_none());
    }
    for oversized in [
        frame(i32::MIN, 0, i32::MAX, 1),
        frame(0, i32::MIN, 1, i32::MAX),
        frame(0, 0, 48_000, 48_000),
        frame(0, 0, 25_000, 25_000),
    ] {
        assert!(PrintCrop::new(oversized, frame(0, 0, 1, 1), PrintSize::Original(1)).is_none());
    }
}

#[test]
fn printed_pixels_are_cropped_by_row_and_alpha_is_opaque() {
    let crop = PrintCrop::new(frame(-8, -3, -4, 0), frame(-7, -2, -5, 0), PrintSize::Original(2)).unwrap();
    let pixels: Vec<_> = (0..12u8).flat_map(|i| [i, 30, 60, 0]).collect();
    assert!(crop.copy_from(&pixels[..pixels.len() - 1]).is_none());
    let image = crop.copy_from(&pixels).unwrap();
    assert_eq!((image.width(), image.height()), (2, 2));
    let expected: Vec<_> = [5, 6, 9, 10].into_iter().flat_map(|i| [i, 30, 60, 255]).collect();
    assert_eq!(image.data(), expected);
}

#[test]
fn black_print_threshold_ignores_alpha_and_preserves_one_percent_cutoff() {
    let area = frame(0, 0, 10, 10);
    let crop = PrintCrop::new(area, area, PrintSize::Original(10)).unwrap();
    let mut pixels = [15, 15, 15, 255].repeat(100);
    assert!(crop.copy_from(&pixels).is_none());
    pixels[1] = 16;
    assert!(crop.copy_from(&pixels).is_none());
    pixels[6] = 16;
    assert!(crop.copy_from(&pixels).is_some());
}
