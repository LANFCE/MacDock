//! 应用列表的搜索框、分类标签和图标网格。交互状态仍由面板持有。
use super::{Apps, Ui, CATS, CELL_H, DIVIDER_H, GRID_Y, ID_APP, ID_CHIP, ID_MORE, ID_SEARCH, RESULTS_IN_MS};
use crate::flyout::ACCENT;
use crate::i18n::t;
use crate::launcher::{caret_visible, ease_out};

const LABEL_SIZE: f32 = 14.0;
const CHIP_SIZE: f32 = 13.0;

const CHIP_Y: f32 = 40.0;
const CHIP_H: f32 = 28.0;
const ICON: f32 = 46.0;

impl Apps {
    fn title(&self) -> &str {
        if self.naming.is_some() {
            return "输入文件夹名称，按 Enter 保存";
        }
        match self.cat {
            Some(c) => self.group_label(c),
            None => {
                if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
                    "搜索应用或文件夹"
                } else {
                    t("Applications")
                }
            }
        }
    }

    pub(super) fn draw_header(&mut self, ui: &mut Ui) {
        let cw = ui.w;
        let my = 14.0;
        let c = self.ink(196);
        let field = (cw - 84.).clamp(64., 458.);
        let start = (cw - field) * 0.5;
        let (fx, fw) = (start + 30., field - 32.);
        let hov = ui.hit(ID_SEARCH, 0., -3., cw - 38., 34.);
        ui.inset(start, -3., field, 34., !self.dark, hov || self.focus);
        if self.focus {
            ui.outline(start, -3., field, 34., 16.5, 1., (65, 153, 255, 135));
        }
        ui.outline(start + 12., my - 7., 12., 12., 5.25, 1.6, c);
        ui.line(start + 22., my + 3., start + 26., my + 7., 1.8, c);
        let caret_on = self.focus && caret_visible(self.blink.elapsed().as_millis());
        let caret = (ACCENT.0, ACCENT.1, ACCENT.2, 255);
        let tx = fx + 6.0;
        let max = fw - 14.0;
        let input = crate::flyout::ime::inline(&self.query);
        if input.is_empty() {
            // a category picked shows its name; the placeholder dims a little once it has the typing
            let a = if self.cat.is_some() { 0xF2 } else { (0xF2 as f32 - 0x40 as f32 * ease_out(self.focus_t)) as u8 };
            ui.smooth_label_mid(tx, my, self.title(), 17.0, self.ink(a), Some(max));
            crate::flyout::ime::caret(ui, &self.query, tx, my, 17.0, 0.);
            if caret_on {
                ui.fill(tx - 1.5, my - 9.0, 1.5, 18.0, 0.0, caret);
            }
        } else {
            let end = ui.smooth_label_mid(tx, my, &input, 17.0, self.ink(0xF5), Some(max));
            crate::flyout::ime::caret(ui, &self.query, tx, my, 17.0, end.min(max));
            if caret_on {
                ui.fill(tx + end.min(max) + 1.0, my - 9.0, 1.5, 18.0, 0.0, caret);
            }
        }
        // "…": MacDock's settings (where the classic full-screen Launchpad can be picked)
        let mx = cw - 32.;
        let hot = ui.hit(ID_MORE, mx, -2., 32., 32.);
        ui.inset(mx, -2., 32., 32., !self.dark, hot);
        for k in 0..3 {
            ui.circle(mx + 10.5 + 5.5 * k as f32, my, 1.45, self.ink(220));
        }
    }

    pub(super) fn draw_chips(&mut self, ui: &mut Ui) {
        let cw = ui.w;
        let widths: Vec<f32> = self
            .cats
            .iter()
            .map(|&c| ui.smooth_label_width(self.group_label(c), CHIP_SIZE) + if c >= CATS.len() { 36. } else { 16. })
            .collect();
        let gap = 6.0;
        let total: f32 = widths.iter().sum::<f32>() + gap * (widths.len().saturating_sub(1)) as f32;
        self.chip_max = (total - cw).max(0.0);
        self.chip_scroll = self.chip_scroll.clamp(0.0, self.chip_max);
        let fade = [
            0.0,
            0.0,
            if self.chip_scroll > 1.0 { 16.0 } else { 0.0 },
            if self.chip_scroll < self.chip_max - 1.0 { 16.0 } else { 0.0 },
        ];
        let (cats, sel, scroll) = (self.cats.clone(), self.cat, self.chip_scroll);
        // when they fit, spread them across the width like macOS does
        let extra =
            if self.chip_max <= 0.0 && widths.len() > 1 { (cw - total) / (widths.len() - 1) as f32 } else { 0.0 };
        let mut over = false;
        ui.layer(0.0, CHIP_Y - 2.0, cw, CHIP_H + 4.0, 1.0, 1.0, fade, |ui| {
            let mut x = -scroll;
            for (k, &c) in cats.iter().enumerate() {
                let w = widths[k];
                let id = ID_CHIP + c as u32;
                let hov = ui.hit(id, x, CHIP_Y, w, CHIP_H);
                over |= hov;
                let on = sel == Some(c);
                let pressed = ui.pressed == Some(id);
                if on {
                    ui.fill(x, CHIP_Y, w, CHIP_H, CHIP_H * 0.5, crate::flyout::ACCENT4);
                } else if pressed || hov {
                    ui.inset(x, CHIP_Y, w, CHIP_H, !self.dark, pressed);
                }
                if c >= CATS.len() {
                    ui.fill(x + 8., CHIP_Y + 8., 8., 4., 1.5, (64, 175, 255, 255));
                    ui.fill(x + 8., CHIP_Y + 10., 15., 10., 2., (64, 175, 255, 255));
                }
                ui.smooth_label_mid(
                    x + if c >= CATS.len() { 28. } else { 8. },
                    CHIP_Y + CHIP_H / 2.,
                    self.group_label(c),
                    CHIP_SIZE,
                    if on { (255, 255, 255, 255) } else { self.ink(225) },
                    None,
                );
                x += w + gap + extra;
            }
        });
        self.over_chips = over;
    }

    fn draw_cell(&self, ui: &mut Ui, i: usize, x: f32, y: f32, cell_w: f32) {
        let Some(ai) = self.app_of(i) else { return };
        let a = &self.apps[ai];
        if a.icon.is_none() {
            crate::launcher::catalog::want_icon(&a.spec);
        }
        let id = ID_APP + i as u32;
        let ix = x + (cell_w - ICON) / 2.0;
        let iy = y + 4.0;
        let target_hover = ui.hit(id, x + 4.0, y, cell_w - 8.0, CELL_H - 4.0);
        if self.kb && i == self.sel || ui.pressed.is_some_and(|v| v >= ID_APP && v != id) && target_hover {
            ui.inset(x + 4., y - 1., cell_w - 8., CELL_H - 2., !self.dark, true);
            ui.outline(x + 4., y - 1., cell_w - 8., CELL_H - 2., 18., 1.4, (65, 153, 255, 205));
        }
        match &a.icon {
            Some(img) => {
                let grow = if ui.pressed == Some(id) {
                    0.
                } else if target_hover || self.kb && i == self.sel {
                    5.
                } else {
                    3.
                };
                ui.image(img, ix - grow, iy - grow, ICON + 2. * grow, ICON + 2. * grow);
            }
            None => ui.fill(ix + ICON * 0.08, iy + ICON * 0.08, ICON * 0.84, ICON * 0.84, ICON * 0.22, self.ink(0x1F)),
        }
        if ui.pressed == Some(id) {
            ui.fill(ix + ICON * 0.06, iy + ICON * 0.06, ICON * 0.88, ICON * 0.88, ICON * 0.22, (0, 0, 0, 0x55));
        }
        ui.app_label(x + cell_w / 2.0, iy + ICON + 7.0, a.display_name(), LABEL_SIZE, self.ink(0xF0), cell_w - 8.0);
    }

    pub(super) fn draw_grid(&mut self, ui: &mut Ui) {
        let cw = ui.w;
        let cell_w = cw / self.cols as f32;
        let view = self.height - GRID_Y;
        if self.recent.is_empty() && self.shown.is_empty() {
            let msg = t(if self.apps.is_empty() { "Loading apps…" } else { "No Results" });
            let mw = ui.text_w(msg, 15.0, 500);
            ui.text_mid((cw - mw) / 2.0, GRID_Y + view / 2.0 - 10.0, msg, 15.0, 500, self.ink(0x99), 0.0);
            return;
        }
        let e = self.changed.map_or(1.0, |c| ease_out(c.elapsed().as_secs_f32() * 1000.0 / RESULTS_IN_MS));
        let scroll = self.scroll;
        let fade = [if scroll > 1.0 { 14.0 } else { 0.0 }, 18.0, 0.0, 0.0];
        let n = self.recent.len() + self.shown.len();
        let this = &*self;
        // a few DIPs of room either side so the selection's corners aren't cut
        ui.layer(-6.0, GRID_Y, cw + 12.0, view + 6.0, 0.12 + 0.88 * e, 0.91 + 0.09 * e, fade, |ui| {
            let base = GRID_Y - scroll;
            if !this.recent.is_empty() {
                let dy = base + 4.0 + CELL_H + DIVIDER_H / 2.0 - 2.0;
                if dy > GRID_Y - 2.0 && dy < GRID_Y + view {
                    ui.line(0.0, dy, cw, dy, 1.0, self.ink(0x1F));
                }
            }
            // only the rows in view
            for i in 0..n {
                let (x, y) = this.cell_xy(i, cw);
                let y = base + y + (1. - e) * (6. + (i / this.cols).min(5) as f32 * 3.);
                if y + CELL_H < GRID_Y - 2.0 {
                    continue;
                }
                if y > GRID_Y + view {
                    if i >= this.recent.len() {
                        break;
                    }
                    continue;
                }
                this.draw_cell(ui, i, x, y, cell_w);
            }
        });
        // a slim scroll bar while there is more than fits
        if self.max_scroll > 0.0 && (self.touch.is_some() || (self.scroll - self.target).abs() > 0.5) {
            let frac = view / (view + self.max_scroll);
            let bh = (view * frac).max(28.0);
            let by = GRID_Y + (view - bh) * (self.scroll / self.max_scroll).clamp(0.0, 1.0);
            ui.fill(cw + 6.0, by, 4.0, bh, 2.0, self.ink(0x55));
        }
    }
}
