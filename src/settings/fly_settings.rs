//! MacDock Settings: every setting in one floating window, applied as it changes.
//!
//! The window keeps its own copy of the config for drawing and sends each change to the app as
//! `Ev::Settings`; the app writes it into the dock's config (the one that gets saved) and redoes what
//! depends on it. Menu bar, desktop widgets, the Alt+Tab switcher and the Claude login option are set up at
//! start, so changing them lights up "Restart MacDock". Close / minimize / full screen are macOS traffic
//! lights; the title row drags the window.

use crate::config::{self, Config};
use crate::flyout::{white, Cmd, Content, Ui};
use crate::i18n::{t, LANGUAGES};
use crate::{push, Ev};
use windows::Win32::Foundation::HWND;

#[path = "schema.rs"]
mod schema;
#[path = "widgets_ui.rs"]
mod widgets_ui;

pub use schema::{apply, defaults_differing, Change, Key, EFFECTS, EFFECT_NAMES};
pub(crate) use widgets_ui::{button, button_red, slider, traffic_lights};

use crate::dock::quick::editor::{self, Edit, Editor};
#[cfg(test)]
use schema::{id_of, needs_restart, reset_animations, MATERIALS};
use schema::{
    pane_groups, restart_state, value_of, Row, ALL, CHOICES, CUSTOM_RGB, LYRIC_CUSTOM, OPTICS, PANES, POS_NAMES,
    TINT_CUSTOM,
};
#[cfg(test)]
use widgets_ui::font_menu_layout;
use widgets_ui::{action, font_name, miniature, pick_colour};

const ID_DIAGNOSTICS: u32 = 126;
const ID_CHECK: u32 = 116;
const ID_RESTART: u32 = 100;
const ID_RESET_ALL: u32 = 103;
const ID_OVERVIEW: u32 = 105;
const ID_NOTICES: u32 = 106;
const ID_WIDGETS: u32 = 104;
const ID_CLOSE: u32 = 110;
const ID_MIN: u32 = 111;
const ID_ZOOM: u32 = 112;
const ID_CHOICE: u32 = 200; // 200 + option index
const ID_LANGUAGE: u32 = 113;
const ID_FONT: u32 = 114;
const ID_DOCK_POS: u32 = 115;

const W: f32 = 768.0;
const COL_GAP: f32 = 30.0;
const SWITCH_H: f32 = 31.0;
const SLIDER_H: f32 = 56.0;
const CHOICE_H: f32 = 44.0;
const GROUP_R: f32 = 16.0;
const INSET: f32 = 16.0;
/// the title row, which drags the window
const TITLE_H: f32 = 22.0;

/// Navigation order and localized titles.
const ID_PANE: u32 = 120; // 120 + page
const SIDE_W: f32 = 170.0;
/// Reserve enough space for the Dock controls at the same window height.
const PANE_H: f32 = 606.0;

fn claude_login_present() -> bool {
    std::env::var_os("USERPROFILE")
        .is_some_and(|h| std::path::PathBuf::from(h).join(".claude").join(".credentials.json").is_file())
}

pub struct Settings {
    editor: Option<Box<Editor>>,
    advanced: bool,
    claude_login: bool,
    cfg: Config,
    /// the restart-only settings as this process started with them
    started: [bool; 4],
    /// "Reset to Defaults" was clicked once: the next click on it resets
    confirm_reset: bool,
    /// the sidebar page shown
    pane: usize,
}

impl Settings {
    pub fn new(cfg: &Config) -> Settings {
        Settings {
            editor: None,
            advanced: false,
            claude_login: claude_login_present(),
            cfg: cfg.clone(),
            started: restart_state(cfg),
            confirm_reset: false,
            pane: 0,
        }
    }

    /// The restart-only settings this process is actually running with.
    pub fn set_started(&mut self, started: [bool; 4]) {
        self.started = started;
    }

    fn restart_due(&self) -> bool {
        restart_state(&self.cfg) != self.started
    }

    fn value(&self, k: Key) -> f64 {
        value_of(&self.cfg, k)
    }

    fn label(&self, k: Key) -> String {
        let v = self.value(k);
        match k {
            Key::IconSize | Key::DockGap => crate::i18n::fmt!("{v:.0} px", "{v:.0} 像素"),
            Key::Magnify => {
                if v <= 1.001 {
                    t("Off").into()
                } else {
                    format!("{v:.2}×")
                }
            }
            Key::GenieMs | Key::HideDelay => crate::i18n::fmt!("{:.2} s", "{:.2} 秒", v / 1000.0),
            Key::MagnifySpeed | Key::HideSpeed => format!("{v:.2}×"),
            k if OPTICS.contains(&k) => format!("{v:.0}%"),
            Key::MenuBarOpacity => format!("{v:.0}%"),
            Key::LyricSize | Key::StockSat => format!("{v:.0}%"),
            Key::DockIceRefract => format!("{v:.0}% ({:.1}×)", v / 100.0),
            Key::DockTintStrength => format!("{:.0}%", v * 100.0),
            _ => String::new(),
        }
    }

    /// A slider's min and max as drawn; None for switches and choices.
    fn range(k: Key) -> Option<(f64, f64)> {
        if k == Key::IconSize {
            return Some(config::ICON_SIZE);
        }
        if k == Key::DockGap {
            return Some(config::DOCK_GAP);
        }
        if OPTICS.contains(&k) {
            return Some((0., 100.));
        }
        if k == Key::MenuBarOpacity {
            return Some((0., 100.));
        }
        if k == Key::DockIceRefract {
            return Some((0., 300.));
        }
        if k == Key::LyricSize {
            return Some((60., 140.));
        }
        if k == Key::StockSat {
            return Some((20., 100.));
        }
        let mut every = Config::default();
        (every.dock_tint, every.seasonal) = ("color".into(), "on".into());
        (every.menu_bar, every.ai_usage, every.app_switcher, every.genie) = (true, true, true, true);
        (0..PANES.len()).flat_map(|p| pane_groups(p, &every)).flat_map(|(_, rows)| rows).find_map(|r| match r {
            Row::Slider(key, _, lo, hi) if key == k => Some((lo, hi)),
            _ => None,
        })
    }

    fn key_of(id: u32) -> Option<Key> {
        ALL.get(id.checked_sub(1)? as usize).copied()
    }

    fn slider_of(id: u32) -> Option<(Key, f64, f64)> {
        let k = Self::key_of(id)?;
        Self::range(k).map(|(lo, hi)| (k, lo, hi))
    }

    fn set(&mut self, k: Key, v: f64, done: bool) {
        if apply(&mut self.cfg, k, v) || done {
            if k == Key::Language {
                crate::i18n::set(&self.cfg.language); // this window redraws before the app sees the change
            }
            if k == Key::InterfaceFont {
                crate::gfx::set_interface_font(&self.cfg.interface_font);
            }
            push(Ev::Settings(Change::Set(k, v, done)));
        }
    }

    fn slide(&mut self, id: u32, fx: f32, done: bool) {
        let Some((k, lo, hi)) = Self::slider_of(id) else { return };
        self.set(k, lo + (hi - lo) * fx.clamp(0.0, 1.0) as f64, done);
    }
}

impl Content for Settings {
    fn fixed_height(&self) -> Option<f32> {
        Some(TITLE_H + 14. + PANE_H)
    }
    // This window has no backdrop blur. Keep desktop text out of the reading surface.
    fn panel_fill(&self) -> (u8, u8, u8, u8) {
        (26, 28, 34, 255)
    }
    fn editing_apps(&self) -> bool {
        self.editor.is_some()
    }
    fn quick_editor(&mut self, editor: Editor) {
        self.pane = 2;
        self.editor = Some(Box::new(editor));
    }
    fn escape(&mut self) -> Cmd {
        if self.editor.take().is_some() {
            Cmd::None
        } else {
            Cmd::Close
        }
    }
    fn right_click(&mut self, id: u32) -> Cmd {
        if let Some(ed) = &self.editor {
            ed.remove(id);
        }
        Cmd::None
    }
    fn drop_on(&mut self, a: u32, b: u32) {
        if let Some(ed) = &self.editor {
            ed.move_to(a, b);
        }
    }
    fn app_drop(&mut self, id: u32, path: String) {
        if let Some(ed) = &mut self.editor {
            ed.file(id, path);
        }
    }
    fn sync_settings(&mut self, c: &Config) {
        self.cfg = c.clone();
    }
    fn width(&self) -> f32 {
        W
    }

    fn padding(&self) -> (f32, f32) {
        (20.0, 14.0)
    }

    fn drag_area(&self, _x: f32, y: f32) -> bool {
        y < TITLE_H + 11.0
    }

    fn redraw_on_move(&self) -> bool {
        false // rows light up per spot; a slider being dragged redraws through the press
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        let cw = ui.w;
        let top = TITLE_H + 14.;
        let bottom = top + PANE_H;
        let due = self.restart_due();
        // A single tinted material for the navigation column.
        if let Some(path) = crate::gfx::rrect(-11., -5., SIDE_W + 22., bottom + 10., 17.) {
            ui.gradient(
                &path,
                (-11., 0.),
                (SIDE_W, bottom),
                &[(0., (66, 97, 153, 124)), (0.47, (74, 86, 127, 89)), (1., (74, 63, 111, 62))],
            );
        }
        ui.outline(-11., -5., SIDE_W + 22., bottom + 10., 17., 0.85, white(26));
        traffic_lights(ui, TITLE_H / 2. + 4.);
        miniature(ui, (SIDE_W - 139.) / 2., 53., &self.cfg, self.pane);
        let brand = "MacDock";
        ui.text_mid((SIDE_W - ui.text_w(brand, 18., 650)) * 0.5, 160., brand, 18., 650, white(252), SIDE_W);
        let mut sy = 193.;
        for (i, &name) in PANES.iter().enumerate() {
            let current = i == self.pane;
            let hot = ui.hit(ID_PANE + i as u32, 0., sy, SIDE_W, 38.);
            if current {
                if let Some(path) = crate::gfx::rrect(0., sy, SIDE_W, 38., 12.) {
                    ui.gradient(
                        &path,
                        (0., sy),
                        (SIDE_W, sy + 38.),
                        &[(0., (36, 142, 255, 244)), (1., (40, 103, 234, 240))],
                    );
                }
                ui.outline(0., sy, SIDE_W, 38., 12., 0.8, white(59));
            } else if hot {
                ui.fill(0., sy, SIDE_W, 38., 12., white(22));
            }
            let col = if current { white(255) } else { (185, 206, 244, 255) };
            let cy = sy + 19.;
            match i {
                0 => {
                    ui.outline(11., cy - 6., 20., 12., 4., 1.4, col);
                    for j in 0..3 {
                        ui.fill(14. + j as f32 * 5.2, cy - 2., 3.6, 4., 1., col);
                    }
                }
                1 => {
                    ui.outline(11., cy - 7., 20., 14., 3., 1.4, col);
                    ui.line(12., cy - 2., 30., cy - 2., 1.2, col);
                    ui.circle(26., cy - 4.5, 0.8, col);
                }
                2 => {
                    ui.outline(11., cy - 8., 20., 14., 3., 1.4, col);
                    ui.line(21., cy + 6., 21., cy + 9., 1.4, col);
                    ui.line(16., cy + 9., 26., cy + 9., 1.4, col);
                }
                4 => {
                    ui.outline(12., cy - 8., 14., 13., 4., 1.4, col);
                    ui.outline(17., cy - 4., 13., 12., 4., 1.4, col);
                }
                5 => {
                    for (dy, x) in [(-5., 17.), (5., 25.)] {
                        ui.line(12., cy + dy, x - 3., cy + dy, 1.4, col);
                        ui.line(x + 3., cy + dy, 30., cy + dy, 1.4, col);
                        ui.outline(x - 2.8, cy + dy - 2.8, 5.6, 5.6, 2.8, 1.4, col);
                    }
                }
                _ => ui.glyph(21., cy, '\u{E713}', 18., col),
            }
            ui.text_mid(
                42.,
                cy,
                t(name),
                14.,
                if current { 600 } else { 450 },
                white(if current { 255 } else { 225 }),
                SIDE_W - 48.,
            );
            sy += 44.;
        }
        if due {
            let msg = t("Restart Dock to apply the menu bar, widgets and Alt+Tab changes.");
            let mh = ui.wrapped_lines(msg, 11.5, 400, SIDE_W - 8.0).len() as f32 * ui.line_h(11.5, 400);
            ui.text_wrap(4.0, bottom - 40.0 - mh - 8.0, msg, 11.5, 400, white(0xD9), SIDE_W - 8.0);
            button(ui, ID_RESTART, 0.0, bottom - 30.0, SIDE_W, t("Restart Dock"), true);
        }

        // the page
        let x = SIDE_W + COL_GAP;
        let pw = cw - x;
        if let Some(ed) = self.editor.as_mut() {
            ed.draw(ui, x, pw);
            return bottom;
        }
        let captions = [
            "Dock behavior, apps and motion",
            "Status items and system controls",
            "Window groups, widgets and weather",
            "Language, search and shortcuts",
            "One material across your desktop",
            "Music, shortcuts and window actions",
        ];
        ui.text_mid(x + 5., 19., t(PANES[self.pane]), 23., 700, white(250), pw);
        ui.text_mid(x + 6., 47., t(captions[self.pane]), 12.5, 400, (203, 215, 237, 195), pw);
        if self.pane == 0 {
            action(ui, 9102, x + pw - 244., 6., 244., '\u{E8B5}', "Import taskbar pins", false);
        }
        if self.pane == 3 {
            action(ui, ID_DIAGNOSTICS, x + pw - 212., 6., 212., '\u{E9D9}', "System diagnostics", false);
        }
        let stage_options = self.pane == 2 && self.cfg.stage_manager;
        let mut y = if self.pane == 0 || stage_options { 68. } else { 76. };
        for (title, mut rows) in pane_groups(self.pane, &self.cfg) {
            if rows.iter().any(|row| matches!(row, Row::Switch(Key::ClaudeOAuth, _)))
                && self.cfg.claude_usage_oauth
                && !self.claude_login
            {
                rows.push(Row::Note("no Claude Code login"));
            }
            if self.pane == 4 && title.is_empty() {
                let half = (pw - 12.) / 2.;
                action(
                    ui,
                    117,
                    x,
                    y,
                    half,
                    '\u{E713}',
                    if self.advanced { "Hide adjustments" } else { "Fine tune" },
                    false,
                );
                action(ui, 118, x + half + 12., y, half, '\u{E777}', "Restore glass", false);
                y += 50.;
                if !self.advanced {
                    continue;
                }
            }
            let gap = if self.pane <= 1 || (stage_options && title != "Widgets") { 10. } else { 18. };
            y = self.group(ui, x, y, pw, title, &rows) + gap;
            if matches!(rows.first(), Some(Row::Switch(Key::Widgets, _))) && self.cfg.desktop_widgets && self.started[1]
            {
                action(ui, ID_WIDGETS, x, y - 10., pw, '\u{E70F}', "Edit Widgets…", false);
                y += 48.;
            }
        }
        let bw = (pw - 12.) / 2.;
        match self.pane {
            2 => {
                ui.text(x + 6., y, t("Quick actions"), 12.5, 600, (207, 220, 242, 211), pw);
                y += 22.;
                action(ui, ID_OVERVIEW, x, y, bw, '\u{E7C4}', "Mission Control", false);
                action(ui, ID_NOTICES, x + bw + 12., y, bw, '\u{EA8F}', "Notification Center", false);
                y += 48.;
            }
            3 => {
                ui.text(
                    x + 6.,
                    y,
                    &format!("MacDock  {}", crate::update::VERSION),
                    12.5,
                    600,
                    (207, 220, 242, 211),
                    pw,
                );
                y += 22.;
                action(ui, ID_CHECK, x, y, bw, '\u{E895}', "Check for updates", false);
                y += 48.;
                action(ui, 119, x + bw + 12., y - 48., bw, '\u{E735}', "Star on GitHub", false);
                if !due {
                    action(ui, ID_RESTART, x, y, bw, '\u{E72C}', "Restart Dock", false);
                }
                let bx = if due { x } else { x + bw + 12. };
                if self.confirm_reset {
                    button_red(ui, ID_RESET_ALL, bx, y + 5., bw, t("Click again to reset"));
                } else {
                    action(ui, ID_RESET_ALL, bx, y, bw, '\u{E777}', "Reset to Defaults", true);
                }
                y += 48.;
            }
            _ => {}
        }
        debug_assert!(y <= bottom, "Settings page {} exceeds its layout: {y}", self.pane);
        bottom
    }

    fn press(&mut self, id: u32, fx: f32) {
        self.slide(id, fx, false);
    }

    fn drag(&mut self, id: u32, fx: f32) {
        self.slide(id, fx, false);
    }

    fn release(&mut self, id: u32, fx: f32) {
        self.slide(id, fx, true);
    }

    fn click_at(&mut self, id: u32, fx: f32, owner: HWND, anchor: (i32, i32)) -> Cmd {
        if self.editor.is_some() {
            if id == editor::DONE {
                self.editor = None;
                return Cmd::None;
            }
            if id == editor::TAP {
                push(Ev::Settings(Change::Quick(Edit::Tap, owner, anchor)));
                return Cmd::None;
            }
            if let Some(i) = editor::index(id) {
                push(Ev::Settings(Change::Quick(Edit::Pick(i), owner, anchor)));
                return Cmd::None;
            }
        }
        if matches!(id, 9100 | 9101) {
            crate::push(crate::Ev::Settings(Change::Quick(
                if id == 9100 { Edit::Trigger } else { Edit::Open },
                owner,
                anchor,
            )));
            return Cmd::None;
        }
        let (key, options): (Key, Vec<&str>) = match id {
            ID_LANGUAGE => (Key::Language, LANGUAGES.iter().map(|&(_, name)| t(name)).collect()),
            ID_DOCK_POS => (Key::DockPosition, POS_NAMES.iter().copied().map(t).collect()),
            ID_FONT => (Key::InterfaceFont, (0..crate::gfx::interface_fonts().len()).map(font_name).collect()),
            _ if id
                == ID_CHOICE
                    + 10 * CHOICES.iter().position(|&k| k == Key::DockTintColor).unwrap() as u32
                    + TINT_CUSTOM as u32 =>
            {
                if let Some(rgb) =
                    pick_colour(owner, config::tint_rgb(&self.cfg.dock_tint_color).unwrap_or((10, 132, 255)))
                {
                    self.set(
                        Key::DockTintColor,
                        CUSTOM_RGB + ((rgb.0 as u32) << 16 | (rgb.1 as u32) << 8 | rgb.2 as u32) as f64,
                        true,
                    );
                }
                return Cmd::None;
            }
            _ if id
                == ID_CHOICE
                    + 10 * CHOICES.iter().position(|&k| k == Key::LyricColor).unwrap() as u32
                    + LYRIC_CUSTOM as u32 =>
            {
                if let Some(rgb) = pick_colour(owner, config::lyric_rgb(&self.cfg.lyric_color)) {
                    self.set(
                        Key::LyricColor,
                        CUSTOM_RGB + ((rgb.0 as u32) << 16 | (rgb.1 as u32) << 8 | rgb.2 as u32) as f64,
                        true,
                    );
                }
                return Cmd::None;
            }
            _ => return self.click(id, fx),
        };
        let selected = self.value(key) as usize;
        if let Some(choice) = widgets_ui::popup_menu(owner, anchor, &options, selected, id == ID_FONT) {
            self.set(key, choice as f64, true);
        }
        Cmd::None
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        // a second click on Reset to Defaults confirms it; anything else in between cancels
        let confirming = std::mem::take(&mut self.confirm_reset);
        match id {
            117 => self.advanced = !self.advanced,
            118 => self.set(Key::GlassStyle, 0., true),
            119 => crate::support::open(),
            9102 => push(Ev::Settings(Change::ImportPins)),
            ID_RESET_ALL if !confirming => self.confirm_reset = true,
            ID_RESET_ALL => {
                for (k, v) in defaults_differing(&self.cfg) {
                    apply(&mut self.cfg, k, v);
                }
                crate::i18n::set(&self.cfg.language);
                push(Ev::Settings(Change::ResetAll));
            }
            ID_CLOSE => return Cmd::Close,
            ID_MIN => return Cmd::Minimize,
            ID_ZOOM => return Cmd::Zoom,
            ID_DIAGNOSTICS => crate::diagnostics::open(),
            ID_CHECK => crate::update::check(true),
            ID_RESTART => push(Ev::Settings(Change::Restart)),
            _ if (ID_PANE..ID_PANE + PANES.len() as u32).contains(&id) => {
                self.editor = None;
                self.pane = (id - ID_PANE) as usize;
            }
            ID_OVERVIEW => crate::overview::open(),
            ID_NOTICES => push(Ev::Notices),
            ID_WIDGETS if self.cfg.desktop_widgets && self.started[1] => {
                push(Ev::Settings(Change::EditWidgets(usize::MAX)))
            }
            _ if (ID_CHOICE..ID_CHOICE + 10 * CHOICES.len() as u32).contains(&id) => {
                let offset = id - ID_CHOICE;
                self.set(CHOICES[(offset / 10) as usize], (offset % 10) as f64, true)
            }
            _ => {
                if let Some(k) = Self::key_of(id).filter(|&k| Self::range(k).is_none()) {
                    let v = if self.value(k) >= 0.5 { 0.0 } else { 1.0 };
                    self.set(k, v, true);
                }
            }
        }
        Cmd::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_colour_from_the_picker() {
        let mut c = Config::default();
        assert!(apply(&mut c, Key::DockTintColor, CUSTOM_RGB + 0x12AB34 as f64));
        assert_eq!((c.dock_tint.as_str(), c.dock_tint_color.as_str()), ("color", "#12AB34"));
        assert_eq!(value_of(&c, Key::DockTintColor), TINT_CUSTOM as f64);
        assert!(!apply(&mut c, Key::DockTintColor, TINT_CUSTOM as f64), "Custom… alone changes nothing");
        assert!(apply(&mut c, Key::DockTintColor, 1.0));
        assert_eq!(c.dock_tint_color, "purple");
    }

    #[test]
    fn switches_toggle_and_sliders_clamp() {
        let mut c = Config::default();
        assert!(apply(&mut c, Key::SecondaryDocks, 0.0));
        assert!(!c.secondary_docks);
        assert!(apply(&mut c, Key::SecondaryDocks, 1.0));
        assert!(c.secondary_docks);
        assert!(!c.hide_maximized);
        assert!(apply(&mut c, Key::HideMaximized, 1.0));
        assert!(c.hide_maximized && !c.auto_hide);
        assert_eq!(value_of(&c, Key::HideMaximized), 1.);
        assert!(apply(&mut c, Key::AutoHide, 1.0));
        assert!(c.auto_hide);
        assert!(!apply(&mut c, Key::AutoHide, 1.0));
        apply(&mut c, Key::GenieMs, 99999.0);
        assert_eq!(c.genie_ms, config::GENIE_MS.1);
        apply(&mut c, Key::IconSize, 47.6);
        assert_eq!(c.icon_size, 48.0);
        assert!(apply(&mut c, Key::Language, 2.0));
        assert_eq!(c.language, "id");
        assert!(apply(&mut c, Key::Language, 3.0));
        assert_eq!(c.language, "zh-CN");
        c.reduce_motion = true;
        reset_animations(&mut c);
        assert!(!c.reduce_motion);
        assert_eq!(c.genie_ms, 500.0);
    }

    #[test]
    fn font_menu_fits_the_work_area() {
        assert_eq!(font_menu_layout(100, 0, 900, 96), (100, 280, false));
        assert_eq!(font_menu_layout(830, 0, 900, 96), (804, 280, true));
        assert_eq!(font_menu_layout(-90, -400, 0, 144), (-129, 259, true));
        assert_eq!(font_menu_layout(140, 0, 300, 96), (140, 152, false));
    }

    #[test]
    fn glass_and_size_controls_round_trip() {
        let mut c = Config::default();
        for n in 0..5 {
            apply(&mut c, Key::GlassStyle, n as f64);
            assert_eq!(c.glass, MATERIALS[n]);
            assert_eq!(value_of(&c, Key::GlassStyle), n as f64);
        }
        apply(&mut c, Key::Glow, 420.);
        assert_eq!(c.glass[4], 100);
        apply(&mut c, Key::IconSize, 200.);
        assert_eq!(c.icon_size, 128.);
        assert!(Settings::slider_of(id_of(Key::IconSize)).is_some());
        assert!(Settings::slider_of(id_of(Key::Glow)).is_some());
    }
    #[test]
    fn reset_all_brings_every_setting_back() {
        let mut c = Config::default();
        assert!(defaults_differing(&c).is_empty());
        c.pinned = vec!["x.exe".into()];
        apply(&mut c, Key::IconSize, 80.0);
        apply(&mut c, Key::WindowFan, 0.0);
        apply(&mut c, Key::Language, 2.0);
        apply(&mut c, Key::ReduceMotion, 1.0);
        let diff = defaults_differing(&c);
        assert_eq!(diff.len(), 4);
        assert!(diff.iter().any(|(k, _)| *k == Key::IconSize));
        for (k, v) in diff {
            apply(&mut c, k, v);
        }
        assert!(defaults_differing(&c).is_empty());
        assert_eq!(c.pinned, vec!["x.exe".to_string()]); // not a setting of this window
    }

    #[test]
    fn dock_gap_rounds_and_clamps() {
        let shown = |c: &Config| {
            pane_groups(0, c).iter().flat_map(|(_, rows)| rows).any(|r| matches!(r, Row::Slider(Key::DockGap, ..)))
        };
        let mut cfg = Config::default();
        assert!(shown(&cfg));
        assert!(Settings::slider_of(id_of(Key::DockGap)).is_some());
        cfg.dock_position = "right".into();
        assert!(!shown(&cfg));
        let mut c = Config::default();
        assert_eq!(c.dock_gap, 5.0, "use the calibrated bottom inset");
        assert!(apply(&mut c, Key::DockGap, 0.4));
        assert_eq!(c.dock_gap, 0.0);
        assert!(apply(&mut c, Key::DockGap, 99.0));
        assert_eq!(c.dock_gap, config::DOCK_GAP.1);
    }

    #[test]
    fn four_pages_route_every_switch() {
        let mut c = Config::default();
        c.stage_manager = true;
        c.menu_bar = true;
        c.ai_usage = true;
        c.app_switcher = true;
        let mut seen = Vec::new();
        for (page, count) in [14, 12, 4, 6, 1, 7].into_iter().enumerate() {
            let before = seen.len();
            for (_, rows) in pane_groups(page, &c) {
                for row in rows {
                    if let Row::Switch(k, _) = row {
                        assert!(!seen.contains(&k), "{k:?}");
                        assert_eq!(Settings::key_of(id_of(k)), Some(k));
                        let mut copy = c.clone();
                        let next = 1. - value_of(&copy, k);
                        assert!(apply(&mut copy, k, next), "{k:?}");
                        assert_eq!(value_of(&copy, k), next);
                        assert_eq!(restart_state(&copy) != restart_state(&c), needs_restart(k));
                        seen.push(k);
                    }
                }
            }
            assert_eq!(seen.len() - before, count);
        }
        assert_eq!(seen.len(), 44); // Win is now a segmented choice.
        for key in [Key::Stage, Key::MenuBar, Key::AiUsage, Key::Switcher] {
            apply(&mut c, key, 0.);
        }
        for page in 0..6 {
            for (_, rows) in pane_groups(page, &c) {
                assert!(!rows.iter().any(|r| matches!(
                    r,
                    Row::Switch(
                        Key::StageSidebar
                            | Key::StageIconsOnly
                            | Key::BatteryPct
                            | Key::MenuBarIme
                            | Key::AiUsage
                            | Key::ClaudeOAuth
                            | Key::TrayIcons
                            | Key::MenuBarFullscreen
                            | Key::ClockSeconds
                            | Key::BarAutoHide
                            | Key::AltBacktick
                            | Key::PerWindow
                            | Key::ThisScreen,
                        _
                    )
                )));
            }
        }
    }
    #[test]
    #[ignore = "offscreen settings layout in all supported languages"]
    fn stage_preview_switch_fits_with_the_widget_editor() {
        for lang in ["en", "zh-CN", "id"] {
            crate::i18n::set(lang);
            for sidebar in [false, true] {
                let mut c = Config::default();
                c.stage_manager = true;
                c.stage_sidebar = sidebar;
                c.desktop_widgets = true;
                let mut s = Settings::new(&c);
                s.pane = 2;
                for dpi in [1., 1.5, 2.] {
                    let (_, spots) = crate::flyout::pointer_preview(&mut s, dpi, None, None);
                    for id in [id_of(Key::StageIconsOnly), ID_WIDGETS, ID_OVERVIEW, ID_NOTICES] {
                        assert!(spots.iter().any(|a| a.id == id && a.y + a.h <= TITLE_H + 14. + PANE_H));
                    }
                    for (i, a) in spots.iter().enumerate() {
                        for b in &spots[i + 1..] {
                            assert!(
                                a.x + a.w <= b.x + 0.01
                                    || b.x + b.w <= a.x + 0.01
                                    || a.y + a.h <= b.y + 0.01
                                    || b.y + b.h <= a.y + 0.01
                            );
                        }
                    }
                }
            }
        }
        crate::i18n::set("en");
    }

    #[test]
    fn precipitation_menu_matches_settings() {
        let mut c = Config::default();
        for n in [1, 2, 3, 0] {
            assert!(apply(&mut c, Key::Snow, n as f64));
            assert_eq!(c.precipitation, EFFECTS[n]);
            assert_eq!(c.snow, n != 3);
        }
        for p in 0..PANES.len() {
            for (_, rows) in pane_groups(p, &c) {
                for row in rows {
                    assert!(!matches!(row, Row::Swatches(..) | Row::Dropdown(Key::InterfaceFont)));
                }
            }
        }
    }

    #[test]
    fn every_key_has_an_id() {
        for (i, k) in ALL.iter().enumerate() {
            assert_eq!(id_of(*k), i as u32 + 1);
            assert_eq!(Settings::key_of(i as u32 + 1), Some(*k));
        }
        assert!(ALL.len() < ID_RESTART as usize);
    }

    /// Render the window to target/settings.png and settings_id.png (cargo test snapshot -- --ignored).
    #[test]
    fn editor_dispatch() {
        let mut s = Settings::new(&Config::default());
        s.quick_editor(Editor::new(std::array::from_fn(|i| if i == 7 { None } else { Some((i.to_string(), None)) })));
        let event = || crate::EVENTS.with(|q| q.borrow_mut().pop());
        s.drop_on(9150, 9152);
        assert!(matches!(event(), Some(Ev::Settings(Change::Quick(Edit::Move(0, 2), _, _)))));
        s.drop_on(9150, 9157);
        assert!(matches!(event(), Some(Ev::Settings(Change::Quick(Edit::Move(0, 7), _, _)))));
        s.drop_on(9157, 9152);
        s.drop_on(9150, editor::DONE);
        s.drop_on(9150, 9150);
        s.right_click(9157);
        s.app_drop(9150, "D:/not-an-app.txt".into());
        assert!(event().is_none());
        s.right_click(9152);
        assert!(matches!(event(),Some(Ev::Settings(Change::Quick(Edit::Set(2,path),_,_))) if path.is_empty()));
        s.drop_on(9153, 9161);
        assert!(matches!(event(),Some(Ev::Settings(Change::Quick(Edit::Set(3,path),_,_))) if path.is_empty()));
        s.click_at(editor::TAP, 0., HWND::default(), (0, 0));
        assert!(matches!(event(), Some(Ev::Settings(Change::Quick(Edit::Tap, _, _)))));
        s.click_at(9157, 0., HWND::default(), (0, 0));
        assert!(matches!(event(), Some(Ev::Settings(Change::Quick(Edit::Pick(7), _, _)))));
        s.app_drop(9157, std::env::current_exe().unwrap().to_string_lossy().to_string());
        assert!(matches!(event(), Some(Ev::Settings(Change::Quick(Edit::Set(7, _), _, _)))));
        assert!(matches!(s.escape(), Cmd::None));
        assert!(!s.editing_apps());
        assert!(matches!(s.escape(), Cmd::Close));
    }

    #[test]
    #[ignore]
    fn editor_snapshot() {
        use windows::Win32::System::Com::*;
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        crate::i18n::set("zh-CN");
        crate::gfx::load_fonts();
        let mut cfg = Config::default();
        let path =
            std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("MacDock-Preview-V2/config.json");
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                cfg.quick = crate::dock::quick::Prefs::read(v["QuickSwitcher"].clone());
            }
        }
        let mut s = Settings::new(&cfg);
        let mut d = crate::dock::Dock::new(HWND::default(), cfg, crate::display::Display::primary());
        s.quick_editor(crate::dock::quick::editor_slots(&mut d));
        for dpi in [1., 1.25, 1.5, 2.] {
            let (_, spots) = crate::flyout::pointer_preview(&mut s, dpi, None, None);
            assert_eq!(spots.iter().filter(|p| editor::index(p.id).is_some()).count(), 8);
            for (i, a) in spots.iter().enumerate() {
                for b in &spots[i + 1..] {
                    assert!(
                        a.x + a.w <= b.x + 0.01
                            || b.x + b.w <= a.x + 0.01
                            || a.y + a.h <= b.y + 0.01
                            || b.y + b.h <= a.y + 0.01,
                        "overlap {} {}",
                        a.id,
                        b.id
                    );
                }
            }
        }
        let (w, h, px) = crate::flyout::snapshot(&mut s, 1.25);
        assert!(crate::gfx::save_png("target/quick-editor.png", w, h, &px));
    }

    #[test]
    #[ignore]
    fn rendered_controls_dispatch() {
        let mut c = Config::default();
        c.stage_manager = true;
        c.menu_bar = true;
        c.ai_usage = true;
        c.app_switcher = true;
        c.desktop_widgets = true;
        let mut s = Settings::new(&c);
        s.advanced = true;
        for page in 0..6 {
            s.click(ID_PANE + page, 0.);
            assert_eq!(s.pane, page as usize);
            let (_, spots) = crate::flyout::pointer_preview(&mut s, 1.25, None, None);
            for (i, a) in spots.iter().enumerate() {
                for b in &spots[i + 1..] {
                    assert!(
                        a.x + a.w <= b.x + 0.01
                            || b.x + b.w <= a.x + 0.01
                            || a.y + a.h <= b.y + 0.01
                            || b.y + b.h <= a.y + 0.01,
                        "overlapping controls {} and {}",
                        a.id,
                        b.id
                    );
                }
            }
            let hit = |id| {
                assert_eq!(
                    spots
                        .iter()
                        .filter(|p| p.id == id && p.w > 0. && p.h > 0. && p.y + p.h < TITLE_H + 14. + PANE_H)
                        .count(),
                    1,
                    "page {page} id {id}"
                )
            };
            for (_, rows) in pane_groups(s.pane, &c) {
                for row in rows {
                    if let Row::Switch(k, _) = row {
                        hit(id_of(k));
                        for want in [1. - value_of(&c, k), value_of(&c, k)] {
                            s.click(id_of(k), 0.);
                            assert_eq!(s.value(k), want);
                            let event = crate::EVENTS.with(|q| q.borrow_mut().pop());
                            assert!(matches!(event,Some(Ev::Settings(Change::Set(key,n,true))) if key==k && n==want));
                        }
                    }
                }
            }
            if page == 0 {
                hit(9102);
                let base = ID_CHOICE + 10 * CHOICES.iter().position(|&k| k == Key::DockPosition).unwrap() as u32;
                for i in [0u32, 2, 1] {
                    hit(base + i);
                    s.click(base + i, 0.);
                    assert_eq!(s.cfg.dock_position, config::POSITIONS[i as usize]);
                    assert!(
                        matches!(crate::EVENTS.with(|q|q.borrow_mut().pop()),Some(Ev::Settings(Change::Set(Key::DockPosition,v,true))) if v==i as f64)
                    );
                }
            }
            if page == 2 {
                for id in [
                    9100,
                    9101,
                    ID_WIDGETS,
                    ID_OVERVIEW,
                    ID_NOTICES,
                    ID_CHOICE,
                    ID_CHOICE + 1,
                    ID_CHOICE + 2,
                    ID_CHOICE + 3,
                ] {
                    hit(id);
                }
            }
            if page == 3 {
                for id in [ID_CHECK, ID_RESTART, ID_RESET_ALL, ID_LANGUAGE, ID_DIAGNOSTICS] {
                    hit(id);
                }
            }
        }
    }
    #[test]
    #[ignore]
    fn snapshot() {
        for (lang, file) in [("en", "settings"), ("id", "settings_id"), ("zh-CN", "settings_zh_cn")] {
            crate::i18n::set(lang);
            let mut s = Settings::new(&Config::default());
            s.cfg.menu_bar = true;
            s.cfg.ai_usage = true;
            s.cfg.stage_manager = true;
            s.cfg.stage_sidebar = true;
            s.cfg.language = lang.into();
            let (w, h, px) = crate::flyout::snapshot(&mut s, 1.25);
            let path = format!(r"{}\target\{file}.png", env!("CARGO_MANIFEST_DIR"));
            assert!(crate::gfx::save_png(&path, w, h, &px));
            for pane in 1..PANES.len() {
                s.pane = pane;
                s.advanced = true;
                let (w, h, px) = crate::flyout::snapshot(&mut s, 1.25);
                assert!(crate::gfx::save_png(&format!("{path}.{pane}.png"), w, h, &px));
            }
            s.pane = 0;
            if crate::gfx::interface_fonts().len() > 1 {
                assert!(apply(&mut s.cfg, Key::InterfaceFont, 1.0));
                crate::gfx::set_interface_font(&s.cfg.interface_font);
                assert_eq!(crate::gfx::ui_face(), s.cfg.interface_font);
                let (_, _, alternate) = crate::flyout::snapshot(&mut s, 1.25);
                assert_ne!(alternate.as_slice(), px.as_slice(), "font selection should repaint Settings");
                crate::gfx::set_interface_font("auto");
            }
        }
        crate::i18n::set("en");
    }
}

#[cfg(test)]
#[path = "settings_matrix.rs"]
mod matrix;
