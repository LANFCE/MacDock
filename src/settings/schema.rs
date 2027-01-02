//! 设置项键枚举、默认值/写入/读取规则与各分页分组定义。

use windows::Win32::Foundation::HWND;

use crate::config::{self, Config};
use crate::i18n::LANGUAGES;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Stage,
    StageSidebar,
    StageIconsOnly,
    IconSize,
    Magnify,
    AutoHide,
    HideMaximized,
    Recents,
    WindowFan,
    Downloads,
    Batteries,
    Tiles,
    Badges,
    HideTaskbar,
    MenuBar,
    Widgets,
    LyricSize,
    LyricColor,
    StockSat,
    Switcher,
    ThisScreen,
    PerWindow,
    UpdateCheck,
    WindowsLogo,
    GlassStyle,
    Transmission,
    Blur,
    Refraction,
    Highlight,
    Glow,
    RightDesktop,
    RightOverview,
    RightSnip,
    RightLock,
    DockStatus,
    MusicControls,
    DockIceGlass,
    DockIceRefract,
    MenuBarIme,
    MenuBarOpacity,
    WinSpotlight,
    /// Alt+Space opens Spotlight (main.rs registers the hotkey)
    SpotlightHotkey,
    BatteryPct,
    SecondaryDocks,
    AiUsage,
    ClaudeOAuth,
    TrayIcons,
    Genie,
    GenieMs,
    MagnifySpeed,
    HideDelay,
    HideSpeed,
    ReduceMotion,
    LiveGlass,
    LaunchBounce,
    LaunchExpand,
    BounceUntilOpened,
    /// index into config::TINTS
    DockTint,
    /// index into config::TINT_COLORS
    DockTintColor,
    DockTintStrength,
    /// the gap between the dock and the screen edge it sits on, in DIPs
    DockGap,
    /// 0 left, 1 bottom, 2 right
    DockPosition,
    /// 0 auto, 1 English, 2 Indonesian, 3 Simplified Chinese
    Language,
    InterfaceFont,
    /// 0 the Apps window, 1 the classic full-screen Launchpad
    LaunchpadStyle,
    /// 0 auto (December), 1 on, 2 off
    Seasonal,
    Snow,
    /// the menu bar goes solid while a maximized window is under it
    MenuBarSolid,
    DockHidden,
    /// 0 the fan of cards, 1 the picker (live previews)
    WindowPreview,
    WindowDots,
    ClickCycles,
    ConfirmClose,
    DockOverFullscreen,
    BarAutoHide,
    ClockSeconds,
    MenuBarFullscreen,
    /// Alt+` cycles through an app's windows while the switcher is on
    AltBacktick,
}

use crate::dock::quick::editor::Edit;
pub enum Change {
    Quick(Edit, HWND, (i32, i32)),
    /// a switch (value 0/1), a slider value or a choice; `done` is false while a slider is still being dragged
    Set(Key, f64, bool),
    /// every setting in this window back to its default (pinned apps, icons and widget layout stay)
    ResetAll,
    Restart,
    ImportPins,
    Open,
    /// the Edit Widgets window, with this tile picked (usize::MAX: none)
    EditWidgets(usize),
}

pub(super) const STYLES: [&str; 2] = ["apps", "classic"];
pub const EFFECTS: [&str; 4] = ["weather", "rain", "snow", "off"];
pub const EFFECT_NAMES: [&str; 4] = ["Weather sync", "Always rain", "Always snow", "Off"];
pub(super) const SEASONS: [&str; 3] = ["auto", "on", "off"];
pub(super) const PREVIEWS: [&str; 2] = ["fan", "picker"];
pub(super) const POS_NAMES: [&str; 3] = ["Left", "Bottom", "Right"];
/// the choice rows, in the order their option ids are numbered (ID_CHOICE + 10 * row + option)
pub(super) const MATERIALS: [[u8; 5]; 5] =
    [[50; 5], [78, 27, 65, 48, 45], [26, 86, 25, 35, 30], [68, 34, 78, 82, 70], [46, 45, 10, 12, 8]];
pub(super) const OPTICS: [Key; 5] = [Key::Transmission, Key::Blur, Key::Refraction, Key::Highlight, Key::Glow];
pub(super) const CHOICES: [Key; 10] = [
    Key::Snow,
    Key::GlassStyle,
    Key::LaunchpadStyle,
    Key::Seasonal,
    Key::DockTint,
    Key::DockTintColor,
    Key::WindowPreview,
    Key::WinSpotlight,
    Key::DockPosition,
    Key::LyricColor,
];
pub(super) const LYRIC_COLOR_NAMES: [&str; 6] = ["Gold", "White", "Blue", "Pink", "Green", "Custom…"];
pub(super) const LYRIC_CUSTOM: usize = 5;
pub(super) const TINT_COLOR_NAMES: [&str; 6] = ["Blue", "Purple", "Pink", "Orange", "Green", "Custom…"];
/// Tint colour option that opens the Windows colour picker (any colour)
pub(super) const TINT_CUSTOM: usize = 5;
/// A picked colour travels as a value: CUSTOM_RGB + 0xRRGGBB
pub(super) const CUSTOM_RGB: f64 = 1000.0;

/// Write a change into a config. Returns false if nothing changed.
pub fn apply(c: &mut Config, k: Key, v: f64) -> bool {
    let on = v >= 0.5;
    let before = (c.icon_size, c.magnify, c.genie_ms, c.magnify_speed, c.hide_delay_ms, c.hide_speed, c.dock_gap);
    let flag = match k {
        Key::WindowsLogo => Some(&mut c.windows_logo),
        Key::MenuBarOpacity => {
            let n = v.round().clamp(0., 100.) as u8;
            return std::mem::replace(&mut c.menu_bar_opacity, n) != n;
        }
        Key::DockIceRefract => {
            let n = v.round().clamp(0., 300.) as u16;
            return std::mem::replace(&mut c.dock_ice_refract, n) != n;
        }
        Key::LyricSize => {
            let n = v.round().clamp(60., 140.) as u8;
            return std::mem::replace(&mut c.lyric_size, n) != n;
        }
        Key::StockSat => {
            let n = v.round().clamp(20., 100.) as u8;
            return std::mem::replace(&mut c.stock_sat, n) != n;
        }
        Key::LyricColor => {
            let s = if v >= CUSTOM_RGB {
                format!("#{:06X}", (v - CUSTOM_RGB).round() as u32 & 0xFF_FFFF)
            } else if (v.round() as usize) < config::LYRIC_COLORS.len() {
                config::LYRIC_COLORS[v.round() as usize].0.to_string()
            } else {
                return false;
            };
            let changed = c.lyric_color != s;
            c.lyric_color = s;
            return changed;
        }
        Key::GlassStyle => {
            let Some(&next) = MATERIALS.get(v as usize) else { return false };
            return std::mem::replace(&mut c.glass, next) != next;
        }
        Key::Transmission | Key::Blur | Key::Refraction | Key::Highlight | Key::Glow => {
            let n = v.round().clamp(0., 100.) as u8;
            return std::mem::replace(&mut c.glass[OPTICS.iter().position(|&x| x == k).unwrap()], n) != n;
        }
        Key::IconSize => {
            c.icon_size = v.round().clamp(config::ICON_SIZE.0, config::ICON_SIZE.1);
            None
        }
        Key::Magnify => {
            c.magnify = ((v * 20.0).round() / 20.0).clamp(config::MAGNIFY.0, config::MAGNIFY.1);
            None
        }
        Key::GenieMs => {
            c.genie_ms = ((v / 10.0).round() * 10.0).clamp(config::GENIE_MS.0, config::GENIE_MS.1);
            None
        }
        Key::MagnifySpeed => {
            c.magnify_speed = ((v * 20.0).round() / 20.0).clamp(config::SPEED.0, config::SPEED.1);
            None
        }
        Key::HideDelay => {
            c.hide_delay_ms = ((v / 10.0).round() * 10.0).clamp(config::HIDE_DELAY_MS.0, config::HIDE_DELAY_MS.1);
            None
        }
        Key::HideSpeed => {
            c.hide_speed = ((v * 20.0).round() / 20.0).clamp(config::SPEED.0, config::SPEED.1);
            None
        }
        Key::InterfaceFont => {
            let fonts = crate::gfx::interface_fonts();
            let face = &fonts[(v.round() as usize).min(fonts.len() - 1)];
            let changed = &c.interface_font != face;
            c.interface_font.clone_from(face);
            return changed;
        }
        Key::Language => {
            let l = LANGUAGES[(v.round() as usize).min(LANGUAGES.len() - 1)].0;
            let changed = c.language != l;
            c.language = l.into();
            return changed;
        }
        Key::LaunchpadStyle => {
            let l = STYLES[(v.round() as usize).min(STYLES.len() - 1)];
            let changed = c.launchpad_style != l;
            c.launchpad_style = l.into();
            return changed;
        }
        Key::Seasonal => {
            let s = SEASONS[(v.round() as usize).min(SEASONS.len() - 1)];
            let changed = c.seasonal != s;
            c.seasonal = s.into();
            return changed;
        }
        Key::WindowPreview => {
            let p = PREVIEWS[(v.round() as usize).min(PREVIEWS.len() - 1)];
            let changed = c.window_preview != p;
            c.window_preview = p.into();
            return changed;
        }
        Key::DockPosition => {
            let p = config::POSITIONS[(v.round() as usize).min(config::POSITIONS.len() - 1)];
            let changed = c.dock_position != p;
            c.dock_position = p.into();
            return changed;
        }
        Key::DockHidden => Some(&mut c.dock_hidden),
        Key::WindowDots => Some(&mut c.window_dots),
        Key::ClickCycles => Some(&mut c.click_cycles),
        Key::ConfirmClose => Some(&mut c.confirm_close),
        Key::DockOverFullscreen => Some(&mut c.dock_over_fullscreen),
        Key::BarAutoHide => Some(&mut c.bar_auto_hide),
        Key::ClockSeconds => Some(&mut c.clock_seconds),
        Key::MenuBarFullscreen => Some(&mut c.menu_bar_fullscreen),
        Key::DockTint => {
            let s = config::TINTS[(v.round() as usize).min(config::TINTS.len() - 1)];
            let changed = c.dock_tint != s;
            c.dock_tint = s.into();
            return changed;
        }
        Key::DockTintColor => {
            let s = if v >= CUSTOM_RGB {
                format!("#{:06X}", (v - CUSTOM_RGB).round() as u32 & 0xFF_FFFF)
            } else if (v.round() as usize) < config::TINT_COLORS.len() {
                config::TINT_COLORS[v.round() as usize].0.to_string()
            } else {
                return false; // "Custom…" itself: the picker sends the colour
            };
            let changed = c.dock_tint_color != s || c.dock_tint != "color";
            c.dock_tint_color = s;
            c.dock_tint = "color".into(); // picking a colour is asking for it
            return changed;
        }
        Key::DockGap => {
            c.dock_gap = v.round().clamp(config::DOCK_GAP.0, config::DOCK_GAP.1);
            None
        }
        Key::DockTintStrength => {
            let s = ((v * 20.0).round() / 20.0).clamp(0.0, 1.0);
            let changed = c.dock_tint_strength != s;
            c.dock_tint_strength = s;
            return changed;
        }
        Key::Snow => {
            let mode = EFFECTS[(v.round() as usize).min(3)];
            let changed = c.precipitation != mode;
            c.snow = mode != "off";
            c.precipitation = mode.into();
            return changed;
        }
        Key::StageSidebar => Some(&mut c.stage_sidebar),
        Key::StageIconsOnly => Some(&mut c.stage_icons_only),
        Key::Stage => Some(&mut c.stage_manager),
        Key::AutoHide => Some(&mut c.auto_hide),
        Key::HideMaximized => Some(&mut c.hide_maximized),
        Key::Recents => Some(&mut c.show_recents),
        Key::WindowFan => Some(&mut c.window_fan),
        Key::Downloads => Some(&mut c.downloads_stack),
        Key::Batteries => Some(&mut c.dock_batteries),
        Key::Tiles => Some(&mut c.icon_tiles),
        Key::Badges => Some(&mut c.badges),
        Key::HideTaskbar => Some(&mut c.hide_taskbar),
        Key::DockStatus => Some(&mut c.dock_status),
        Key::MusicControls => Some(&mut c.music_controls),
        Key::DockIceGlass => Some(&mut c.dock_ice_glass),
        Key::MenuBarIme => Some(&mut c.menu_bar_ime),
        Key::MenuBar => Some(&mut c.menu_bar),
        Key::Widgets => Some(&mut c.desktop_widgets),
        Key::Switcher => Some(&mut c.app_switcher),
        Key::ThisScreen => Some(&mut c.switcher_this_screen),
        Key::PerWindow => Some(&mut c.switcher_per_window),
        Key::AltBacktick => Some(&mut c.alt_backtick),
        Key::UpdateCheck => Some(&mut c.update_check),
        Key::RightDesktop => Some(&mut c.right_actions[0]),
        Key::RightOverview => Some(&mut c.right_actions[1]),
        Key::RightSnip => Some(&mut c.right_actions[2]),
        Key::RightLock => Some(&mut c.right_actions[3]),
        Key::WinSpotlight => {
            let old = (c.win_launchpad, c.win_spotlight, c.win_fullscreen);
            (c.win_launchpad, c.win_spotlight, c.win_fullscreen) = (v == 1. || v == 3., v == 2., v == 3.);
            return old != (c.win_launchpad, c.win_spotlight, c.win_fullscreen);
        }
        Key::SpotlightHotkey => Some(&mut c.spotlight_hotkey),
        Key::BatteryPct => Some(&mut c.battery_percent),
        Key::SecondaryDocks => Some(&mut c.secondary_docks),
        Key::AiUsage => Some(&mut c.ai_usage),
        Key::ClaudeOAuth => Some(&mut c.claude_usage_oauth),
        Key::TrayIcons => Some(&mut c.tray_icons),
        Key::MenuBarSolid => Some(&mut c.menu_bar_solid),
        Key::Genie => Some(&mut c.genie),
        Key::ReduceMotion => Some(&mut c.reduce_motion),
        Key::LiveGlass => Some(&mut c.live_glass),
        Key::LaunchBounce => Some(&mut c.launch_bounce),
        Key::LaunchExpand => Some(&mut c.launch_expand),
        Key::BounceUntilOpened => Some(&mut c.attention_repeat),
    };
    match flag {
        Some(f) => {
            let changed = *f != on;
            *f = on;
            changed
        }
        None => {
            before != (c.icon_size, c.magnify, c.genie_ms, c.magnify_speed, c.hide_delay_ms, c.hide_speed, c.dock_gap)
        }
    }
}

#[test]
fn win_choice_roundtrip() {
    let mut c = Config::default();
    for i in [1., 2., 3., 0.] {
        assert!(apply(&mut c, Key::WinSpotlight, i));
        assert_eq!(value_of(&c, Key::WinSpotlight), i);
    }
}

#[cfg(test)]
pub fn reset_animations(c: &mut Config) {
    let d = Config::default();
    c.genie_ms = d.genie_ms;
    c.magnify_speed = d.magnify_speed;
    c.hide_delay_ms = d.hide_delay_ms;
    c.hide_speed = d.hide_speed;
    c.reduce_motion = d.reduce_motion;
    c.launch_bounce = d.launch_bounce;
    c.launch_expand = d.launch_expand;
    c.attention_repeat = d.attention_repeat;
}

/// The settings in this window whose value differs from the default, with the default value.
pub fn defaults_differing(c: &Config) -> Vec<(Key, f64)> {
    let d = Config::default();
    let mut all = d.clone();
    all.stage_manager = true;
    all.menu_bar = true;
    all.ai_usage = true;
    all.app_switcher = true;
    let mut keys = Vec::new();
    for pane in 0..PANES.len() {
        for (_, rows) in pane_groups(pane, &all) {
            for row in rows {
                match row {
                    Row::Slider(k, ..) | Row::Switch(k, _) | Row::Choice(k, ..) | Row::Dropdown(k) => keys.push(k),
                    _ => {}
                }
            }
        }
    }
    keys.into_iter()
        .filter_map(|k| {
            let v = value_of(&d, k);
            (value_of(c, k) != v).then_some((k, v))
        })
        .collect()
}

/// Set up once at start: a change only takes effect after a restart.
pub(super) fn needs_restart(k: Key) -> bool {
    matches!(k, Key::MenuBar | Key::Widgets | Key::Switcher | Key::ClaudeOAuth)
}

/// The restart-only settings, in the order `Settings::started` keeps them.
pub(super) fn restart_state(c: &Config) -> [bool; 4] {
    [c.menu_bar, c.desktop_widgets, c.app_switcher, c.claude_usage_oauth]
}

pub(super) enum Row {
    Quick(u32),
    Dropdown(Key),
    Switch(Key, &'static str),
    Slider(Key, &'static str, f64, f64),
    /// a segmented control: one of these options
    Choice(Key, &'static str, &'static [&'static str]),
    /// grey explanation under the rows above
    Note(&'static str),
    /// colour dots for a choice, the last one opening the colour picker
    Swatches(Key, &'static str),
}

pub(super) const PANES: [&str; 6] = ["Dock", "Menu Bar", "Desktop", "General", "Liquid Glass", "Dock shortcuts"];

/// A page's groups: (title, rows); rows that do nothing in the current setup are left out.
pub(super) fn pane_groups(p: usize, c: &Config) -> Vec<(&'static str, Vec<Row>)> {
    let mut v: Vec<(&'static str, Vec<Row>)> = Vec::new();
    use Key::*;
    use Row::Switch as S;
    match p {
        0 => {
            let mut behavior = vec![
                S(AutoHide, "Automatically hide the dock"),
                S(HideMaximized, "Hide Dock when a window is maximized"),
                S(DockHidden, "Completely hide Dock"),
                Row::Choice(DockPosition, "Screen position", &POS_NAMES),
                Row::Slider(IconSize, "Dock size", 16., 128.),
                S(SecondaryDocks, "Bottom dock on every monitor"),
                S(WindowFan, "Preview windows on hover"),
                S(ClickCycles, "Click cycles through an app's windows"),
            ];
            if c.dock_position == "bottom" {
                let (lo, hi) = config::DOCK_GAP;
                behavior.insert(5, Row::Slider(DockGap, "Distance from bottom", lo, hi));
            }
            v.push(("Dock behavior", behavior));
            v.push((
                "Dock items",
                vec![
                    S(Recents, "Show recent apps"),
                    S(Downloads, "Show Downloads stack"),
                    S(Batteries, "Show battery when a supported device connects"),
                    S(Badges, "Notification badges"),
                ],
            ));
            v.push((
                "Animation",
                vec![
                    S(Genie, "Animate minimize and restore"),
                    S(LaunchBounce, "Bounce icons while apps open"),
                    S(LaunchExpand, "Expand windows from Dock on launch"),
                    S(ReduceMotion, "Reduce motion"),
                ],
            ));
        }
        1 => {
            let mut bar = vec![S(MenuBar, "Menu bar")];
            if c.menu_bar {
                bar.push(S(WindowsLogo, "Use Windows logo instead of Apple"));
                bar.push(S(MenuBarFullscreen, "Keep menu bar over non-exclusive full screen"));
                bar.push(Row::Slider(MenuBarOpacity, "Menu bar opacity", 0., 100.));
                bar.push(S(BarAutoHide, "Automatically hide the menu bar"));
                bar.push(S(ClockSeconds, "Show seconds"));
                bar.push(S(BatteryPct, "Battery percentage"));
                bar.push(S(MenuBarIme, "Show input method in menu bar"));
                bar.push(S(TrayIcons, "Background apps button"));
            }
            bar.push(S(DockStatus, "Show Dock status when the menu bar is off"));
            if !c.menu_bar && c.dock_status {
                bar.push(Row::Note(if c.dock_hidden {
                    "Run macdock.exe --settings to reopen settings."
                } else {
                    "If space is limited, right-click a Dock icon for the system menu."
                }));
            }
            v.push(("Status area", bar));
            if c.menu_bar {
                let mut ai = vec![S(AiUsage, "AI usage in the menu bar")];
                if c.ai_usage {
                    ai.push(S(ClaudeOAuth, "Read limits from Claude Code login"));
                }
                ai.push(Row::Note(
                    "Usage comes from local logs. Only Claude quota lookup sends a request to Anthropic.",
                ));
                v.push(("Usage tracking", ai));
            }
            v.push(("Windows taskbar", vec![S(HideTaskbar, "Hide the Windows taskbar")]));
        }
        2 => {
            let mut group = vec![S(Stage, "Stage Manager")];
            if c.stage_manager {
                group.push(S(StageSidebar, "Show recent apps on the left"));
                group.push(S(StageIconsOnly, "Use icons and titles instead of live previews"));
                group.push(Row::Note(if c.stage_sidebar {
                    "The sidebar steps aside for overlapping windows. Scroll to browse groups."
                } else {
                    "Move to the middle of the left edge to reveal window groups."
                }));
            }
            v.push(("Window groups", group));
            v.push((
                "Quick Switcher",
                vec![
                    Row::Quick(0),
                    Row::Quick(1),
                    Row::Note("Hold, point and release. Esc cancels. Cannot be used with Stage Manager."),
                ],
            ));
            let mut wrows = vec![S(Widgets, "Desktop widgets")];
            if c.desktop_widgets {
                wrows.push(Row::Slider(LyricSize, "Lyric font size", 60., 140.));
                wrows.push(Row::Choice(LyricColor, "Lyric highlight color", &LYRIC_COLOR_NAMES));
                wrows.push(Row::Slider(StockSat, "Stock color saturation", 20., 100.));
            }
            v.push(("Widgets", wrows));
            v.push(("Weather effects", vec![Row::Choice(Snow, "Mode", &EFFECT_NAMES)]));
        }
        5 => {
            v.push((
                "Quick actions",
                vec![
                    S(MusicControls, "Show left-side music controls"),
                    S(RightDesktop, "Show desktop"),
                    S(RightOverview, "Mission Control"),
                    S(RightSnip, "Take screenshot"),
                    S(RightLock, "Lock computer"),
                ],
            ));
            v.push((
                "Dock behavior",
                vec![
                    S(ConfirmClose, "Confirm closing windows and quitting apps"),
                    S(DockOverFullscreen, "Reveal Dock at the edge in full screen"),
                ],
            ));
        }
        4 => {
            let mut app = vec![
                Row::Choice(GlassStyle, "Style", &["Native", "Clarity", "Frosted", "Crystal", "Minimal"]),
                S(DockIceGlass, "Ice crystal liquid glass (classic frost when off)"),
            ];
            if c.dock_ice_glass {
                app.push(Row::Slider(DockIceRefract, "Ice refraction strength", 0., 300.));
            }
            v.push(("Appearance", app));
            v.push((
                "",
                OPTICS
                    .into_iter()
                    .zip(["Transparency", "Background blur", "Refraction", "Edge highlights", "Pointer light"])
                    .map(|(k, label)| Row::Slider(k, label, 0., 100.))
                    .collect(),
            ));
        }
        _ => {
            v.push(("", vec![Row::Dropdown(Language), S(UpdateCheck, "Automatically check GitHub for updates")]));
            v.push((
                "Search",
                vec![
                    Row::Choice(
                        WinSpotlight,
                        "Windows key",
                        &["Start menu", "Apps window", "Spotlight", "Full-screen Launchpad"],
                    ),
                    S(SpotlightHotkey, "Alt+Space opens Spotlight"),
                ],
            ));
            let mut tab = vec![S(Switcher, "Mac-style Alt+Tab")];
            if c.app_switcher {
                tab.push(S(ThisScreen, "Alt+Tab: windows on this screen only"));
                tab.push(S(PerWindow, "Alt+Tab: one entry per window"));
                tab.push(S(AltBacktick, "Alt+` switches between an app's windows"));
            }
            v.push(("Window switching", tab));
        }
    }
    v
}

/// A setting's value as the window shows it: a switch as 0/1, a choice as its index.
pub(super) fn value_of(c: &Config, k: Key) -> f64 {
    let b = |x: bool| if x { 1.0 } else { 0.0 };
    match k {
        Key::WindowsLogo => b(c.windows_logo),
        Key::MenuBarOpacity => c.menu_bar_opacity as f64,
        Key::DockIceRefract => c.dock_ice_refract as f64,
        Key::GlassStyle => MATERIALS.iter().position(|x| *x == c.glass).unwrap_or(5) as f64,
        Key::Transmission | Key::Blur | Key::Refraction | Key::Highlight | Key::Glow => {
            c.glass[OPTICS.iter().position(|&x| x == k).unwrap()] as f64
        }
        Key::IconSize => c.icon_size,
        Key::Magnify => c.magnify,
        Key::GenieMs => c.genie_ms,
        Key::MagnifySpeed => c.magnify_speed,
        Key::HideDelay => c.hide_delay_ms,
        Key::HideSpeed => c.hide_speed,
        Key::InterfaceFont => crate::gfx::interface_font_index(&c.interface_font) as f64,
        Key::Language => LANGUAGES.iter().position(|&(code, _)| code == c.language).unwrap_or(0) as f64,
        Key::LaunchpadStyle => STYLES.iter().position(|l| *l == c.launchpad_style).unwrap_or(0) as f64,
        Key::Seasonal => SEASONS.iter().position(|l| *l == c.seasonal).unwrap_or(0) as f64,
        Key::WindowPreview => PREVIEWS.iter().position(|l| *l == c.window_preview).unwrap_or(0) as f64,
        Key::DockPosition => config::POSITIONS.iter().position(|l| *l == c.dock_position).unwrap_or(1) as f64,
        Key::DockHidden => b(c.dock_hidden),
        Key::WindowDots => b(c.window_dots),
        Key::ClickCycles => b(c.click_cycles),
        Key::ConfirmClose => b(c.confirm_close),
        Key::DockOverFullscreen => b(c.dock_over_fullscreen),
        Key::BarAutoHide => b(c.bar_auto_hide),
        Key::ClockSeconds => b(c.clock_seconds),
        Key::MenuBarFullscreen => b(c.menu_bar_fullscreen),
        Key::DockTint => config::TINTS.iter().position(|l| *l == c.dock_tint).unwrap_or(0) as f64,
        // a #RRGGBB from config.json highlights none of the named ones
        Key::DockTintColor => config::TINT_COLORS
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(&c.dock_tint_color))
            .map_or(TINT_CUSTOM as f64, |i| i as f64),
        Key::DockTintStrength => c.dock_tint_strength,
        Key::DockGap => c.dock_gap,
        Key::Snow => EFFECTS.iter().position(|x| *x == c.precipitation).unwrap_or(0) as f64,
        Key::StageSidebar => b(c.stage_sidebar),
        Key::StageIconsOnly => b(c.stage_icons_only),
        Key::Stage => b(c.stage_manager),
        Key::AutoHide => b(c.auto_hide),
        Key::HideMaximized => b(c.hide_maximized),
        Key::Recents => b(c.show_recents),
        Key::WindowFan => b(c.window_fan),
        Key::Downloads => b(c.downloads_stack),
        Key::Batteries => b(c.dock_batteries),
        Key::Tiles => b(c.icon_tiles),
        Key::Badges => b(c.badges),
        Key::HideTaskbar => b(c.hide_taskbar),
        Key::DockStatus => b(c.dock_status),
        Key::MusicControls => b(c.music_controls),
        Key::DockIceGlass => b(c.dock_ice_glass),
        Key::MenuBarIme => b(c.menu_bar_ime),
        Key::MenuBar => b(c.menu_bar),
        Key::Widgets => b(c.desktop_widgets),
        Key::LyricSize => c.lyric_size as f64,
        Key::LyricColor => config::LYRIC_COLORS
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(&c.lyric_color))
            .map_or(LYRIC_CUSTOM as f64, |i| i as f64),
        Key::StockSat => c.stock_sat as f64,
        Key::Switcher => b(c.app_switcher),
        Key::ThisScreen => b(c.switcher_this_screen),
        Key::PerWindow => b(c.switcher_per_window),
        Key::AltBacktick => b(c.alt_backtick),
        Key::UpdateCheck => b(c.update_check),
        Key::RightDesktop => b(c.right_actions[0]),
        Key::RightOverview => b(c.right_actions[1]),
        Key::RightSnip => b(c.right_actions[2]),
        Key::RightLock => b(c.right_actions[3]),
        Key::WinSpotlight => {
            if c.win_spotlight {
                2.
            } else if c.win_launchpad && c.win_fullscreen {
                3.
            } else {
                b(c.win_launchpad)
            }
        }
        Key::SpotlightHotkey => b(c.spotlight_hotkey),
        Key::BatteryPct => b(c.battery_percent),
        Key::SecondaryDocks => b(c.secondary_docks),
        Key::AiUsage => b(c.ai_usage),
        Key::ClaudeOAuth => b(c.claude_usage_oauth),
        Key::TrayIcons => b(c.tray_icons),
        Key::MenuBarSolid => b(c.menu_bar_solid),
        Key::Genie => b(c.genie),
        Key::ReduceMotion => b(c.reduce_motion),
        Key::LiveGlass => b(c.live_glass),
        Key::LaunchBounce => b(c.launch_bounce),
        Key::LaunchExpand => b(c.launch_expand),
        Key::BounceUntilOpened => b(c.attention_repeat),
    }
}

pub(super) const ALL: [Key; 78] = [
    Key::DockStatus,
    Key::DockIceGlass,
    Key::DockIceRefract,
    Key::LyricSize,
    Key::LyricColor,
    Key::StockSat,
    Key::MenuBarIme,
    Key::MenuBarOpacity,
    Key::RightDesktop,
    Key::RightOverview,
    Key::RightSnip,
    Key::RightLock,
    Key::WindowsLogo,
    Key::GlassStyle,
    Key::Transmission,
    Key::Blur,
    Key::Refraction,
    Key::Highlight,
    Key::Glow,
    Key::StageSidebar,
    Key::StageIconsOnly,
    Key::Stage,
    Key::IconSize,
    Key::Magnify,
    Key::AutoHide,
    Key::Recents,
    Key::WindowFan,
    Key::Downloads,
    Key::Batteries,
    Key::Tiles,
    Key::Badges,
    Key::HideTaskbar,
    Key::MenuBar,
    Key::Widgets,
    Key::Switcher,
    Key::ThisScreen,
    Key::PerWindow,
    Key::AltBacktick,
    Key::WinSpotlight,
    Key::SpotlightHotkey,
    Key::BatteryPct,
    Key::AiUsage,
    Key::ClaudeOAuth,
    Key::TrayIcons,
    Key::SecondaryDocks,
    Key::Genie,
    Key::GenieMs,
    Key::MagnifySpeed,
    Key::HideDelay,
    Key::HideSpeed,
    Key::ReduceMotion,
    Key::Language,
    Key::InterfaceFont,
    Key::LaunchpadStyle,
    Key::Seasonal,
    Key::Snow,
    Key::LiveGlass,
    Key::LaunchBounce,
    Key::LaunchExpand,
    Key::BounceUntilOpened,
    Key::DockTint,
    Key::DockTintColor,
    Key::DockTintStrength,
    Key::DockGap,
    Key::DockPosition,
    Key::MenuBarSolid,
    Key::DockHidden,
    Key::WindowPreview,
    Key::WindowDots,
    Key::ClickCycles,
    Key::MenuBarFullscreen,
    Key::UpdateCheck,
    Key::HideMaximized,
    Key::MusicControls,
    Key::ConfirmClose,
    Key::DockOverFullscreen,
    Key::BarAutoHide,
    Key::ClockSeconds,
];

pub(super) fn id_of(k: Key) -> u32 {
    ALL.iter().position(|&x| x == k).unwrap_or(0) as u32 + 1
}
