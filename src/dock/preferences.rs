//! 将设置增量应用到当前 Dock，保持各屏幕的局部覆盖。
use super::*;

impl Dock {
    // -------------------------------------------------------------- auto-hide

    pub(crate) fn auto_hide(&self) -> bool {
        self.cfg.auto_hide
    }

    /// Change a setting owned by another part of the app (the menu bar) through the dock's config, so the
    /// dock's next save doesn't write the old value back.
    pub(crate) fn update_config(&mut self, f: impl FnOnce(&mut Config)) -> &Config {
        f(&mut self.cfg);
        self.persist();
        &self.cfg
    }

    pub(super) fn persist(&mut self) {
        self.cfg.save();
        self.config_dirty = true;
    }

    pub(crate) fn mirror_config(&mut self, cfg: &Config, relayout: bool) {
        let old = std::mem::replace(&mut self.cfg, cfg.clone());
        self.settings_changed(&old, relayout);
        if old.pinned != cfg.pinned || old.recent != cfg.recent || old.icon_overrides != cfg.icon_overrides {
            self.refresh(false);
            for i in 0..self.items.len() {
                let key = &self.items[i].key;
                if old.icon_overrides.get(key) != cfg.icon_overrides.get(key) {
                    self.reload_icon(i);
                }
            }
        }
    }

    pub(crate) fn config(&self) -> &Config {
        &self.cfg
    }

    /// The Settings panel changed the config (already saved): redo what depends on what changed. `relayout`
    /// is false while a size slider is still being dragged (icons are cut again once it is let go).
    pub(crate) fn settings_changed(&mut self, old: &Config, relayout: bool) {
        if old.launch_bounce && !self.cfg.launch_bounce {
            // A slow launcher can remain pending after the preference changes.
            // Stop its arc immediately, without cancelling attention notifications.
            for item in &mut self.items {
                if !item.attention_bounce {
                    item.bounce_t = 0.;
                }
            }
            self.wake();
        }
        if (old.dock_status, old.menu_bar) != (self.cfg.dock_status, self.cfg.menu_bar) {
            if self.show_status() {
                self.panels.update_status();
            }
            self.fit_icons();
            self.fit_window();
            self.panels.clear();
            self.drawn.clear();
            self.wake();
        }
        if old.music_controls != self.cfg.music_controls {
            self.control_press = None;
            self.control_hover = None;
            self.panels.inside = false;
            self.panels.point(None);
            self.panels.clear();
            self.drawn.clear();
            self.wake();
        }
        if old.right_actions != self.cfg.right_actions {
            self.panels.widths.get_or_insert(old.right_actions.map(|v| v as u8 as f32));
            self.control_press = None;
            self.drawn.clear();
            self.wake();
        }
        if old.glass != self.cfg.glass {
            self.behind = None;
            self.glass_layer = None;
            self.backdrop_gen = self.backdrop_gen.wrapping_add(1);
            self.drawn.clear();
            self.wake();
        }
        if old.dock_ice_refract != self.cfg.dock_ice_refract {
            self.glass_layer = None;
            self.drawn.clear();
            self.wake();
        }
        if old.dock_ice_glass != self.cfg.dock_ice_glass {
            self.load_frost();
            self.behind = None;
            self.glass_layer = None;
            self.backdrop_gen = self.backdrop_gen.wrapping_add(1);
            self.drawn.clear();
            self.wake();
        }
        if old.live_glass != self.cfg.live_glass {
            // off: stop every capture and fall back to the wallpaper glass; on: the next frame starts them again
            if let Some(b) = self.backdrop.as_mut() {
                b.clear();
            }
            self.behind = None;
            self.backdrop_gen += 1;
            self.drawn.clear();
            self.wake();
        }
        if (&old.dock_tint, &old.dock_tint_color, old.dock_tint_strength)
            != (&self.cfg.dock_tint, &self.cfg.dock_tint_color, self.cfg.dock_tint_strength)
        {
            self.drawn.clear();
            self.wake();
        }
        if (old.auto_hide, old.hide_maximized, old.dock_hidden)
            != (self.cfg.auto_hide, self.cfg.hide_maximized, self.cfg.dock_hidden)
        {
            self.maximized = self.cached_maximized();
            self.apply_auto_hide();
        }
        if old.dock_hidden != self.cfg.dock_hidden {
            if self.cfg.dock_hidden {
                self.unreserve();
                self.conceal();
                self.wall_strip = None;
                self.behind = None;
                self.glass_layer = None;
                self.glass = None;
                self.frost = None;
                self.over = None;
                self.label = None;
                crate::wireless::want(false);
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_SNOW);
                }
            } else {
                self.load_frost();
                if !self.slides_away() {
                    self.reserve();
                    self.hide = 0.;
                }
                if !self.fullscreen {
                    self.reveal();
                }
            }
            self.sync_edge_timer();
        }
        if old.dock_over_fullscreen != self.cfg.dock_over_fullscreen {
            if self.fullscreen && !self.cfg.dock_over_fullscreen && !self.hidden {
                self.conceal();
            }
            self.sync_edge_timer();
        }
        if old.window_preview != self.cfg.window_preview || old.window_fan != self.cfg.window_fan {
            previews_hide();
            self.fan_hover = None;
        }
        if old.interface_font != self.cfg.interface_font || old.language != self.cfg.language {
            self.label = None;
            for item in &mut self.items {
                item.badge_text = None;
            }
        }
        if old.badges != self.cfg.badges {
            unsafe {
                if self.cfg.badges {
                    self.seen = Some(badges::Seen::load());
                    if self.main_dock() {
                        SetTimer(self.hwnd, TIMER_TOASTS, 3000, None);
                    }
                } else {
                    let _ = KillTimer(self.hwnd, TIMER_TOASTS);
                    self.seen = None;
                    for it in &mut self.items {
                        it.badge = 0;
                        it.badge_text = None;
                        it.last_badge = None;
                        it.attention_pending = false;
                    }
                }
            }
            self.update_badges();
        }
        if old.show_recents != self.cfg.show_recents
            || old.downloads_stack != self.cfg.downloads_stack
            || old.dock_batteries != self.cfg.dock_batteries
        {
            self.refresh(false);
        }
        if old.dock_position != self.cfg.dock_position {
            // Explorer moves desktop icons only after the AppBar change.
            unsafe {
                SetTimer(self.hwnd, TIMER_WORKAREA, 420, None);
            }
            self.load_frost();
            self.repaint_batteries();
            self.unreserve();
            self.fit_b = f64::MAX;
            self.fit_icons();
            self.fit_window();
            if !self.cfg.auto_hide {
                self.reserve();
            }
            self.drawn.clear();
            self.wake();
        }
        // the gap moves the window and the AppBar strip, so it is laid out again like a size change
        let look = old.icon_size != self.cfg.icon_size
            || old.magnify != self.cfg.magnify
            || old.icon_tiles != self.cfg.icon_tiles
            || old.dock_gap != self.cfg.dock_gap;
        if relayout && (look || self.look_pending) {
            self.look_pending = false;
            self.apply_display();
        } else if look {
            self.look_pending = true;
            self.fit_icons();
            self.fit_window();
        }
        self.drawn.clear();
        self.wake();
    }

    pub(crate) fn set_auto_hide(&mut self, on: bool) {
        self.cfg.auto_hide = on;
        self.persist();
        self.maximized = self.cached_maximized();
        self.apply_auto_hide();
    }
}
