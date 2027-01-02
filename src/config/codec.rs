//! 配置 JSON 编解码与旧字段迁移。这里不访问磁盘，也不触发保存。
use super::{
    tint_rgb, Config, APPS_ITEM, DOCK_GAP, GENIE_MS, HIDE_DELAY_MS, ICON_SIZE, MAGNIFY, POSITIONS, SPEED, TINTS,
};
use serde_json::{json, Map, Value};

impl Config {
    pub(super) fn clean_visuals(v: &mut Value) {
        if let Some(m) = v.as_object_mut() {
            if !m.contains_key("WinKeyFullscreen")
                && m.get("LaunchpadStyle").and_then(Value::as_str) == Some("classic")
                && m.get("WinKeyLaunchpad").and_then(Value::as_bool) == Some(true)
                && m.get("WinKeySpotlight").and_then(Value::as_bool) != Some(true)
            {
                m.insert("WinKeyFullscreen".into(), Value::Bool(true));
            }
            for key in [
                "IconSize",
                "Magnify",
                "DockGap",
                "IconTiles",
                "IconOverrides",
                "InterfaceFont",
                "LaunchpadStyle",
                "DockTint",
                "DockTintColor",
                "DockTintStrength",
                "LiveGlass",
                "DockLiquidGlass",
                "Seasonal",
                "GenieDuration",
                "MagnifySpeed",
                "AutoHideSpeed",
                "AutoHideDelay",
                "BounceUntilOpened",
                "WindowDots",
                "WindowPreview",
                "MenuBarSolidWhenMaximized",
            ] {
                m.remove(key);
            }
        }
    }

    // 旧版在资源管理器后加入一次“应用”。用户随后移除时，保留标记防止再次加入。
    pub(super) fn migrate_apps(fields: &mut Map<String, Value>) {
        if fields.contains_key("AppsInDock") {
            return;
        }
        if let Some(pins) = fields.get_mut("Pinned").and_then(Value::as_array_mut) {
            if !pins.iter().any(|pin| pin.as_str() == Some(APPS_ITEM)) {
                pins.insert(pins.len().min(1), Value::String(APPS_ITEM.into()));
            }
        }
        fields.insert("AppsInDock".into(), Value::Bool(true));
    }

    pub(super) fn cleaned(&self) -> Value {
        let mut v = self.to_value();
        Self::clean_visuals(&mut v);
        v
    }

    pub(super) fn from_value(value: Option<Value>) -> Option<Config> {
        let mut c = Config::default();
        let Some(Value::Object(mut v)) = value else { return None };
        // 备份只参与读取。即使主文件不可写，内存中的配置也应完成迁移。
        Self::migrate_apps(&mut v);
        let classic = v.get("LaunchpadStyle").and_then(|x| x.as_str()) == Some("classic");
        let mut b = |k: &str, d: &mut bool| {
            if let Some(x) = v.remove(k).and_then(|x| x.as_bool()) {
                *d = x;
            }
        };
        b("HideTaskbar", &mut c.hide_taskbar);
        b("DockStatus", &mut c.dock_status);
        b("DockMusic", &mut c.music_controls);
        b("MusicControls", &mut c.music_controls);
        b("DockIceGlass", &mut c.dock_ice_glass);
        b("MenuBarIme", &mut c.menu_bar_ime);
        b("MenuBar", &mut c.menu_bar);
        b("Genie", &mut c.genie);
        b("IconTiles", &mut c.icon_tiles);
        b("AutoHide", &mut c.auto_hide);
        b("HideDockWhenMaximized", &mut c.hide_maximized);
        b("Badges", &mut c.badges);
        b("TrayIcons", &mut c.tray_icons);
        b("MenuBarSolidWhenMaximized", &mut c.menu_bar_solid);
        b("AiUsage", &mut c.ai_usage);
        b("ClaudeUsageOAuth", &mut c.claude_usage_oauth);
        b("ShowRecents", &mut c.show_recents);
        b("YunineUpdateCheck", &mut c.update_check); // Only this fork’s saved preference overrides the default.
        b("WindowFan", &mut c.window_fan);
        b("WinKeySpotlight", &mut c.win_spotlight);
        for (i, name) in ["RightDesktop", "RightOverview", "RightSnip", "RightLock"].iter().enumerate() {
            b(name, &mut c.right_actions[i]);
        }
        b("WinKeyLaunchpad", &mut c.win_launchpad);
        c.win_launchpad &= !c.win_spotlight;
        c.win_fullscreen = c.win_launchpad && classic;
        b("WinKeyFullscreen", &mut c.win_fullscreen);
        c.win_fullscreen &= c.win_launchpad;
        b("SpotlightHotkey", &mut c.spotlight_hotkey);
        b("Snow", &mut c.snow);
        b("DownloadsStack", &mut c.downloads_stack);
        b("DockBatteries", &mut c.dock_batteries);
        b("BatteryPercent", &mut c.battery_percent);
        b("SecondaryDocks", &mut c.secondary_docks);
        b("StageManager", &mut c.stage_manager);
        b("StageSidebar", &mut c.stage_sidebar);
        b("StageIconsOnly", &mut c.stage_icons_only);
        b("DesktopWidgets", &mut c.desktop_widgets);
        b("AppSwitcher", &mut c.app_switcher);
        b("SwitcherThisScreen", &mut c.switcher_this_screen);
        b("SwitcherPerWindow", &mut c.switcher_per_window);
        b("AltBacktick", &mut c.alt_backtick);
        b("ReduceMotion", &mut c.reduce_motion);
        // "DockLiquidGlass" is the name people guessed for it (#12); LiveGlass wins when both are there
        b("DockLiquidGlass", &mut c.live_glass);
        b("LiveGlass", &mut c.live_glass);
        b("LaunchBounce", &mut c.launch_bounce);
        b("LaunchExpand", &mut c.launch_expand);
        b("BounceUntilOpened", &mut c.attention_repeat);
        b("WindowsLogo", &mut c.windows_logo);
        b("DockHidden", &mut c.dock_hidden);
        b("WindowDots", &mut c.window_dots);
        b("ClickCycles", &mut c.click_cycles);
        b("ConfirmClose", &mut c.confirm_close);
        b("DockOverFullscreen", &mut c.dock_over_fullscreen);
        b("BarAutoHide", &mut c.bar_auto_hide);
        b("ClockSeconds", &mut c.clock_seconds);
        b("MenuBarFullscreen", &mut c.menu_bar_fullscreen);
        if let Some(n) = v.remove("LyricSize").and_then(|v| v.as_f64()) {
            if n.is_finite() {
                c.lyric_size = n.round().clamp(60.0, 140.0) as u8;
            }
        }
        if let Some(s) = v.remove("LyricColor").and_then(|v| v.as_str().map(String::from)) {
            if crate::config::LYRIC_COLORS.iter().any(|(n, _)| n.eq_ignore_ascii_case(&s))
                || crate::config::tint_rgb(&s).is_some()
            {
                c.lyric_color = s;
            }
        }
        if let Some(n) = v.remove("StockSat").and_then(|v| v.as_f64()) {
            if n.is_finite() {
                c.stock_sat = n.round().clamp(20.0, 100.0) as u8;
            }
        }
        c.precipitation = v
            .remove("Precipitation")
            .and_then(|v| v.as_str().map(String::from))
            .filter(|s| matches!(s.as_str(), "weather" | "rain" | "snow" | "off"))
            .unwrap_or_else(|| if c.snow { "weather".into() } else { "off".into() });
        c.snow = c.precipitation != "off";
        if let Some(s) = v.remove("Seasonal").and_then(|x| x.as_str().map(String::from)) {
            if ["auto", "on", "off"].contains(&s.as_str()) {
                c.seasonal = s;
            }
        }
        let mut f = |k: &str, d: &mut f64, lo: f64, hi: f64| {
            if let Some(x) = v.remove(k).and_then(|x| x.as_f64()) {
                *d = x.clamp(lo, hi);
            }
        };
        f("GenieDuration", &mut c.genie_ms, GENIE_MS.0, GENIE_MS.1);
        f("MagnifySpeed", &mut c.magnify_speed, SPEED.0, SPEED.1);
        f("AutoHideDelay", &mut c.hide_delay_ms, HIDE_DELAY_MS.0, HIDE_DELAY_MS.1);
        f("AutoHideSpeed", &mut c.hide_speed, SPEED.0, SPEED.1);
        f("DockTintStrength", &mut c.dock_tint_strength, 0.0, 1.0);
        if let Some(Value::String(face)) = v.remove("InterfaceFont") {
            c.interface_font = face;
        }
        if let Some(l) = v.remove("Language").and_then(|x| x.as_str().map(String::from)) {
            if crate::i18n::LANGUAGES.iter().any(|&(code, _)| code == l) {
                c.language = l;
            }
        }
        if let Some(s) = v.remove("DockTint").and_then(|x| x.as_str().map(String::from)) {
            if TINTS.contains(&s.as_str()) {
                c.dock_tint = s;
            }
        }
        if let Some(s) = v.remove("DockTintColor").and_then(|x| x.as_str().map(String::from)) {
            if tint_rgb(&s).is_some() {
                c.dock_tint_color = s;
            }
        }
        if let Some(l) = v.remove("LaunchpadStyle").and_then(|x| x.as_str().map(String::from)) {
            if ["apps", "classic"].contains(&l.as_str()) {
                c.launchpad_style = l;
            }
        }
        if let Some(l) = v.remove("WindowPreview").and_then(|x| x.as_str().map(String::from)) {
            if ["picker", "fan"].contains(&l.as_str()) {
                c.window_preview = l;
            }
        }
        if let Some(l) = v.remove("DockPosition").and_then(|x| x.as_str().map(String::from)) {
            if POSITIONS.contains(&l.as_str()) {
                c.dock_position = l;
            }
        }
        if let Some(Value::Array(r)) = v.remove("Recent") {
            c.recent =
                r.into_iter().filter(|x| x["Key"].is_string() && crate::apps::recent_window(x)).take(3).collect();
        }
        c.claude_limit_5h = v.remove("ClaudeLimit5h").and_then(|x| x.as_u64()).filter(|x| *x > 0);
        if let Some(Value::Object(o)) = v.remove("IconOverrides") {
            c.icon_overrides = o;
        }
        if let Some(Value::Array(p)) = v.remove("Pinned") {
            c.pinned = p.iter().filter_map(|s| s.as_str().map(String::from)).collect();
        }
        if let Some(x) = v.remove("IconSize").and_then(|x| x.as_f64()) {
            c.icon_size = x.clamp(ICON_SIZE.0, ICON_SIZE.1);
        }
        if let Some(x) = v.remove("Magnify").and_then(|x| x.as_f64()) {
            c.magnify = x.clamp(MAGNIFY.0, MAGNIFY.1);
        }
        if let Some(x) = v.remove("DockBottomGap").and_then(|x| x.as_f64()) {
            c.dock_gap = x.round().clamp(DOCK_GAP.0, DOCK_GAP.1);
        }
        v.remove("FullscreenReveal");
        if let Some(x) = v.remove("MenuBarOpacity").and_then(|x| x.as_u64()) {
            c.menu_bar_opacity = x.min(100) as u8;
        }
        if let Some(x) = v.remove("DockIceRefract").and_then(|x| x.as_u64()) {
            c.dock_ice_refract = x.min(300) as u16;
        }
        if let Some(size) = v.remove("DockSize").and_then(|v| v.as_f64()) {
            c.icon_size = size.clamp(16., 128.);
        }
        if let Some(Ok(levels)) = v.remove("GlassLevels").map(serde_json::from_value::<[u8; 5]>) {
            c.glass = levels.map(|x| x.min(100));
        }
        c.quick = super::quick::Prefs::read(v.remove("QuickSwitcher").unwrap_or_default());
        if c.quick.trigger != 0 {
            c.stage_manager = false;
        }
        c.extra = std::sync::Arc::new(v);
        Some(c)
    }

    pub(super) fn to_value(&self) -> Value {
        let mut m = (*self.extra).clone();
        let mut quick = self.quick.json();
        if self.retry_quick != 0 && self.quick.trigger == 0 && !self.stage_manager {
            quick["trigger"] = json!(self.retry_quick);
        }
        let fields = json!({
            "Pinned": self.pinned,
            "IconSize": self.icon_size, "DockSize": self.icon_size, "WindowsLogo":self.windows_logo,"GlassLevels":self.glass,
            "Magnify": self.magnify,
            "HideTaskbar": self.hide_taskbar,
            "MenuBar": self.menu_bar,
            "Genie": self.genie,
            "IconTiles": self.icon_tiles,
            "AutoHide": self.auto_hide,
            "HideDockWhenMaximized": self.hide_maximized,
            "Badges": self.badges,
            "TrayIcons": self.tray_icons,
            "AiUsage": self.ai_usage,
            "ClaudeLimit5h": self.claude_limit_5h,
            "ClaudeUsageOAuth": self.claude_usage_oauth,
            "IconOverrides": self.icon_overrides,
            "Recent": self.recent,
            "ShowRecents": self.show_recents,
            "YunineUpdateCheck": self.update_check,
            "WindowFan": self.window_fan,
            "WinKeySpotlight": self.win_spotlight,
            "DockStatus":self.dock_status,
            "WinKeyLaunchpad":self.win_launchpad,
            "WinKeyFullscreen":self.win_fullscreen,
            "RightDesktop":self.right_actions[0],
            "RightOverview":self.right_actions[1],
            "RightSnip":self.right_actions[2],
            "RightLock":self.right_actions[3],
            "SpotlightHotkey": self.spotlight_hotkey || self.retry_spotlight,
            "Seasonal": self.seasonal,
            "Snow": self.snow,
            "Precipitation": self.precipitation,
            "DownloadsStack": self.downloads_stack,
            "DockBatteries": self.dock_batteries,
            "BatteryPercent": self.battery_percent,
            "SecondaryDocks": self.secondary_docks,
            "StageManager": self.stage_manager,
            "QuickSwitcher": quick,
            "StageSidebar": self.stage_sidebar,
            "StageIconsOnly": self.stage_icons_only,
            "DesktopWidgets": self.desktop_widgets,
            "LyricSize": self.lyric_size,
            "LyricColor": self.lyric_color,
            "StockSat": self.stock_sat,
            "AppSwitcher": self.app_switcher,
            "SwitcherThisScreen": self.switcher_this_screen,
            "SwitcherPerWindow": self.switcher_per_window,
            "AltBacktick": self.alt_backtick,
            "GenieDuration": self.genie_ms,
            "MagnifySpeed": self.magnify_speed,
            "AutoHideDelay": self.hide_delay_ms,
            "AutoHideSpeed": self.hide_speed,
            "ReduceMotion": self.reduce_motion,
            "LiveGlass": self.live_glass,
            "LaunchBounce": self.launch_bounce,
            "LaunchExpand": self.launch_expand,
            "BounceUntilOpened": self.attention_repeat,
            "DockTint": self.dock_tint,
            "DockTintColor": self.dock_tint_color,
            "DockTintStrength": self.dock_tint_strength,
            "Language": self.language,
            "InterfaceFont": self.interface_font,
            "LaunchpadStyle": self.launchpad_style,
            "DockHidden": self.dock_hidden,
            "WindowPreview": self.window_preview,
            "WindowDots": self.window_dots,
            "ClickCycles": self.click_cycles,
            "MenuBarFullscreen": self.menu_bar_fullscreen,
        });
        if let Value::Object(f) = fields {
            m.extend(f);
        }
        // written apart: one more key in the json! above overflows the macro's recursion limit
        m.insert("DockBottomGap".into(), json!(self.dock_gap));
        m.insert("ConfirmClose".into(), json!(self.confirm_close));
        m.insert("DockOverFullscreen".into(), json!(self.dock_over_fullscreen));
        m.insert("BarAutoHide".into(), json!(self.bar_auto_hide));
        m.insert("ClockSeconds".into(), json!(self.clock_seconds));
        m.insert("MusicControls".into(), json!(self.music_controls));
        m.insert("DockIceGlass".into(), json!(self.dock_ice_glass));
        m.insert("DockIceRefract".into(), json!(self.dock_ice_refract));
        m.insert("MenuBarIme".into(), json!(self.menu_bar_ime));
        m.insert("MenuBarOpacity".into(), json!(self.menu_bar_opacity));
        m.insert("DockPosition".into(), json!(self.dock_position));
        m.insert("MenuBarSolidWhenMaximized".into(), json!(self.menu_bar_solid));
        Value::Object(m)
    }
}
