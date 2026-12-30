//! 网格、命中区与搜索栏的绘制。

use super::{Launchpad, COLS, ID_APP, ID_DOT, ID_SEARCH, ID_SETTINGS, PER_PAGE, ROWS};
use crate::flyout::{white, Ui, ACCENT};
use crate::i18n::t;
use crate::launcher::catalog::want_icon;
use crate::launcher::{caret_visible, ease_out, RESULTS_IN_MS};

const SEARCH_W: f32 = 240.0;
const SEARCH_H: f32 = 30.0;

impl Launchpad {
    /// The grid on screen: left edge, top, cell size, icon size.
    fn grid(&self) -> (f32, f32, f32, f32, f32) {
        let (w, h) = self.screen;
        let gw = (w * 0.74).min(1240.0);
        let cell_w = gw / COLS as f32;
        let top = 96.0;
        let grid_h = (h - top - 96.0).max(300.0);
        let cell_h = grid_h / ROWS as f32;
        let icon = (cell_w * 0.5).min(cell_h * 0.62).clamp(48.0, 104.0);
        ((w - gw) / 2.0, top, cell_w, cell_h, icon)
    }

    /// One page of icons, shifted `dx` DIPs sideways; only the page shown gets clickable spots.
    fn draw_page(&self, ui: &mut Ui, page: usize, dx: f32, live: bool) {
        let (x0, top, cell_w, cell_h, icon) = self.grid();
        let start = page * PER_PAGE;
        for cell in 0..PER_PAGE {
            let Some(&ai) = self.shown.get(start + cell) else { break };
            let (r, c) = (cell / COLS, cell % COLS);
            let x = x0 + c as f32 * cell_w + dx;
            let y = top + r as f32 * cell_h;
            if x + cell_w < 0.0 || x > self.screen.0 {
                continue;
            }
            let ix = x + (cell_w - icon) / 2.0;
            let iy = y + (cell_h - icon - 26.0) / 2.0;
            let id = ID_APP + cell as u32;
            if live {
                ui.hit(id, ix - 10.0, iy - 6.0, icon + 20.0, icon + 34.0);
            }
            let selected = live && !self.query.is_empty() && start + cell == self.sel;
            if selected {
                ui.fill(ix - 10.0, iy - 8.0, icon + 20.0, icon + 20.0, 22.0, white(0x33));
            }
            let a = &self.apps[ai];
            if a.icon.is_none() {
                want_icon(&a.spec);
            }
            match &a.icon {
                Some(img) => ui.grid_icon(img, ix, iy, icon),
                None => ui.fill(ix + icon * 0.08, iy + icon * 0.08, icon * 0.84, icon * 0.84, icon * 0.22, white(0x1F)),
            }
            if live && ui.pressed == Some(id) {
                ui.fill(ix + icon * 0.06, iy + icon * 0.06, icon * 0.88, icon * 0.88, icon * 0.22, (0, 0, 0, 0x55));
            }
            let max = cell_w - 12.0;
            let tw = ui.text_w(a.display_name(), 12.5, 500).min(max);
            let (tx, ty) = (x + (cell_w - tw) / 2.0, iy + icon + 8.0);
            ui.text(tx, ty + 1.0, a.display_name(), 12.5, 500, (0, 0, 0, 0x70), max); // shadow keeps it readable on bright wallpapers
            ui.text(tx, ty, a.display_name(), 12.5, 500, white(0xF2), max);
        }
    }

    pub(super) fn draw_panel(&mut self, ui: &mut Ui) -> f32 {
        let (w, h) = self.screen;
        // search field, small and centred at the top
        let sx = (w - SEARCH_W) / 2.0;
        let sy = 34.0;
        let hov = ui.hit(ID_SEARCH, sx, sy, SEARCH_W, SEARCH_H);
        // empty and idle, the glass and the label sit in the middle; focused, the label slides to the left edge
        // where the typing starts and the field brightens
        let f = ease_out(self.focus_t);
        let lit = if hov && !self.focus { 0x0E } else { 0 };
        ui.fill(sx, sy, SEARCH_W, SEARCH_H, SEARCH_H / 2.0, white(0x2E + (0x14 as f32 * f) as u8 + lit));
        ui.outline(sx, sy, SEARCH_W, SEARCH_H, SEARCH_H / 2.0, 1.0, white(0x2E + (0x30 as f32 * f) as u8 + lit));
        let my = sy + SEARCH_H / 2.0;
        let caret_on = self.focus && caret_visible(self.blink.elapsed().as_millis());
        let caret = (ACCENT.0, ACCENT.1, ACCENT.2, 255);
        let input = crate::flyout::ime::inline(&self.query);
        if input.is_empty() {
            let label = t("Search");
            let lw = ui.text_w(label, 13.0, 400);
            let (centre, left) = ((w - lw - 20.0) / 2.0, sx + 10.0);
            let gx = centre + (left - centre) * f;
            let a = (0xB3 as f32 - 0x33 as f32 * f) as u8;
            ui.glyph(gx + 6.0, my, '\u{E721}', 11.5, white(0xB3));
            ui.text_mid(gx + 20.0, my, label, 13.0, 400, white(a), 0.0);
            crate::flyout::ime::caret(ui, &self.query, gx + 20., my, 13.0, 0.);
            if caret_on {
                ui.fill(gx + 19.0, my - 7.5, 1.5, 15.0, 0.0, caret);
            }
        } else {
            ui.glyph(sx + 16.0, my, '\u{E721}', 11.5, white(0xB3));
            let tx = sx + 30.0;
            let end = ui.text_mid(tx, my, &input, 13.0, 400, white(0xF2), SEARCH_W - 44.0);
            crate::flyout::ime::caret(ui, &self.query, tx, my, 13.0, end.min(SEARCH_W - 44.));
            if caret_on {
                ui.fill(tx + end.min(SEARCH_W - 44.0) + 1.0, my - 7.5, 1.5, 15.0, 0.0, caret);
            }
        }

        // Settings button in top right
        let btn_sz = 30.0;
        let btn_x = (w - 48.0).max(sx + SEARCH_W + 20.0);
        let btn_y = sy + (SEARCH_H - btn_sz) / 2.0;
        let hov_set = ui.hit(ID_SETTINGS, btn_x, btn_y, btn_sz, btn_sz);
        let bg_set = white(if ui.pressed == Some(ID_SETTINGS) {
            0x44
        } else if hov_set {
            0x2D
        } else {
            0x1A
        });
        ui.fill(btn_x, btn_y, btn_sz, btn_sz, btn_sz / 2.0, bg_set);
        ui.outline(btn_x, btn_y, btn_sz, btn_sz, btn_sz / 2.0, 1.0, white(if hov_set { 0x3F } else { 0x24 }));
        ui.glyph(
            btn_x + btn_sz / 2.0,
            btn_y + btn_sz / 2.0,
            '\u{E713}',
            13.0,
            white(if hov_set { 0xFF } else { 0xD0 }),
        );

        let (_, top, _, cell_h, _) = self.grid();
        let grid_h = cell_h * ROWS as f32;
        if self.shown.is_empty() {
            let msg = t(if self.apps.is_empty() { "Loading apps…" } else { "No Results" });
            let mw = ui.text_w(msg, 20.0, 500);
            ui.text_mid((w - mw) / 2.0, top + grid_h / 2.0, msg, 20.0, 500, white(0xB3), 0.0);
        }
        // every page within reach of `pos`, side by side; only the settled one takes clicks
        let pages_n = self.pages();
        let settled = self.swipe.is_none() && (self.pos - self.page as f32).abs() < 0.02;
        let first = self.pos.floor().max(0.0) as usize;
        let fresh = self.changed.map(|c| ease_out(c.elapsed().as_secs_f32() * 1000.0 / RESULTS_IN_MS));
        if let Some(e) = fresh {
            // new results: the grid fades in and settles from a touch smaller
            ui.layer(0.0, top - 12.0, w, grid_h + 24.0, 0.25 + 0.75 * e, 0.97 + 0.03 * e, [0.0; 4], |ui| {
                self.draw_page(ui, self.page, 0.0, true);
            });
        } else {
            for p in first..(first + 2).min(pages_n) {
                let dx = (p as f32 - self.pos) * w;
                if dx.abs() < w {
                    self.draw_page(ui, p, dx, settled && p == self.page);
                }
            }
        }

        // page dots
        let pages = self.pages();
        let dy = top + grid_h + 30.0;
        if pages > 1 {
            let gap = 18.0;
            let x0 = (w - gap * (pages - 1) as f32) / 2.0;
            for p in 0..pages {
                let cx = x0 + gap * p as f32;
                let hov = ui.hit(ID_DOT + p as u32, cx - 8.0, dy - 8.0, 16.0, 16.0);
                let a = if p == self.page {
                    0xF2
                } else if hov {
                    0x99
                } else {
                    0x59
                };
                ui.circle(cx, dy, 4.0, white(a));
            }
        }
        h
    }
}
