//! 界面与组件字体、文字采样和线程本地测量及字形缓存。
use tiny_skia::Pixmap;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Gdi::*;

#[cfg(test)]
use super::surface::make_font;
use super::surface::{measure_gdi, text_gdi};
use super::Font;
use crate::platform::wide;

const UI: &str = "Segoe UI Variable Text";
static INTERFACE_FACE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn interface_fonts() -> &'static [String] {
    static FAMILIES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FAMILIES.get_or_init(|| {
        unsafe extern "system" fn collect(font: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, data: LPARAM) -> i32 {
            let face = &(*font).lfFaceName;
            let end = face.iter().position(|&c| c == 0).unwrap_or(face.len());
            let name = String::from_utf16_lossy(&face[..end]);
            if !name.is_empty() && !name.starts_with('@') {
                (*(data.0 as *mut Vec<String>)).push(name);
            }
            1
        }
        let mut fonts = Vec::<String>::new();
        unsafe {
            let dc = GetDC(HWND::default());
            if !dc.0.is_null() {
                let query = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
                // SAFETY: 枚举和回调同步完成，回调独占 fonts，且不会保存系统字体指针。
                EnumFontFamiliesExW(dc, &query, Some(collect), LPARAM((&mut fonts as *mut Vec<String>) as isize), 0);
                ReleaseDC(HWND::default(), dc);
            }
        }
        fonts.sort_unstable();
        fonts.dedup();
        fonts.insert(0, "auto".into());
        fonts
    })
}

pub(crate) fn interface_font_index(face: &str) -> usize {
    interface_fonts().iter().position(|name| name == face).unwrap_or(0)
}

pub(crate) fn set_interface_font(face: &str) {
    let index = if face == "auto" { 0 } else { interface_font_index(face) };
    INTERFACE_FACE.store(index, std::sync::atomic::Ordering::Relaxed);
}

// Load the two OFL fonts for this process only. Keep the user's explicit
// font selection and all symbol fonts untouched.
static PRIVATE_FONTS: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();

// Optional optical sizes derived from the packaged Inter variable font.
// GDI cannot reliably select optical size on a variable font by family name.
static WIDGET_FACES: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();

pub(crate) fn load_fonts() {
    PRIVATE_FONTS.get_or_init(|| {
        let add = |file: &str| {
            let Ok(mut path) = std::env::current_exe() else { return false };
            path.pop();
            path.push("fonts");
            path.push(file);
            let face = wide(&path.to_string_lossy());
            unsafe {
                AddFontResourceExW(
                    PCWSTR(face.as_ptr()),
                    FONT_RESOURCE_CHARACTERISTICS(FR_PRIVATE.0 | FR_NOT_ENUM.0),
                    None,
                ) > 0
            }
        };
        let base = (add("Inter.ttf"), add("SourceHanSansCN-Regular.otf"));
        WIDGET_FACES.get_or_init(|| (add("PlateDisplay.ttf"), add("PlateText.ttf")));
        base
    });
}

#[test]
#[ignore = "requires the packaged fonts directory beside the test binary"]
fn private_faces_resolve_in_gdi() {
    load_fonts();
    assert_eq!(PRIVATE_FONTS.get(), Some(&(true, true)));
    for (s, face, weight) in [
        ("Settings", "Inter", 400),
        ("程序坞", "Source Han Sans CN", 400),
        ("22:58", "Plate Display", 300),
        ("6°", "Plate Display", 250),
        ("32%", "Plate Text", 600),
    ] {
        let f = widget_type(s, Font { face: ui_face(), px: 28, weight }).0;
        assert_eq!(f.face, face);
        unsafe {
            let dc = CreateCompatibleDC(HDC::default());
            let font = make_font(f);
            let old = SelectObject(dc, font);
            let mut name = [0; 64];
            let n = GetTextFaceW(dc, Some(&mut name));
            SelectObject(dc, old);
            let _ = DeleteObject(font);
            let _ = DeleteDC(dc);
            assert!(n > 0);
            let actual = String::from_utf16_lossy(&name[..n as usize]);
            let actual = actual.trim_end_matches('\0');
            assert!(actual == face || (face == "Source Han Sans CN" && actual == "思源黑体 CN"), "{actual}");
        }
        assert!(smooth_text(s, f).unwrap().data().iter().any(|b| *b != 0));
    }
}

fn text_face(s: &str, mut f: Font) -> Font {
    if INTERFACE_FACE.load(std::sync::atomic::Ordering::Relaxed) != 0 || f.face != ui_face() {
        return f;
    }
    if let Some(&(latin, han)) = PRIVATE_FONTS.get() {
        if latin && s.is_ascii() {
            f.face = "Inter";
        } else if han && s.chars().any(|c| matches!(c, '。'..='ヿ' | '㐀'..='鿿' | '！'..='￯')) {
            f.face = "Source Han Sans CN";
        }
    }
    f
}

pub(crate) fn ui_face() -> &'static str {
    match INTERFACE_FACE.load(std::sync::atomic::Ordering::Relaxed) {
        0 if crate::i18n::lang() == crate::i18n::Lang::ZhCn => "Microsoft YaHei UI",
        0 => UI,
        i => &interface_fonts()[i],
    }
}
pub(crate) const ICONS: &str = "Segoe Fluent Icons";

/// Measure text in pixels without rasterizing it.
/// Text is drawn and measured over and over with the same strings (every frame of an animation, every
/// redraw of a panel), and each GDI round trip makes a font, a DC and a bitmap; so both are remembered.
/// Per thread, and dropped wholesale when they grow past their cap (rendered text is kept smaller: RAM matters).
const TEXT_CACHE_MAX: usize = 3000;
const TEXT_PIX_MAX: usize = 320;
pub(crate) fn clear_panel_text() {
    MEASURED.with(|m| m.borrow_mut().clear());
    RENDERED.with(|m| m.borrow_mut().clear());
}

thread_local! {
    static MEASURED: std::cell::RefCell<std::collections::HashMap<(String, Font), (i32, i32)>> = Default::default();
    static RENDERED: std::cell::RefCell<std::collections::HashMap<(String, Font, (u8, u8, u8), u8), Option<Pixmap>>> = Default::default();
}

pub(crate) fn measure(s: &str, f: Font) -> (i32, i32) {
    let f = text_face(s, f);
    let key = (s.to_string(), f);
    if let Some(v) = MEASURED.with(|m| m.borrow().get(&key).copied()) {
        return v;
    }
    let v = measure_gdi(s, f);
    MEASURED.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > TEXT_CACHE_MAX {
            m.clear();
        }
        m.insert(key, v);
    });
    v
}

/// Text in a colour (r, g, b) as a premultiplied BGRA pixmap, sized to the text's cell.
pub(crate) fn text_ex(s: &str, f: Font, rgb: (u8, u8, u8)) -> Option<Pixmap> {
    cached_text(s, f, rgb, 1)
}

fn widget_type(s: &str, mut f: Font) -> (Font, u8) {
    if f.face == ui_face() && INTERFACE_FACE.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        if PRIVATE_FONTS.get().is_some_and(|p| p.0) && s.chars().all(|c| c.is_ascii() || "°–−·…".contains(c)) {
            f.face = "Inter";
        } else {
            f = text_face(s, f);
        }
        // The bundled CJK face is Regular. GDI synthetic bold closes counters.
        if f.face == "Source Han Sans CN" {
            f.weight = 400;
        }
        if f.face == "Inter" {
            let (display, text) = WIDGET_FACES.get().copied().unwrap_or_default();
            if display && f.weight <= 400 && f.px >= 20 && s.bytes().any(|c| c.is_ascii_digit()) {
                f.face = "Plate Display";
                f.weight = 400;
            } else if text && f.weight >= 500 {
                f.face = "Plate Text";
                f.weight = 400;
            } else {
                f.weight = f.weight.clamp(350, 550);
            }
        }
    }
    let samples = if f.px <= 26 && s.len() <= 256 { 4 } else { 2 };
    (f, samples)
}

pub(crate) fn widget_height(f: Font) -> f32 {
    let (f, n) = widget_type("8", f);
    measure("8", Font { px: f.px * n as i32, ..f }).1 as f32 / n as f32
}

pub(crate) fn widget_width(s: &str, f: Font) -> f32 {
    let (f, n) = widget_type(s, f);
    measure(s, Font { px: f.px * n as i32, ..f }).0 as f32 / n as f32
}

pub(crate) fn widget_text(s: &str, f: Font, rgb: (u8, u8, u8)) -> Option<Pixmap> {
    let (f, n) = widget_type(s, f);
    cached_text(s, f, rgb, n)
}

/// Font is already measured at twice the target size. Cache the final
/// coverage mask so panel animations never resample the glyphs again.
pub(crate) fn panel_text(s: &str, doubled: Font, rgb: (u8, u8, u8)) -> Option<Pixmap> {
    cached_text(s, doubled, rgb, 3)
}

pub(crate) fn smooth_text(s: &str, f: Font) -> Option<Pixmap> {
    cached_text(s, f, (255, 255, 255), 2)
}

pub(crate) fn smooth_text_width(s: &str, f: Font) -> f64 {
    f64::from(measure(s, Font { px: f.px * 2, ..f }).0) / 2.0
}

fn cached_text(s: &str, f: Font, rgb: (u8, u8, u8), smooth: u8) -> Option<Pixmap> {
    if s.is_empty() {
        return None;
    }
    let f = text_face(s, f);
    let key = (s.to_string(), f, rgb, smooth);
    if let Some(v) = RENDERED.with(|m| m.borrow().get(&key).cloned()) {
        return v;
    }
    let v = if smooth == 3 {
        let mask = text_gdi(s, f, rgb)?;
        let stride = mask.width() as usize;
        let mut out = Pixmap::new(mask.width().div_ceil(2), mask.height().div_ceil(2))?;
        let pitch = out.width() as usize;
        for (i, p) in out.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (2 * (i % pitch), 2 * (i / pitch));
            let mut sum = 0;
            for row in y..(y + 2).min(mask.height() as usize) {
                for col in x..(x + 2).min(stride) {
                    sum += mask.data()[(row * stride + col) * 4 + 3] as i32;
                }
            }
            let a = (sum + 2) / 4;
            // Steepen the coverage curve without a halo outside the glyph.
            let a = (a + (a - 98) * a * (255 - a) / if f.px <= 34 { 36000 } else { 64000 }).clamp(0, 255) as u32;
            p.copy_from_slice(&[
                (rgb.2 as u32 * a / 255) as u8,
                (rgb.1 as u32 * a / 255) as u8,
                (rgb.0 as u32 * a / 255) as u8,
                a as u8,
            ]);
        }
        Some(out)
    } else if smooth == 4 {
        // Average all sixteen coverage samples. A single bilinear lookup would
        // skip twelve of them and leave stems uneven at small point sizes.
        let mask = text_gdi(s, Font { px: f.px * 4, ..f }, rgb)?;
        let mut out = Pixmap::new(mask.width().div_ceil(4), mask.height().div_ceil(4))?;
        let width = mask.width() as usize;
        let stride = out.width() as usize;
        for (i, p) in out.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % stride * 4, i / stride * 4);
            let mut sum = 0u32;
            for j in y..(y + 4).min(mask.height() as usize) {
                for k in x..(x + 4).min(width) {
                    sum += mask.data()[(j * width + k) * 4 + 3] as u32;
                }
            }
            let a = (sum + 8) / 16;
            let strength = if f.face == "Source Han Sans CN" { 790 } else { 1050 };
            let a = a + a * (255 - a) / strength;
            p.copy_from_slice(&[
                (rgb.2 as u32 * a / 255) as u8,
                (rgb.1 as u32 * a / 255) as u8,
                (rgb.0 as u32 * a / 255) as u8,
                a as u8,
            ]);
        }
        Some(out)
    } else if smooth == 2 {
        let mask = text_gdi(s, Font { px: f.px * 2, ..f }, rgb)?;
        let mut out = Pixmap::new(mask.width().div_ceil(2), mask.height().div_ceil(2))?;
        let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        out.draw_pixmap(0, 0, mask.as_ref(), &paint, tiny_skia::Transform::from_scale(0.5, 0.5), None);
        // Restore contrast after 2x coverage filtering. Keep premultiplied
        // white edges neutral on transparent surfaces at fractional DPI.
        if rgb == (255, 255, 255) && f.px <= 24 && matches!(f.face, "Inter" | "Source Han Sans CN") {
            for p in out.data_mut().chunks_exact_mut(4) {
                let a = p[3] as i32;
                let sharpen = (a - 112) * a * (255 - a) / 65536;
                p.fill((a + sharpen).clamp(0, 255) as u8);
            }
        }
        Some(out)
    } else {
        text_gdi(s, f, rgb)
    };
    RENDERED.with(|m| {
        let mut m = m.borrow_mut();
        const LIMIT: usize = 3 * 1024 * 1024;
        let bytes = |p: &Option<Pixmap>| p.as_ref().map_or(0, |p| p.data().len());
        if bytes(&v) > LIMIT / 4 {
            return;
        }
        if m.len() >= TEXT_PIX_MAX || m.values().map(bytes).sum::<usize>() + bytes(&v) > LIMIT {
            m.clear();
        }
        m.insert(key, v.clone());
    });
    v
}

pub(super) fn release_idle_cache() {
    RENDERED.with(|slot| {
        let mut images = slot.borrow_mut();
        if images.values().flatten().map(|p| p.data().len()).sum::<usize>() > 512 * 1024 {
            images.clear();
        }
    });
}

#[cfg(test)]
mod smooth_text_tests {
    use super::*;

    #[test]
    fn measured_menu_width_matches_filtered_glyphs() {
        for px in [14, 18, 21, 28] {
            for label in ["编辑", "Microsoft Edge", "Ctrl+Shift+S"] {
                let font = Font { face: "Microsoft YaHei UI", px, weight: 400 };
                let img = smooth_text(label, font).unwrap();
                // The GDI bitmap includes two padding pixels before downsampling.
                assert_eq!(img.width(), smooth_text_width(label, font).ceil() as u32 + 1);
                assert!(img.data().chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255));
            }
        }
    }
}
