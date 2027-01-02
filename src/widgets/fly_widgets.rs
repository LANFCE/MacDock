//! Edit Widgets: a window panel to add, remove, order and size the desktop widgets, give each a colour and
//! its options (a countdown's label and date, the weather's city), and set the grid's columns, scale, glass
//! and corner. Every change is saved and shown on the desktop at once (the scale when the slider is let go,
//! text when Enter is pressed or the field is left).

use crate::fly_settings::{button, button_red, slider, traffic_lights};
use crate::flyout::{white, Cmd, Content, Ui, ACCENT};
use crate::i18n::t;
use crate::widget_cfg::{
    self, Size, Tile, WidgetCfg, ACCENTS, GLASSES, GLASS_NAMES, KINDS, MAX_TILES, POSITIONS, SCALE,
};
use crate::widget_data;

const W: f32 = 660.0;
const COL_GAP: f32 = 22.0;
const TITLE_H: f32 = 22.0;
const GROUP_R: f32 = 10.0;
const INSET: f32 = 12.0;
const ROW_H: f32 = 36.0;

const ID_TILE: u32 = 1000; // + 10 * tile + part (0 row, 1..=5 size, 6 up, 7 down, 8 remove)
const ID_SWATCH: u32 = 1400;
const ID_FIELD: u32 = 1420;
const ID_ADD: u32 = 1500;
const ID_GALLERY: u32 = 1515;
const ID_COLS: u32 = 1600; // + columns
const ID_SCALE: u32 = 1610;
const ID_GLASS: u32 = 1620;
const ID_GLASS_OPACITY: u32 = 1628;
const ID_POS: u32 = 1630;
const ID_RESET: u32 = 1700;
const ID_DONE: u32 = 1701;
const ID_NOTEPAD: u32 = 1702;
const ID_EDIT_NOTE: u32 = 1703;
const ID_STOCK_QUERY: u32 = 1720;
const ID_STOCK_SEARCH: u32 = 1721;
const ID_STOCK_SAT: u32 = 1722;
const ID_LYRIC_SIZE: u32 = 1723;
const ID_STOCK_ADD: u32 = 1730; // + 0..5
const ID_STOCK_ITEM: u32 = 1750; // + 4 * idx + (0 up, 1 down, 2 del)
const ID_CLOSE: u32 = 110; // the traffic lights, as in Settings
const ID_MIN: u32 = 111;
const ID_ZOOM: u32 = 112;

pub struct EditWidgets {
    cfg: WidgetCfg,
    baseline: widget_cfg::EditBaseline,
    sel: Option<usize>,
    /// the field being typed in (0: label or city, 1: date) and its text so far
    edit: Option<(u8, String)>,
    /// the scale while its slider is held
    scale_drag: Option<f32>,
    glass_opacity_drag: Option<u8>,
    stock_sat_drag: Option<u8>,
    lyric_size_drag: Option<u8>,
    /// the corner was picked here (else a drag on the desktop owns it)
    pos_changed: bool,
    confirm_reset: bool,
    gallery: bool,
    previews: Vec<Option<tiny_skia::Pixmap>>,
    /// [`widget_cfg::saves`] when `cfg` was last read or written here
    seen: u32,
    stock_query: String,
    stock_focus: bool,
    stock_hits: Vec<widget_data::SearchHit>,
    stock_searched: bool,
    stock_items: Vec<(String, String, String)>,
}

impl EditWidgets {
    pub fn new(sel: usize) -> EditWidgets {
        let (cfg, baseline) = widget_cfg::EditBaseline::load();
        let sel = (sel < cfg.tiles.len()).then_some(sel);
        EditWidgets {
            gallery: sel.is_none(),
            previews: Vec::new(),
            cfg,
            baseline,
            sel,
            edit: None,
            scale_drag: None,
            glass_opacity_drag: None,
            stock_sat_drag: None,
            lyric_size_drag: None,
            pos_changed: false,
            confirm_reset: false,
            seen: widget_cfg::saves(),
            stock_query: String::new(),
            stock_focus: false,
            stock_hits: Vec::new(),
            stock_searched: false,
            stock_items: widget_data::watchlist_entries(),
        }
    }

    /// Take the layout from disk if something else saved it since (a widget removed, resized or moved from its
    /// right-click menu while this window is open), so a change here doesn't write the old list back.
    fn sync(&mut self) {
        if self.seen == widget_cfg::saves() {
            return;
        }
        self.seen = widget_cfg::saves();
        let (disk, baseline) = widget_cfg::EditBaseline::load();
        self.baseline = baseline;
        if disk.tiles != self.cfg.tiles {
            self.edit = None;
            self.sel = self.sel.filter(|&i| i < disk.tiles.len() && self.cfg.tiles.get(i) == disk.tiles.get(i));
        }
        self.cfg = disk;
    }

    /// 只有确认仍在编辑原布局且写入成功，才通知桌面重载。
    fn apply(&mut self) {
        if self.baseline.save(&mut self.cfg, self.pos_changed) {
            self.pos_changed = false;
            self.seen = widget_cfg::saves();
            crate::widgets::reload();
        }
    }

    /// Put a field's text into the tile; returns whether anything changed.
    fn commit(&mut self) -> bool {
        let (Some((f, text)), Some(i)) = (self.edit.take(), self.sel) else { return false };
        let Some(tile) = self.cfg.tiles.get_mut(i) else { return false };
        let text = text.trim().to_string();
        let slot = if f == 0 { &mut tile.text } else { &mut tile.date };
        if *slot == text {
            return false;
        }
        *slot = text;
        true
    }

    fn fields(kind: &str) -> &'static [(&'static str, &'static str)] {
        match kind {
            "countdown" => &[("Label", "Christmas"), ("Date", "MM-DD or YYYY-MM-DD")],
            "weather" => &[("City", "e.g. Jakarta")],
            _ => &[],
        }
    }

    fn header(ui: &mut Ui, x: f32, y: f32, s: &str) -> f32 {
        ui.text(x + 4.0, y, t(s), 12.0, 600, white(0x99), 0.0);
        y + 22.0
    }

    /// A row of equal segments across w; cur is the lit one.
    fn segments(ui: &mut Ui, id0: u32, x: f32, y: f32, w: f32, opts: &[&str], cur: Option<usize>) {
        let h = 26.0;
        ui.fill(x, y, w, h, 7.0, white(0x1A));
        let sw = w / opts.len() as f32;
        for (j, o) in opts.iter().enumerate() {
            let sx = x + sw * j as f32;
            let hov = ui.hit(id0 + j as u32, sx, y, sw, h);
            if cur == Some(j) {
                ui.fill(sx + 2.0, y + 2.0, sw - 4.0, h - 4.0, 5.5, white(0x5C));
            } else if hov {
                ui.fill(sx + 2.0, y + 2.0, sw - 4.0, h - 4.0, 5.5, white(0x24));
            }
            let o = t(o);
            let tw = ui.text_w(o, 12.0, 500).min(sw - 8.0);
            ui.text_mid(
                sx + (sw - tw) / 2.0,
                y + h / 2.0,
                o,
                12.0,
                500,
                white(if cur == Some(j) { 0xFF } else { 0xB3 }),
                sw - 8.0,
            );
        }
    }

    fn field(&self, ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, value: &str, hint: &str, focused: bool) {
        let h = 28.0;
        ui.hit(id, x, y, w, h);
        ui.fill(x, y, w, h, 7.0, white(if focused { 0x22 } else { 0x14 }));
        if focused {
            ui.outline(x - 1.0, y - 1.0, w + 2.0, h + 2.0, 8.0, 2.0, (ACCENT.0, ACCENT.1, ACCENT.2, 0xD0));
        }
        let tx = x + 9.0;
        if value.is_empty() {
            ui.text_mid(tx, y + h / 2.0, t(hint), 13.0, 400, white(0x55), w - 18.0);
        }
        let vw =
            if value.is_empty() { 0.0 } else { ui.text_mid(tx, y + h / 2.0, value, 13.0, 400, white(0xF0), w - 18.0) };
        if focused {
            let cx = (tx + vw + 1.0).min(x + w - 8.0);
            ui.line(cx, y + 7.0, cx, y + h - 7.0, 1.5, white(0xE0));
        }
    }

    fn draw_list(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
        let mut y = Self::header(ui, x, y, "Widgets");
        let n = self.cfg.tiles.len();
        let h = (n.max(1) as f32) * ROW_H;
        ui.fill(x, y, w, h, GROUP_R, white(0x0F));
        if n == 0 {
            ui.text_mid(
                x + INSET,
                y + ROW_H / 2.0,
                t("No widgets yet. Add one below."),
                13.0,
                400,
                white(0x80),
                w - 2.0 * INSET,
            );
            return y + h;
        }
        for i in 0..n {
            let tile = self.cfg.tiles[i].clone();
            let ry = y + i as f32 * ROW_H;
            let id = ID_TILE + 10 * i as u32;
            let hov = ui.hit(id, x, ry, w, ROW_H);
            if self.sel == Some(i) {
                ui.fill(x + 3.0, ry + 3.0, w - 6.0, ROW_H - 6.0, 7.0, (ACCENT.0, ACCENT.1, ACCENT.2, 0x55));
            } else if hov {
                ui.fill(x + 3.0, ry + 3.0, w - 6.0, ROW_H - 6.0, 7.0, white(0x12));
            }
            let c = tile.color();
            ui.circle(x + INSET + 5.0, ry + ROW_H / 2.0, 5.0, (c.0, c.1, c.2, 255));
            // right to left: remove, down, up, then the 5 size chips (小/宽/大/竖/长)
            let mut bx = x + w - 6.0;
            for (part, g, on) in [(8u32, '\u{E711}', true), (7, '\u{E70D}', i + 1 < n), (6, '\u{E70E}', i > 0)] {
                bx -= 22.0;
                let over = on && ui.hit(id + part, bx, ry + 6.0, 22.0, ROW_H - 12.0);
                if over {
                    ui.fill(bx + 1.0, ry + 7.0, 20.0, ROW_H - 14.0, 5.0, white(0x22));
                }
                ui.glyph(
                    bx + 11.0,
                    ry + ROW_H / 2.0,
                    g,
                    10.0,
                    white(if !on {
                        0x30
                    } else if part == 8 && over {
                        0xFF
                    } else {
                        0xA8
                    }),
                );
            }
            bx -= 4.0;
            for (k, sz) in Size::ALL.iter().enumerate().rev() {
                let cw = 19.0;
                bx -= cw + 2.0;
                let over = ui.hit(id + 1 + k as u32, bx, ry + 7.0, cw, ROW_H - 14.0);
                let lit = tile.size == *sz;
                ui.fill(
                    bx,
                    ry + 7.0,
                    cw,
                    ROW_H - 14.0,
                    5.0,
                    if lit {
                        white(0x5C)
                    } else if over {
                        white(0x26)
                    } else {
                        white(0x14)
                    },
                );
                let label = t(sz.name());
                let l = &label[..label.chars().next().unwrap().len_utf8()];
                let lw = ui.text_w(l, 11.0, 600);
                ui.text_mid(
                    bx + (cw - lw) / 2.0,
                    ry + ROW_H / 2.0,
                    l,
                    11.0,
                    600,
                    white(if lit { 0xFF } else { 0xA0 }),
                    0.0,
                );
            }
            let name = t(widget_cfg::kind_name(&tile.kind));
            let sub = match tile.kind.as_str() {
                "countdown" if !tile.text.trim().is_empty() => tile.text.trim().to_string(),
                "weather" if !tile.text.trim().is_empty() => tile.text.trim().to_string(),
                "stocks" if !tile.text.trim().is_empty() => tile.text.trim().to_string(),
                _ => String::new(),
            };
            let nx = x + INSET + 18.0;
            let max = bx - nx - 8.0;
            let nw = ui.text_mid(nx, ry + ROW_H / 2.0, name, 13.0, 500, white(0xEB), max);
            if !sub.is_empty() && max - nw > 30.0 {
                ui.text_mid(nx + nw + 6.0, ry + ROW_H / 2.0, &sub, 12.0, 400, white(0x80), max - nw - 6.0);
            }
            if i + 1 < n {
                ui.fill(x + INSET, ry + ROW_H - 0.5, w - 2.0 * INSET, 1.0, 0.0, white(0x14));
            }
        }
        y += h;
        y
    }

    fn gallery(&mut self, ui: &mut Ui, y: f32) -> f32 {
        if self.previews.is_empty() {
            self.previews = KINDS.iter().map(|(kind, _, _)| crate::widgets::preview(kind)).collect();
        }
        let full = self.cfg.tiles.len() >= MAX_TILES;
        let columns = KINDS.len().div_ceil(3);
        let cell = ui.w / columns as f32;
        let side = (cell - 32.).min(118.);
        let pitch = side + 38.;
        for (k, (_, name, _)) in KINDS.iter().enumerate() {
            let x = (k % columns) as f32 * cell;
            let top = y + (k / columns) as f32 * pitch;
            let left = x + (cell - side) / 2.;
            let hover = !full && ui.hit(ID_ADD + k as u32, x + 2., top, cell - 4., pitch - 3.);
            if hover {
                ui.fill(x + 2., top, cell - 4., pitch - 3., 18., white(0x18));
            }
            if let Some(image) = &self.previews[k] {
                ui.image(image, left, top + 7., side, side);
            }
            if !full {
                let (cx, cy) = (left + side - 6., top + 14.);
                ui.circle(cx, cy, 10., if hover { (ACCENT.0, ACCENT.1, ACCENT.2, 255) } else { (55, 62, 78, 245) });
                ui.fill(cx - 5., cy - 0.8, 10., 1.6, 0.8, white(255));
                ui.fill(cx - 0.8, cy - 5., 1.6, 10., 0.8, white(255));
            }
            let label = t(name);
            let tw = ui.text_w(label, 12., 500).min(cell - 10.);
            ui.text_mid(x + (cell - tw) / 2., top + side + 21., label, 12., 500, white(0xF2), cell - 10.);
        }
        let bottom = y + pitch * KINDS.len().div_ceil(columns) as f32 + 6.;
        button(ui, ID_GALLERY, 0., bottom, 140., t("Edit Widgets"), false);
        button(ui, ID_DONE, ui.w - 110., bottom, 110., t("Done"), true);
        bottom + 30.
    }

    fn draw_selected(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
        let Some(i) = self.sel.filter(|&i| i < self.cfg.tiles.len()) else {
            let y = Self::header(ui, x, y, "Widget");
            ui.fill(x, y, w, 58.0, GROUP_R, white(0x0F));
            ui.text_wrap(
                x + INSET,
                y + 12.0,
                t("Pick a widget on the left to set its colour and options."),
                12.5,
                400,
                white(0x80),
                w - 2.0 * INSET,
            );
            return y + 58.0;
        };
        let tile = self.cfg.tiles[i].clone();
        let mut y = Self::header(ui, x, y, widget_cfg::kind_name(&tile.kind));
        let fields = Self::fields(&tile.kind);
        let notes = matches!(tile.kind.as_str(), "notes" | "tasks");
        let is_stocks = tile.kind == "stocks";
        let is_media = tile.kind == "now_playing";
        let hits_n = if is_stocks && self.stock_searched { self.stock_hits.len().min(4).max(1) } else { 0 };
        let list_n = if is_stocks { self.stock_items.len().min(12) } else { 0 };
        let stocks_h = if is_stocks {
            42.0 + if hits_n > 0 { 8.0 + hits_n as f32 * 28.0 } else { 0.0 } + 24.0 + list_n.max(1) as f32 * 26.0 + 10.0
        } else {
            0.0
        };
        let top_h = if is_stocks { 66.0 } else { 64.0 };
        let mut h = top_h
            + if is_media { 54.0 } else { 0.0 }
            + fields.len() as f32 * 58.0
            + if notes { 46.0 } else { 0.0 }
            + stocks_h;
        if tile.kind == "notes" {
            h += 38.0;
        }
        if tile.kind == "countdown" {
            h += 40.0;
        }
        ui.fill(x, y, w, h, GROUP_R, white(0x0F));
        let (cur_lyric_size, _, cur_stock_sat) = crate::widgets::current_appearance();
        let mut fy = if is_stocks {
            let sat = self.stock_sat_drag.unwrap_or(cur_stock_sat).clamp(20, 100);
            let val = format!("{sat}%");
            let vw = ui.text_w(&val, 12.0, 400);
            ui.text(x + INSET, y + 10.0, t("Stock color saturation"), 12.0, 500, white(0xB0), 0.0);
            ui.text(x + w - INSET - vw, y + 10.0, &val, 12.0, 400, white(0x8C), 0.0);
            slider(ui, ID_STOCK_SAT, x + INSET, y + 34.0, w - 2.0 * INSET, (sat as f32 - 20.0) / 80.0);
            y + 66.0
        } else {
            ui.text(x + INSET, y + 10.0, t("Colour"), 12.0, 500, white(0xB0), 0.0);
            let step = ((w - 2.0 * INSET) / ACCENTS.len() as f32).min(26.0);
            for (j, _) in ACCENTS.iter().enumerate() {
                let c = if j == 0 { widget_cfg::default_accent(&tile.kind) } else { ACCENTS[j] };
                let (cx, cy) = (x + INSET + step * (j as f32 + 0.5), y + 42.0);
                ui.hit(ID_SWATCH + j as u32, cx - step / 2.0, cy - 12.0, step, 24.0);
                if tile.accent as usize == j {
                    ui.circle(cx, cy, 10.5, white(0xF0));
                    ui.circle(cx, cy, 8.5, (0x26, 0x26, 0x2A, 255));
                }
                ui.circle(cx, cy, 7.5, (c.0, c.1, c.2, 255));
            }
            let mut next_y = y + 64.0;
            if is_media {
                let sz = self.lyric_size_drag.unwrap_or(cur_lyric_size).clamp(60, 140);
                let val = format!("{sz}%");
                let vw = ui.text_w(&val, 12.0, 400);
                ui.text(x + INSET, next_y, t("Lyric font size"), 12.0, 500, white(0xB0), 0.0);
                ui.text(x + w - INSET - vw, next_y, &val, 12.0, 400, white(0x8C), 0.0);
                slider(ui, ID_LYRIC_SIZE, x + INSET, next_y + 24.0, w - 2.0 * INSET, (sz as f32 - 60.0) / 80.0);
                next_y += 54.0;
            }
            next_y
        };
        for (f, (label, hint)) in fields.iter().enumerate() {
            ui.text(x + INSET, fy, t(label), 12.0, 500, white(0xB0), 0.0);
            let (focused, value) = match &self.edit {
                Some((ef, buf)) if *ef as usize == f => (true, buf.clone()),
                _ => (false, if f == 0 { tile.text.clone() } else { tile.date.clone() }),
            };
            self.field(ui, ID_FIELD + f as u32, x + INSET, fy + 20.0, w - 2.0 * INSET, &value, hint, focused);
            fy += 58.0;
        }
        if tile.kind == "countdown" {
            ui.text_wrap(
                x + INSET,
                fy - 4.0,
                t("No date counts down to Christmas. MM-DD comes back every year."),
                11.5,
                400,
                white(0x80),
                w - 2.0 * INSET,
            );
            fy += 40.0;
        }
        if tile.kind == "notes" {
            button(ui, ID_EDIT_NOTE, x + INSET, fy, w - 2.0 * INSET, t("Edit Note"), true);
            fy += 38.0;
        }
        if notes {
            button(ui, ID_NOTEPAD, x + INSET, fy, w - 2.0 * INSET, t("Open in default editor"), false);
        }
        if is_stocks {
            let iw = w - 2.0 * INSET;
            let btn_w = 56.0;
            let fw = iw - btn_w - 6.0;
            self.field(
                ui,
                ID_STOCK_QUERY,
                x + INSET,
                fy,
                fw,
                &self.stock_query,
                "Search stock (e.g. 苹果 / AAPL / 7203)",
                self.stock_focus,
            );
            button(ui, ID_STOCK_SEARCH, x + INSET + fw + 6.0, fy, btn_w, t("Search"), true);
            fy += 38.0;
            if self.stock_searched {
                if self.stock_hits.is_empty() {
                    ui.text_mid(x + INSET + 4.0, fy + 14.0, t("No matching stocks"), 12.0, 400, white(0x78), iw);
                    fy += 28.0;
                } else {
                    for (k, hit) in self.stock_hits.iter().take(4).enumerate() {
                        let exists = self.stock_items.iter().any(|(c, _, _)| c == &hit.canonical);
                        let ry = fy + k as f32 * 28.0;
                        ui.fill(x + INSET, ry + 1.0, iw, 25.0, 6.0, white(0x14));
                        let add_w = 48.0;
                        let ax = x + INSET + iw - add_w - 3.0;
                        let over = !exists && ui.hit(ID_STOCK_ADD + k as u32, ax, ry + 3.0, add_w, 21.0);
                        ui.fill(
                            ax,
                            ry + 3.0,
                            add_w,
                            21.0,
                            5.0,
                            if exists {
                                white(0x14)
                            } else if over {
                                (ACCENT.0, ACCENT.1, ACCENT.2, 0xFF)
                            } else {
                                (ACCENT.0, ACCENT.1, ACCENT.2, 0xC8)
                            },
                        );
                        let lbl = t(if exists { "Added" } else { "Add" });
                        let lw = ui.text_w(lbl, 11.0, 600);
                        ui.text_mid(ax + (add_w - lw) / 2.0, ry + 13.5, lbl, 11.0, 600, white(if exists { 0x80 } else { 0xFF }), 0.0);
                        let text_max = ax - (x + INSET + 8.0) - 6.0;
                        let cw = ui.text_mid(x + INSET + 8.0, ry + 13.5, &hit.display_code, 12.0, 700, white(0xF5), text_max);
                        let meta = format!("{} · {}", hit.name, hit.exchange);
                        if text_max - cw > 24.0 {
                            ui.text_mid(x + INSET + 14.0 + cw, ry + 13.5, &meta, 11.5, 400, white(0x96), text_max - cw - 6.0);
                        }
                    }
                    fy += self.stock_hits.len().min(4) as f32 * 28.0 + 8.0;
                }
            }
            ui.text(x + INSET, fy + 2.0, t("Watchlist"), 11.5, 600, white(0x99), 0.0);
            fy += 22.0;
            let count = self.stock_items.len().min(12);
            if count == 0 {
                ui.text_mid(x + INSET + 4.0, fy + 13.0, t("No matching stocks"), 12.0, 400, white(0x70), iw);
            } else {
                for (k, (_, code, alias)) in self.stock_items.iter().take(count).enumerate() {
                    let ry = fy + k as f32 * 26.0;
                    if k > 0 {
                        ui.fill(x + INSET, ry, iw, 0.8, 0.0, white(0x12));
                    }
                    let mut bx = x + INSET + iw;
                    for (part, g, on) in [(2u32, '\u{E711}', true), (1, '\u{E70D}', k + 1 < count), (0, '\u{E70E}', k > 0)] {
                        bx -= 22.0;
                        let over = on && ui.hit(ID_STOCK_ITEM + 4 * k as u32 + part, bx, ry + 2.0, 22.0, 22.0);
                        if over {
                            ui.fill(bx + 1.0, ry + 3.0, 20.0, 20.0, 5.0, white(0x22));
                        }
                        ui.glyph(
                            bx + 11.0,
                            ry + 13.0,
                            g,
                            9.5,
                            white(if !on { 0x30 } else if part == 2 && over { 0xFF } else { 0xA0 }),
                        );
                    }
                    let max_t = (bx - (x + INSET + 4.0) - 6.0).max(40.0);
                    let cw = ui.text_mid(x + INSET + 4.0, ry + 13.0, code, 12.0, 600, white(0xEE), max_t);
                    if !alias.is_empty() && max_t - cw > 24.0 {
                        ui.text_mid(x + INSET + 10.0 + cw, ry + 13.0, alias, 11.5, 400, white(0x88), max_t - cw - 6.0);
                    }
                }
            }
        }
        y += h;
        y
    }

    fn draw_layout(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) -> f32 {
        let y = Self::header(ui, x, y, "Layout");
        let h = 5.0 * 56.0 + 36.0 + 32.0;
        ui.fill(x, y, w, h, GROUP_R, white(0x0F));
        let (ix, iw) = (x + INSET, w - 2.0 * INSET);
        let mut ry = y + 8.0;
        let label = |ui: &mut Ui, ry: f32, s: &str, val: &str| {
            ui.text(ix, ry, t(s), 12.0, 500, white(0xB0), 0.0);
            if !val.is_empty() {
                let vw = ui.text_w(val, 12.0, 400);
                ui.text(ix + iw - vw, ry, val, 12.0, 400, white(0x8C), 0.0);
            }
        };
        label(ui, ry, "Columns", "");
        Self::segments(
            ui,
            ID_COLS + 1,
            ix,
            ry + 20.0,
            iw,
            &["1", "2", "3", "4"],
            Some(self.cfg.columns.clamp(1, 4) - 1),
        );
        ry += 56.0;
        let sc = self.scale_drag.unwrap_or(self.cfg.scale);
        label(ui, ry, "Size", &format!("{:.0}%", sc * 100.0));
        slider(ui, ID_SCALE, ix, ry + 24.0, iw, (sc - SCALE.0) / (SCALE.1 - SCALE.0));
        ry += 56.0;
        label(ui, ry, "Glass", "");
        let gcur = GLASSES.iter().position(|g| *g == self.cfg.glass);
        Self::segments(ui, ID_GLASS, ix, ry + 20.0, iw, &GLASS_NAMES[..3], gcur.filter(|&c| c < 3));
        Self::segments(
            ui,
            ID_GLASS + 3,
            ix,
            ry + 52.0,
            iw,
            &GLASS_NAMES[3..],
            gcur.filter(|&c| c >= 3).map(|c| c - 3),
        );
        ry += 88.0;
        let op = self.glass_opacity_drag.unwrap_or(self.cfg.glass_opacity).min(100);
        label(ui, ry, "Glass opacity", &format!("{op}%"));
        slider(ui, ID_GLASS_OPACITY, ix, ry + 24.0, iw, op as f32 / 100.0);
        ry += 56.0;
        let cur = POSITIONS.iter().position(|p| *p == self.cfg.position);
        label(ui, ry, "Corner", if cur.is_none() { t("Moved by hand") } else { "" });
        // a 2x2 of corners, as they sit on the screen
        Self::segments(ui, ID_POS, ix, ry + 20.0, iw, &["Top Left", "Top Right"], cur.filter(|&c| c < 2));
        Self::segments(
            ui,
            ID_POS + 2,
            ix,
            ry + 52.0,
            iw,
            &["Bottom Left", "Bottom Right"],
            cur.filter(|&c| c >= 2).map(|c| c - 2),
        );
        y + h
    }
}

impl Content for EditWidgets {
    fn frost_radius(&self) -> Option<f32> {
        Some(crate::widgets::FROST_RADIUS + 6.)
    }

    fn width(&self) -> f32 {
        W
    }

    fn padding(&self) -> (f32, f32) {
        (20.0, 14.0)
    }

    fn drag_area(&self, _x: f32, y: f32) -> bool {
        y < TITLE_H + 4.0
    }

    fn redraw_on_move(&self) -> bool {
        true // the rows, chips and swatches light up under the mouse
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        self.sync();
        let cw = ui.w;
        let col = (cw - COL_GAP) / 2.0;
        traffic_lights(ui, TITLE_H / 2.0);
        let title = t(if self.gallery { "Widget Gallery" } else { "Edit Widgets" });
        let tw = ui.text_w(title, 13.0, 600);
        ui.text_mid((cw - tw) / 2.0, TITLE_H / 2.0, title, 13.0, 600, white(0xD9), 0.0);
        let top = TITLE_H + 14.0;
        if self.gallery {
            return self.gallery(ui, top);
        }
        button(ui, ID_GALLERY, 0., top, col, t("+ Add Widget"), false);
        let ly = self.draw_list(ui, 0.0, top + 44., col);
        let x = col + COL_GAP;
        let mut ry = self.draw_selected(ui, x, top, col);
        ry = self.draw_layout(ui, x, ry + 18.0, col);
        ry += 18.0;
        let bw = (col - 10.0) / 2.0;
        if self.confirm_reset {
            button_red(ui, ID_RESET, x, ry, bw, t("Click again to reset"));
        } else {
            button(ui, ID_RESET, x, ry, bw, t("Reset Widgets"), false);
        }
        button(ui, ID_DONE, x + bw + 10.0, ry, bw, t("Done"), true);
        ly.max(ry + 30.0)
    }

    fn press(&mut self, id: u32, fx: f32) {
        self.sync();
        if id == ID_SCALE {
            self.commit_and_apply();
            let v = SCALE.0 + fx.clamp(0.0, 1.0) * (SCALE.1 - SCALE.0);
            self.scale_drag = Some((v * 20.0).round() / 20.0);
        } else if id == ID_GLASS_OPACITY {
            let v = (fx.clamp(0.0, 1.0) * 100.0).round().clamp(0.0, 100.0) as u8;
            self.glass_opacity_drag = Some(v);
            crate::widgets::set_glass_opacity_preview(Some(v));
        } else if id == ID_STOCK_SAT {
            let v = (20.0 + fx.clamp(0.0, 1.0) * 80.0).round().clamp(20.0, 100.0) as u8;
            self.stock_sat_drag = Some(v);
            let (ls, lc, _) = crate::widgets::current_appearance();
            crate::widgets::set_appearance(ls, lc, v);
        } else if id == ID_LYRIC_SIZE {
            let v = (60.0 + fx.clamp(0.0, 1.0) * 80.0).round().clamp(60.0, 140.0) as u8;
            self.lyric_size_drag = Some(v);
            let (_, lc, ss) = crate::widgets::current_appearance();
            crate::widgets::set_appearance(v, lc, ss);
        }
    }

    fn drag(&mut self, id: u32, fx: f32) {
        if id == ID_SCALE {
            let v = SCALE.0 + fx.clamp(0.0, 1.0) * (SCALE.1 - SCALE.0);
            self.scale_drag = Some((v * 20.0).round() / 20.0);
        } else if id == ID_GLASS_OPACITY {
            let v = (fx.clamp(0.0, 1.0) * 100.0).round().clamp(0.0, 100.0) as u8;
            if self.glass_opacity_drag != Some(v) {
                self.glass_opacity_drag = Some(v);
                crate::widgets::set_glass_opacity_preview(Some(v));
            }
        } else if id == ID_STOCK_SAT {
            let v = (20.0 + fx.clamp(0.0, 1.0) * 80.0).round().clamp(20.0, 100.0) as u8;
            if self.stock_sat_drag != Some(v) {
                self.stock_sat_drag = Some(v);
                let (ls, lc, _) = crate::widgets::current_appearance();
                crate::widgets::set_appearance(ls, lc, v);
            }
        } else if id == ID_LYRIC_SIZE {
            let v = (60.0 + fx.clamp(0.0, 1.0) * 80.0).round().clamp(60.0, 140.0) as u8;
            if self.lyric_size_drag != Some(v) {
                self.lyric_size_drag = Some(v);
                let (_, lc, ss) = crate::widgets::current_appearance();
                crate::widgets::set_appearance(v, lc, ss);
            }
        }
    }

    fn release(&mut self, id: u32, fx: f32) {
        if id == ID_SCALE {
            self.drag(id, fx);
            if let Some(v) = self.scale_drag.take() {
                if (v - self.cfg.scale).abs() > 0.001 {
                    self.cfg.scale = v;
                    self.apply();
                }
            }
        } else if id == ID_GLASS_OPACITY {
            self.drag(id, fx);
            if let Some(v) = self.glass_opacity_drag.take() {
                crate::widgets::set_glass_opacity_preview(None);
                if v != self.cfg.glass_opacity {
                    self.cfg.glass_opacity = v;
                    self.apply();
                }
            }
        } else if id == ID_STOCK_SAT {
            self.drag(id, fx);
            if let Some(v) = self.stock_sat_drag.take() {
                let (ls, lc, _) = crate::widgets::current_appearance();
                crate::widgets::set_appearance(ls, lc, v);
                crate::push(crate::Ev::Settings(crate::fly_settings::Change::Set(
                    crate::fly_settings::Key::StockSat,
                    v as f64,
                    true,
                )));
            }
        } else if id == ID_LYRIC_SIZE {
            self.drag(id, fx);
            if let Some(v) = self.lyric_size_drag.take() {
                let (_, lc, ss) = crate::widgets::current_appearance();
                crate::widgets::set_appearance(v, lc, ss);
                crate::push(crate::Ev::Settings(crate::fly_settings::Change::Set(
                    crate::fly_settings::Key::LyricSize,
                    v as f64,
                    true,
                )));
            }
        }
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        self.sync();
        let confirming = std::mem::take(&mut self.confirm_reset);
        // a click anywhere but the field being typed in ends the typing
        let in_field = (ID_FIELD..ID_FIELD + 2).contains(&id);
        if id != ID_STOCK_QUERY {
            self.stock_focus = false;
        }
        if !in_field || self.edit.as_ref().is_some_and(|e| ID_FIELD + e.0 as u32 != id) {
            if self.commit() {
                self.apply();
            }
        }
        let n = self.cfg.tiles.len();
        let changed = match id {
            ID_CLOSE | ID_DONE => return Cmd::Close,
            ID_GALLERY => {
                self.gallery = !self.gallery;
                false
            }
            ID_MIN => return Cmd::Minimize,
            ID_ZOOM => return Cmd::Zoom,
            ID_RESET if !confirming => {
                self.confirm_reset = true;
                false
            }
            ID_RESET => {
                self.cfg = WidgetCfg::default();
                self.sel = None;
                self.pos_changed = true;
                true
            }
            ID_EDIT_NOTE => {
                // sync() may have changed the selection between press and release.
                if self.sel.and_then(|i| self.cfg.tiles.get(i)).is_some_and(|tile| tile.kind == "notes") {
                    crate::notes::open();
                }
                false
            }
            ID_NOTEPAD => {
                match self.sel.and_then(|i| self.cfg.tiles.get(i)).map(|t| t.kind.as_str()) {
                    Some("tasks") => widget_data::edit_file(&widget_data::tasks_path(), widget_data::tasks_header()),
                    Some("notes") => widget_data::edit_file(&widget_data::notes_path(), ""),
                    _ => {}
                }
                false
            }
            ID_STOCK_QUERY => {
                self.stock_focus = true;
                false
            }
            ID_STOCK_SEARCH => {
                self.run_stock_search();
                false
            }
            _ if (ID_STOCK_ADD..ID_STOCK_ADD + 5).contains(&id) => {
                let k = (id - ID_STOCK_ADD) as usize;
                if let Some(hit) = self.stock_hits.get(k).cloned() {
                    if !self.stock_items.iter().any(|(c, _, _)| c == &hit.canonical) && self.stock_items.len() < 12 {
                        self.stock_items.push((hit.canonical, hit.display_code, hit.name));
                        self.persist_stocks();
                    }
                }
                false
            }
            _ if (ID_STOCK_ITEM..ID_STOCK_ITEM + 4 * 12).contains(&id) => {
                let k = ((id - ID_STOCK_ITEM) / 4) as usize;
                let part = (id - ID_STOCK_ITEM) % 4;
                let len = self.stock_items.len();
                if k < len {
                    match part {
                        0 if k > 0 => {
                            self.stock_items.swap(k, k - 1);
                            self.persist_stocks();
                        }
                        1 if k + 1 < len => {
                            self.stock_items.swap(k, k + 1);
                            self.persist_stocks();
                        }
                        2 => {
                            self.stock_items.remove(k);
                            self.persist_stocks();
                        }
                        _ => {}
                    }
                }
                false
            }
            _ if (ID_TILE..ID_TILE + 10 * n as u32).contains(&id) => {
                let (i, part) = (((id - ID_TILE) / 10) as usize, (id - ID_TILE) % 10);
                match part {
                    0 => {
                        self.sel = if self.sel == Some(i) { None } else { Some(i) };
                        if self.sel.and_then(|s| self.cfg.tiles.get(s)).is_some_and(|t| t.kind == "stocks") {
                            self.stock_items = widget_data::watchlist_entries();
                        }
                        false
                    }
                    1..=5 => {
                        let sz = Size::ALL[part as usize - 1];
                        let ch = self.cfg.tiles[i].size != sz;
                        self.cfg.resize_group(i, sz);
                        self.sel = Some(i);
                        ch
                    }
                    6 | 7 => {
                        let j = if part == 6 { i.wrapping_sub(1) } else { i + 1 };
                        if j < n {
                            self.cfg.tiles.swap(i, j);
                            self.sel = Some(j);
                            true
                        } else {
                            false
                        }
                    }
                    8 => {
                        crate::widgets::preserve_positions(&mut self.cfg);
                        self.cfg.tiles.remove(i);
                        self.sel = match self.sel {
                            Some(s) if s == i => None,
                            Some(s) if s > i => Some(s - 1),
                            s => s,
                        };
                        true
                    }
                    _ => false,
                }
            }
            _ if (ID_SWATCH..ID_SWATCH + ACCENTS.len() as u32).contains(&id) => {
                match self.sel.and_then(|i| self.cfg.tiles.get_mut(i)) {
                    Some(tile) => {
                        tile.accent = (id - ID_SWATCH) as u8;
                        true
                    }
                    None => false,
                }
            }
            _ if in_field => {
                if self.edit.is_none() {
                    if let Some(tile) = self.sel.and_then(|i| self.cfg.tiles.get(i)) {
                        let f = (id - ID_FIELD) as u8;
                        self.edit = Some((f, if f == 0 { tile.text.clone() } else { tile.date.clone() }));
                    }
                }
                false
            }
            _ if (ID_ADD..ID_ADD + KINDS.len() as u32).contains(&id) => {
                if n < MAX_TILES {
                    self.gallery = false;
                    self.cfg.tiles.push(Tile::new(KINDS[(id - ID_ADD) as usize].0));
                    self.sel = Some(self.cfg.tiles.len() - 1);
                    true
                } else {
                    false
                }
            }
            _ if (ID_COLS + 1..=ID_COLS + 4).contains(&id) => {
                let c = (id - ID_COLS) as usize;
                let ch = self.cfg.columns != c;
                self.cfg.columns = c;
                ch
            }
            _ if (ID_GLASS..ID_GLASS + GLASSES.len() as u32).contains(&id) => {
                let g = GLASSES[(id - ID_GLASS) as usize];
                let ch = self.cfg.glass != g;
                self.cfg.glass = g.into();
                ch
            }
            _ if (ID_POS..ID_POS + POSITIONS.len() as u32).contains(&id) => {
                self.cfg.position = POSITIONS[(id - ID_POS) as usize].into();
                self.cfg.offset = None;
                for tile in &mut self.cfg.tiles {
                    tile.origin = None;
                }
                self.pos_changed = true;
                true
            }
            _ => false,
        };
        if changed {
            self.apply();
        }
        Cmd::None
    }

    fn char(&mut self, c: char) -> Cmd {
        if self.stock_focus {
            match c {
                '\r' => self.run_stock_search(),
                '\u{8}' => {
                    self.stock_query.pop();
                }
                c if !c.is_control() && self.stock_query.chars().count() < 40 => self.stock_query.push(c),
                _ => {}
            }
            return Cmd::None;
        }
        let Some((f, buf)) = self.edit.as_mut() else { return Cmd::None };
        let max = if *f == 0 { 60 } else { 10 };
        match c {
            '\r' => self.commit_and_apply(),
            '\t' => {
                // to the next field of this tile, if it has one
                let next = (*f + 1) as usize;
                self.commit_and_apply();
                let tile = self.sel.and_then(|i| self.cfg.tiles.get(i));
                if let Some(tile) = tile.filter(|t| next < Self::fields(&t.kind).len()) {
                    self.edit = Some((next as u8, if next == 0 { tile.text.clone() } else { tile.date.clone() }));
                }
            }
            '\u{8}' => {
                buf.pop();
            }
            c if !c.is_control() && buf.chars().count() < max => buf.push(c),
            _ => {}
        }
        Cmd::None
    }

    fn escape(&mut self) -> Cmd {
        if self.gallery {
            self.gallery = false;
            return Cmd::None;
        }
        if self.stock_focus {
            self.stock_focus = false;
            return Cmd::None;
        }
        if self.edit.take().is_some() {
            return Cmd::None; // Esc in a field drops the typing, a second one closes
        }
        Cmd::Close
    }

    fn closing(&mut self) {
        crate::widgets::set_glass_opacity_preview(None);
        crate::widgets::editing(false);
        self.commit_and_apply();
    }
}

impl EditWidgets {
    fn commit_and_apply(&mut self) {
        if self.commit() {
            self.apply();
        }
    }

    fn run_stock_search(&mut self) {
        let q = self.stock_query.trim().to_string();
        if q.is_empty() {
            self.stock_hits.clear();
            self.stock_searched = false;
            return;
        }
        self.stock_hits = widget_data::search_stocks(&q);
        self.stock_searched = true;
    }

    fn persist_stocks(&mut self) {
        let pairs: Vec<(String, String)> =
            self.stock_items.iter().map(|(c, _, a)| (c.clone(), a.clone())).collect();
        widget_data::save_watchlist_entries(&pairs);
        if let Some(tile) = self.sel.and_then(|i| self.cfg.tiles.get_mut(i)) {
            if tile.kind == "stocks" && !tile.text.is_empty() {
                tile.text.clear();
                self.apply();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "run alone in a test process, uses a PID-specific temporary configuration"]
    fn widget_editor_rejects_external_layout_replacement() {
        use serde_json::json;
        use std::fs;
        use std::os::windows::fs::OpenOptionsExt;

        let path = crate::config::path();
        assert!(path.contains(&format!("macdock-test-{}", std::process::id())));
        fs::create_dir_all(crate::config::dir()).unwrap();
        let before = json!({"Widgets":{"Tiles":[{"Kind":"weather","Text":"杭州"}]}});
        fs::write(&path, before.to_string()).unwrap();
        let mut editor = EditWidgets::new(0);
        editor.edit = Some((0, "上海".into()));
        let revision = widget_cfg::saves();
        let external = json!({"Widgets":{"Tiles":[
            {"Kind":"countdown","Text":"生日","Date":"12-31"},
            {"Kind":"weather","Text":"北京","Future":42}
        ]}, "Custom":17})
        .to_string();
        fs::write(&path, &external).unwrap();
        editor.closing();
        assert_eq!(fs::read_to_string(&path).unwrap(), external);
        assert_eq!(widget_cfg::saves(), revision);

        let locked = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let mut recovered = EditWidgets::new(0);
        drop(locked);
        recovered.cfg.columns = 3;
        recovered.apply();
        assert_eq!(fs::read_to_string(&path).unwrap(), external);
        assert_eq!(widget_cfg::saves(), revision);

        // 正常编辑可连续保存，并且不碰其他设置区或同卡片的未来字段。
        let mut fresh = EditWidgets::new(1);
        assert!(crate::config::save_key("Custom", json!(18)));
        fresh.edit = Some((0, "南京".into()));
        fresh.commit_and_apply();
        fresh.cfg.scale = 1.15;
        fresh.apply();
        fresh.cfg.columns = 4;
        fresh.apply();
        let disk = crate::config::snapshot().unwrap();
        assert_eq!(disk["Custom"], 18);
        assert_eq!(disk["Widgets"]["Columns"], 4);
        assert_eq!(disk["Widgets"]["Tiles"][1]["Text"], "南京");
        assert_eq!(disk["Widgets"]["Tiles"][1]["Future"], 42);
        assert_eq!(widget_cfg::saves(), revision + 3);
    }

    #[test]
    fn native_note_action_is_separate_from_opening_the_file() {
        let mut e = EditWidgets::new(0);
        e.gallery = false;
        e.cfg.tiles = vec![Tile::new("notes"), Tile::new("tasks")];
        for dpi in [1., 1.5, 2.] {
            e.sel = Some(0);
            let (_, hits) = crate::flyout::pointer_preview(&mut e, dpi, None, None);
            let native = hits.iter().find(|s| s.id == ID_EDIT_NOTE).unwrap();
            let file = hits.iter().find(|s| s.id == ID_NOTEPAD).unwrap();
            assert!(native.y + native.h <= file.y);
            e.sel = Some(1);
            let (_, hits) = crate::flyout::pointer_preview(&mut e, dpi, None, None);
            assert!(hits.iter().all(|s| s.id != ID_EDIT_NOTE));
            assert!(hits.iter().any(|s| s.id == ID_NOTEPAD));
        }
    }

    #[test]
    #[ignore]
    fn edit_widgets_snapshot() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let mut e = EditWidgets::new(0);
        e.cfg = WidgetCfg::default();
        e.cfg.tiles.push(Tile { size: Size::Wide, accent: 1, text: "Christmas".into(), ..Tile::new("countdown") });
        e.cfg.tiles.push(Tile::new("weather"));
        e.gallery = false;
        e.sel = Some(4);
        e.edit = Some((1, "12-2".into()));
        let (w, h, px) = crate::flyout::snapshot(&mut e, 1.5);
        assert!(crate::gfx::save_png("target/edit_widgets.png", w, h, &px));
        crate::i18n::set("zh-CN");
        e.cfg.tiles[4].text.clear();
        let (w, h, px) = crate::flyout::snapshot(&mut e, 1.5);
        e.gallery = true;
        let (gw, gh, gallery) = crate::flyout::snapshot(&mut e, 1.5);
        assert!(crate::gfx::save_png("target/widgets_gallery.png", gw, gh, &gallery));
        crate::i18n::set("en");
        assert!(crate::gfx::save_png("target/edit_widgets_zh.png", w, h, &px));
    }
}
