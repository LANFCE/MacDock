//! 把提交的设置应用到各窗口和服务，处理运行时冲突与回退。
use super::*;

impl App {
    pub(super) fn on_settings(&mut self, ch: fly_settings::Change) -> bool {
        use fly_settings::{Change, Key};
        let old = self.dock.config().clone();
        let mut done = true;
        match ch {
            Change::Open => {
                self.open_settings();
                return true;
            }
            Change::EditWidgets(sel) => {
                self.open_widget_editor(sel);
                return true;
            }
            Change::Restart => {
                return !restart();
            }
            Change::ImportPins => {
                let items = pins::taskbar();
                let empty = items.is_empty();
                let count = self.dock.insert_pins(self.dock.cfg.pinned.len(), items);
                let msg = if empty {
                    shell::wide(i18n::t("No readable Windows taskbar pins."))
                } else if count == 0 {
                    shell::wide(i18n::t("All pins already exist or are unavailable."))
                } else {
                    shell::wide(&format!("{} {count}", i18n::t("New pins added:")))
                };
                unsafe {
                    MessageBoxW(
                        self.win.as_ref().map(|w| w.hwnd).unwrap_or_default(),
                        windows::core::PCWSTR(msg.as_ptr()),
                        w!("MacDock"),
                        MB_OK,
                    );
                }
            }
            Change::Quick(row, owner, anchor) => {
                let editing = !matches!(row, dock::quick::editor::Edit::Trigger);
                dock::quick::edit(&mut self.dock, row, owner, anchor);
                if editing {
                    if let Some(w) =
                        self.win.as_mut().filter(|w| !self.win_widgets && (owner.0.is_null() || w.hwnd == owner))
                    {
                        w.quick_editor(dock::quick::editor_slots(&mut self.dock));
                    }
                }
                self.update_fullscreen();
            }
            Change::ResetAll => {
                dock::quick::disable(&mut self.dock);
                // one change at a time, so each gets the same follow-up as when it is set by hand
                for (k, v) in fly_settings::defaults_differing(self.dock.config()) {
                    self.on_settings(Change::Set(k, v, true));
                }
                return true;
            }
            Change::Set(k, v, d) => {
                if k == Key::Stage && v >= 0.5 && self.dock.cfg.quick.trigger != 0 {
                    dock::quick::stage_blocked(self.dock.hwnd);
                    if let Some(win) = self.win.as_mut() {
                        win.sync_settings(&self.dock.cfg);
                    }
                    return true;
                }
                // Never persist a preference we could not apply, even briefly.
                if k == Key::SpotlightHotkey {
                    let on = v >= 0.5;
                    if old.spotlight_hotkey != on && !set_spotlight_hotkey(on) {
                        if let Some(win) = self.win.as_mut() {
                            win.sync_settings(&old);
                        }
                        let msg = shell::wide(i18n::t("Alt+Space is unavailable. Check other keyboard shortcuts."));
                        unsafe {
                            MessageBoxW(
                                self.win.as_ref().map(|w| w.hwnd).unwrap_or_default(),
                                windows::core::PCWSTR(msg.as_ptr()),
                                w!("MacDock"),
                                MB_OK | MB_ICONWARNING,
                            );
                        }
                        return true;
                    }
                    self.dock.cfg.spotlight_chosen();
                }
                // 用户打开动画时先取得覆层，失败时不写入无法兑现的设置。
                let pending_genie = if k == Key::Genie && v >= 0.5 && self.genie.is_none() {
                    match genie::Genie::try_new() {
                        Ok(g) => Some(g),
                        Err(err) => {
                            crate::platform::report_error("enable Genie overlay", &err);
                            if let Some(win) = self.win.as_mut() {
                                win.sync_settings(&old);
                            }
                            let msg = shell::wide(&err.to_string());
                            unsafe {
                                MessageBoxW(
                                    self.dock.hwnd,
                                    windows::core::PCWSTR(msg.as_ptr()),
                                    w!("MacDock"),
                                    MB_OK | MB_ICONWARNING,
                                );
                            }
                            return true;
                        }
                    }
                } else {
                    None
                };
                if k == Key::Stage && v >= 0.5 {
                    self.dock.cfg.quick_chosen();
                }
                done = d;
                let changed = fly_settings::apply(&mut self.dock.cfg, k, v);
                self.dock.config_dirty = true;
                if done {
                    self.dock.cfg.save();
                }
                if old.glass != self.dock.cfg.glass || old.windows_logo != self.dock.cfg.windows_logo {
                    gfx::set_material(self.dock.cfg.glass);
                    menubar::WINDOWS_LOGO.store(self.dock.cfg.windows_logo, std::sync::atomic::Ordering::Relaxed);
                    if let Some(b) = self.bar.as_mut() {
                        b.redraw();
                    }
                }
                if done
                    && matches!(
                        k,
                        Key::GlassStyle | Key::Transmission | Key::Blur | Key::Refraction | Key::Highlight | Key::Glow
                    )
                    && self.dock.cfg.desktop_widgets
                {
                    widgets::reload();
                }
                if !changed && !done {
                    return true;
                }
                let c = self.dock.config().clone();
                match k {
                    Key::StageSidebar => {
                        stage::set_sidebar(c.stage_sidebar);
                        self.update_fullscreen();
                    }
                    Key::StageIconsOnly => stage::set_icons_only(c.stage_icons_only),
                    Key::Stage => {
                        if c.stage_manager != stage::enabled() {
                            stage::toggle();
                        }
                        if c.stage_manager != stage::enabled() {
                            self.dock.update_config(|cfg| cfg.stage_manager = stage::enabled());
                        }
                        self.update_fullscreen();
                    }
                    Key::UpdateCheck => update::enable(c.update_check),
                    Key::WinSpotlight => winkey::set(c.win_spotlight || c.win_launchpad),
                    Key::AltBacktick => switcher::set_backtick(c.alt_backtick),
                    Key::ConfirmClose => dock::set_close_confirmation(c.confirm_close),
                    Key::BarAutoHide | Key::ClockSeconds => {
                        if let Some(b) = self.bar.as_mut() {
                            b.appearance(c.bar_auto_hide, c.clock_seconds, true);
                        }
                        self.update_fullscreen();
                    }
                    Key::MenuBarFullscreen => self.update_fullscreen(),
                    Key::Genie => {
                        if let Some(mut g) = pending_genie {
                            g.start();
                            g.pause(self.fullscreen);
                            self.genie = Some(g);
                        } else if !c.genie {
                            if let Some(mut g) = self.genie.take() {
                                g.stop();
                            }
                        }
                    }
                    Key::InterfaceFont => {
                        gfx::set_interface_font(&c.interface_font);
                        if let Some(b) = self.bar.as_mut() {
                            b.redraw();
                        }
                    }
                    Key::Language => {
                        i18n::set(&c.language);
                        if let Some(w) = &self.win {
                            let title = shell::wide(i18n::t("Dock Settings"));
                            unsafe {
                                let _ = SetWindowTextW(w.hwnd, windows::core::PCWSTR(title.as_ptr()));
                            }
                        }
                        if let Some(b) = self.bar.as_mut() {
                            b.redraw();
                        }
                    }
                    Key::HideTaskbar => {
                        if c.hide_taskbar {
                            taskbar::hide();
                        } else {
                            taskbar::restore(false);
                        }
                    }
                    Key::MenuBarSolid => {
                        if let Some(b) = self.bar.as_mut() {
                            b.set_solid_option(c.menu_bar_solid);
                        }
                        self.update_fullscreen();
                    }
                    Key::MenuBarOpacity => {
                        if let Some(b) = self.bar.as_mut() {
                            b.set_opacity(c.menu_bar_opacity);
                        }
                    }
                    Key::ReduceMotion => {
                        widgets::reduce_motion(c.reduce_motion);
                        if let Some(b) = self.bar.as_mut() {
                            b.set_reduce_motion(c.reduce_motion);
                        }
                    }
                    Key::LyricSize | Key::LyricColor | Key::StockSat => {
                        widgets::set_appearance(c.lyric_size, config::lyric_rgb(&c.lyric_color), c.stock_sat);
                    }
                    Key::DockIceRefract => {
                        widgets::set_ice_refract(c.dock_ice_refract as u32);
                    }
                    Key::BatteryPct | Key::AiUsage | Key::TrayIcons | Key::MenuBarIme => {
                        let (o, on) = match k {
                            Key::BatteryPct => (menubar::BarOpt::BatteryPercent, c.battery_percent),
                            Key::AiUsage => (menubar::BarOpt::AiUsage, c.ai_usage),
                            Key::MenuBarIme => (menubar::BarOpt::Ime, c.menu_bar_ime),
                            _ => (menubar::BarOpt::TrayIcons, c.tray_icons),
                        };
                        if let Some(b) = self.bar.as_mut() {
                            b.set_option(o, on);
                        }
                        if k == Key::AiUsage {
                            if on && c.menu_bar {
                                ai_usage::start(c.claude_limit_5h, c.claude_usage_oauth, || {});
                            } else {
                                ai_usage::disable();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.dock.settings_changed(&old, done);
        if old.secondary_docks != self.dock.cfg.secondary_docks || old.dock_position != self.dock.cfg.dock_position {
            self.reconcile_displays();
            self.update_fullscreen();
        }
        stage::set_dock_inset(self.dock.stage_inset());
        self.sync_config(self.dock.hwnd, done);
        if done {
            self.apply_genie_timing();
            snow::sync(&self.dock.cfg);
        }
        true
    }

    // Propagate a saved change before another screen handles input and saves its copy.
    pub(super) fn sync_config(&mut self, source: HWND, relayout: bool) {
        let cfg = if source == self.dock.hwnd {
            if !std::mem::take(&mut self.dock.config_dirty) {
                return;
            }
            if self.secondary.is_empty() && (self.win.is_none() || self.win_widgets) {
                return;
            }
            self.dock.cfg.clone()
        } else {
            let Some(d) = self.secondary.iter_mut().find(|d| d.hwnd == source) else { return };
            if !std::mem::take(&mut d.config_dirty) {
                return;
            }
            self.dock.mirror_config(&d.cfg, relayout);
            self.dock.cfg.clone()
        };
        if let Some(w) = self.win.as_mut().filter(|_| !self.win_widgets) {
            w.sync_settings(&cfg);
        }
        for d in &mut self.secondary {
            if d.hwnd != source {
                d.mirror_config(&cfg, relayout);
            }
        }
    }

    pub(super) fn apply_genie_timing(&mut self) {
        let c = self.dock.config();
        flyout::set_motion(!c.reduce_motion);
        crate::backdrop::PANEL_LIVE
            .store(c.live_glass && compat::desktop().borderless, std::sync::atomic::Ordering::Relaxed);
        let secs = (c.genie_secs(false), c.genie_secs(true));
        if let Some(g) = self.genie.as_mut() {
            g.secs = secs;
        }
    }
}
