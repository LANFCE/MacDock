//! 浮层面板壁纸背景、毛玻璃采样/模糊/裁剪与快照测试辅助。

use tiny_skia::{Color, FillRule, Paint, Pixmap, PixmapPaint, Stroke, Transform};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SystemParametersInfoW, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

#[cfg(test)]
use super::content::Content;
#[cfg(test)]
use super::ui::Spot;
use super::ui::Ui;
use super::{motion, white, Flyout, GLASS_IN_MS, GLASS_R, MARGIN, PANEL_IN_MS, STAGE_IN_MS};
use crate::gfx::rgba;
#[cfg(test)]
use crate::gfx::Font;
use crate::gfx::{self, Surface};

/// The blurred, dimmed wallpaper behind full-screen panels, kept for the next open (screen px).
static BACKDROP: std::sync::Mutex<Option<std::sync::Arc<Pixmap>>> = std::sync::Mutex::new(None);

// Keep the exact pre-blurred source rather than a full monitor of pixels when closed.
static SEED: std::sync::Mutex<Option<std::sync::Arc<Pixmap>>> = std::sync::Mutex::new(None);
fn blurred_seed(w: u32, h: u32) -> Option<std::sync::Arc<Pixmap>> {
    let mut cache = SEED.lock().ok()?;
    if let Some(s) = cache.as_ref().filter(|s| s.width() == w && s.height() == h) {
        return Some(s.clone());
    }
    let mut small = gfx::wallpaper(w, h)?;
    gfx::blur(&mut small, 9.);
    let small = std::sync::Arc::new(small);
    *cache = Some(small.clone());
    Some(small)
}

pub(super) fn clear_backdrop() {
    if let Ok(mut cache) = BACKDROP.try_lock() {
        cache.take();
    }
}

pub fn forget_backdrop() {
    *BACKDROP.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *SEED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Build the backdrop on a worker (decoding and blurring the wallpaper takes ~150 ms) so the Launchpad's first frame doesn't wait.
pub fn warm_backdrop() {
    std::thread::spawn(|| unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        if sw > 0 && sh > 0 {
            let _ = blurred_seed((sw as u32 / 8).max(8) + 16, (sh as u32 / 8).max(8) + 16);
        }
    });
}

/// The wallpaper at `w` x `h`, heavily blurred and dimmed like the macOS Launchpad background.
fn stage_backdrop(w: u32, h: u32) -> std::sync::Arc<Pixmap> {
    let mut cache = BACKDROP.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(b) = cache.as_ref().filter(|b| b.width() == w && b.height() == h) {
        return b.clone();
    }
    let Some(mut pm) = Pixmap::new(w, h) else {
        return std::sync::Arc::new(Pixmap::new(1, 1).expect("1x1 fallback pixmap"));
    };
    pm.fill(Color::from_rgba8(0x1E, 0x22, 0x30, 0xFF));
    // blur a small copy and stretch it: smooth, and cheap enough to do on open
    let (bw, bh) = ((w / 8).max(8), (h / 8).max(8));
    // blurred with a margin that is cut off after, so the edges don't fade into the dark outside
    const M: u32 = 8;
    if let Some(small) = blurred_seed(bw + 2 * M, bh + 2 * M) {
        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        let (kx, ky) = (w as f32 / bw as f32, h as f32 / bh as f32);
        let tf = Transform::from_row(kx, 0.0, 0.0, ky, -(M as f32) * kx, -(M as f32) * ky);
        pm.draw_pixmap(0, 0, small.as_ref().as_ref(), &paint, tf, None);
    }
    if let Some(rect) = tiny_skia::Rect::from_xywh(0.0, 0.0, w as f32, h as f32) {
        let mut veil = Paint::default();
        veil.set_color(Color::from_rgba8(0, 0, 0, 0x5A));
        pm.fill_rect(rect, &veil, Transform::identity(), None);
    }
    let b = std::sync::Arc::new(pm);
    *cache = Some(b.clone());
    b
}

pub(super) fn stage_backdrop_ref(w: u32, h: u32) -> std::sync::Arc<Pixmap> {
    stage_backdrop(w, h)
}

// Only the outermost black penumbra is clipped by the window rectangle.
// Fade that margin to zero, leaving the inner rounded panel untouched.
pub(super) fn feather_shadow(pm: &mut Pixmap, scale: f32) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let band = ((6. * scale).ceil() as usize).min(w / 2).min(h / 2);
    if band == 0 {
        return;
    }
    let pixels = pm.data_mut();
    for i in 0..band {
        let u = i as f32 / band as f32;
        let k = (u * u * (3. - 2. * u) * 256.).round() as u16;
        let fade = |a: &mut u8| *a = ((*a as u16 * k + 128) >> 8) as u8;
        for y in [i, h - 1 - i] {
            for x in i..w - i {
                fade(&mut pixels[4 * (y * w + x) + 3]);
            }
        }
        for x in [i, w - 1 - i] {
            for y in i + 1..h - 1 - i {
                fade(&mut pixels[4 * (y * w + x) + 3]);
            }
        }
    }
}

#[test]
fn settings_shadow_reaches_zero_before_the_rectangular_cutoff() {
    for d in [1., 1.25, 1.5, 2.] {
        let mut pm = Pixmap::new(60, 49).unwrap();
        pm.fill(Color::from_rgba8(0, 0, 0, 128));
        feather_shadow(&mut pm, d);
        for i in 0..60 * 49 {
            let (x, y) = (i % 60, i / 60);
            let edge = x.min(59 - x).min(y).min(48 - y);
            let alpha = pm.data()[4 * i + 3];
            if edge == 0 {
                assert_eq!(alpha, 0);
            }
            if edge >= (6. * d).ceil() as usize {
                assert_eq!(alpha, 128);
            }
        }
    }
}

// Blend straight into the layered window's DIB. The old path allocated
// a full copy of the lens and another transformed frame on every tick.
pub(super) fn compose_panel(sf: &mut Surface, glass: &Pixmap, labels: &Pixmap, s: f32, t: f32) {
    if t >= 1. {
        sf.bytes().copy_from_slice(glass.data());
        gfx::blit_over(&mut sf.pixmap(), labels, 0, 0);
        return;
    }
    let e = gfx::reveal(t);
    let z = 0.96 + 0.04 * e;
    let ax = sf.w as f32 - MARGIN * s;
    let ay = MARGIN * s;
    let mut dst = sf.pixmap();
    dst.fill(Color::TRANSPARENT);
    let paint = PixmapPaint { opacity: e, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
    dst.draw_pixmap(0, 0, glass.as_ref(), &paint, Transform::from_row(z, 0., 0., z, ax - ax * z, ay - ay * z), None);
    dst.draw_pixmap(
        0,
        0,
        labels.as_ref(),
        &PixmapPaint { opacity: e, ..Default::default() },
        Transform::identity(),
        None,
    );
}

#[test]
fn direct_panel_matches_two_buffer_animation() {
    for s in [1., 1.25, 1.5, 2.] {
        let mut glass = Pixmap::new(153, 125).unwrap();
        glass.fill(Color::from_rgba8(32, 90, 120, 220));
        let mut labels = Pixmap::new(153, 150).unwrap();
        let glyph = gfx::smooth_text("12:45", Font { face: gfx::ui_face(), px: 14, weight: 400 }).unwrap();
        gfx::blit_over(&mut labels.as_mut(), &glyph, 19, 36);
        let mut sf = Surface::new(153, 125).unwrap();
        for t in [0., 0.33, 0.75, 1.] {
            let e = gfx::reveal(t);
            let z = 0.96 + 0.04 * e;
            let ax = 153. - MARGIN * s;
            let ay = MARGIN * s;
            let mut reference = Pixmap::new(153, 125).unwrap();
            if t < 1. {
                let paint =
                    PixmapPaint { opacity: e, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
                reference.draw_pixmap(
                    0,
                    0,
                    glass.as_ref(),
                    &paint,
                    Transform::from_row(z, 0., 0., z, ax - ax * z, ay - ay * z),
                    None,
                );
                reference.draw_pixmap(
                    0,
                    0,
                    labels.as_ref(),
                    &PixmapPaint { opacity: e, ..Default::default() },
                    Transform::identity(),
                    None,
                );
            } else {
                reference.data_mut().copy_from_slice(glass.data());
                gfx::blit_over(&mut reference.as_mut(), &labels, 0, 0);
            }
            sf.bytes().fill(255);
            compose_panel(&mut sf, &glass, &labels, s, t);
            assert!(sf.bytes() == reference.data(), "scale {s}, progress {t}");
        }
    }
}

// Dock 托盘跟随入口，保留工作区边距。坐标已是物理像素，副屏可为负值。
fn dock_tray_left(center: i32, width: i32, area: windows::Win32::Foundation::RECT, dpi: f32) -> i32 {
    let end = (area.right - width - (4. * dpi) as i32).max(area.left);
    (center - width / 2).clamp(area.left, end)
}

#[test]
fn dock_tray_follows_its_button_on_each_monitor() {
    for dpi in [1.0, 1.25, 1.5, 1.75, 2.0] {
        for left in [-1920, 0, 1920] {
            let area = windows::Win32::Foundation::RECT { left, top: -80, right: left + 1920, bottom: 1000 };
            let width = (260. * dpi) as i32;
            let x = left + 1200;
            assert_eq!(dock_tray_left(x, width, area, dpi) + width / 2, x);
            assert_eq!(dock_tray_left(left, width, area, dpi), left);
            assert_eq!(dock_tray_left(area.right, width, area, dpi) + width, area.right - (4. * dpi) as i32);
            assert_eq!(dock_tray_left(x, 2100, area, dpi), left);
        }
    }
}

/// The bottom of the primary monitor's work area in px: above the dock when it reserves its strip.
fn work_bottom_px() -> i32 {
    let mut r = windows::Win32::Foundation::RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut r as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    if ok && r.bottom > r.top {
        r.bottom
    } else {
        unsafe { GetSystemMetrics(SM_CYSCREEN) }
    }
}

impl Flyout {
    /// The glass window: what is on screen behind it, blurred and bent at the rim like a lens, with a dark tint
    /// so the labels read on any wallpaper. Captured once, before the window first shows.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_glass(x: i32, y: i32, pw: u32, ph: u32, w: f32, panel_h: f32, s: f32) -> Option<Pixmap> {
        let under = Self::glass_under(x, y, pw, ph, s)?;
        Self::glass_body(&under, pw, ph, w, panel_h, s)
    }

    /// What is on screen where the window will be, blurred.
    pub(super) fn glass_under(x: i32, y: i32, pw: u32, ph: u32, s: f32) -> Option<Pixmap> {
        let mut under = Self::raw_under(x, y, pw, ph)?;
        gfx::blur(&mut under, gfx::frost(17.) * s);
        Some(under)
    }

    pub(super) fn raw_under(x: i32, y: i32, pw: u32, ph: u32) -> Option<Pixmap> {
        gfx::capture_screen(x, y, pw, ph).or_else(|| {
            let mut p = Pixmap::new(pw, ph)?;
            p.fill(Color::from_rgba8(0x30, 0x30, 0x34, 0xFF));
            Some(p)
        })
    }

    // At this radius the low frequencies are all that survive. Retain one
    // sixteenth of the source pixels, dropping the full-size capture at once.
    pub(super) fn frost_sample(bg: Pixmap, radius: f32) -> Option<Pixmap> {
        let (w, h) = (bg.width(), bg.height());
        let mut small = gfx::resize_area(&bg, w.div_ceil(4), h.div_ceil(4))?;
        drop(bg);
        gfx::blur(&mut small, radius / 4.);
        Some(small)
    }

    pub(super) fn frost_backing(bg: &Pixmap, w: u32, h: u32) -> Option<Pixmap> {
        let mut pm = Pixmap::new(w, h)?;
        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        let ratio = Transform::from_scale(w as f32 / bg.width() as f32, (h as f32 / bg.height() as f32).max(4.));
        pm.fill(Color::from_rgba8(48, 48, 52, 255));
        pm.draw_pixmap(0, 0, bg.as_ref(), &paint, ratio, None);
        Some(pm)
    }

    pub(super) fn glass_body(under: &Pixmap, pw: u32, ph: u32, w: f32, panel_h: f32, s: f32) -> Option<Pixmap> {
        let mut pm = Pixmap::new(pw, ph)?;
        let (gx, gy, gw, gh, r) = (MARGIN * s, MARGIN * s, w * s, panel_h * s, GLASS_R * s);
        if let Some((sh, sx, sy)) = gfx::rrect_shadow(gx, gy + 5.0 * s, gw, gh, r, 12.0 * s, (0, 0, 0, 0x70)) {
            // straight row blends (tiny-skia's general pipeline took several ms for these two big copies)
            gfx::blit_over(&mut pm.as_mut(), &sh, sx.round() as i32, sy.round() as i32);
        }
        let (g, lx, ly) = gfx::panel_glass(under, gx, gy, gw, gh, r, 16. * s)?;
        gfx::blit_over(&mut pm.as_mut(), &g, lx, ly);
        gfx::panel_sheen(&mut pm.as_mut(), gx, gy, gw, gh, r);
        gfx::dock_edge(&mut pm.as_mut(), Transform::from_scale(s, s), (MARGIN, MARGIN, w, panel_h), GLASS_R, s);
        Some(pm)
    }

    /// The content is drawn straight over a copy of the backdrop at the zoom's scale (no second full-screen
    /// layer to transform), and the fade is the window's own opacity, so a frame costs about a copy and a draw.
    pub(super) fn render_stage(&mut self, sw: i32, sh: i32) {
        let (pw, ph) = (sw as u32, sh as u32);
        let s = self.dpi;
        let t = if motion() && self.content.motion() {
            (self.born.elapsed().as_secs_f32() * 1000.0 / STAGE_IN_MS).min(1.0)
        } else {
            1.0
        };
        let e = crate::gfx::reveal(t);
        let back = stage_backdrop_ref(pw, ph);
        // Draw directly into the DIB. One less full-screen allocation and copy.
        if self.surface.as_ref().is_none_or(|sf| sf.w != pw || sf.h != ph) {
            self.surface = Surface::new(pw, ph);
        }
        let Some(sf) = self.surface.as_mut() else { return };
        sf.bytes().copy_from_slice(back.data());
        let z = 1.0 + 0.08 * (1.0 - e);
        let (ox, oy) = (sw as f32 / 2.0 * (1.0 - z) / (s * z), sh as f32 / 2.0 * (1.0 - z) / (s * z));
        let mut spots = std::mem::take(&mut self.spots);
        spots.clear();
        {
            let mut ui = Ui {
                pm: sf.pixmap(),
                s: s * z,
                ox,
                oy,
                mouse: self.mouse,
                pressed: self.press,
                spots: &mut spots,
                w: sw as f32 / s,
                fs: s,
                still: e >= 1.0,
            };
            self.content.draw(&mut ui);
        }
        self.spots = spots;
        self.view = (s * z, ox, oy);
        self.pos = (0, 0);
        self.stage_alpha = (e * 255.0).round().clamp(1.0, 255.0) as u8;
        sf.present_alpha(self.hwnd, 0, 0, self.stage_alpha);
    }

    pub(super) fn render_glass(&mut self, ch: f32) {
        let w = self.content.width() - 2.0 * MARGIN;
        let (padx, pady) = self.content.padding();
        let s = self.dpi;
        let panel_h = ch + 2.0 * pady;
        let top = self.content.glass_top();
        let full_h = top.map_or(panel_h, |t| t.1 + 2.0 * pady);
        let (pw, ph) = (((w + 2.0 * MARGIN) * s).ceil() as u32, ((full_h + 2.0 * MARGIN) * s).ceil() as u32);
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        let x = (self.screen_w_px - pw as i32) / 2;
        let y = match top {
            // a fixed top, growing down
            Some((f, _)) => ((sh as f32 * f) as i32 - (MARGIN * s) as i32).max(self.top_px - (40.0 * s) as i32).max(0),
            // centred, a little above the middle as macOS places it, and never under the menu bar
            None => ((sh - ph as i32) / 2 - (24.0 * s) as i32).max(self.top_px - (40.0 * s) as i32).max(0),
        };
        let (x, y) = self.content.centered_work_area().map_or((x, y), |(r, _)| {
            (r.left + (r.right - r.left - pw as i32) / 2, r.top + (r.bottom - r.top - ph as i32) / 2)
        });
        self.pos = (x, y);
        let stale = self.glass.as_ref().is_none_or(|g| g.width() != pw || g.height() != ph);
        if top.is_none() {
            if stale {
                self.glass = Self::build_glass(x, y, pw, ph, w, panel_h, s);
            }
        } else if stale || (self.glass_h - panel_h).abs() > 0.25 {
            // the screen is captured once (before the window shows); only the glass is cut again as it grows
            if self.under.as_ref().is_none_or(|u| u.width() != pw || u.height() != ph) {
                self.under = Self::glass_under(x, y, pw, ph, s);
            }
            if let Some(u) = self.under.as_ref() {
                self.glass = Self::glass_body(u, pw, ph, w, panel_h, s);
                self.glass_h = panel_h;
            }
        }
        let Some(base) = self.glass.as_ref() else { return };
        let mut pm = base.clone();
        let (ox, oy) = (MARGIN + padx, MARGIN + pady);
        let mut spots = Vec::new();
        let t = if motion() && self.content.motion() { self.born.elapsed().as_secs_f32() } else { 1.0 };
        let opening = t * 1000.0 < GLASS_IN_MS;
        {
            let mut ui = Ui {
                pm: pm.as_mut(),
                s,
                ox,
                oy,
                mouse: self.mouse,
                pressed: self.press,
                spots: &mut spots,
                w: w - 2.0 * padx,
                fs: s,
                still: true,
            };
            self.content.draw(&mut ui);
        }
        self.spots = spots;
        self.view = (s, ox, oy);
        self.content.placed(&self.spots, (x + (ox * s) as i32, y + (oy * s) as i32), s);
        if opening {
            let u = crate::gfx::reveal(t * 1000.0 / GLASS_IN_MS);
            let z = 0.935 + 0.065 * u;
            let a = crate::gfx::reveal(t / 0.16);
            if let Some(mut out) = Pixmap::new(pw, ph) {
                let (ax, ay) = (pw as f32 / 2.0, (MARGIN + panel_h / 2.0) * s);
                self.view = (s * z, ox + ax * (1. - z) / (s * z), oy + ay * (1. - z) / (s * z));
                let paint =
                    PixmapPaint { opacity: a, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
                out.draw_pixmap(
                    0,
                    0,
                    pm.as_ref(),
                    &paint,
                    Transform::from_row(z, 0.0, 0.0, z, ax - ax * z, ay - ay * z),
                    None,
                );
                pm = out;
            }
        }
        if self.surface.as_ref().is_none_or(|sf| sf.w != pw || sf.h != ph) {
            self.surface = Surface::new(pw, ph);
        }
        if let Some(sf) = self.surface.as_mut() {
            sf.bytes().copy_from_slice(pm.data());
            sf.present(self.hwnd, x, y);
        }
    }

    pub(super) fn render_panel(&mut self) {
        if let Some(ch) = self.content.glass() {
            return self.render_glass(ch);
        }
        let w = self.content.width() - 2.0 * MARGIN; // the width includes the shadow margin, as in Flyout.cs
        let (padx, pady) = self.content.padding();
        let s = self.dpi;
        // measure pass: draw into a scratch pixmap sized for the tallest panel, keep the height
        let cw = w - 2.0 * padx;
        let max_h = 1000.0; // the tallest a panel measures; a shorter screen cuts it further below
        let (pw, ph_max) = (((w + 2.0 * MARGIN) * s).ceil() as u32, ((max_h + 2.0 * MARGIN) * s).ceil() as u32);
        let (ox, oy) = (MARGIN + padx, MARGIN + pady);

        self.opening_layer = None;
        use crate::menubar::Extra;
        let control = !self.kind.centred();
        let frost = self.content.frost_radius().map(gfx::frost).filter(|r| *r > 0.);
        let use_glass = control || frost.is_some();
        // Start at the visible height. A longer device list or session history
        // falls back to the original bound, with fresh hit regions.
        let hint = match self.kind {
            Extra::Calendar => 420.,
            Extra::ControlCenter => 490.,
            Extra::Ai => 624.,
            _ => max_h + 2. * MARGIN,
        };
        let mut rows =
            self.surface.as_ref().filter(|_| control).map_or((hint * s).ceil() as u32, |sf| sf.h).min(ph_max);
        let (foreground, ch, mut spots) = if let Some(h) = self.content.fixed_height() {
            (None, h, Vec::new())
        } else {
            loop {
                let Some(mut scratch) = Pixmap::new(pw, rows) else { return };
                let mut hits = Vec::new();
                let mut ui = Ui {
                    pm: scratch.as_mut(),
                    s,
                    ox,
                    oy,
                    mouse: self.mouse,
                    pressed: self.press,
                    spots: &mut hits,
                    w: cw,
                    fs: s,
                    still: true,
                };
                let ch = self.content.draw(&mut ui);
                if self.pointer_light() {
                    ui.panel_light(padx, pady, ch);
                }
                if rows < ph_max && ((ch + 2. * oy) * s).ceil() as u32 > rows {
                    rows = ph_max;
                    continue;
                }
                break ((!self.kind.centred()).then_some(scratch), ch, hits);
            }
        };
        // no taller than the room left between its top and the bottom of the work area (above the dock): at
        // 1080p and 150% the screen is 720 DIPs, so Settings is cut there and scrolls (issue #7)
        let top_y = self.moved.map_or(self.top_px - (7.0 * s) as i32, |m| m.1);
        let room = (self.notice_area.map_or_else(work_bottom_px, |r| r.bottom) - top_y) as f32 / s - 2.0 * MARGIN;
        let panel_h = (ch + 2.0 * pady).min(max_h).min(room.max(160.0));
        self.overflow = if self.full { 0.0 } else { (ch + 2.0 * pady - panel_h).max(0.0) };
        self.scroll = self.scroll.clamp(0.0, self.overflow);
        let total_h = ((panel_h + 2.0 * MARGIN) * s).ceil() as u32;
        // right-align under the anchor, inside the screen
        let win_w = pw as i32;
        let x = if self.kind.centred() {
            (self.screen_w_px - win_w) / 2 // a window of its own, not under a menu bar item
        } else {
            self.anchor_px + (MARGIN * s) as i32 - win_w
        };
        let x = x.min(self.screen_w_px - win_w - (4.0 * s) as i32).max((8.0 * s) as i32);
        let x = self.notice_area.map_or(x, |r| {
            if self.kind == Extra::Settings {
                r.left + ((r.right - r.left - win_w) / 2).max(0)
            } else if self.from_dock && self.kind == Extra::Tray {
                dock_tray_left(self.anchor_px, win_w, r, s)
            } else {
                (r.right - win_w - (4. * s) as i32).max(r.left)
            }
        });
        let y = if let Some(r) = self.notice_area.filter(|_| self.from_dock) {
            (r.bottom - total_h as i32).max(r.top)
        } else {
            self.top_px - (7.0 * s) as i32
        };
        let (x, y) = self.moved.unwrap_or((x, y));
        // Capture once before showing the panel. Reuse this strip on subpages
        // so resizing never feeds a copy of the visible panel into its own lens.
        if control && self.under.is_none() && self.surface.is_none() {
            let max_px = ((room
                .max(160.)
                .min(if matches!(self.kind, Extra::Ai | Extra::Wifi | Extra::Notifications) { 1000. } else { 680. })
                + 2. * MARGIN)
                * s)
                .ceil() as u32;
            let seed_h = match self.kind {
                Extra::Calendar => total_h,
                Extra::Tray => total_h.max(max_px.min((340. * s).ceil() as u32)),
                _ => total_h.max(max_px),
            };
            // Store the raw pre-open image. Both opening and live frames
            // must pass through exactly one blur of the same size.
            self.under = Self::raw_under(x, y, pw, if self.from_dock { total_h } else { seed_h });
        }
        if control && (self.glass.is_none() || self.glass_h != panel_h) {
            self.glass = None;
            self.glass = self.under.as_ref().and_then(|bg| {
                let mut pm = Pixmap::new(pw, total_h)?;
                pm.fill(Color::from_rgba8(48, 48, 52, 255));
                gfx::blit_over(&mut pm.as_mut(), bg, 0, 0);
                gfx::blur(&mut pm, gfx::frost(17.) * s);
                Self::glass_body(&pm, pw, total_h, w, panel_h, s)
            });
            if self.kind == Extra::Calendar
                && !crate::backdrop::PANEL_LIVE.load(std::sync::atomic::Ordering::Relaxed)
                && self.glass.is_some()
            {
                self.under = None;
            }
            self.glass_h = panel_h;
            if self.surface.is_none() {
                self.born = std::time::Instant::now() - std::time::Duration::from_secs_f32(self.resume_ms / 1000.);
            }
        }
        // Gallery, tile editor and scrollable lists have different heights.
        // Keep one pre-open, already blurred sample. Do not feed the panel
        // back into itself on selection, resizing or mouse movement.
        if let Some(radius) = frost.filter(|_| !control) {
            if self.surface.is_none() && self.under.is_none() {
                let height = ((room.max(160.).min(max_h) + 2. * MARGIN) * s).ceil() as u32;
                self.under = gfx::capture_screen(x, y, pw, height).and_then(|bg| Self::frost_sample(bg, radius * s));
            }
            if self.glass.as_ref().is_none_or(|p| p.width() != pw || p.height() != total_h) {
                self.glass = self.under.as_ref().and_then(|bg| {
                    let pm = Self::frost_backing(bg, pw, total_h)?;
                    Self::glass_body(&pm, pw, total_h, w, panel_h, s)
                });
            }
        }
        if control && self.overflow == 0. && !self.full {
            if let (Some(glass), Some(layer)) = (&self.glass, &foreground) {
                if self.surface.as_ref().is_none_or(|sf| sf.w != pw || sf.h != total_h) {
                    self.surface = None;
                    self.surface = Surface::new(pw, total_h);
                }
                if let Some(sf) = &mut self.surface {
                    self.spots = spots;
                    self.pos = (x, y);
                    self.view = (s, ox, oy);
                    self.content.placed(&self.spots, (x + (ox * s) as i32, y + (oy * s) as i32), s);
                    let t = if motion() && self.moved.is_none() {
                        (self.born.elapsed().as_secs_f32() * 1000. / PANEL_IN_MS).min(1.)
                    } else {
                        1.
                    };
                    compose_panel(sf, glass, layer, s, t);
                    sf.present(self.hwnd, x, y);
                    if t < 1. && !self.content.animating() {
                        self.opening_layer = foreground;
                    }
                    return;
                }
            }
        }
        let Some(mut pm) = Pixmap::new(pw, total_h) else { return };
        if let Some(lens) =
            self.glass.as_ref().filter(|lens| use_glass && lens.width() == pw && lens.height() == total_h)
        {
            pm.data_mut().copy_from_slice(lens.data());
        } else {
            // shadow + panel
            if let Some(path) = gfx::rrect(MARGIN * s, MARGIN * s, w * s, panel_h * s, 16.0 * s) {
                let settings = self.kind == Extra::Settings;
                let shadow = if settings {
                    gfx::rrect_shadow(MARGIN * s, MARGIN * s, w * s, panel_h * s, 16. * s, 13. * s, (0, 0, 0, 0x80))
                } else {
                    gfx::shadow(&path, 13.0 * s, (0, 0, 0, 0x80))
                };
                if let Some((sh, sx, sy)) = shadow {
                    pm.draw_pixmap(
                        sx.round() as i32,
                        (sy + 6.0 * s).round() as i32,
                        sh.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        None,
                    );
                    if settings {
                        feather_shadow(&mut pm, s);
                    }
                }
                // clear the panel area so the translucent fill isn't darkened by the shadow under it
                let mut clear = Paint::default();
                clear.blend_mode = tiny_skia::BlendMode::Clear;
                pm.fill_path(&path, &clear, FillRule::Winding, Transform::identity(), None);
                let mut paint = Paint::default();
                paint.set_color(rgba(self.content.panel_fill()));
                paint.anti_alias = true;
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
            if let Some(p) =
                gfx::rrect(MARGIN * s + 0.5 * s, MARGIN * s + 0.5 * s, w * s - s, panel_h * s - s, 15.5 * s)
            {
                let mut paint = Paint::default();
                paint.set_color(rgba(white(0x2A)));
                paint.anti_alias = true;
                pm.stroke_path(&p, &paint, &Stroke { width: s, ..Default::default() }, Transform::identity(), None);
            }
        }
        if self.full {
            return self.render_full(w, panel_h, padx, pady);
        }
        let oy = oy - self.scroll;
        let foreground = foreground.filter(|_| self.overflow == 0.);
        if foreground.is_none() {
            spots.clear();
            let mut ui = Ui {
                pm: pm.as_mut(),
                s,
                ox,
                oy,
                mouse: self.mouse,
                pressed: self.press,
                spots: &mut spots,
                w: cw,
                fs: s,
                still: true,
            };
            if self.overflow > 0.0 {
                // clipped to the panel, its edges fading where more is to scroll to
                let (sc, ov) = (self.scroll, self.overflow);
                let fade = [if sc > 0.5 { 18.0 } else { 0.0 }, if sc < ov - 0.5 { 18.0 } else { 0.0 }, 0.0, 0.0];
                let content = &mut self.content;
                ui.layer(-padx, sc - pady + 1.0, w, panel_h - 2.0, 1.0, 1.0, fade, |ui| {
                    content.draw(ui);
                });
            } else {
                self.content.draw(&mut ui);
            }
        }
        self.spots = spots;
        self.view = (s, ox, oy);

        self.pos = (x, y);
        self.content.placed(&self.spots, (x + (ox * s) as i32, y + (oy * s) as i32), s);

        if self.surface.as_ref().is_none_or(|sf| sf.w != pw || sf.h != total_h) {
            self.surface = Surface::new(pw, total_h);
        }
        // opening: fade in and grow from 96% towards the menu bar item (or the middle, for centred panels)
        let t = if motion() && self.moved.is_none() {
            (self.born.elapsed().as_secs_f32() * 1000.0 / PANEL_IN_MS).min(1.0)
        } else {
            1.0
        };
        if t < 1.0 {
            let e = crate::gfx::reveal(t);
            let z = 0.96 + 0.04 * e;
            let ax = if self.kind.centred() { pw as f32 / 2.0 } else { pw as f32 - MARGIN * s };
            let ay = if self.kind.centred() { total_h as f32 / 2.0 } else { MARGIN * s };
            if let Some(mut out) = Pixmap::new(pw, total_h) {
                if foreground.is_none() {
                    self.view = (s * z, ox + ax * (1. - z) / (s * z), oy + ay * (1. - z) / (s * z));
                }
                let paint =
                    PixmapPaint { opacity: e, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
                out.draw_pixmap(
                    0,
                    0,
                    pm.as_ref(),
                    &paint,
                    Transform::from_row(z, 0.0, 0.0, z, ax - ax * z, ay - ay * z),
                    None,
                );
                pm = out;
            }
        }
        if let Some(sf) = self.surface.as_mut() {
            if let Some(layer) = foreground {
                if t < 1. {
                    let paint = PixmapPaint { opacity: crate::gfx::reveal(t), ..Default::default() };
                    pm.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), None);
                } else {
                    gfx::blit_over(&mut pm.as_mut(), &layer, 0, 0);
                }
            }
            let src = &pm.data()[..(pw * total_h * 4) as usize];
            sf.bytes().copy_from_slice(src);
            sf.present(self.hwnd, x, y);
        }
    }

    /// Full screen: an opaque backdrop over the whole monitor, the panel's content scaled up in its middle.
    pub(super) fn render_full(&mut self, w: f32, panel_h: f32, padx: f32, pady: f32) {
        let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let Some(mut pm) = Pixmap::new(sw as u32, sh as u32) else { return };
        pm.fill(Color::from_rgba8(0x1C, 0x1C, 0x1E, 0xFF));
        let s0 = self.dpi;
        let z = ((sh as f32 * 0.9) / (panel_h * s0)).min((sw as f32 * 0.9) / (w * s0)).clamp(1.0, 1.6);
        let s = s0 * z;
        let ox = (sw as f32 / s - w) / 2.0 + padx;
        let oy = (sh as f32 / s - panel_h) / 2.0 + pady;
        let mut spots = Vec::new();
        {
            let cw = w - 2.0 * padx;
            let mut ui = Ui {
                pm: pm.as_mut(),
                s,
                ox,
                oy,
                mouse: self.mouse,
                pressed: self.press,
                spots: &mut spots,
                w: cw,
                fs: s,
                still: true,
            };
            self.content.draw(&mut ui);
        }
        self.spots = spots;
        self.view = (s, ox, oy);
        self.pos = (0, 0);
        let (pw, ph) = (sw as u32, sh as u32);
        if self.surface.as_ref().is_none_or(|sf| sf.w != pw || sf.h != ph) {
            self.surface = Surface::new(pw, ph);
        }
        if let Some(sf) = self.surface.as_mut() {
            sf.bytes().copy_from_slice(pm.data());
            sf.present(self.hwnd, 0, 0);
        }
    }
}

/// Test aid: a full-screen panel over the blurred wallpaper at `w` x `h` DIPs and scale `s`.
#[cfg(test)]
pub fn snapshot_stage(content: &mut dyn Content, w: f32, h: f32, s: f32) -> (u32, u32, Vec<u8>) {
    let (pw, ph) = ((w * s) as u32, (h * s) as u32);
    assert!(content.stage(w, h));
    let back = stage_backdrop(pw, ph);
    let mut pm = (*back).clone();
    let mut spots = Vec::new();
    let mut ui = Ui {
        pm: pm.as_mut(),
        s,
        ox: 0.0,
        oy: 0.0,
        mouse: None,
        pressed: None,
        spots: &mut spots,
        w,
        fs: s,
        still: true,
    };
    content.draw(&mut ui);
    (pw, ph, pm.data().to_vec())
}

/// Test aid: a glass window the way `render_glass` paints it, over what is on screen in the middle right now.
#[cfg(test)]
pub fn snapshot_glass(content: &mut dyn Content, s: f32) -> (u32, u32, Vec<u8>) {
    let w = content.width() - 2.0 * MARGIN;
    let (padx, pady) = content.padding();
    let panel_h = content.glass().unwrap() + 2.0 * pady;
    let (pw, ph) = (((w + 2.0 * MARGIN) * s).ceil() as u32, ((panel_h + 2.0 * MARGIN) * s).ceil() as u32);
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let (x, y) = ((sw - pw as i32) / 2, (sh - ph as i32) / 2);
    let mut pm = Flyout::build_glass(x, y, pw, ph, w, panel_h, s).unwrap();
    let mut spots = Vec::new();
    let mut ui = Ui {
        pm: pm.as_mut(),
        s,
        ox: MARGIN + padx,
        oy: MARGIN + pady,
        mouse: None,
        pressed: None,
        spots: &mut spots,
        w: w - 2.0 * padx,
        fs: s,
        still: true,
    };
    content.draw(&mut ui);
    // on a mid-grey so the shadow and the rim show
    let mut out = Pixmap::new(pw, ph).unwrap();
    out.fill(Color::from_rgba8(0x80, 0x80, 0x80, 255));
    out.draw_pixmap(0, 0, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    (pw, ph, out.data().to_vec())
}

#[cfg(test)]
pub fn control_preview(content: &mut dyn Content, s: f32) -> (Pixmap, Vec<Spot>) {
    pointer_preview(content, s, None, None)
}

#[cfg(test)]
pub fn pointer_preview(
    content: &mut dyn Content,
    s: f32,
    mouse: Option<(f32, f32)>,
    pressed: Option<u32>,
) -> (Pixmap, Vec<Spot>) {
    let w = content.width() - 2. * MARGIN;
    let (px, py) = content.padding();
    let pw = (content.width() * s).ceil() as u32;
    let mut layer = Pixmap::new(pw, (800. * s) as u32).unwrap();
    let mut spots = Vec::new();
    let mut ui = Ui {
        pm: layer.as_mut(),
        s,
        ox: MARGIN + px,
        oy: MARGIN + py,
        mouse,
        pressed,
        spots: &mut spots,
        w: w - 2. * px,
        fs: s,
        still: true,
    };
    let ch = content.draw(&mut ui);
    ui.panel_light(px, py, ch);
    let h = ch + 2. * py;
    let ph = ((h + 2. * MARGIN) * s).ceil() as u32;
    let mut bg = Pixmap::new(pw, ph).unwrap();
    for (i, p) in bg.data_mut().chunks_exact_mut(4).enumerate() {
        let x = (i as u32 % pw) as f32 / pw as f32;
        let y = (i as u32 / pw) as f32 / ph as f32;
        let glow = (1. - ((x - 0.9).powi(2) + (y - 0.17).powi(2)) * 2.).max(0.).powi(2);
        let blue = (1. - ((x - 0.14).powi(2) + (y - 0.57).powi(2)) * 2.).max(0.).powi(2);
        p.copy_from_slice(&[
            (43. + 92. * glow + 85. * blue) as u8,
            (26. + 39. * glow + 47. * blue) as u8,
            (21. + 68. * glow + 8. * blue) as u8,
            255,
        ]);
    }
    let mut pm = Flyout::glass_body(&bg, pw, ph, w, h, s).unwrap();
    gfx::blit_over(&mut pm.as_mut(), &layer, 0, 0);
    (pm, spots)
}

/// Test aid: paint a panel the way `Flyout::render` does, on a dark backdrop, and return (w, h, BGRA).
#[cfg(test)]
pub fn snapshot(content: &mut dyn Content, s: f32) -> (u32, u32, Vec<u8>) {
    let w = content.width() - 2.0 * MARGIN;
    let (padx, pady) = content.padding();
    let cw = w - 2.0 * padx;
    let pw = ((w + 2.0 * MARGIN) * s).ceil() as u32;
    let mut spots = Vec::new();
    let mut scratch = Pixmap::new(pw, (1200.0 * s) as u32).unwrap();
    let ch = {
        let mut ui = Ui {
            pm: scratch.as_mut(),
            s,
            ox: MARGIN + padx,
            oy: MARGIN + pady,
            mouse: None,
            pressed: None,
            spots: &mut spots,
            w: cw,
            fs: s,
            still: true,
        };
        content.draw(&mut ui)
    };
    let panel_h = ch + 2.0 * pady;
    let ph = ((panel_h + 2.0 * MARGIN) * s).ceil() as u32;
    let mut pm = Pixmap::new(pw, ph).unwrap();
    pm.fill(Color::from_rgba8(0x40, 0x30, 0x28, 255));
    if let Some(path) = gfx::rrect(MARGIN * s, MARGIN * s, w * s, panel_h * s, 16.0 * s) {
        let mut paint = Paint::default();
        paint.set_color(rgba(content.panel_fill()));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
    let mut ui = Ui {
        pm: pm.as_mut(),
        s,
        ox: MARGIN + padx,
        oy: MARGIN + pady,
        mouse: None,
        pressed: None,
        spots: &mut spots,
        w: cw,
        fs: s,
        still: true,
    };
    content.draw(&mut ui);
    (pw, ph, pm.data().to_vec())
}

#[cfg(test)]
mod glass_bench {
    /// How long cutting Spotlight's glass takes at its tallest (it is re-cut every frame while it grows).
    #[test]
    #[ignore]
    fn glass_cut_time() {
        let s = 1.25;
        let (w, h) = (660.0, 400.0);
        let (pw, ph) = (((w + 2.0 * super::MARGIN) * s) as u32, ((h + 2.0 * super::MARGIN) * s) as u32);
        let t = std::time::Instant::now();
        let under = super::Flyout::glass_under(400, 300, pw, ph, s).unwrap();
        let cap = t.elapsed();
        let _ = super::Flyout::glass_body(&under, pw, ph, w, 60.0, s); // the shadow's base, once
        let t = std::time::Instant::now();
        for k in 0..20 {
            let _ = super::Flyout::glass_body(&under, pw, ph, w, 60.0 + k as f32 * 17.0, s);
        }
        println!("capture+blur {:?}, cut {:?} per frame", cap, t.elapsed() / 20);
        let (gx, gy, gw, gh, r) = (super::MARGIN * s, super::MARGIN * s, w * s, 300.0 * s, super::GLASS_R * s);
        let t = std::time::Instant::now();
        let _ = crate::gfx::rrect_shadow(gx, gy, gw, gh, r, 12.0 * s, (0, 0, 0, 0x70));
        println!("shadow {:?}", t.elapsed());
        let t = std::time::Instant::now();
        let (mut g, _, _) =
            crate::gfx::liquid_glass(&under, gx, gy, gw, gh, r, 16.0 * s, (0.0, 0.0), (0.0, 0.0)).unwrap();
        println!("lens {:?}", t.elapsed());
        let t = std::time::Instant::now();
        crate::gfx::white_wash(&mut g, gy, gh, 0x20, 0x0E);
        println!("wash {:?}", t.elapsed());
    }
}

#[test]
fn editor_reuses_frost_at_different_heights() {
    let mut bg = Pixmap::new(663, 903).unwrap();
    for (i, p) in bg.data_mut().chunks_exact_mut(4).enumerate() {
        let v = if (i % 663) / 24 % 2 == 0 { 42 } else { 221 };
        p.copy_from_slice(&[v, v, v, 255]);
    }
    let sample = Flyout::frost_sample(bg, 32.).unwrap();
    assert_eq!((sample.width(), sample.height()), (166, 226));
    let large = Flyout::frost_backing(&sample, 663, 903).unwrap();
    for height in [287, 640, 899] {
        let panel = Flyout::frost_backing(&sample, 663, height).unwrap();
        assert!(panel.data() == &large.data()[..panel.data().len()]);
        let row = &panel.data()[4 * (663 * 130 + 120)..4 * (663 * 130 + 540)];
        assert!(row.chunks_exact(4).all(|p| (100..=160).contains(&p[0]) && p[3] == 255));
    }
}
