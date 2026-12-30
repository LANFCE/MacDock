//! 执行 Dock 产生的命令，并处理窗口归属和台前调度联动。
use super::*;

impl App {
    /// The dock icon a window belongs to, in screen pixels.
    pub(super) fn icon_for(&mut self, h: HWND, source: Option<HWND>) -> (genie::R, genie::Pour) {
        use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
        let mon = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
        let dock = self
            .secondary
            .iter_mut()
            .find(|d| source.map_or(d.display.id == mon, |src| d.hwnd == src))
            .unwrap_or(&mut self.dock);
        let pour = dock.pour();
        let (x, y, w, hh) = dock.icon_rect_for(h);
        let d = dock.dpi;
        (genie::R { x: x * d, y: y * d, w: w * d, h: hh * d }, pour)
    }

    pub(super) fn restore_stage_from_dock(&mut self, h: HWND, source: HWND) -> bool {
        stage::activate_from_dock(h, || {
            let (icon, _) = self.icon_for(h, Some(source));
            RECT {
                left: icon.x.round() as i32,
                top: icon.y.round() as i32,
                right: (icon.x + icon.w).round() as i32,
                bottom: (icon.y + icon.h).round() as i32,
            }
        })
    }

    /// Returns false to quit.
    pub(super) fn act(&mut self, a: Act, source: HWND) -> bool {
        match a {
            Act::DockClick { front, wins, active } => {
                if self.restore_stage_from_dock(front, source) {
                    return true;
                }
                if self.genie.as_mut().is_some_and(|g| g.reverse_click(&wins)) {
                    return true;
                }
                let action = if active {
                    // Explicit window cycling has already been handled by Dock::click.
                    let mut open = Vec::new();
                    for h in wins {
                        if !open.contains(&h) && unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() } {
                            open.push(h);
                        }
                    }
                    if !open.contains(&front) {
                        return true;
                    }
                    genie::remember_hidden(&open);
                    Act::Minimize { fg: front, wins: open }
                } else {
                    let hidden = genie::take_hidden(&wins);
                    if let Some(&first) = hidden.first() {
                        return self.act(Act::Restore { front: first, minimized: hidden }, source);
                    }
                    if let Some(&visible) = wins.iter().find(|&&h| !unsafe { IsIconic(h) }.as_bool()) {
                        shell::activate(visible);
                        return true;
                    }
                    let minimized: Vec<_> = wins.into_iter().filter(|&h| unsafe { IsIconic(h).as_bool() }).collect();
                    if minimized.is_empty() {
                        shell::activate(front);
                        return true;
                    }
                    Act::Restore { front, minimized }
                };
                return self.act(action, source);
            }
            Act::Quit => return false,
            Act::RecallQQ(session) => {
                if !session.restore() {
                    self.close_flyout();
                    let right = unsafe { GetSystemMetrics(SM_CXSCREEN) } - 10;
                    let top = self.bar.as_ref().map_or(8, |b| b.bottom_px());
                    let content = Box::new(fly_tray::TrayFly::for_qq(session));
                    self.fly = flyout::Flyout::open(menubar::Extra::Tray, content, right, top, self.dock.dpi);
                }
            }
            Act::RecallWeChat(session) => {
                if !session.restore() {
                    self.close_flyout();
                    let right = unsafe { GetSystemMetrics(SM_CXSCREEN) } - 10;
                    let top = self.bar.as_ref().map_or(8, |b| b.bottom_px());
                    let content = Box::new(fly_tray::TrayFly::for_wechat(session));
                    self.fly = flyout::Flyout::open(menubar::Extra::Tray, content, right, top, self.dock.dpi);
                }
            }
            Act::DockPanel { kind, center_x, top } => self.panel_at(kind, center_x, Some(top)),
            Act::OpenSettings => self.open_settings(),
            Act::OpenLaunchpad => self.open_launchpad(),
            Act::Fullscreen => self.update_fullscreen(),
            Act::Minimize { fg, wins } => {
                for &h in &wins {
                    stage::release_cover(h);
                }
                let (icon, pour) = self.icon_for(fg, Some(source));
                match self.genie.as_mut() {
                    Some(g) => g.minimize_from_dock(fg, wins, icon, pour),
                    None => genie::minimize_all(&wins),
                }
            }
            Act::Restore { front, minimized } => {
                // Explicit window cycling and context menu activation skip DockClick.
                // Let Stage own a parked window exactly once. Keep Show All separate.
                if minimized.as_slice() == [front] && self.restore_stage_from_dock(front, source) {
                    return true;
                }
                let (icon, pour) = self.icon_for(front, Some(source));
                match self.genie.as_mut() {
                    Some(g) => g.restore(front, minimized, icon, pour),
                    None => genie::restore_async(front, minimized),
                }
            }
        }
        true
    }
}
