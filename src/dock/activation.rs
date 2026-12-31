//! 应用启动、同一应用内的窗口选择和固定项操作。
use super::*;

impl Item {
    pub(super) fn retain_click_targets(&mut self) {
        // 关窗和下一轮刷新之间也能点击图标。丢弃已经销毁或换了进程的句柄，
        // 保留台前调度停放的窗口和正在参与最小化/还原的窗口。
        self.wins.retain(|w| {
            w.pid != 0
                && shell::window_pid(w.hwnd) == w.pid
                && (unsafe { IsWindowVisible(w.hwnd).as_bool() || IsIconic(w.hwnd).as_bool() }
                    || crate::stage::parked(w.hwnd))
        });
    }

    pub(super) fn recent_launch(&self) -> bool {
        !self.running() && self.key.starts_with("run:") && self.profile_directory.is_none()
    }
}

impl Dock {
    /// Another window of the app (middle click, Shift+click, "New Window" in its menu): its own new-window
    /// switch, the relaunch command its window names, or simply started again (shell::new_window). An app that
    /// is not running is just opened. The icon bounces until the window is there.
    pub(super) fn open_new_window(&mut self, i: usize) {
        previews_hide();
        if !self.items[i].running() {
            self.launch_item(i);
            return;
        }
        let it = &mut self.items[i];
        let profile = it.profile_directory.clone().or_else(|| it.wins.iter().find_map(|w| w.profile_directory.clone()));
        let relaunch = it.wins.iter().find_map(|w| w.relaunch.clone());
        if shell::new_window(it.exe.as_deref(), it.launch.as_deref(), relaunch.as_deref(), profile.as_deref()) {
            it.launching = true;
            it.launch_started = Instant::now();
            it.wins_at_launch = it.wins.len();
        }
        self.wake();
    }

    /// Start an item that is not running. Its icon bounces until its window is there; a folder opens in
    /// Explorer and never gets a window of its own, so it hops once.
    fn launch_item(&mut self, i: usize) -> bool {
        let it = &mut self.items[i];
        let Some(l) = it.launch.as_deref() else { return false };
        if !shell::launch_checked(l, it.recent_launch()) {
            it.launching = false;
            return false;
        }
        if it.folder {
            if self.cfg.launch_bounce {
                it.bounce_t = 0.001;
            }
        } else {
            it.launching = true;
            it.launch_started = Instant::now();
            it.wins_at_launch = 0;
        }
        self.wake();
        true
    }

    pub(super) fn click_foreground(&self) -> HWND {
        let fg = unsafe { GetForegroundWindow() };
        if shell::window_pid(fg) == std::process::id() {
            self.last_app
        } else {
            fg
        }
    }

    pub(super) fn click(&mut self, i: usize) -> Option<Act> {
        self.wake();
        let it = &mut self.items[i];
        if it.trash {
            let fg = self.click_foreground();
            self.trash_click.request(self.hwnd, fg);
            return None;
        }
        if it.stack {
            self.downloads_menu(i);
            return None;
        }
        if it.batteries {
            self.batteries_menu(i);
            return None;
        }
        it.retain_click_targets();
        if it.launch.as_deref() == Some(APPS_ITEM) {
            return Some(Act::OpenLaunchpad);
        }
        // The normal window inventory omits apps hidden to their notification icon.
        // Check for stale visible-window entries too, before the next inventory tick.
        if let Some(spec) = it.launch.as_deref() {
            if !it.wins.iter().any(|w| unsafe { IsWindowVisible(w.hwnd).as_bool() }) {
                if let Some(session) = crate::qq::find(spec, it.exe.as_deref()) {
                    return Some(Act::RecallQQ(session));
                }
            }
            if crate::wechat::is_client(spec, it.exe.as_deref())
                && !it.wins.iter().any(|w| unsafe { IsWindowVisible(w.hwnd) }.as_bool())
            {
                if let Some(session) = crate::wechat::find(spec, it.exe.as_deref()) {
                    return Some(Act::RecallWeChat(session));
                }
            }
        }
        if !self.items[i].running() {
            self.launch_item(i);
            return None;
        }
        let it = &self.items[i];
        // the app the user was in, even if the dock itself somehow got focus
        if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x12) } < 0 {
            let wins: Vec<_> = it.wins.iter().map(|w| w.hwnd).filter(|&h| !unsafe { IsIconic(h) }.as_bool()).collect();
            let fg = unsafe { GetForegroundWindow() };
            crate::genie::remember_hidden(&wins);
            if wins.contains(&fg) {
                return Some(Act::Minimize { fg, wins });
            }
            // A covered app cannot be sampled from the foreground desktop.
            crate::genie::minimize_all(&wins);
            return None;
        }
        let fg = self.click_foreground();
        // a just-minimized last window can still be "foreground" while iconic: that one wants restoring
        if !unsafe { IsIconic(fg) }.as_bool() && it.wins.iter().any(|w| w.hwnd == fg) {
            // the app is in front and has more windows: the click goes to the next one, round and round (one
            // that is minimized comes out of the icon); "Minimize All" is in the menu
            if self.cfg.click_cycles && it.wins.len() >= 2 {
                let alive = |h: isize| it.wins.iter().any(|w| w.hwnd.0 as isize == h);
                if let Some(next) = next_in_ring(&it.ring, fg.0 as isize, alive).map(|h| HWND(h as *mut _)) {
                    if unsafe { IsIconic(next) }.as_bool() {
                        return Some(Act::Restore { front: next, minimized: vec![next] });
                    }
                    shell::activate(next);
                    return None;
                }
            }
            return Some(Act::DockClick { front: fg, wins: it.wins.iter().map(|w| w.hwnd).collect(), active: true });
        }
        let minimized: Vec<HWND> =
            it.wins.iter().map(|w| w.hwnd).filter(|&h| unsafe { IsIconic(h) }.as_bool()).collect();
        let front = minimized.first().copied().unwrap_or(it.wins[0].hwnd);
        Some(Act::DockClick { front, wins: it.wins.iter().map(|w| w.hwnd).collect(), active: false })
    }

    /// Screen rect (DIPs) of the dock icon that owns a window, for the genie to aim at.
    pub(crate) fn icon_rect_for(&mut self, hwnd: HWND) -> (f64, f64, f64, f64) {
        self.peek(1.4); // a hidden dock slides up to catch the window
        if self.trash_click.aimed_at(hwnd) {
            if let Some(it) = self.items.iter().find(|i| i.trash && !i.leaving) {
                return self.icon_screen(it.x, it.size);
            }
        }
        let b = self.b();
        match self.items.iter().find(|i| !i.leaving && i.wins.iter().any(|w| w.hwnd == hwnd)) {
            Some(it) => self.icon_screen(it.x, it.size),
            None => {
                let span = if self.edge().vertical() { self.win_h } else { self.win_w };
                self.icon_screen(span / 2.0 - b / 2.0, b)
            }
        }
    }

    pub(super) fn unpin(&mut self, i: usize) {
        let Some(l) = self.items[i].launch.clone() else { return };
        self.cfg.pinned.retain(|p| !eq_ic(p, &l));
        self.persist();
        self.items[i].leaving = true;
        self.refresh(false);
    }

    /// Keep an app (shell:AppsFolder\… or a path) in the dock, at the end of the pinned ones.
    pub(crate) fn insert_pins(&mut self, at: usize, items: Vec<String>) -> usize {
        let n = crate::pins::insert(&mut self.cfg.pinned, at, items);
        if n > 0 {
            self.persist();
            self.refresh(false);
            self.wake();
        }
        n
    }

    pub(crate) fn unpin_spec(&mut self, spec: &str) {
        if !crate::pins::remove_matching(&mut self.cfg.pinned, spec) {
            return;
        }
        self.persist();
        self.refresh(true);
        self.wake();
    }

    pub(crate) fn pin(&mut self, spec: &str) {
        if crate::pins::contains(&self.cfg.pinned, spec) {
            return;
        }
        self.cfg.pinned.push(spec.to_string());
        self.persist();
        self.refresh(true);
        self.wake();
    }

    pub(super) fn keep(&mut self, i: usize) {
        let Some(l) = self.items[i].launch.clone() else { return };
        if crate::pins::contains(&self.cfg.pinned, &l) {
            return;
        }
        self.cfg.pinned.push(l);
        self.persist();
        // it reappears as a pinned item right away, in the same spot of the running list's order
        self.items.remove(i);
        self.refresh(true);
    }
}
