//! 设置窗口共享控件、桌面微缩预览、分组行渲染与系统颜色选择器。

use windows::Win32::Foundation::HWND;

use super::schema::{id_of, needs_restart, Key, Row, CHOICES, TINT_COLOR_NAMES, TINT_CUSTOM};
use super::{Settings, CHOICE_H, GROUP_R, ID_CHOICE, ID_CLOSE, ID_FONT, ID_LANGUAGE, INSET, SLIDER_H, SWITCH_H};
use crate::config::{self, Config};
use crate::flyout::{white, Ui, ACCENT};
use crate::i18n::{t, LANGUAGES};

// Dimensions and coordinates are in screen pixels, including on monitors above the primary.
pub(super) fn font_menu_layout(anchor_y: i32, top: i32, bottom: i32, dpi: u32) -> (i32, u32, bool) {
    let px = |dip: i32| (dip * dpi as i32 + 48) / 96;
    let field_top = anchor_y - px(26);
    let above = (field_top - top - px(8)).max(0);
    let below = (bottom - anchor_y - px(8)).max(0);
    let limit = px(280);
    if below < limit && above > below {
        (field_top, above.min(limit).max(1) as u32, true)
    } else {
        (anchor_y, below.min(limit).max(1) as u32, false)
    }
}

pub(super) fn font_name(index: usize) -> &'static str {
    if index == 0 {
        t("Auto")
    } else {
        &crate::gfx::interface_fonts()[index]
    }
}

impl Settings {
    pub(super) fn group(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, title: &str, rows: &[Row]) -> f32 {
        let top = if title.is_empty() {
            y
        } else {
            ui.text(x + 6.0, y, t(title), 12.5, 600, (207, 220, 242, 211), w - 12.);
            y + 22.0
        };
        let switch_h = if self.pane <= 1 { 28. } else { SWITCH_H };
        let slider_h = if self.pane == 0 { 32. } else { SLIDER_H };
        let h: f32 = rows
            .iter()
            .map(|r| match r {
                Row::Quick(_) | Row::Switch(..) => switch_h,
                Row::Slider(..) => slider_h,
                Row::Dropdown(_) | Row::Choice(..) | Row::Swatches(..) => CHOICE_H,
                Row::Note(s) => note_h(ui, t(s), w),
            })
            .sum();
        if let Some(path) = crate::gfx::rrect(x, top, w, h, GROUP_R) {
            ui.gradient(
                &path,
                (x, top),
                (x + w * 0.08, top + h),
                &[(0., (210, 222, 255, 25)), (1., (192, 207, 238, 15))],
            );
        }
        ui.outline(x, top, w, h, GROUP_R, 0.8, white(23));
        let mut ry = top;
        let n = rows.len();
        for (i, r) in rows.iter().enumerate() {
            match *r {
                Row::Quick(row) => {
                    let cy = ry + switch_h / 2.;
                    if ui.hit(9100 + row, x + 3., ry, w - 6., switch_h) {
                        ui.fill(x + 4., ry + 2., w - 8., switch_h - 4., 12., white(15));
                    }
                    let (title, value) = if row == 0 {
                        ("Trigger", crate::dock::quick::label(self.cfg.quick.trigger))
                    } else {
                        ("Eight directions", "Arrange apps…")
                    };
                    ui.text_mid(x + INSET, cy, t(title), 13.5, 400, white(240), w * 0.42);
                    let tw = ui.smooth_label_width(t(value), 12.5).min(w * 0.50 - INSET);
                    ui.smooth_label_mid(x + w - INSET - tw - 18., cy, t(value), 12.5, white(215), Some(tw + 1.));
                    ui.glyph(x + w - INSET - 5., cy, '\u{E76C}', 10., white(173));
                    ry += switch_h;
                }
                Row::Switch(k, label) => {
                    let on = self.value(k) >= 0.5;
                    let id = id_of(k);
                    let cy = ry + switch_h / 2.;
                    let needs_bottom = matches!(
                        k,
                        Key::DockStatus
                            | Key::MusicControls
                            | Key::RightDesktop
                            | Key::RightOverview
                            | Key::RightSnip
                            | Key::RightLock
                    );
                    let disabled = matches!(k, Key::AutoHide | Key::HideMaximized | Key::DockOverFullscreen)
                        && self.cfg.dock_hidden
                        || needs_bottom && (self.cfg.dock_hidden || self.cfg.dock_position != "bottom");
                    let hover = !disabled && ui.hit(id, x + 3., ry, w - 6., switch_h);
                    if hover {
                        ui.fill(
                            x + 4.,
                            ry + 2.,
                            w - 8.,
                            switch_h - 4.,
                            12.,
                            white(if ui.pressed == Some(id) { 26 } else { 13 }),
                        );
                    }
                    let label = t(label);
                    let note = t(if disabled && needs_bottom {
                        if self.cfg.dock_hidden {
                            "Dock hidden"
                        } else {
                            "Bottom only"
                        }
                    } else {
                        "restart"
                    });
                    let nw = if needs_restart(k) || disabled && needs_bottom {
                        ui.text_w(note, 10.5, 500) + 14.
                    } else {
                        0.
                    };
                    let right = x + w - INSET - 34.;
                    ui.text_mid(
                        x + INSET,
                        cy,
                        label,
                        13.5,
                        400,
                        white(if disabled { 95 } else { 242 }),
                        right - x - INSET - 20. - nw,
                    );
                    if nw > 0. {
                        let nx = right - nw - 12.;
                        ui.fill(nx, cy - 8., nw, 16., 8., white(16));
                        ui.text_mid(nx + 7., cy, note, 10.5, 500, (203, 215, 236, 205), nw - 10.);
                    }
                    ui.fill(
                        right,
                        cy - 10.,
                        34.,
                        20.,
                        10.,
                        if disabled {
                            white(22)
                        } else if on {
                            (32, 136, 255, 255)
                        } else {
                            white(59)
                        },
                    );
                    ui.outline(right, cy - 10., 34., 20., 10., 0.7, white(39));
                    let cx = right + if on { 24. } else { 10. };
                    ui.circle(cx, cy + 0.7, 8.6, (0, 0, 0, 48));
                    ui.circle(
                        cx,
                        cy,
                        if ui.pressed == Some(id) { 7. } else { 8. },
                        white(if disabled { 95 } else { 255 }),
                    );
                    ry += switch_h;
                }
                Row::Slider(k, label, lo, hi) if self.pane == 0 => {
                    let cy = ry + slider_h / 2.;
                    ui.text_mid(x + INSET, cy, t(label), 13., 400, white(235), 172.);
                    let val = self.label(k);
                    let vw = ui.text_w(&val, 12., 400);
                    ui.text_mid(x + w - INSET - vw, cy, &val, 12., 400, white(190), 0.);
                    let f = ((self.value(k) - lo) / (hi - lo)).clamp(0., 1.) as f32;
                    slider(ui, id_of(k), x + INSET + 182., cy - KNOB, w - 2. * INSET - 256., f);
                    ry += slider_h;
                }
                Row::Slider(k, label, lo, hi) => {
                    ui.text_mid(x + INSET, ry + 17.0, t(label), 13.0, 400, white(0xEB), w - 110.0);
                    let val = self.label(k);
                    let vw = ui.text_w(&val, 12.0, 400);
                    ui.text_mid(x + w - INSET - vw, ry + 17.0, &val, 12.0, 400, white(0x8C), 0.0);
                    let f = ((self.value(k) - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
                    slider(ui, id_of(k), x + INSET, ry + 30.0, w - 2.0 * INSET, f);
                    ry += SLIDER_H;
                }
                Row::Dropdown(key) => {
                    let selected = self.value(key) as usize;
                    let (id, caption, name) = if key == Key::InterfaceFont {
                        (ID_FONT, "Interface font", font_name(selected))
                    } else {
                        (ID_LANGUAGE, "Language", t(LANGUAGES[selected].1))
                    };
                    let cy = ry + CHOICE_H / 2.0;
                    ui.text_mid(x + INSET, cy, t(caption), 13.0, 400, white(0xEB), 0.0);
                    let width = if key == Key::InterfaceFont {
                        w - 2.0 * INSET - ui.text_w(t(caption), 13.0, 400) - 12.0
                    } else {
                        132.0
                    };
                    let left = x + w - INSET - width;
                    let hover = ui.hit(id, left, cy - 13.0, width, 26.0);
                    ui.fill(left, cy - 13.0, width, 26.0, 7.0, white(if hover { 0x42 } else { 0x28 }));
                    ui.text_mid(left + 10.0, cy, name, 12.0, 500, white(0xEB), width - 36.0);
                    ui.glyph(left + width - 14.0, cy, '\u{E70D}', 10.0, white(0xC0));
                    ry += CHOICE_H;
                }
                Row::Choice(k, label, opts) => {
                    ui.text_mid(x + INSET, ry + CHOICE_H / 2.0, t(label), 13.0, 400, white(0xEB), 0.0);
                    let cur = self.value(k).round() as usize;
                    // segments shrink their padding to leave room for the label (five options: Glass tint)
                    let text_w: Vec<f32> = opts.iter().map(|o| ui.text_w(t(o), 12.0, 500)).collect();
                    let room = w - 2.0 * INSET - ui.text_w(t(label), 13.0, 400) - 16.0;
                    let pad = ((room - text_w.iter().sum::<f32>()) / opts.len() as f32).clamp(10.0, 22.0);
                    let seg_w: Vec<f32> = text_w.iter().map(|tw| tw + pad).collect();
                    let total: f32 = seg_w.iter().sum();
                    let (sx, sy, sh) = (x + w - INSET - total, ry + (CHOICE_H - 26.0) / 2.0, 26.0);
                    ui.fill(sx, sy, total, sh, 13.0, (8, 14, 29, 110));
                    let mut cx = sx;
                    for (j, o) in opts.iter().enumerate() {
                        let sw = seg_w[j];
                        let row = CHOICES.iter().position(|&key| key == k).unwrap() as u32;
                        let hov = ui.hit(ID_CHOICE + 10 * row + j as u32, cx, sy, sw, sh);
                        if j == cur {
                            ui.fill(cx + 2.0, sy + 2.0, sw - 4.0, sh - 4.0, 11., (40, 133, 245, 245));
                        } else if hov {
                            ui.fill(cx + 2.0, sy + 2.0, sw - 4.0, sh - 4.0, 11., white(0x24));
                        }
                        ui.text_mid(
                            cx + pad / 2.0,
                            sy + sh / 2.0,
                            t(o),
                            12.0,
                            500,
                            white(if j == cur { 0xFF } else { 0xB3 }),
                            0.0,
                        );
                        cx += sw;
                    }
                    ry += CHOICE_H;
                }
                Row::Swatches(k, label) => {
                    let cy = ry + CHOICE_H / 2.0;
                    ui.text_mid(x + INSET, cy, t(label), 13.0, 400, white(0xEB), 0.0);
                    let row = CHOICES.iter().position(|&key| key == k).unwrap() as u32;
                    let cur = self.value(k).round() as usize;
                    let custom = config::tint_rgb(&self.cfg.dock_tint_color).filter(|_| cur == TINT_CUSTOM);
                    const R: f32 = 9.0;
                    const STEP: f32 = 28.0;
                    let n = TINT_COLOR_NAMES.len();
                    let x0 = x + w - INSET - R - (n - 1) as f32 * STEP;
                    for j in 0..n {
                        let cx = x0 + j as f32 * STEP;
                        let hov = ui.hit(
                            ID_CHOICE + 10 * row + j as u32,
                            cx - R - 3.0,
                            cy - R - 3.0,
                            2.0 * R + 6.0,
                            2.0 * R + 6.0,
                        );
                        if hov || j == cur {
                            ui.circle(cx, cy, R + 3.0, white(if j == cur { 0xD0 } else { 0x40 }));
                        }
                        if j < config::TINT_COLORS.len() {
                            let (r, g, b) = config::TINT_COLORS[j].1;
                            ui.circle(cx, cy, R, (r, g, b, 255));
                        } else if let Some((r, g, b)) = custom {
                            ui.circle(cx, cy, R, (r, g, b, 255));
                        } else {
                            // the picker: a ring of the named colours around a plus
                            for (q, (_, (r, g, b))) in config::TINT_COLORS.iter().enumerate() {
                                let a = q as f32 / config::TINT_COLORS.len() as f32 * std::f32::consts::TAU;
                                ui.circle(cx + 4.5 * a.cos(), cy + 4.5 * a.sin(), 4.6, (*r, *g, *b, 255));
                            }
                            ui.glyph(cx, cy, '\u{E710}', 8.0, white(0xFF));
                        }
                        if j == cur {
                            ui.circle(cx, cy, 3.0, white(0xFF));
                        }
                    }
                    ry += CHOICE_H;
                }
                Row::Note(s) => {
                    let s = t(s);
                    let nh = note_h(ui, s, w);
                    ui.text_wrap(x + INSET, ry + 8.0, s, 11.5, 400, (203, 215, 237, 190), w - 2.0 * INSET);
                    ry += nh;
                }
            }
            if i + 1 < n && !matches!(rows[i + 1], Row::Note(_)) {
                ui.fill(x + INSET, ry - 0.35, w - 2.0 * INSET, 0.7, 0.0, white(22));
            }
        }
        ry
    }
}

pub(super) fn note_h(ui: &Ui, s: &str, w: f32) -> f32 {
    let lines = ui.wrapped_lines(s, 11.5, 400, w - 2.0 * INSET);
    lines.len() as f32 * ui.line_h(11.5, 400) + 16.0
}

pub(super) const KNOB: f32 = 9.0;

/// macOS settings slider: thin track, accent fill up to a white knob.
pub(crate) fn slider(ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, f: f32) {
    // the spot spans the track exactly, so the press fraction is the value
    ui.hit(id, x, y - 6.0, w, 2.0 * KNOB + 12.0);
    let cy = y + KNOB;
    ui.fill(x, cy - 2.0, w, 4.0, 2.0, white(0x33));
    let kx = x + w * f;
    ui.fill(x, cy - 2.0, (kx - x).max(4.0), 4.0, 2.0, (ACCENT.0, ACCENT.1, ACCENT.2, 255));
    let kx = kx.clamp(x + KNOB, x + w - KNOB);
    ui.circle(kx, cy + 1.0, KNOB, (0, 0, 0, 0x40));
    ui.circle(kx, cy, KNOB, white(255));
}

pub(crate) fn button(ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, text: &str, primary: bool) {
    let hov = ui.hit(id, x, y, w, 30.0);
    let fill = match (primary, hov) {
        (true, false) => (ACCENT.0, ACCENT.1, ACCENT.2, 255),
        (true, true) => (0x30, 0x98, 0xFF, 255),
        (false, false) => white(0x1C),
        (false, true) => white(0x2A),
    };
    ui.fill(x, y, w, 30.0, 8.0, fill);
    let tw = ui.text_w(text, 13.0, 500);
    ui.text_mid(x + (w - tw) / 2.0, y + 15.0, text, 13.0, 500, white(0xF2), 0.0);
}

/// A button for a step that cannot be undone, asking to be clicked again.
pub(crate) fn button_red(ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, text: &str) {
    let hov = ui.hit(id, x, y, w, 30.0);
    ui.fill(x, y, w, 30.0, 8.0, if hov { (0xFF, 0x4D, 0x45, 255) } else { (0xE5, 0x3E, 0x36, 255) });
    let tw = ui.text_w(text, 13.0, 500);
    ui.text_mid(x + (w - tw) / 2.0, y + 15.0, text, 13.0, 500, white(0xFF), 0.0);
}

/// Close, minimize, zoom: macOS window buttons at the left of the title row, their marks shown on hover.
pub(crate) fn traffic_lights(ui: &mut Ui, cy: f32) {
    const R: f32 = 6.0;
    const STEP: f32 = 20.0;
    let x0 = 2.0 + R;
    // one hover for the group, like macOS: all three marks show together
    let over: Vec<bool> = (0..3)
        .map(|i| ui.hit(ID_CLOSE + i, x0 + i as f32 * STEP - R - 2.0, cy - R - 3.0, 2.0 * R + 4.0, 2.0 * R + 6.0))
        .collect();
    let hov = over.iter().any(|&h| h);
    let colors = [(0xFF, 0x5F, 0x57, 255), (0xFE, 0xBC, 0x2E, 255), (0x28, 0xC8, 0x40, 255)];
    let mark = (0x4D, 0x00, 0x00, 0xCC);
    for (i, c) in colors.iter().enumerate() {
        let cx = x0 + i as f32 * STEP;
        ui.circle(cx, cy, R, *c);
        if !hov {
            continue;
        }
        let d = 2.6;
        match i {
            0 => {
                ui.line(cx - d, cy - d, cx + d, cy + d, 1.2, mark);
                ui.line(cx - d, cy + d, cx + d, cy - d, 1.2, mark);
            }
            1 => ui.line(cx - 3.2, cy, cx + 3.2, cy, 1.2, mark),
            _ => {
                ui.line(cx - 3.2, cy, cx + 3.2, cy, 1.2, mark);
                ui.line(cx, cy - 3.2, cx, cy + 3.2, 1.2, mark);
            }
        }
    }
}

// A small vector desktop, rendered only when the settings window redraws.
// The elements follow the current configuration without a screenshot cache.
pub(super) fn miniature(ui: &mut Ui, x: f32, y: f32, c: &Config, pane: usize) {
    let (w, h) = (139., 78.);
    ui.fill(x - 4., y - 2., w + 8., h + 8., 13., (4, 8, 22, 85));
    ui.fill(x - 3., y - 3., w + 6., h + 6., 12., white(62));
    if let Some(path) = crate::gfx::rrect(x, y, w, h, 10.) {
        ui.gradient(
            &path,
            (x, y),
            (x + w, y + h),
            &[(0., (41, 77, 172, 255)), (0.48, (110, 203, 255, 255)), (1., (243, 179, 229, 255))],
        );
    }
    for (i, colors) in [
        [(0., (62, 136, 249, 255)), (0.62, (74, 82, 219, 255)), (1., (157, 101, 250, 255))],
        [(0., (22, 52, 137, 255)), (0.6, (65, 103, 232, 255)), (1., (212, 123, 219, 255))],
        [(0., (15, 31, 99, 255)), (0.65, (29, 70, 171, 255)), (1., (129, 72, 192, 255))],
    ]
    .iter()
    .enumerate()
    {
        let d = i as f32;
        let mut b = tiny_skia::PathBuilder::new();
        b.move_to(x, y + 21. + d * 15.);
        b.cubic_to(x + 43., y + 64. + d * 4., x + 74., y + 8. + d * 32., x + w, y + 18. + d * 17.);
        b.line_to(x + w, y + h - 10.);
        b.quad_to(x + w, y + h, x + w - 10., y + h);
        b.line_to(x + 10., y + h);
        b.quad_to(x, y + h, x, y + h - 10.);
        b.close();
        if let Some(path) = b.finish() {
            ui.gradient(&path, (x, y), (x + w, y + h), colors);
        }
    }
    if c.menu_bar {
        ui.fill(x + 4., y + 4., 131., 8., 4., white(if pane == 1 { 215 } else { 118 }));
        for (dx, len) in [(8., 4.), (16., 16.), (36., 9.), (49., 10.), (115., 3.), (121., 9.)] {
            ui.fill(x + dx, y + 7., len, 2., 1., (16, 35, 83, 175));
        }
        if c.tray_icons {
            ui.circle(x + 104., y + 8., 1.4, (24, 45, 95, 205));
        }
        if c.ai_usage {
            ui.circle(x + 110., y + 8., 1.4, (37, 74, 198, 220));
        }
    }
    if c.desktop_widgets {
        for i in 0..2 {
            let dx = x + 94. + i as f32 * 20.;
            ui.fill(dx, y + 17., 18., 18., 5., (26, 38, 99, 117));
            ui.outline(dx, y + 17., 18., 18., 5., 0.65, white(112));
            if i == 0 {
                ui.circle(dx + 9., y + 26., 6., white(230));
                ui.line(dx + 9., y + 22., dx + 9., y + 26., 1., (24, 38, 70, 240));
                ui.line(dx + 9., y + 26., dx + 12., y + 28., 1., (24, 38, 70, 240));
            } else {
                ui.circle(dx + 9., y + 26., 4., (255, 210, 91, 255));
                ui.fill(dx + 3., y + 26., 10., 4., 2., white(224));
            }
        }
    }
    if c.stage_manager && c.stage_sidebar {
        for i in 0..2 {
            ui.fill(x + 5., y + 23. + i as f32 * 15., 17., 12., 2.5, (14, 26, 58, 201));
            ui.outline(x + 5., y + 23. + i as f32 * 15., 17., 12., 2.5, 0.5, white(154));
        }
    }
    if c.dock_hidden {
    } else if c.auto_hide {
        ui.fill(x + 53., y + 73., 33., 2., 1., white(182));
    } else {
        ui.fill(x + 23., y + 58., 93., 16., 7., white(103));
        ui.outline(x + 23., y + 58., 93., 16., 7., 0.8, white(162));
        for (i, (r, g, b)) in [
            (38, 150, 255),
            (255, 252, 250),
            (102, 87, 229),
            (255, 114, 104),
            (76, 209, 136),
            (254, 182, 63),
            (73, 124, 240),
        ]
        .into_iter()
        .enumerate()
        {
            let a = x + 28. + 12.2 * i as f32;
            ui.fill(a, y + 61., 10., 10., 3., (r, g, b, 255));
            ui.outline(a, y + 61., 10., 10., 3., 0.6, white(125));
            if i % 2 == 0 {
                ui.circle(a + 5., y + 66., 2.3, white(220));
            } else {
                ui.fill(a + 2., y + 64., 6., 2., 1., (23, 50, 126, 154));
            }
        }
    }
    ui.outline(x, y, w, h, 10., 0.8, white(88));
}

pub(super) fn action(ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, icon: char, title: &str, danger: bool) {
    let hot = ui.hit(id, x, y, w, 40.);
    ui.fill(x, y, w, 40., 14., white(if hot { 36 } else { 19 }));
    ui.outline(x, y, w, 40., 14., 0.8, white(25));
    let tint = if danger { (255, 146, 139, 255) } else { (146, 197, 255, 255) };
    ui.glyph(x + 21., y + 20., icon, 15., tint);
    ui.text_mid(x + 39., y + 20., t(title), 13., 500, if danger { tint } else { white(241) }, w - 65.);
    ui.glyph(x + w - 17., y + 20., '\u{E76C}', 10., white(137));
}

/// The Windows colour picker, opened on `start`; the picked colour, or None when cancelled.
pub(super) fn pick_colour(owner: HWND, start: (u8, u8, u8)) -> Option<(u8, u8, u8)> {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_ANYCOLOR, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
    thread_local! {
        // the picker's 16 custom colour slots, kept while MacDock runs
        static SLOTS: std::cell::RefCell<[COLORREF; 16]> = const { std::cell::RefCell::new([COLORREF(0xFFFFFF); 16]) };
    }
    let bgr = |(r, g, b): (u8, u8, u8)| COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16);
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        let mut cc = CHOOSECOLORW {
            lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: owner,
            rgbResult: bgr(start),
            lpCustColors: slots.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR,
            ..Default::default()
        };
        unsafe { ChooseColorW(&mut cc) }.as_bool().then(|| {
            let c = cc.rgbResult.0;
            ((c & 0xFF) as u8, (c >> 8 & 0xFF) as u8, (c >> 16 & 0xFF) as u8)
        })
    })
}

pub(super) fn popup_menu(
    owner: HWND,
    anchor: (i32, i32),
    options: &[&str],
    selected: usize,
    capped: bool,
) -> Option<usize> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, SetMenuInfo, TrackPopupMenu, MENUINFO, MF_CHECKED, MF_STRING,
        MIM_MAXHEIGHT, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    };
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (index, name) in options.iter().enumerate() {
            let label = crate::shell::wide(name);
            let flags = if index == selected { MF_STRING | MF_CHECKED } else { MF_STRING };
            if AppendMenuW(menu, flags, index + 1, PCWSTR(label.as_ptr())).is_err() {
                let _ = DestroyMenu(menu);
                return None;
            }
        }
        let mut flags = TPM_RETURNCMD | TPM_NONOTIFY;
        let mut y = anchor.1;
        if capped {
            let dpi = GetDpiForWindow(owner).max(96);
            let monitor = MonitorFromPoint(POINT { x: anchor.0, y }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let height = if GetMonitorInfoW(monitor, &mut mi).as_bool() {
                let (edge, height, upwards) = font_menu_layout(y, mi.rcWork.top, mi.rcWork.bottom, dpi);
                y = edge;
                if upwards {
                    flags |= TPM_BOTTOMALIGN;
                }
                height
            } else {
                280 * dpi / 96
            };
            let info = MENUINFO {
                cbSize: std::mem::size_of::<MENUINFO>() as u32,
                fMask: MIM_MAXHEIGHT,
                cyMax: height,
                ..Default::default()
            };
            if SetMenuInfo(menu, &info).is_err() {
                let _ = DestroyMenu(menu);
                return None;
            }
        }
        let choice = TrackPopupMenu(menu, flags, anchor.0, y, 0, owner, None).0;
        let _ = DestroyMenu(menu);
        (choice > 0).then(|| (choice - 1) as usize)
    }
}
