//! 跟踪各屏覆盖状态、桌面层级和 Dock 生命周期。
use super::*;

impl App {
    /// Show desktop (Win+D, the three-finger swipe down) lifts the desktop window into the topmost band,
    /// above topmost windows that were lower in it: dock, menu bar and widgets vanish and only the wallpaper
    /// is left. Put ours back on top of it while the desktop is up, and the widgets back down after.
    pub(super) fn keep_over_desktop(&mut self, fg: HWND) {
        // Explorer can announce Progman before it has actually moved above
        // the widgets. Rely on the explicit command during that transition.
        let desktop = is_desktop(fg);
        let requested = SHOW_DESKTOP.get().is_some_and(|(_, at)| at.elapsed().as_millis() < 1200);
        if desktop && shell::exclusive_fullscreen() {
            return;
        }
        let up = desktop && (requested || desktop_raised());
        if !desktop && !requested {
            SHOW_DESKTOP.set(None);
        }
        if up {
            for d in std::iter::once(&self.dock).chain(&self.secondary) {
                d.raise_on_desktop();
            }
            if let Some(b) = self.bar.as_ref() {
                b.raise_on_desktop();
            }
        }
        widgets::set_raised(up);
    }

    pub(super) fn update_fullscreen(&mut self) {
        // 立即刷新覆盖之前收到的位置变动；扫描中再次到达的变动另开一个窗口。
        if geometry::consume() {
            crate::backdrop::layout_changed();
        }
        let exclusive = shell::exclusive_fullscreen();
        let fg = unsafe { GetForegroundWindow() };
        let px = self.bar.as_ref().and_then(|b| b.coverage_height());
        let Some(snapshot) = snapshot::scan(px, &mut self.fs_history) else {
            // 设备切换过程中枚举可能失败；保留上次结果，不在未知拓扑上解除阻塞。
            if exclusive {
                self.pause_desktop(true);
                self.dock.set_fullscreen(true);
                for d in &mut self.secondary {
                    d.set_fullscreen(true);
                }
                if let Some(b) = &mut self.bar {
                    b.set_hidden(true);
                }
                self.bar_away = true;
                ai_usage::set_paused(true);
                stage::block_all();
            }
            return;
        };
        // 前台已经是桌面时，三指下滑可能只有几何通知。复用全屏扫描，不再加钩子。
        if snapshot.desktop_raised() != self.desktop_lifted {
            self.desktop_lifted = snapshot.desktop_raised();
            if is_desktop(fg) {
                self.desktop_pending = true;
            }
        }
        let fg_pid = shell::window_pid(fg);
        let policy = snapshot.policy(fg, fg_pid, exclusive, self.dock.cfg.menu_bar_fullscreen);
        // SHQueryUserNotificationState 只报告系统状态，不能用于推断具体独占屏幕。
        let transient = fg.is_invalid() || fg_pid == std::process::id();
        self.pause_desktop(policy.pause || (transient && self.fullscreen && snapshot.owners().next().is_some()));
        stage::fullscreen(&snapshot, exclusive);
        for d in std::iter::once(&mut self.dock).chain(&mut self.secondary) {
            d.yield_edges(!exclusive && snapshot.crowded(d.display.id));
            d.set_fullscreen(exclusive || snapshot.on(d.display.id));
        }
        let changed = self.bar_away != policy.hide_bar;
        if changed {
            self.bar_away = policy.hide_bar;
            ai_usage::set_paused(policy.hide_bar);
        }
        if let Some(b) = self.bar.as_mut() {
            let (overlaps, yielding) = snapshot.primary_overlap(b.bottom_px());
            let entering = b.apply_context(policy.hide_bar, policy.overlay, overlaps, yielding);
            if policy.overlay && (entering || changed || self.bar_foreground != fg) {
                // 视频有可能也是置顶窗口；不在每次拖动扫描时重排顶栏。
                unsafe {
                    #[cfg(test)]
                    snapshot::metrics::position();
                    let _ = SetWindowPos(b.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            b.poll_covered(snapshot.covered);
        }
        self.bar_foreground = fg;
    }

    fn pause_desktop(&mut self, on: bool) {
        if self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        if let Some(g) = self.genie.as_mut() {
            g.pause(on);
        }
        snow::pause(on);
        widgets::pause(on);
        if !on {
            taskbar::keep_hidden();
        }
    }

    pub(super) fn reconcile_displays(&mut self) {
        self.refresh_displays(false);
    }

    pub(super) fn refresh_displays(&mut self, settled: bool) {
        // a side dock is one strip, on the monitor at that edge of the desktop. A bottom dock stays on
        // the primary, and SecondaryDocks adds the others.
        let edge = config::DockEdge::parse(&self.dock.cfg.dock_position);
        let primary = display::dock_monitor(edge);
        if settled && primary == self.dock.display {
            self.dock.apply_display();
        } else {
            self.dock.place_on(primary);
        }
        stage::set_dock_inset(self.dock.stage_inset());
        let wanted = if edge.vertical() || !self.dock.cfg.secondary_docks { Vec::new() } else { display::secondary() };
        self.secondary.retain_mut(|dock| {
            if let Some(d) = wanted.iter().find(|d| d.id == dock.display.id) {
                if settled || *d != dock.display {
                    dock.display = *d;
                    dock.apply_display();
                }
                true
            } else {
                destroy_dock(dock);
                false
            }
        });
        for d in wanted {
            if self.secondary.iter().any(|dock| dock.display.id == d.id) {
                continue;
            }
            let hwnd = match dock::try_create_window() {
                Ok(hwnd) => hwnd,
                Err(err) => {
                    crate::platform::report_error("create secondary Dock", err);
                    continue;
                }
            };
            dropfiles::register(hwnd);
            let mut dock = Dock::new(hwnd, self.dock.cfg.clone(), d);
            dock.start();
            self.secondary.push(dock);
        }
    }
}
