//! 输入框、候选行和命中区共用父面板的布局常量。

use super::documents::file_icon;
use super::pages::PAGES;
use super::{Hit, Spotlight, BAR, ID_FIELD, ID_ROW, LIST_TOP, PAD, ROW};
use crate::flyout::{white, Ui, ACCENT};
use crate::i18n::t;
use crate::launcher::catalog::want_icon;
use crate::launcher::{caret_visible, ease_out, RESULTS_IN_MS};

impl Spotlight {
    pub(super) fn draw_field(&mut self, ui: &mut Ui) {
        let cw = ui.w;
        let my = BAR / 2.0;
        // the magnifier
        let c = white(0xC8);
        ui.outline(2.0, my - 9.0, 14.0, 14.0, 7.0, 1.9, c);
        ui.line(13.6, my + 2.6, 18.5, my + 7.5, 2.1, c);
        ui.hit(ID_FIELD, 0.0, 0.0, cw, BAR);
        let tx = 30.0;
        let max = cw - tx - 8.0;
        let caret_on = caret_visible(self.blink.elapsed().as_millis());
        let caret = (ACCENT.0, ACCENT.1, ACCENT.2, 255);
        let input = crate::flyout::ime::inline(&self.query);
        let end = if input.is_empty() {
            ui.text_mid(tx, my, t("Spotlight Search"), 21.0, 400, white(0x8C), max);
            0.0
        } else {
            ui.text_mid(tx, my, &input, 21.0, 400, white(0xF5), max)
        };
        crate::flyout::ime::caret(ui, &self.query, tx, my, 21.0, end.min(max));
        if caret_on {
            ui.fill(tx + end.min(max) + if end > 0.0 { 1.0 } else { -1.5 }, my - 11.0, 1.6, 22.0, 0.0, caret);
        }
    }

    pub(super) fn draw_rows(&mut self, ui: &mut Ui) {
        let cw = ui.w;
        let n = self.rows();
        if n == 0 || self.h <= BAR + 1.0 {
            return;
        }
        let a = match self.changed {
            Some(c) => ease_out(c.elapsed().as_secs_f32() * 1000.0 / RESULTS_IN_MS),
            None => 1.0,
        };
        let view = self.h - BAR;
        let (hits, sel, q) = (self.hits.clone(), self.sel, self.query.trim().to_string());
        let (apps, recent, sum) = (&self.apps, &self.recent, self.sum.as_deref().unwrap_or(""));
        ui.layer(-PAD.0, BAR, cw + 2.0 * PAD.0, view, 1.0, 1.0, [0.0, 0.0, 0.0, 0.0], |ui| {
            ui.line(0.0, BAR + 0.5, cw, BAR + 0.5, 1.0, white(0x1F));
            let rise = (1.0 - a) * 6.0;
            for (r, hit) in hits.iter().enumerate() {
                let y = LIST_TOP + r as f32 * ROW + rise;
                let id = ID_ROW + r as u32;
                let hov = ui.hit(id, -8.0, y, cw + 16.0, ROW);
                let on = r == sel;
                if on {
                    ui.fill(
                        -8.0,
                        y + 1.0,
                        cw + 16.0,
                        ROW - 2.0,
                        11.0,
                        (ACCENT.0, ACCENT.1, ACCENT.2, (0xC8 as f32 * a) as u8),
                    );
                } else if hov {
                    ui.fill(-8.0, y + 1.0, cw + 16.0, ROW - 2.0, 11.0, white((0x1A as f32 * a) as u8));
                }
                let ty = y + ROW / 2.0;
                let fade = |c: u8| (c as f32 * a) as u8;
                // a square tile in place of an icon, with a symbol on it (settings, the sum)
                let tile = |ui: &mut Ui, g: char, bg: (u8, u8, u8, u8)| {
                    ui.fill(0.0, ty - 14.0, 28.0, 28.0, 7.0, (bg.0, bg.1, bg.2, fade(bg.3)));
                    ui.glyph(14.0, ty, g, 15.0, white(fade(0xF5)));
                };
                let (name, kind): (String, &str) = match *hit {
                    Hit::Calc => {
                        tile(ui, '\u{E8EF}', (0xFF, 0x9F, 0x0A, 0xFF));
                        (format!("= {sum}"), t("Calculator"))
                    }
                    Hit::App(ai) => {
                        let app = &apps[ai];
                        if app.icon.is_none() {
                            want_icon(&app.spec);
                        }
                        match &app.icon {
                            Some(img) => ui.image(img, 0.0, ty - 14.0, 28.0, 28.0),
                            None => ui.fill(2.0, ty - 12.0, 24.0, 24.0, 6.0, white(0x22)),
                        }
                        (app.display_name().to_owned(), t("Application"))
                    }
                    Hit::Setting(pi) => {
                        tile(ui, '\u{E713}', (0x8E, 0x8E, 0x93, 0xFF));
                        (t(PAGES[pi].name).to_string(), t("System Settings"))
                    }
                    Hit::File(fi) => {
                        let f = &recent[fi];
                        match file_icon(&f.link) {
                            Some(img) => ui.image(&img, 0.0, ty - 14.0, 28.0, 28.0),
                            None => ui.glyph(
                                14.0,
                                ty,
                                if f.folder { '\u{E8B7}' } else { '\u{E8A5}' },
                                18.0,
                                white(fade(0xE0)),
                            ),
                        }
                        let source = if f.folder {
                            t("Folder")
                        } else if f.link.to_ascii_lowercase().ends_with(".lnk") {
                            t("Document")
                        } else {
                            match std::path::Path::new(&f.link)
                                .parent()
                                .and_then(|p| p.file_name())
                                .and_then(|p| p.to_str())
                            {
                                Some("Desktop") => "桌面",
                                Some("Downloads") => "下载",
                                Some("Documents") => "文档",
                                _ => t("Document"),
                            }
                        };
                        (f.name.clone(), source)
                    }
                    Hit::Web => {
                        ui.glyph(14.0, ty, '\u{E774}', 17.0, white(fade(0xE0)));
                        (format!("{} \u{201C}{q}\u{201D}", t("Search the Web for")), "")
                    }
                };
                let kw = if kind.is_empty() { 0.0 } else { ui.text_w(kind, 12.0, 400) + 12.0 };
                ui.text_mid(
                    40.0,
                    ty,
                    &name,
                    14.5,
                    if on || *hit == Hit::Calc { 500 } else { 400 },
                    white(fade(0xF5)),
                    cw - 48.0 - kw,
                );
                if !kind.is_empty() {
                    ui.text_mid(cw - kw + 4.0, ty, kind, 12.0, 400, white(fade(if on { 0xE0 } else { 0x8C })), 0.0);
                }
            }
        });
    }
}
