use super::*;

#[test]
fn invalid_surfaces_are_rejected_before_allocating_a_bitmap() {
    for (w, h) in [(0, 1), (1, 0), (u32::MAX, 2), (65536, 65536), (1 << 29, 1)] {
        assert!(Surface::new(w, h).is_none());
    }
}

#[test]
fn text_metrics_and_premultiplied_masks_agree() {
    let f = Font { face: "Segoe UI", px: 17, weight: 400 };
    let (w, h) = measure_gdi("MacDock", f);
    let image = text_gdi("MacDock", f, (233, 127, 34)).unwrap();
    assert_eq!((image.width(), image.height()), ((w + 2) as u32, h as u32));
    assert!(image.data().chunks_exact(4).any(|p| p[3] != 0));
    for p in image.data().chunks_exact(4) {
        let a = p[3] as u32;
        assert_eq!(p, &[((34 * a) / 255) as u8, ((127 * a) / 255) as u8, ((233 * a) / 255) as u8, a as u8]);
    }
}

#[test]
fn invalid_font_height_is_rejected_without_negation_overflow() {
    let bad = Font { face: "Segoe UI", px: i32::MIN, weight: 400 };
    assert_eq!(measure_gdi("text", bad), (0, 0));
    assert!(text_gdi("text", bad, (0, 0, 0)).is_none());
}

/// 只绘制进程自己的内存位图。进程级计数单独运行，避免其它图形测试影响结果。
#[test]
#[ignore = "isolated GDI resource probe"]
fn dib_lifetime_live() {
    use std::hash::{Hash, Hasher};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};
    fn count() -> u32 {
        // SAFETY: 当前进程伪句柄只在调用内使用。
        unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) }
    }
    let f = Font { face: "Segoe UI", px: 19, weight: 400 };
    let masks = ["MacDock", "便签", "A 屏幕  B", "09:12"];
    let render = |s| text_gdi(s, f, (212, 91, 55)).unwrap();
    let originals = masks.map(render);
    let mut digest = std::collections::hash_map::DefaultHasher::new();
    for image in &originals {
        image.data().hash(&mut digest);
    }
    let before = count();
    let held = Surface::new(8, 8).unwrap();
    assert!(count() > before, "GDI counter did not see the live control bitmap");
    drop(held);
    assert_eq!(count(), before);
    let start = std::time::Instant::now();
    for i in 0..1024 {
        let mut surface = Surface::new(109, 37).unwrap();
        surface.bytes().fill(i as u8);
        assert_eq!(surface.bytes().len(), 109 * 37 * 4);
        let k = i % masks.len();
        assert_eq!(render(masks[k]).data(), originals[k].data());
    }
    let after = count();
    println!("GDI count {before} -> {after}, masks {:016x}, 1024 iterations {:?}", digest.finish(), start.elapsed());
    assert_eq!(after, before, "GDI objects left after dropping all temporary surfaces");
}
