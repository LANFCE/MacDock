//! Preview settings use %APPDATA%\MacDock-Preview-V2\config.json, separate from the installed app.

use serde_json::{json, Map, Value};

mod codec;
pub(crate) mod quick;
mod storage;
use storage::{checked_read, transaction};
pub(crate) use storage::{
    commit_tasks, dir, mark_notification, path, read_app_history, read_disk, read_display_profiles,
    read_notification_marks, tasks_path, update_app_history, update_display_profiles, LauncherMap,
};

#[derive(Clone)]
pub struct Config {
    pub pinned: Vec<String>,
    pub icon_size: f64,
    pub windows_logo: bool,
    pub glass: [u8; 5],
    pub magnify: f64,
    /// Gap between the dock and the screen edge it sits on, in DIPs (0: the plate touches the edge).
    pub dock_gap: f64,
    /// Which screen edge the dock sits on: "left", "bottom" or "right".
    pub dock_position: String,
    pub hide_taskbar: bool,
    pub menu_bar: bool,
    pub menu_bar_opacity: u8,
    pub genie: bool,
    /// Put every app icon on a macOS-style squircle tile.
    pub icon_tiles: bool,
    /// Slide the dock away until the pointer touches the bottom edge (no space reserved for it).
    pub auto_hide: bool,
    pub hide_maximized: bool,
    /// Red unread badges from window titles and Action Center toasts.
    pub badges: bool,
    /// Host the notification-area icons behind a ^ item in the menu bar.
    pub tray_icons: bool,
    /// A maximized window under the menu bar turns the bar solid (dark or light by theme), as macOS does; off keeps
    /// the bar as it is over every window.
    pub menu_bar_solid: bool,
    /// Claude Code / Codex token burn and limits in the menu bar, read from their local logs.
    pub ai_usage: bool,
    /// Tokens per 5-hour Claude block that count as 100% (Claude Code logs no limit itself). None = no %.
    pub claude_limit_5h: Option<u64>,
    /// Ask Anthropic's usage endpoint (with Claude Code's own login) for Claude's real 5-hour / weekly limits.
    pub claude_usage_oauth: bool,
    /// Dock item key → image or exe the user picked as its icon (right-click → Change Icon…).
    pub icon_overrides: Map<String, Value>,
    /// Up to 3 apps that ran unpinned and quit, newest first, shown after a divider like macOS
    /// ({Key, Launch, Exe, Aumid, Name}).
    pub recent: Vec<Value>,
    pub show_recents: bool,
    /// Ask GitHub for a newer MacDock release at start and every 6 hours (nothing installs without a click).
    pub update_check: bool,
    /// Hovering an app with two or more windows fans their snapshots out above its icon.
    pub window_fan: bool,
    /// A tap of the Windows key opens Spotlight instead of Start.
    pub win_spotlight: bool,
    pub win_launchpad: bool,
    pub win_fullscreen: bool,
    pub dock_status: bool,
    pub music_controls: bool,
    pub dock_ice_glass: bool,
    pub dock_ice_refract: u16,
    pub menu_bar_ime: bool,
    pub right_actions: [bool; 4],
    /// Alt+Space opens Spotlight. On by default as it always was; off leaves the key to launchers such as Flow Launcher.
    pub spotlight_hotkey: bool,
    /// Christmas touches (snow, festive dock dots, calendar countdown): "auto" (December only), "on", "off"
    pub seasonal: String,
    /// snow drifting through the menu bar while the Christmas theme is on
    pub snow: bool,
    pub precipitation: String,
    /// A Downloads folder item before the Trash; click lists the newest files.
    pub downloads_stack: bool,
    /// A Batteries tile before Downloads: the charge of wireless mice, keyboards and headsets (wireless.rs).
    pub dock_batteries: bool,
    /// The battery percentage next to the battery icon (off like macOS; still shown at 20% or less).
    pub battery_percent: bool,
    /// Show a dock on secondary monitors, in addition to the primary monitor.
    pub secondary_docks: bool,
    pub stage_manager: bool,
    pub quick: quick::Prefs,
    pub stage_sidebar: bool,
    pub stage_icons_only: bool,
    /// macOS-style widgets on the desktop (clock, date, battery, system).
    pub desktop_widgets: bool,
    /// Lyric text scale (%) in the Now Playing widget (60..=140).
    pub lyric_size: u8,
    /// Active lyric highlight color: "gold", "white", "blue", "pink", "green", or "#RRGGBB".
    pub lyric_color: String,
    /// Saturation (%) of green/red indicators in the Stocks widget (20..=100).
    pub stock_sat: u8,
    // the widget layout is its own "Widgets" object (widget_cfg.rs), written by the widget window
    /// macOS-style Alt+Tab: one icon per app in a frosted panel (replaces the Windows switcher).
    pub app_switcher: bool,
    /// Alt+Tab lists only the windows on the monitor it opens on (and the current virtual desktop always).
    pub switcher_this_screen: bool,
    /// Alt+Tab lists each window on its own (titled, in Z-order) instead of one icon per app.
    pub switcher_per_window: bool,
    /// Alt+` cycles through the windows of the app in front while the Alt+Tab switcher is on (Alt+Shift+` goes back).
    pub alt_backtick: bool,
    /// How long the Genie minimize takes, in ms (restoring takes a little less).
    pub genie_ms: f64,
    /// Multiplier on how fast icons grow and shrink under the pointer.
    pub magnify_speed: f64,
    /// How long a hidden dock lingers after the pointer leaves, in ms.
    pub hide_delay_ms: f64,
    /// Multiplier on how fast an auto-hiding dock slides in and out.
    pub hide_speed: f64,
    /// Snap instead of animating: magnification, auto-hide and a very short minimize.
    pub reduce_motion: bool,
    /// The dock's glass shows the app windows behind it, captured live (backdrop.rs). Off: the wallpaper only,
    /// for GPUs or drivers that struggle with window capture.
    pub live_glass: bool,
    /// An app's icon bounces while it starts, as on macOS (#18: some want it still).
    pub launch_bounce: bool,
    /// Play the DWM thumbnail "Dock expansion" overlay when an app window first opens.
    pub launch_expand: bool,
    /// An app asking for attention (a new message) keeps bouncing until it is opened, instead of five times (#32).
    pub attention_repeat: bool,
    /// A colour laid over the dock's glass: "none" (clear, the default), "auto" (dark in Windows dark mode,
    /// light otherwise), "dark", "light" or "color" (dock_tint_color).
    pub dock_tint: String,
    /// For "color": blue, purple, pink, orange, green, or any "#RRGGBB".
    pub dock_tint_color: String,
    /// How strong the tint is, 0 to 1.
    pub dock_tint_strength: f64,
    /// Interface language: "auto" (follow Windows), "en", "id" or "zh-CN".
    pub language: String,
    pub interface_font: String,
    /// All apps: "apps" (the macOS 26 Apps window, the default) or "classic" (the full-screen Launchpad).
    pub launchpad_style: String,
    pub dock_hidden: bool,
    /// What hovering an app with several windows shows: "fan" (the hand of cards, the default) or "picker" (a row
    /// of live previews with titles and close buttons).
    pub window_preview: String,
    /// An app with two windows gets two running dots, with three or more three (off, the default: always one, as
    /// on macOS).
    pub window_dots: bool,
    /// Clicking the icon of the app in front goes to its next window when it has several (off, the default: the
    /// click minimizes them all, as it does for an app with one window).
    pub click_cycles: bool,
    /// The menu bar stays where it is, on top, while a full-screen app is in front (off, the default: it goes
    /// away with the dock until that app leaves). Exclusive full screen, which nothing can be drawn over, still
    /// sends it away.
    pub confirm_close: bool,
    pub dock_over_fullscreen: bool,
    pub bar_auto_hide: bool,
    pub clock_seconds: bool,
    pub menu_bar_fullscreen: bool,
    // Transient registration failures affect this session only. Preserve the
    // last requested shortcuts on unrelated saves and retry on the next start.
    retry_quick: u8,
    retry_spotlight: bool,
    /// 组件布局和更高版本的未知字段在配置副本间只读共享。拖动设置滑块或
    /// 同步副屏时不复制整棵 JSON 树，序列化生成可修改的独立对象。
    extra: std::sync::Arc<Map<String, Value>>,
    // Each clone has its own last-successful view. Share the immutable bytes
    // until that clone writes, never the dirty state of a different editor.
    saved: std::cell::RefCell<Option<std::sync::Arc<Value>>>,
}

/// Allowed ranges (min, max) of the numeric settings.
pub const ICON_SIZE: (f64, f64) = (16.0, 128.0);
pub const MAGNIFY: (f64, f64) = (1.0, 3.0);
pub const GENIE_MS: (f64, f64) = (150.0, 1500.0);
pub const HIDE_DELAY_MS: (f64, f64) = (0.0, 2000.0);
pub const SPEED: (f64, f64) = (0.25, 4.0);
/// Settings slider range for the gap under the dock, in DIPs
pub const DOCK_GAP: (f64, f64) = (0.0, 24.0);

/// `DockPosition` values, in the order Settings shows them.
pub const POSITIONS: [&str; 3] = ["left", "bottom", "right"];

/// Screen edge the dock sits on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DockEdge {
    Left,
    Bottom,
    Right,
}

impl DockEdge {
    pub fn parse(s: &str) -> Self {
        match s {
            "left" => Self::Left,
            "right" => Self::Right,
            _ => Self::Bottom,
        }
    }

    #[cfg(test)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Bottom => "bottom",
            Self::Right => "right",
        }
    }

    /// Icons stack vertically on a side edge.
    pub fn vertical(self) -> bool {
        !matches!(self, Self::Bottom)
    }

    /// Which way magnification grows: left is +X, right is −X, bottom is −Y (up).
    #[cfg(test)]
    pub fn cross_sign(self) -> f64 {
        match self {
            Self::Left => 1.0,
            Self::Right | Self::Bottom => -1.0,
        }
    }
}

/// Centers of items laid out along the dock, in DIPs from the start of the content.
#[cfg(test)]
pub fn along_centers(widths: &[f64], gap: f64) -> Vec<f64> {
    let mut x = 0.0;
    let mut out = Vec::with_capacity(widths.len());
    for &w in widths {
        out.push(x + w / 2.0);
        x += w + gap;
    }
    out
}

/// Cross-axis position of an icon's top-left (x on a side dock, y on the bottom).
/// `outer` is the plate edge that touches the screen side: the bottom, the left, or the right.
/// A larger icon stays on that edge and grows inward (`cross_sign`).
pub fn icon_cross(edge: DockEdge, outer: f64, pad: f64, size: f64, bounce: f64) -> f64 {
    match edge {
        DockEdge::Left => outer + pad + bounce,
        DockEdge::Right | DockEdge::Bottom => outer - pad - size - bounce,
    }
}

impl Config {
    /// Per-frame smoothing factor for a rate (1/s) scaled by a speed setting; 1 = jump there now.
    pub fn ease(&self, dt: f64, rate: f64, speed: f64) -> f64 {
        if self.reduce_motion {
            1.0
        } else {
            1.0 - (-dt * rate * speed).exp()
        }
    }

    /// The Christmas theme is on now: always, never, or (auto) through December.
    pub fn festive(&self) -> bool {
        match self.seasonal.as_str() {
            "on" => true,
            "off" => false,
            _ => unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }.wMonth == 12,
        }
    }

    /// Genie length in seconds for a minimize (false) or a restore (true).
    pub fn genie_secs(&self, _restore: bool) -> f64 {
        if self.reduce_motion {
            0.15
        } else {
            self.genie_ms / 1000.0
        }
    }
}

/// The dock's Apps item (macOS 26's Launchpad icon): opens the Apps window, or the full-screen Launchpad.
pub const APPS_ITEM: &str = "macdock:apps";

/// Values of DockTint, in the order Settings shows them.
pub const TINTS: [&str; 5] = ["none", "auto", "dark", "light", "color"];
/// Named DockTintColor values, in the order Settings shows them (macOS accent colours).
pub const TINT_COLORS: [(&str, (u8, u8, u8)); 5] = [
    ("blue", (10, 132, 255)),
    ("purple", (191, 90, 242)),
    ("pink", (255, 55, 95)),
    ("orange", (255, 159, 10)),
    ("green", (48, 209, 88)),
];

#[cfg(test)]
mod tint_tests {
    use super::*;
    #[test]
    fn tint_defaults_clear_and_parses_colours() {
        let mut c = Config::default();
        assert_eq!(c.dock_tint_rgba(true), None, "clear glass by default, as in 0.7.0");
        c.dock_tint = "auto".into();
        assert_eq!(c.dock_tint_rgba(true), Some((36, 31, 28, 89)));
        assert_eq!(c.dock_tint_rgba(false), Some((249, 247, 245, 89)));
        c.dock_tint = "color".into();
        c.dock_tint_color = "#FF8000".into();
        c.dock_tint_strength = 1.0;
        assert_eq!(c.dock_tint_rgba(false), Some((255, 128, 0, 255)));
        c.dock_tint_strength = 0.0;
        assert_eq!(c.dock_tint_rgba(false), None);
        assert_eq!(tint_rgb("Purple"), Some((191, 90, 242)));
        assert_eq!(tint_rgb("#12345"), None);
        assert_eq!(tint_rgb("nope"), None);
        let v = Config::from_value(Some(serde_json::json!({"DockTint": "dark", "DockTintColor": "#00ff00", "DockTintStrength": 3.0, "AppsInDock": true}))).unwrap();
        assert_eq!((v.dock_tint.as_str(), v.dock_tint_color.as_str(), v.dock_tint_strength), ("dark", "#00ff00", 1.0));
        let back = Config::from_value(Some(v.to_value())).unwrap();
        assert_eq!(back.dock_tint, "dark");
    }
}

/// Preset highlight colours for the Now Playing lyric line.
pub const LYRIC_COLORS: [(&str, (u8, u8, u8)); 5] = [
    ("gold", (255, 230, 153)),
    ("white", (255, 255, 255)),
    ("blue", (138, 204, 255)),
    ("pink", (255, 174, 200)),
    ("green", (140, 224, 174)),
];

/// A LyricColor as RGB: a name from LYRIC_COLORS or "#RRGGBB".
pub fn lyric_rgb(s: &str) -> (u8, u8, u8) {
    if let Some(&(_, c)) = LYRIC_COLORS.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
        return c;
    }
    tint_rgb(s).unwrap_or(LYRIC_COLORS[0].1)
}

/// A DockTintColor as RGB: a name from TINT_COLORS or "#RRGGBB".
pub fn tint_rgb(s: &str) -> Option<(u8, u8, u8)> {
    if let Some(&(_, c)) = TINT_COLORS.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
        return Some(c);
    }
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some((p(0)?, p(2)?, p(4)?))
}

impl Config {
    /// The colour laid over the dock's glass (RGBA), or None for clear glass.
    pub fn dock_tint_rgba(&self, system_dark: bool) -> Option<(u8, u8, u8, u8)> {
        const DARK: (u8, u8, u8) = (36, 31, 28);
        const LIGHT: (u8, u8, u8) = (249, 247, 245);
        let rgb = match self.dock_tint.as_str() {
            "auto" => {
                if system_dark {
                    DARK
                } else {
                    LIGHT
                }
            }
            "dark" => DARK,
            "light" => LIGHT,
            "color" => tint_rgb(&self.dock_tint_color)?,
            _ => return None,
        };
        let a = (self.dock_tint_strength.clamp(0.0, 1.0) * 255.0).round() as u8;
        (a > 0).then_some((rgb.0, rgb.1, rgb.2, a))
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            pinned: [
                r"shell:AppsFolder\Microsoft.Windows.Explorer",
                APPS_ITEM,
                r"shell:AppsFolder\Chrome",
                r"shell:AppsFolder\Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows",
                r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
                r"shell:AppsFolder\Microsoft.VisualStudioCode",
                r"shell:AppsFolder\com.squirrel.Discord.Discord",
                r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            icon_size: 38.0,
            windows_logo: false,
            glass: [50; 5],
            magnify: 1.55,
            dock_gap: 5.0,
            dock_position: "bottom".into(),
            hide_taskbar: true,
            menu_bar: true,
            menu_bar_opacity: 22,
            genie: true,
            icon_tiles: false,
            auto_hide: false,
            hide_maximized: false,
            badges: true,
            tray_icons: true,
            menu_bar_solid: false,
            ai_usage: false, // Local agent logs are opt-in.
            claude_limit_5h: None,
            claude_usage_oauth: false,
            icon_overrides: Map::new(),
            recent: Vec::new(),
            show_recents: true,
            update_check: true,
            window_fan: true,
            win_spotlight: false,
            win_launchpad: false,
            win_fullscreen: false,
            dock_status: false,
            music_controls: true,
            dock_ice_glass: false,
            dock_ice_refract: 240,
            menu_bar_ime: true,
            right_actions: [true; 4],
            spotlight_hotkey: true, // as it has always been; Flow Launcher and the like can ask for the key off
            seasonal: "auto".into(),
            snow: true,
            precipitation: "weather".into(),
            downloads_stack: true,
            dock_batteries: true,
            desktop_widgets: true,
            lyric_size: 85,
            lyric_color: "gold".into(),
            stock_sat: 52,
            app_switcher: true,
            switcher_this_screen: false, // opt in: existing multi-monitor setups keep the all-screens list
            switcher_per_window: false,  // opt in: the one-icon-per-app list stays the default
            alt_backtick: true,
            battery_percent: false,
            secondary_docks: true,
            stage_manager: false,
            quick: Default::default(),
            stage_sidebar: false,
            stage_icons_only: false,
            genie_ms: 500.0,
            magnify_speed: 1.0,
            hide_delay_ms: 350.0,
            hide_speed: 1.0,
            reduce_motion: false,
            live_glass: true,
            launch_bounce: true,
            launch_expand: false,
            attention_repeat: false,
            dock_tint: "none".into(),
            dock_tint_color: "blue".into(),
            dock_tint_strength: 0.35,
            language: "auto".into(),
            interface_font: "auto".into(),
            launchpad_style: "apps".into(),
            // the window and full-screen options are opt in: an upgraded dock acts as it did until they are turned on
            dock_hidden: false,
            window_preview: "fan".into(),
            window_dots: false,
            click_cycles: false,
            confirm_close: true,
            dock_over_fullscreen: false,
            bar_auto_hide: false,
            clock_seconds: false,
            menu_bar_fullscreen: false, // a full-screen video keeps the whole screen unless asked
            retry_quick: 0,
            retry_spotlight: false,
            extra: Default::default(),
            saved: Default::default(),
        }
    }
}

fn warn_storage() {
    #[cfg(not(test))]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static WARNED: AtomicBool = AtomicBool::new(false);
        if WARNED.swap(true, Ordering::Relaxed) {
            return;
        }
        let msg=match crate::i18n::lang(){
            crate::i18n::Lang::ZhCn=>"无法读写设置，改动可能未保存。请检查文件权限和内容。若文件损坏，请先备份原件，再从 config.json.bak 恢复。",
            crate::i18n::Lang::Id=>"Pengaturan tidak dapat dibaca atau disimpan. Periksa izin dan isi berkas. Cadangkan berkas yang rusak sebelum memulihkan config.json.bak.",
            _=>"Settings could not be read or saved. Check permissions and file contents. Back up damaged files before restoring config.json.bak.",
        };
        let text = format!("{msg}\n{}", path());
        let _ = std::thread::Builder::new().name("settings-warning".into()).spawn(move || unsafe {
            use windows::Win32::UI::WindowsAndMessaging::*;
            MessageBoxW(
                None,
                windows::core::PCWSTR(crate::platform::wide(&text).as_ptr()),
                windows::core::w!("MacDock"),
                MB_OK | MB_ICONWARNING,
            );
        });
    }
}

impl Config {
    pub fn load() -> Config {
        let mut source = snapshot();
        if source.as_ref().is_none_or(|v| v.get("AppsInDock").is_none()) {
            // 首次创建或迁移时须以锁内重读为准。只改迁移涉及的键，不能将旧视图
            // 整份写回，否则可能抹掉其他窗口刚保存的内容或新版的嵌套字段。
            let result = transaction(|old| {
                let mut current = match old {
                    Some(value) => value.clone(),
                    None if source.is_none() => Self::default().cleaned(),
                    None => return Err(std::io::ErrorKind::NotFound.into()),
                };
                let fields = current.as_object_mut().ok_or(std::io::ErrorKind::InvalidData)?;
                Self::migrate_apps(fields);
                source = Some(current.clone());
                Ok(current)
            });
            if result.is_err() {
                warn_storage();
            }
        }
        let mut v = source.unwrap_or_else(|| json!({"AppsInDock":true}));
        Self::clean_visuals(&mut v);
        let c = Self::from_value(Some(v)).unwrap_or_default();
        c.remember();
        c
    }

    #[cfg(test)]
    pub(crate) fn test_reload(&self) -> Self {
        let mut view = self.cleaned();
        view["AppsInDock"] = Value::Bool(true);
        Self::from_value(Some(view)).unwrap()
    }

    fn remember(&self) {
        self.saved.replace(Some(std::sync::Arc::new(self.cleaned())));
    }

    /// A string setting this build has no field for (read-only, kept as it is on save).
    pub fn extra_str(&self, key: &str) -> Option<String> {
        self.extra.get(key).and_then(|v| v.as_str()).map(String::from)
    }

    /// 首帧预览中断后的保护性设置只写一个字段。同步当前副本的保存基线，
    /// 否则用户切回实时预览时，false 会被误认为“与启动时相同”而漏写。
    pub(crate) fn save_stage_fallback(&mut self) -> bool {
        self.stage_icons_only = true;
        if !save_key("StageIconsOnly", Value::Bool(true)) {
            return false;
        }
        if let Some(snapshot) = self.saved.borrow_mut().as_mut() {
            std::sync::Arc::make_mut(snapshot)["StageIconsOnly"] = Value::Bool(true);
        }
        true
    }

    pub fn quick_unavailable(&mut self) {
        self.retry_quick = std::mem::take(&mut self.quick.trigger);
    }
    pub fn spotlight_unavailable(&mut self) {
        self.retry_spotlight = std::mem::take(&mut self.spotlight_hotkey);
    }
    pub fn quick_chosen(&mut self) {
        self.retry_quick = 0;
    }
    pub fn spotlight_chosen(&mut self) {
        self.retry_spotlight = false;
    }

    pub fn save(&self) {
        if self.try_save().is_err() {
            warn_storage();
        }
    }

    fn try_save(&self) -> std::io::Result<()> {
        let view = self.cleaned();
        let base = self.saved.borrow().clone();
        transaction(|old| {
            let Some(old) = old else { return Ok(view.clone()) };
            let mut next = old.clone();
            Self::clean_visuals(&mut next);
            let target = next.as_object_mut().unwrap();
            // A mode can span several legacy fields. Saving just the changed
            // bit would let a dormant flag reappear after switching modes.
            let changed = |k: &str| base.as_ref().is_none_or(|b| b.get(k) != view.get(k));
            let win = ["WinKeyLaunchpad", "WinKeyFullscreen", "WinKeySpotlight"];
            let win_changed = win.iter().any(|k| changed(k));
            let trigger_changed =
                base.as_ref().is_none_or(|b| b["QuickSwitcher"]["trigger"] != view["QuickSwitcher"]["trigger"]);
            for (k, v) in view.as_object().unwrap() {
                if matches!(k.as_str(), "Widgets" | "WidgetItems" | "WidgetPosition" | "WidgetOffset") {
                    continue;
                }
                let mode = (win_changed && win.contains(&k.as_str()))
                    || (changed("Pinned") && k == "AppsInDock")
                    || (trigger_changed && k == "StageManager")
                    || (changed("Precipitation") && k == "Snow");
                if !mode && !changed(k) {
                    continue;
                }
                // 触发键、点击动作、应用槽位来自不同编辑入口。只同步局部修改，
                // 保留较新版本的附加字段和其他窗口刚修改的同级选项。
                if k == "QuickSwitcher" {
                    if let (Some(current), Some(requested)) =
                        (target.get_mut(k).and_then(Value::as_object_mut), v.as_object())
                    {
                        for (field, value) in requested {
                            if base.as_ref().is_none_or(|b| b[k].get(field) != Some(value)) {
                                current.insert(field.clone(), value.clone());
                            }
                        }
                        continue;
                    }
                }
                target.insert(k.clone(), v.clone());
            }
            if changed("StageManager") && self.stage_manager {
                if let Some(quick) = target.get_mut("QuickSwitcher").and_then(Value::as_object_mut) {
                    quick.insert("trigger".into(), json!(0));
                }
            }
            Ok(next)
        })?;
        self.saved.replace(Some(std::sync::Arc::new(view)));
        Ok(())
    }
}

/// Both live options must come from one snapshot even across an atomic save.
pub fn switcher_options() -> (bool, bool) {
    let v = snapshot().unwrap_or_default();
    let flag = |key: &str| v.get(key).and_then(Value::as_bool).unwrap_or(false);
    (flag("SwitcherThisScreen"), flag("SwitcherPerWindow"))
}

/// 主设置、组件和切换器共用同一恢复规则。主文件缺失时沿用首次启动逻辑，
/// 损坏时只读备份。写入事务仍须通过主文件校验，避免覆盖可恢复的数据。
pub(crate) fn snapshot() -> Option<Value> {
    snapshot_at(&path())
}

fn snapshot_at(file: &str) -> Option<Value> {
    match checked_read(file) {
        Ok(current) => current,
        Err(_) => {
            warn_storage();
            let backup = checked_read(&format!("{file}.bak")).ok().flatten();
            Some(backup.unwrap_or_else(|| json!({"AppsInDock":true})))
        }
    }
}

pub(crate) fn save_key(key: &str, value: Value) -> bool {
    update_key(key, |_| Some(value))
}

/// 在持锁的最新快照上检查、更新一个键。返回 None 拒绝覆盖时，主文件和备份都保持原样。
pub(crate) fn update_key(key: &str, update: impl FnOnce(&Value) -> Option<Value>) -> bool {
    let saved = transaction(|old| {
        let mut disk = old.cloned().unwrap_or_else(|| Config::default().cleaned());
        let value = update(&disk).ok_or(std::io::ErrorKind::InvalidData)?;
        disk[key] = value;
        Ok(disk)
    });
    if saved.is_err() {
        warn_storage();
    }
    saved.is_ok()
}

#[cfg(test)]
mod tests;

#[test]
fn migration_keeps_dock_accessible() {
    for legacy in [false, true] {
        let mut v = json!({"FullscreenReveal":legacy,"AppsInDock":true,"IconSize":92});
        Config::clean_visuals(&mut v);
        let mut c = Config::from_value(Some(v)).unwrap();
        assert!(!c.dock_hidden);
        assert_eq!(c.icon_size, 38.);
        c.dock_hidden = true;
        c.auto_hide = true;
        c.hide_maximized = true;
        c.windows_logo = true;
        c.icon_size = 66.;
        c.glass = [10, 25, 55, 65, 98];
        let mut next = c.to_value();
        Config::clean_visuals(&mut next);
        let again = Config::from_value(Some(next)).unwrap();
        assert!(again.dock_hidden && again.auto_hide && again.hide_maximized && again.windows_logo);
        assert_eq!(again.glass, c.glass);
        assert_eq!(again.icon_size, c.icon_size);
        c.dock_gap = 19.;
        assert_eq!(Config::from_value(Some(c.cleaned())).unwrap().dock_gap, 19.);
    }
}
#[test]
fn clean_preset_preserves_features() {
    let mut v = json!({"FullscreenReveal":true,"IconSize":90,"IconTiles":true,"Magnify":2,"DockGap":25,
        "IconOverrides":{"test":"icon.png"},"Precipitation":"rain","AutoHide":true,"AppsInDock":true});
    Config::clean_visuals(&mut v);
    let c = Config::from_value(Some(v)).unwrap();
    assert_eq!((c.icon_size, c.magnify, c.dock_gap), (38., 1.55, 5.));
    assert!(!c.dock_hidden);
    assert!(c.auto_hide && !c.icon_tiles && c.icon_overrides.is_empty());
    assert_eq!(c.precipitation, "rain");
}
