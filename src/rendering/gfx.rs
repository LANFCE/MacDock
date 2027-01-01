//! Drawing helpers: the layered-window surface, rounded rects, the wallpaper frost and GDI text masks.
//! Everything is premultiplied BGRA, the layout UpdateLayeredWindow wants, so tiny-skia renders straight
//! into the DIB with no copy. Colours are given as (b, g, r, a) for that reason.

use tiny_skia::{Path, PathBuilder};

mod desktop;
mod device;
mod glass;
mod icons;
mod image;
mod lens;
mod pixels;
mod surface;
mod text;
mod wallpaper;

pub(crate) use desktop::{forget_desktop, wallpaper_probe};
pub(crate) use device::{d3d, d3d_pending, new_d3d, prepare_d3d, release_idle_device};
#[cfg(test)]
pub(crate) use glass::liquid_glass;
pub(crate) use glass::{
    dock_band, dock_edge, finish_dock, glass_light, icon_contact, icon_reflection, moving_lens, panel_glass,
    panel_sheen, plate_edge,
};
pub(crate) use icons::{icon_pixmap, monogram, sample_icon, tray_icon};
pub(crate) use image::{image_bytes, image_file, save_png};
pub(crate) use lens::{dock_glass, ice_liquid_glass};
#[cfg(test)]
pub(crate) use pixels::white_wash;
pub(crate) use pixels::{blit_over, blur, draw_pixmap_aa, over_sparse, resize_area, rrect_shadow, shadow, shrink};
pub(crate) use surface::{capture_screen, set_alpha, Surface};
#[cfg(test)]
use surface::{measure_gdi, text_gdi};
pub(crate) use text::{
    clear_panel_text, interface_font_index, interface_fonts, load_fonts, measure, panel_text, set_interface_font,
    smooth_text, smooth_text_width, text_ex, ui_face, widget_height, widget_text, widget_width, ICONS,
};
pub(crate) use wallpaper::{wallpaper, wallpaper_on, wallpaper_sig, widget_wallpaper};

/// Straight (r, g, b, a) to the BGRA layout our surfaces use.
pub(crate) fn rgba(c: (u8, u8, u8, u8)) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.2, c.1, c.0, c.3)
}

// Exact critically damped response. Share one decay factor across the row.
pub(crate) fn glide(value: f64, goal: f64, speed: &mut f64, step: (f64, f64, f64)) -> f64 {
    let (dt, omega, decay) = step;
    let joint = *speed + omega * (value - goal);
    let next = goal + (value - goal + joint * dt) * decay;
    *speed = (*speed - omega * joint * dt) * decay;
    if (next - goal).abs() < 0.001 && speed.abs() < 0.06 {
        *speed = 0.;
        goal
    } else {
        next
    }
}

/// Shared reveal curve. Finite duration and zero velocity at the resting end.
pub(crate) fn reveal(t: f32) -> f32 {
    let p = t.clamp(0., 1.);
    // Critically damped start, with a cubic envelope to stop at exactly t=1.
    1. - (1. - p).powi(3) * (1. + 6. * p) * (-3. * p).exp()
}

#[test]
fn reveal_settles_without_overshoot() {
    assert_eq!((reveal(-1.), reveal(2.)), (0., 1.));
    for i in 0..1000 {
        assert!(reveal(i as f32 / 1000.) <= reveal((i + 1) as f32 / 1000.));
    }
    assert!(1. - reveal(0.99) < 0.00001);
}

/// Same sRGB light falloff and rim on every BGRA glass surface.
// One atomic snapshot shared by the panel, widget and Dock renderers.
static MATERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0x3232323232);
pub(crate) fn set_material(v: [u8; 5]) {
    MATERIAL.store(u64::from_le_bytes([v[0], v[1], v[2], v[3], v[4], 0, 0, 0]), std::sync::atomic::Ordering::Relaxed);
}
pub(crate) fn material() -> [u8; 8] {
    MATERIAL.load(std::sync::atomic::Ordering::Relaxed).to_le_bytes()
}
pub(crate) fn frost(radius: f32) -> f32 {
    radius * (material()[1] as f32 / 50.).min(1.8)
}

pub(crate) fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = r * 0.447_715; // r * (1 - 0.5523), cubic control offset from the corner
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + k, x + k, y, x + r, y);
    p.close();
    p.finish()
}

pub(crate) fn has_rgb(bytes: &[u8]) -> bool {
    bytes.chunks_exact(4).any(|p| p[0] | p[1] | p[2] != 0)
}

#[test]
fn blank_capture_ignores_alpha_but_preserves_dark_detail() {
    assert!(!has_rgb(&[0, 0, 0, 255, 0, 0, 0, 0]));
    for i in 0..3 {
        let mut pixels = [0; 128];
        pixels[124 + i] = 1;
        assert!(has_rgb(&pixels));
    }
}

/// Text style for [`text_ex`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Font {
    pub(crate) face: &'static str,
    pub(crate) px: i32,
    pub(crate) weight: i32,
}

#[cfg(test)]
mod dib_tests;

pub(crate) fn release_idle_caches() {
    pixels::release_idle_shadow();
    text::release_idle_cache();
}
