//! 控制中心各页面绘制与共享控件（开关、滑块、电池、矢量图标）渲染。

use super::{
    ControlCenter, State, ID_BACK, ID_BRIGHT, ID_BT_DEV, ID_BT_DOT, ID_BT_TEXT, ID_DARK, ID_DISPLAY_TEXT, ID_ENERGY,
    ID_FOOTER, ID_MIC, ID_MIXER, ID_MON, ID_NEXT, ID_NOTIFICATIONS, ID_OUT, ID_OVERVIEW, ID_PLAY, ID_PM, ID_POWER_DOT,
    ID_POWER_TEXT, ID_PREV, ID_SAVER_DOT, ID_SOUND_TEXT, ID_STAGE, ID_VOL, ID_WIFI_DOT, ID_WIFI_TEXT, MAX_ROWS, OFF,
    SLIDER_W, THUMB, TRACK_INSET,
};
use crate::flyout::{white, Ui, ACCENT4};
use crate::sysctl;

impl ControlCenter {
    pub(super) fn draw_main(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let w = ui.w;
        let zh = crate::i18n::lang() == crate::i18n::Lang::ZhCn;
        let col = w * 0.5;
        let state = |on| crate::i18n::t(if on { "On" } else { "Off" });
        let wifi = if st.wifi_sub == crate::i18n::t("Not connected · Ethernet") {
            if zh {
                "有线网络"
            } else {
                "Ethernet"
            }
        } else {
            &st.wifi_sub
        };
        let bt = st.bt.map(state).unwrap_or(if st.bt_looked { crate::i18n::t("Unavailable") } else { "…" });
        toggle(ui, 0., 0., col - 4., '\u{E701}', "Wi-Fi", wifi, st.wifi_on == Some(true), ID_WIFI_DOT, ID_WIFI_TEXT);
        toggle(
            ui,
            col + 4.,
            0.,
            col - 4.,
            '\u{E702}',
            crate::i18n::t("Bluetooth"),
            bt,
            st.bt == Some(true),
            ID_BT_DOT,
            ID_BT_TEXT,
        );
        toggle(
            ui,
            0.,
            65.,
            col - 4.,
            '\u{E708}',
            crate::i18n::t("Dark Mode"),
            state(self.dark),
            self.dark,
            ID_DARK,
            ID_DARK,
        );
        let saver = st.saver.unwrap_or(self.saver);
        let mode = crate::i18n::t(if saver { "Saver" } else { sysctl::POWER_MODES[self.power].0 });
        toggle(
            ui,
            col + 4.,
            65.,
            col - 4.,
            '\u{E945}',
            crate::i18n::t("Power Mode"),
            mode,
            self.power != 1 || saver,
            ID_POWER_DOT,
            ID_POWER_TEXT,
        );
        let mut y = 130.;
        // display and sound
        let title_h = ui.line_h(12.5, 600);
        // a desktop has no panel brightness: the tile then drives the external monitors (DDC/CI)
        let ext = st.monitors.as_ref().and_then(|m| m.first()).map(|m| m.level as f32 / 100.0);
        for (id, text_id, title, v) in [
            (ID_BRIGHT, ID_DISPLAY_TEXT, "Display", st.brightness.or(ext)),
            (ID_VOL, ID_SOUND_TEXT, "Sound", st.volume),
            (ID_MIC, ID_SOUND_TEXT, "Microphone", st.mic),
        ] {
            if id == ID_MIC && v.is_none() {
                continue;
            }
            if id == ID_BRIGHT && v.is_none() && !st.polling[0] && st.monitors.is_some() {
                continue; // nothing adjustable (a monitor without DDC/CI)
            }
            let h = 5.0 + title_h + 5.0 + 26.0 + 5.0;
            tile(ui, 0., y, w, h);
            // One material for the title and slider. Keep their actions separate.
            ui.hit(text_id, 4.0, y, w - 8.0, title_h + 7.0);
            ui.heading(14., y + 5. + title_h / 2., crate::i18n::t(title), 14., None);
            chevron(ui, w - 16., y + 5. + title_h / 2.);
            let sy = y + 5.0 + title_h + 5.0;
            let ready = v.is_some();
            let v = self.drag.filter(|d| d.0 == id).map(|d| d.1).or(v).unwrap_or(0.0);
            let g = if id == ID_BRIGHT {
                '\u{E706}'
            } else if id == ID_MIC {
                '\u{E720}'
            } else if v <= 0.001 {
                '\u{E74F}'
            } else if v < 0.34 {
                '\u{E993}'
            } else if v < 0.67 {
                '\u{E994}'
            } else {
                '\u{E995}'
            };
            let percent = if ready { format!("{:.0}%", v * 100.) } else { "–".to_string() };
            let tw = ui.smooth_label_width(&percent, 12.);
            ui.smooth_label_mid(w - 31. - tw, y + 5. + title_h / 2., &percent, 12., white(188), None);
            slider(ui, id, 10.0, sy, SLIDER_W, v, g, self.elevation(id));
            y += h + 8.;
        }

        // Use the same endpoint indices and serialized setter as the Sound page.
        if let Some(outs) = st.outputs.as_ref().filter(|o| !o.is_empty()) {
            let count = outs.len().min(MAX_ROWS);
            let cols = count.min(2);
            let width = (w - 14.) / cols as f32;
            for (i, out) in outs.iter().take(count).enumerate() {
                let x = 7. + (i % cols) as f32 * width;
                let top = y + (i / cols) as f32 * 33.;
                let hot = ui.hit(ID_OUT + i as u32, x, top, width, 32.);
                let bg = if out.default { (36, 133, 248, 198) } else { white(if hot { 46 } else { 22 }) };
                ui.fill(x + 3., top + 1., width - 6., 28., 14., bg);
                ui.glyph(x + 19., top + 15., if out.default { '\u{E73E}' } else { '\u{E767}' }, 13., white(235));
                ui.smooth_label_mid(x + 31., top + 15., &out.name, 12., white(245), Some(width - 42.));
            }
            y += count.div_ceil(cols) as f32 * 33. + 3.;
        }
        y = draw_batteries(ui, st, y);

        // now playing
        if let Some(m) = &st.media {
            let h = 60.0;
            tile(ui, 0.0, y, w, h);
            let (ax, ay) = (10.0, y + 10.0);
            ui.fill(ax, ay, 40.0, 40.0, 7.0, OFF);
            if let Some(a) = &m.art {
                // square-crop the art into the rounded box
                let side = a.width().min(a.height()) as f32;
                let (sw, sh) = (40.0 * a.width() as f32 / side, 40.0 * a.height() as f32 / side);
                ui.image_rounded(a, ax - (sw - 40.0) / 2.0, ay - (sh - 40.0) / 2.0, sw, sh, (ax, ay, 40.0, 40.0), 7.0);
            } else {
                ui.fill(ax, ay, 40., 40., 8., (54, 115, 229, 215));
                ui.glyph(ax + 20., ay + 20., '\u{E8D6}', 20., white(245));
            }
            let ctrl_w = 3.0 * 28.0;
            let tx = ax + 40.0 + 10.0;
            let tw = w - tx - ctrl_w - 10.0 - 6.0;
            ui.heading(tx, y + 21., &m.title, 13.5, Some(tw));
            ui.smooth_label_mid(tx, y + 40., &m.artist, 12., white(194), Some(tw));
            let mut bx = w - 10.0 - ctrl_w;
            for (index, id) in [ID_PREV, ID_PLAY, ID_NEXT].into_iter().enumerate() {
                if !m.can(index as u8) {
                    bx += 28.;
                    continue;
                }
                let by = y + (h - 28.0) / 2.0;
                ui.hit(id, bx, by, 28., 28.);
                let (x, y) = (bx + 14., by + 14.);
                if id == ID_PLAY && m.playing {
                    for dx in [-6., 1.5] {
                        ui.fill(x + dx, y - 7., 4.5, 14., 1.3, white(255));
                    }
                } else {
                    let dir = if id == ID_PREV { -1. } else { 1. };
                    let size = if id == ID_PLAY { 7.5 } else { 5.4 };
                    let mut p = tiny_skia::PathBuilder::new();
                    p.move_to(x - dir * size * 0.72, y - size);
                    p.line_to(x + dir * size * 0.93, y);
                    p.line_to(x - dir * size * 0.72, y + size);
                    p.close();
                    ui.mark(p, white(249), 0.);
                    if id != ID_PLAY {
                        ui.line(x + dir * 5.6, y - 4.8, x + dir * 5.6, y + 4.8, 2., white(246));
                    }
                }
                bx += 28.0;
            }
            y += h + 8.0;
        }
        y += 1.;
        let actions = [
            (ID_OVERVIEW, '\u{E7C4}', if zh { "窗口概览" } else { "Overview" }),
            (ID_STAGE, '\u{E8A9}', if zh { "台前调度" } else { "Stage" }),
            (ID_NOTIFICATIONS, '\u{EA8F}', if zh { "通知设置" } else { "Notifications" }),
            (ID_MIXER, '\u{E9E9}', if zh { "混音器" } else { "Mixer" }),
            (ID_SAVER_DOT, '\u{EC0A}', if zh { "节能模式" } else { "Saver" }),
        ];
        let count = if st.saver_tile.is_some() { 5 } else { 4 };
        let step = w / count as f32;
        for (i, &(id, g, label)) in actions[..count].iter().enumerate() {
            let x = (i as f32 + 0.5) * step;
            let cy = y + 27.;
            let hot = ui.hit(id, x - step / 2., y, step, 70.);
            let on = id == ID_SAVER_DOT && st.saver_tile == Some(true);
            if id == ID_STAGE && crate::stage::enabled() {
                ui.circle(x, cy, 22., (41, 134, 252, 255));
            } else if on {
                ui.circle(x, cy, 22., (50, 191, 107, 255));
            } else {
                ui.inset(x - 22., cy - 22., 44., 44., false, hot);
            }
            symbol(ui, id, x, cy, g);
            let tw = ui.smooth_label_width(label, 11.5).min(step - 2.);
            ui.smooth_label_mid(x - tw / 2., cy + 36., label, 11.5, white(226), Some(step - 2.));
        }
        y += 73.;
        if self.offer {
            for (id, x, label) in [
                (8101, 0., if zh { "去点 Star" } else { "Star on GitHub" }),
                (8102, w / 2., if zh { "不再提醒" } else { "Don’t ask again" }),
            ] {
                let hot = ui.hit(id, x, y, w / 2., 32.);
                ui.text_mid(x + 10., y + 16., label, 12., 500, white(if hot { 255 } else { 190 }), w / 2. - 12.);
            }
            y += 32.;
        }
        y
    }

    pub(super) fn draw_power(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let w = ui.w;
        let mut y = header(ui, crate::i18n::t("Power Mode"));
        if st.pc.is_some() || !st.devices.is_empty() {
            y = section(ui, y, crate::i18n::t("Batteries"));
            if let Some(pc) = &st.pc {
                ui.heading(12., y + 14., pc, 14., Some(w - 24.));
                y += 30.;
            }
            for d in &st.devices {
                let level = if d.known { format!("{}%", d.level) } else { "–".into() };
                ui.smooth_label_mid(12., y + 14., &d.name, 13., white(226), Some(w - 84.));
                ui.smooth_label_mid(w - 58., y + 14., &level, 13., white(245), Some(52.));
                y += 29.;
            }
            y += 8.;
        }
        for (i, (name, _)) in sysctl::POWER_MODES.iter().enumerate() {
            let g = ['\u{EC0A}', '\u{E83F}', '\u{E945}'][i];
            y += choice_row(ui, ID_PM + i as u32, y, w, g, crate::i18n::t(name), None, self.power == i);
        }
        if st.saver.unwrap_or(self.saver) {
            y += 6.0;
            y += ui.text_wrap(
                10.0,
                y,
                crate::i18n::t("Energy Saver is on, so Windows runs at Efficiency until it turns off."),
                11.5,
                400,
                white(0x99),
                w - 20.0,
            );
        }
        footer(ui, y, w, crate::i18n::t("Power Settings…"))
    }

    pub(super) fn draw_sound(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let w = ui.w;
        let mut y = header(ui, crate::i18n::t("Sound"));
        let v = self.drag.filter(|d| d.0 == ID_VOL).map(|d| d.1).or(st.volume).unwrap_or(0.0);
        slider(ui, ID_VOL, 10.0, y, SLIDER_W, v, vol_glyph(v), self.elevation(ID_VOL));
        y += 26.0 + 12.0;
        if let Some(v) = st.mic {
            y = section(ui, y, crate::i18n::t("Microphone"));
            slider(ui, ID_MIC, 10., y, SLIDER_W, v, '\u{E720}', self.elevation(ID_MIC));
            y += 38.;
        }
        y = section(ui, y, crate::i18n::t("Output"));
        match &st.outputs {
            None => y += note(ui, y, w, crate::i18n::t("Loading…")),
            Some(o) if o.is_empty() => y += note(ui, y, w, crate::i18n::t("No output devices")),
            Some(outs) => {
                for (i, o) in outs.iter().take(MAX_ROWS).enumerate() {
                    let n = o.name.to_lowercase();
                    let g = if ["headphone", "headset", "earbud", "buds", "airpods"].iter().any(|k| n.contains(k)) {
                        '\u{E7F6}'
                    } else {
                        '\u{E767}'
                    };
                    y += choice_row(ui, ID_OUT + i as u32, y, w, g, &o.name, None, o.default);
                }
            }
        }
        footer(ui, y, w, crate::i18n::t("Sound Settings…"))
    }

    pub(super) fn draw_display(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let w = ui.w;
        let mut y = header(ui, crate::i18n::t("Display"));
        let lh = ui.line_h(11.5, 600);
        let mut any = false;
        if let Some(b) = st.brightness {
            any = true;
            ui.text(10.0, y, crate::i18n::t("Built-in Display"), 11.5, 600, white(0x99), w - 20.0);
            y += lh + 4.0;
            let v = self.drag.filter(|d| d.0 == ID_BRIGHT).map(|d| d.1).unwrap_or(b);
            slider(ui, ID_BRIGHT, 10.0, y, SLIDER_W, v, '\u{E706}', self.elevation(ID_BRIGHT));
            y += 26.0 + 10.0;
        }
        for (i, m) in st.monitors.iter().flatten().take(MAX_ROWS).enumerate() {
            any = true;
            let id = ID_MON + i as u32;
            ui.text(10.0, y, &m.name, 11.5, 600, white(0x99), w - 20.0);
            y += lh + 4.0;
            let v = self.drag.filter(|d| d.0 == id).map(|d| d.1).unwrap_or(m.level as f32 / 100.0);
            slider(ui, id, 10.0, y, SLIDER_W, v, '\u{E706}', self.elevation(id));
            y += 26.0 + 10.0;
        }
        if !any {
            let msg = if st.monitors.is_none() {
                "Looking for displays…"
            } else {
                "This display's brightness can't be changed from Windows (DDC/CI is off or unsupported)."
            };
            y += note(ui, y, w, crate::i18n::t(msg));
        }
        // dark mode lives here too, as a switch row
        y += 2.0;
        let rh = 32.0;
        ui.row(ID_DARK, 0.0, y, w, rh);
        ui.glyph(22.0, y + rh / 2.0, '\u{E708}', 13.0, white(0xF2));
        ui.text_mid(42.0, y + rh / 2.0, crate::i18n::t("Dark Mode"), 12.5, 500, white(0xF2), w - 42.0 - 52.0);
        ui.switch(ID_DARK, w - 10.0 - 36.0, y + (rh - 20.0) / 2.0, self.dark);
        y += rh;
        footer(ui, y, w, crate::i18n::t("Display Settings…"))
    }

    pub(super) fn draw_bluetooth(&mut self, ui: &mut Ui, st: &State) -> f32 {
        let w = ui.w;
        let mut y = header(ui, crate::i18n::t("Bluetooth"));
        if let Some(on) = st.bt {
            ui.switch(ID_BT_DOT, w - 10.0 - 36.0, 4.0, on);
        }
        match st.bt {
            None if st.bt_looked => y += note(ui, y, w, crate::i18n::t("No Bluetooth adapter found.")),
            None => y += note(ui, y, w, crate::i18n::t("Loading…")),
            Some(false) => y += note(ui, y, w, crate::i18n::t("Bluetooth is off.")),
            Some(true) => {
                y = section(ui, y, crate::i18n::t("My Devices"));
                let batt = &st.devices;
                match &st.bt_devs {
                    None => y += note(ui, y, w, crate::i18n::t("Looking for devices…")),
                    Some(d) if d.is_empty() => y += note(ui, y, w, crate::i18n::t("No paired devices")),
                    Some(devs) => {
                        for (i, d) in devs.iter().take(MAX_ROWS).enumerate() {
                            let mut sub =
                                crate::i18n::t(if d.connected { "Connected" } else { "Not Connected" }).to_string();
                            let n = d.name.to_lowercase();
                            if let Some(b) = batt.iter().find(|b| {
                                b.known && {
                                    let bn = b.name.to_lowercase();
                                    bn.contains(&n) || n.contains(&bn)
                                }
                            }) {
                                sub = format!("{sub} · {}%", b.level);
                            }
                            let g = if ["headphone", "headset", "earbud", "buds", "airpods"]
                                .iter()
                                .any(|k| n.contains(k))
                            {
                                '\u{E7F6}'
                            } else if n.contains("mouse") || n.contains("mx ") {
                                '\u{E962}'
                            } else if n.contains("keyboard") || n.contains("keys") {
                                '\u{E765}'
                            } else if n.contains("controller") || n.contains("gamepad") {
                                '\u{E7FC}'
                            } else {
                                '\u{E702}'
                            };
                            y += choice_row(ui, ID_BT_DEV + i as u32, y, w, g, &d.name, Some(&sub), d.connected);
                        }
                    }
                }
            }
        }
        footer(ui, y, w, crate::i18n::t("Bluetooth Settings…"))
    }
}

fn vol_glyph(v: f32) -> char {
    if v <= 0.001 {
        '\u{E74F}'
    } else if v < 0.34 {
        '\u{E993}'
    } else if v < 0.67 {
        '\u{E994}'
    } else {
        '\u{E995}'
    }
}

/// Back chevron and the page title; returns where the page's content starts.
fn header(ui: &mut Ui, title: &str) -> f32 {
    if ui.hit(ID_BACK, 0.0, 0.0, 28.0, 28.0) {
        ui.circle(14.0, 14.0, 14.0, white(0x1C));
    }
    ui.glyph(14.0, 14.0, '\u{E76B}', 11.0, white(0xF2));
    ui.text_mid(32.0, 14.0, title, 13.5, 600, white(0xF2), 0.0);
    36.0
}

fn section(ui: &mut Ui, y: f32, label: &str) -> f32 {
    ui.text(10.0, y, label, 11.5, 600, white(0x80), 0.0);
    y + ui.line_h(11.5, 600) + 4.0
}

fn note(ui: &mut Ui, y: f32, w: f32, msg: &str) -> f32 {
    ui.text_wrap(10.0, y, msg, 11.5, 400, white(0x99), w - 20.0) + 6.0
}

/// A row with a round icon (blue when chosen or connected), a name, an optional status line and a check.
#[allow(clippy::too_many_arguments)]
fn choice_row(ui: &mut Ui, id: u32, y: f32, w: f32, g: char, title: &str, sub: Option<&str>, on: bool) -> f32 {
    let h = if sub.is_some() { 42.0 } else { 36.0 };
    ui.row(id, 0.0, y, w, h);
    let cy = y + h / 2.0;
    ui.circle(24.0, cy, 13.0, if on { ACCENT4 } else { OFF });
    ui.glyph(24.0, cy, g, 12.0, white(0xFF));
    let tx = 46.0;
    let tw = w - tx - 30.0;
    match sub {
        Some(s) => {
            let (h1, h2) = (ui.line_h(13.0, 500), ui.line_h(11.5, 400));
            let ty = cy - (h1 + h2) / 2.0;
            ui.text(tx, ty, title, 13.0, 500, white(0xF2), tw);
            ui.text(tx, ty + h1, s, 11.5, 400, white(0xBB), tw);
        }
        None => {
            ui.text_mid(tx, cy, title, 12.5, 500, white(0xF2), tw);
        }
    }
    if on && sub.is_none() {
        ui.glyph(w - 16.0, cy, '\u{E73E}', 11.0, white(0xF2));
    }
    h
}

/// Divider and the "X Settings…" link at the bottom of a page; returns the content height.
fn footer(ui: &mut Ui, y: f32, w: f32, label: &str) -> f32 {
    ui.fill(6.0, y + 5.0, w - 12.0, 1.0, 0.0, white(0x1A));
    let ry = y + 10.0;
    ui.row(ID_FOOTER, 0.0, ry, w, 28.0);
    ui.text_mid(10.0, ry + 14.0, label, 12.5, 400, white(0xE6), w - 20.0);
    ry + 28.0
}

// Keep percentages separate from device names so a long name never hides the level.
fn draw_batteries(ui: &mut Ui, st: &State, y: f32) -> f32 {
    let unknown = st.bt_devs.iter().flatten().filter(|d| {
        st.bt == Some(true) && d.connected && !st.devices.iter().any(|b| b.name.eq_ignore_ascii_case(&d.name))
    });
    let count = usize::from(st.pc.is_some()) + st.devices.len() + unknown.clone().count();
    if count == 0 {
        return y;
    }
    let cols = count.min(2);
    let width = (ui.w - 12.) / cols as f32;
    let h = count.div_ceil(cols) as f32 * 30.;
    ui.hit(ID_ENERGY, 0., y, ui.w, h);
    let mut i = 0;
    let mut cell = |name: &str, value: &str, tint| {
        let x = 6. + (i % cols) as f32 * width;
        let cy = y + (i / cols) as f32 * 30. + 15.;
        ui.glyph(x + 12., cy, '\u{E83F}', 14., tint);
        let tw = ui.smooth_label_width(value, 12.);
        ui.smooth_label_mid(x + 25., cy, name, 12., white(224), Some(width - tw - 40.));
        ui.smooth_label_mid(x + width - tw - 7., cy, value, 12., white(248), Some(tw + 2.));
        i += 1;
    };
    if let Some(pc) = &st.pc {
        let pct = pc.split_whitespace().nth(1).unwrap_or("–");
        cell("PC", pct, if pc.contains('+') { (132, 232, 166, 255) } else { white(210) });
    }
    for d in &st.devices {
        let text = if d.known { format!("{}%", d.level) } else { "–".to_owned() };
        let tint = if !d.known {
            white(145)
        } else if d.level <= 20 {
            (255, 142, 117, 255)
        } else {
            (132, 232, 166, 255)
        };
        cell(&d.name, &text, tint);
    }
    for d in unknown {
        cell(&d.name, "–", white(145));
    }
    y + h + 8.
}

fn tile(ui: &mut Ui, x: f32, y: f32, w: f32, _h: f32) {
    ui.fill(x + 12., y - 3., w - 24., 0.8, 0.4, white(38));
}

fn chevron(ui: &mut Ui, x: f32, y: f32) {
    let mut p = tiny_skia::PathBuilder::new();
    p.move_to(x - 1.6, y - 3.5);
    p.line_to(x + 1.6, y);
    p.line_to(x - 1.6, y + 3.5);
    ui.mark(p, white(169), 1.45);
}

fn symbol(ui: &mut Ui, id: u32, x: f32, y: f32, fallback: char) {
    let ink = white(252);
    let mut p = tiny_skia::PathBuilder::new();
    match id {
        ID_WIFI_DOT => ui.wifi(x - 10., y - 7., 20., 15., 3, false),
        ID_BT_DOT => {
            p.move_to(x - 5., y - 5.);
            p.line_to(x + 5., y + 4.);
            p.line_to(x, y + 9.);
            p.line_to(x, y - 9.);
            p.line_to(x + 5., y - 4.);
            p.line_to(x - 5., y + 5.);
            ui.mark(p, ink, 1.85);
        }
        ID_DARK => {
            p.move_to(x + 8., y + 2.);
            p.cubic_to(x + 5., y + 12., x - 9., y + 9., x - 8., y - 1.);
            p.quad_to(x - 7., y - 8., x - 1., y - 8.);
            p.cubic_to(x - 4., y - 1., x + 2., y + 4., x + 8., y + 2.);
            p.close();
            ui.mark(p, ink, 0.);
        }
        ID_POWER_DOT => {
            p.move_to(x + 3., y - 10.);
            p.line_to(x - 7., y + 1.);
            p.line_to(x - 1., y + 1.);
            p.line_to(x - 3., y + 10.);
            p.line_to(x + 7., y - 2.);
            p.line_to(x + 1., y - 2.);
            p.close();
            ui.mark(p, ink, 0.);
        }
        ID_STAGE => {
            for dy in [-8., -2., 4.] {
                ui.fill(x - 10., y + dy, 4., 4., 1., ink);
            }
            ui.fill(x - 4., y - 8., 14., 16., 2.5, ink);
        }
        ID_OVERVIEW => {
            for (a, b, w, h) in [(-10., -8., 11., 9.), (3., -8., 7., 9.), (-10., 3., 7., 5.), (-1., 3., 11., 5.)] {
                ui.fill(x + a, y + b, w, h, 1.6, ink);
            }
        }
        ID_NOTIFICATIONS => {
            p.move_to(x - 8., y + 5.);
            p.cubic_to(x - 4., y + 1., x - 8., y - 8., x, y - 8.);
            p.cubic_to(x + 8., y - 8., x + 4., y + 1., x + 8., y + 5.);
            p.close();
            ui.mark(p, ink, 0.);
            ui.line(x - 1., y + 7.5, x + 1., y + 7.5, 2.4, ink);
        }
        ID_MIXER => {
            for (a, b) in [(-7., 2.), (0., -4.), (7., 3.)] {
                ui.line(x + a, y - 8., x + a, y + 8., 1.6, ink);
                ui.circle(x + a, y + b, 2.7, ink);
            }
        }
        ID_SAVER_DOT => {
            p.move_to(x - 6., y + 5.);
            p.quad_to(x - 9., y - 5., x + 9., y - 9.);
            p.quad_to(x + 9., y + 10., x - 4., y + 6.);
            p.line_to(x + 4., y - 4.);
            p.close();
            ui.mark(p, ink, 0.);
            ui.line(x - 9., y + 9., x - 4., y + 3., 1.8, ink);
        }
        _ => ui.glyph(x, y, fallback, 18., ink),
    }
}

/// Round icon button (toggles) and title/subtitle beside it (opens more).
#[allow(clippy::too_many_arguments)]
fn toggle(ui: &mut Ui, x: f32, y: f32, w: f32, g: char, title: &str, sub: &str, on: bool, dot_id: u32, text_id: u32) {
    let cy = y + 28.5;
    ui.hit(text_id, x, y, w, 57.);
    ui.hit(dot_id, x + 4., y + 6., 44., 45.);
    if y == 0. {
        ui.fill(x + 11., y + 60., w - 22., 0.7, 0.35, white(32));
    }
    let cx = x + 26.;
    let active = match dot_id {
        ID_DARK => (125, 91, 235, 255),
        ID_POWER_DOT => (48, 177, 105, 255),
        _ => ACCENT4,
    };
    ui.circle(cx, cy, 18., if on { active } else { (14, 26, 47, 90) });
    // The icon is part of the card. Only the outer glass carries a rim.
    symbol(ui, dot_id, cx, cy, g);
    if text_id != dot_id {
        chevron(ui, x + w - 12., cy);
    }
    ui.heading(x + 51., cy - 9., title, 13.5, Some(w - 70.));
    ui.smooth_label_mid(x + 51., cy + 10., sub, 12., white(204), Some(w - 70.));
}

/// Keep the whole 26 DIP row interactive, including the glyph and the track ends.
fn slider(ui: &mut Ui, id: u32, x: f32, y: f32, w: f32, v: f32, g: char, lift: f32) {
    ui.hit(id, x, y - 3., w, 32.);
    let v = v.clamp(0., 1.);
    let sun = g == '\u{E706}';
    let cy = y + 13.;
    let left = x + TRACK_INSET;
    let span = w - TRACK_INSET;
    let cx = left + THUMB + (span - 2. * THUMB) * v;
    let r = THUMB + 2.8 * lift;
    let track = (left + THUMB - r, cy - r, span + 2. * (r - THUMB), 2. * r);
    let (tx, ty, tw, th) = track;
    let width = cx + r - tx;
    let (a, b, c) = if sun { (255, 193, 69) } else { (90, 186, 255) };
    let energy = lift.max(0.);
    ui.fill(tx, ty, tw, th, r, (3, 8, 20, 119));
    ui.outline(tx, ty, tw, th, r, 0.9, white(52));
    ui.fill(tx, ty, width, th, r, (247, 249, 255, 243));
    ui.light((tx, ty, width, th), r, (cx, cy), 94., (a, b, c, (19. + energy * 100.) as u8), 0);
    if energy > 0. {
        ui.light(track, r, (cx, cy), 58., (a, b, c, (energy * 76.) as u8), 205);
        // A convex highlight stays centred at the actual input point even at 0 and 100%.
        let lens = r - 1.6;
        ui.circle(cx, cy, lens, white((90. * energy) as u8));
        ui.outline(cx - lens, cy - lens, 2. * lens, 2. * lens, lens, 1.2, white((235. * energy) as u8));
        ui.light(
            (cx - lens, cy - lens, 2. * lens, 2. * lens),
            lens,
            (cx - 3., cy - lens),
            lens * 1.5,
            white((187. * energy) as u8),
            0,
        );
    }
    let x = left + THUMB;
    let ink = (38, 49, 67, 255);
    if id == ID_MIC {
        ui.fill(x - 2.5, cy - 7., 5., 9., 2.5, ink);
        ui.line(x, cy + 3., x, cy + 7., 1.4, ink);
        ui.line(x - 3., cy + 7., x + 3., cy + 7., 1.4, ink);
        let mut p = tiny_skia::PathBuilder::new();
        p.move_to(x - 5., cy - 1.);
        p.cubic_to(x - 5., cy + 6., x + 5., cy + 6., x + 5., cy - 1.);
        ui.mark(p, ink, 1.3);
    } else if sun {
        let core = 2.45 + 1.5 * v + 0.45 * lift;
        ui.circle(x, cy, core, ink);
        for i in 0..8 {
            let (dy, dx) = (i as f32 * std::f32::consts::FRAC_PI_4 + v * 0.68).sin_cos();
            let start = core + 1.7;
            let end = start + 1.05 + 1.65 * v + lift;
            ui.line(x + start * dx, cy + start * dy, x + end * dx, cy + end * dy, 1.35, ink);
        }
    } else {
        let k = 1. + 0.12 * lift;
        let mut p = tiny_skia::PathBuilder::new();
        p.move_to(x - 7. * k, cy - 2.5 * k);
        p.line_to(x - 4. * k, cy - 2.5 * k);
        p.line_to(x, cy - 6. * k);
        p.line_to(x, cy + 6. * k);
        p.line_to(x - 4. * k, cy + 2.5 * k);
        p.line_to(x - 7. * k, cy + 2.5 * k);
        p.close();
        ui.mark(p, ink, 0.);
        if v <= 0.001 {
            ui.line(x + 3., cy - 2., x + 7., cy + 2., 1.4, ink);
            ui.line(x + 3., cy + 2., x + 7., cy - 2., 1.4, ink);
        } else {
            for i in 0..3 {
                let strength = (3. * v - i as f32).clamp(0., 1.);
                if i > 0 && strength == 0. {
                    break;
                }
                let r = (1.7 + i as f32 * 2.1 + 0.65 * strength) * k;
                let mut p = tiny_skia::PathBuilder::new();
                p.move_to(x + 1. + r * 0.79, cy - r);
                p.quad_to(x + 1. + r * 1.48, cy, x + 1. + r * 0.79, cy + r);
                ui.mark(p, (38, 49, 67, if i == 0 { 255 } else { (strength * 255.) as u8 }), 1.36);
            }
        }
    }
}
