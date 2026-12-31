//! 处理系统、应用、下载与外设菜单。弹出前后由 Dock 保持焦点和悬停状态。
use super::*;

impl Dock {
    pub(super) fn show_system_menu(&mut self, at: Anchor) -> Option<Act> {
        use crate::menubar::{BarAct, MenuBar};
        self.menu_up = true;
        self.label_alpha = 0.;
        self.frame();
        let action = MenuBar::dock_menu(self.hwnd, &self.cfg, at, self.dpi);
        self.menu_up = false;
        self.wake();
        match action? {
            BarAct::Quit => Some(Act::Quit),
            BarAct::OpenSettings => Some(Act::OpenSettings),
            BarAct::ToggleAutoHide => {
                self.set_auto_hide(!self.cfg.auto_hide);
                None
            }
            _ => None,
        }
    }

    pub(super) fn context_menu(&mut self) -> Option<Act> {
        previews_hide();
        let (mx, my) = self.cursor();
        let idx = self.item_at(self.along(mx, my)).filter(|&i| self.hit_item(i, mx, my));
        let dpi = self.dpi;
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let (sx, sy) = self.slide_offset();
        if self.controls().and_then(|l| l.light_at(mx - sx, my - sy)).is_some_and(|v| v.0 == 0) {
            let (rows, ids) = crate::music::menu();
            if let Some(id) = self.popup(&rows, Anchor::Point(p.x, p.y), dpi).and_then(|i| ids.get(i).cloned()) {
                crate::music::choose(id);
            }
            self.wake();
            return None;
        }
        if self.show_status() && self.control_at((mx, my)) == Some(controls::Button::System) {
            return self.show_system_menu(Anchor::Point(p.x, p.y));
        }
        enum Do {
            Hide,
            SystemMenu,
            QuitDock,
            Profile,
            Settings,
            Launchpad,
            OpenTrash,
            EmptyTrash,
            Activate(HWND),
            Launch,
            NewWindow,
            ShowAll,
            MinimizeAll,
            Unpin,
            Keep,
            Explorer,
            QuitApp,
            CloseCurrent(HWND, u32),
            CloseTab(HWND, u32),
            HideStack,
            FolderStack,
            ForgetRecent,
            ToggleRecents,
            ToggleStack,
            ToggleBatteries,
            HideBatteries,
            BtSettings,
        }
        let mut entries: Vec<Entry> = Vec::new();
        let mut acts: Vec<Option<Do>> = Vec::new();
        let mut add = |e: Entry, d: Option<Do>| {
            entries.push(e);
            acts.push(d);
        };
        let anchor;
        match idx {
            None => {
                // the plate between icons (the divider on macOS): dock settings
                add(Entry::item(if self.cfg.auto_hide { "Turn Hiding Off" } else { "Turn Hiding On" }), Some(Do::Hide));
                add(Entry::Sep, None);
                add(Entry::item("Show Recent Apps").checked(self.cfg.show_recents), Some(Do::ToggleRecents));
                add(Entry::item("Show Downloads Stack").checked(self.cfg.downloads_stack), Some(Do::ToggleStack));
                add(Entry::item("Show Batteries").checked(self.cfg.dock_batteries), Some(Do::ToggleBatteries));
                add(Entry::Sep, None);
                add(Entry::item("Launchpad"), Some(Do::Launchpad));
                add(Entry::item("Dock Settings…"), Some(Do::Settings));
                if !self.cfg.menu_bar {
                    add(Entry::Sep, None);
                    add(Entry::item("System Menu").gesture("›"), Some(Do::SystemMenu));
                    add(Entry::item("Quit Dock"), Some(Do::QuitDock));
                }
                anchor = Anchor::Point(p.x, p.y);
            }
            Some(i) => {
                let it = &self.items[i];
                if it.stack {
                    add(Entry::item("Open Downloads"), Some(Do::Launch));
                    add(Entry::item("Remove from Dock"), Some(Do::HideStack));
                } else if it.batteries {
                    add(Entry::item("Bluetooth & devices…"), Some(Do::BtSettings));
                    add(Entry::item("Remove from Dock"), Some(Do::HideBatteries));
                } else if it.trash {
                    add(Entry::item("Open"), Some(Do::OpenTrash));
                    add(Entry::item("Empty Recycle Bin"), Some(Do::EmptyTrash));
                } else if it.launch.as_deref() == Some(APPS_ITEM) {
                    add(Entry::item("Open"), Some(Do::Launch));
                    add(Entry::Sep, None);
                    add(Entry::item("Dock Settings…"), Some(Do::Settings));
                    if it.pinned() {
                        add(Entry::item("Remove from Dock"), Some(Do::Unpin));
                    }
                } else {
                    for w in it.wins.iter().take(12) {
                        let t: String = if w.title.chars().count() > 48 {
                            w.title.chars().take(47).chain(Some('…')).collect()
                        } else {
                            w.title.clone()
                        };
                        add(Entry::named(t), Some(Do::Activate(w.hwnd)));
                    }
                    if it.running() {
                        add(Entry::Sep, None);
                    }
                    if it.running() {
                        add(Entry::item("New Window").gesture("Shift+Click"), Some(Do::NewWindow));
                        let target = it
                            .wins
                            .iter()
                            .find(|w| w.hwnd == self.last_app)
                            .or_else(|| it.wins.iter().find(|w| !unsafe { IsIconic(w.hwnd) }.as_bool()))
                            .or_else(|| it.wins.first());
                        if let Some(w) = target {
                            add(Entry::item("Close Current Window…"), Some(Do::CloseCurrent(w.hwnd, w.pid)));
                        }
                        if let Some(w) = target.filter(|w| w.exe.as_deref().or(it.exe.as_deref()).is_some_and(tab_app))
                        {
                            add(
                                Entry::item("Close Current Tab").gesture("Ctrl+W"),
                                Some(Do::CloseTab(w.hwnd, shell::window_pid(w.hwnd))),
                            );
                        }
                    } else if it.launch.is_some() {
                        add(Entry::item("Open"), Some(Do::Launch));
                    }
                    if it.folder {
                        add(Entry::item("Recent Items").gesture("Shift+Click"), Some(Do::FolderStack));
                    }
                    if it.wins.len() >= 2 {
                        add(Entry::item("Show All Windows"), Some(Do::ShowAll));
                        add(Entry::item("Minimize All"), Some(Do::MinimizeAll));

                        add(Entry::Sep, None);
                    }
                    if !it.pinned() && !it.running() && self.cfg.recent.iter().any(|r| r["Key"] == it.key.as_str()) {
                        add(Entry::item("Remove from Recents"), Some(Do::ForgetRecent));
                    }
                    if it.pinned() {
                        add(Entry::item("Remove from Dock"), Some(Do::Unpin));
                    } else if it.launch.is_some() {
                        add(Entry::item("Keep in Dock"), Some(Do::Keep));
                    }
                    if it.exe.as_ref().is_some_and(|e| std::path::Path::new(e).exists()) {
                        add(Entry::item("Show in Explorer"), Some(Do::Explorer));
                    }
                    add(Entry::Sep, None);
                    add(Entry::item("Dock Settings…"), Some(Do::Settings));
                    if it.running() {
                        add(Entry::Sep, None);
                        add(Entry::item(crate::i18n::fill("Quit {}…", &it.name)), Some(Do::QuitApp));
                    }
                }
                // Keep power and system actions reachable without a blank gap.
                if !self.cfg.menu_bar && (!self.show_status() || self.controls().is_none()) {
                    add(Entry::Sep, None);
                    add(Entry::item("System Menu").gesture("›"), Some(Do::SystemMenu));
                }
                // inward from the icon: above a bottom dock, beside a side dock
                anchor = self.menu_anchor(i);
            }
        }
        add(Entry::Sep, None);
        add(Entry::item("Only show windows on this display").checked(self.profile.local), Some(Do::Profile));
        let chosen = self.popup(&entries, anchor, dpi);
        self.wake();
        let d = chosen.and_then(|c| acts.get_mut(c).and_then(|a| a.take()))?;
        let i = idx.unwrap_or(0);
        match d {
            Do::Profile => self.toggle_local_windows(),
            Do::Hide => self.set_auto_hide(!self.cfg.auto_hide),
            Do::SystemMenu => return self.show_system_menu(Anchor::Point(p.x, p.y)),
            Do::QuitDock => {
                if confirm_exit(self.hwnd) {
                    return Some(Act::Quit);
                }
            }
            Do::Settings => return Some(Act::OpenSettings),
            Do::Launchpad => return Some(Act::OpenLaunchpad),
            Do::OpenTrash => shell::launch(TRASH),
            Do::EmptyTrash => {
                unsafe {
                    let _ = SHEmptyRecycleBinW(HWND::default(), PCWSTR::null(), 0);
                }
                // the full ↔ empty icon arrives with the next refresh
                shell_tiles_stale();
            }
            Do::Activate(h) if unsafe { IsIconic(h) }.as_bool() => {
                return Some(Act::Restore { front: h, minimized: vec![h] });
            }
            Do::Activate(h) => shell::activate(h),
            Do::FolderStack => self.downloads_menu(i),
            Do::Launch => {
                if self.items[i].launch.as_deref() == Some(APPS_ITEM) {
                    return Some(Act::OpenLaunchpad);
                }
                if let Some(l) = self.items[i].launch.clone() {
                    if let Some(session) = crate::qq::find(&l, self.items[i].exe.as_deref()) {
                        return Some(Act::RecallQQ(session));
                    }
                    if let Some(session) = crate::wechat::find(&l, self.items[i].exe.as_deref()) {
                        return Some(Act::RecallWeChat(session));
                    }
                    shell::launch_checked(&l, self.items[i].recent_launch());
                }
            }
            Do::NewWindow => self.open_new_window(i),
            Do::ShowAll => {
                // the ones on screen come up together, in the order they are in; minimized ones follow out of the icon
                let wins: Vec<HWND> = self.items[i].wins.iter().map(|w| w.hwnd).collect();
                let iconic = |h: &HWND| unsafe { IsIconic(*h) }.as_bool();
                for h in wins.iter().rev().filter(|h| !iconic(h)) {
                    shell::raise(*h);
                }
                let minimized: Vec<HWND> = wins.iter().copied().filter(iconic).collect();
                let front = wins.iter().copied().find(|h| !iconic(h)).or(minimized.first().copied())?;
                if minimized.is_empty() {
                    shell::activate(front);
                    return None;
                }
                return Some(Act::Restore { front, minimized });
            }
            Do::MinimizeAll => {
                let wins: Vec<HWND> = self.items[i].wins.iter().map(|w| w.hwnd).collect();
                let front = self.last_app;
                if wins.contains(&front) && !unsafe { IsIconic(front) }.as_bool() {
                    // the app is in front: each window flies into the icon. The genie takes the front one's picture
                    // off the screen, so let the menu that was just over it get off the screen first
                    unsafe {
                        let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                        let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                    }
                    return Some(Act::Minimize { fg: front, wins });
                }
                crate::genie::minimize_all(&wins);
            }
            Do::Unpin => self.unpin(i),
            Do::Keep => self.keep(i),
            Do::Explorer => {
                if let Some(e) = self.items[i].exe.clone() {
                    shell::show_in_explorer(&e);
                }
            }
            Do::CloseTab(h, pid) => close_tab(h, pid),
            Do::CloseCurrent(h, pid) => {
                if let Some(w) = self.items[i].wins.iter().find(|w| w.hwnd == h && w.pid == pid) {
                    let question = shell::wide(&crate::i18n::fill(
                        "Close the window “{}”?",
                        &w.title.chars().take(70).collect::<String>(),
                    ));
                    if !self.cfg.confirm_close
                        || unsafe {
                            MessageBoxW(
                                self.hwnd,
                                PCWSTR(question.as_ptr()),
                                w!("Dock"),
                                MB_OKCANCEL | MB_ICONQUESTION | MB_TOPMOST | MB_DEFBUTTON2,
                            ) == IDOK
                        }
                    {
                        request_close(self.hwnd, std::slice::from_ref(w));
                    }
                }
            }
            Do::QuitApp => {
                let it = &self.items[i];
                if confirm_close_all(self.hwnd, &it.name, it.wins.len()) {
                    request_close(self.hwnd, &it.wins);
                }
            }
            Do::ToggleRecents => {
                self.cfg.show_recents = !self.cfg.show_recents;
                self.persist();
                self.refresh(false);
            }
            Do::ToggleStack => {
                self.cfg.downloads_stack = !self.cfg.downloads_stack;
                self.persist();
                self.refresh(false);
            }
            Do::HideStack => {
                self.cfg.downloads_stack = false;
                self.persist();
                self.items[i].leaving = true;
                self.refresh(false);
            }
            Do::ToggleBatteries => {
                self.cfg.dock_batteries = !self.cfg.dock_batteries;
                self.persist();
                self.refresh(false);
            }
            Do::HideBatteries => {
                self.cfg.dock_batteries = false;
                self.persist();
                self.items[i].leaving = true;
                self.refresh(false);
            }
            Do::BtSettings => shell::launch("ms-settings:bluetooth"),
            Do::ForgetRecent => {
                let key = self.items[i].key.clone();
                self.cfg.recent.retain(|r| r["Key"] != key.as_str());
                self.persist();
                self.refresh(false);
            }
        }
        None
    }

    pub(super) fn recent_item(&mut self, r: &serde_json::Value) -> Item {
        let s = |k: &str| r[k].as_str().map(String::from);
        let key = s("Key").unwrap_or_default();
        let launch = s("Launch").unwrap_or_default();
        let (name, icon) = self
            .icons
            .get(&key)
            .cloned()
            .unwrap_or_else(|| (s("Name").unwrap_or_default(), self.app_icon(&key, &launch, s("Exe").as_deref())));
        self.icons.insert(key.clone(), (name.clone(), icon.clone()));
        let mut it = Item::new(key, name, icon, 0.0);
        it.aumid = s("Aumid");
        it.exe = s("Exe");
        it.launch = Some(launch);
        it
    }

    /// Show a dock menu with the hover label cleared first (it would show through behind the menu).
    pub(super) fn popup(&mut self, entries: &[Entry], anchor: Anchor, dpi: f64) -> Option<usize> {
        self.menu_up = true;
        self.label_alpha = 0.0;
        self.frame();
        let chosen = menu::popup(self.hwnd, entries, anchor, dpi);
        self.menu_up = false;
        chosen
    }

    /// The Downloads stack: its newest files in a menu above the icon (macOS "List" view); click opens one.
    pub(super) fn downloads_menu(&mut self, i: usize) {
        let Some(mut dir) = self.items[i].launch.clone() else { return };
        let mut parents = Vec::new();
        loop {
            // listed on a worker: the folder can be on a network share or a drive that just went away, and the UI thread
            // must not wait on that for more than a moment
            let (tx, rx) = std::sync::mpsc::channel();
            let d = dir.clone();
            static LISTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _ = std::thread::Builder::new().name("folder-stack".into()).spawn(move || {
                let Ok(_permit) = LISTING.try_lock() else { return };
                // Bound the live set even for a directory with millions of entries.
                use std::cmp::Reverse;
                let mut newest = std::collections::BinaryHeap::with_capacity(16);
                let Ok(rd) = std::fs::read_dir(&d) else { return };
                let start = Instant::now();
                for e in rd.flatten() {
                    if start.elapsed() > Duration::from_millis(170) {
                        return;
                    }
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") {
                        continue;
                    }
                    let Ok(md) = e.metadata() else { continue };
                    let Ok(t) = md.created().or_else(|_| md.modified()) else { continue };
                    newest.push(Reverse((t, name, e.path().to_string_lossy().into_owned(), md.is_dir())));
                    if newest.len() > 15 {
                        newest.pop();
                    }
                }
                let files: Vec<_> = newest.into_sorted_vec().into_iter().map(|v| v.0).collect();
                let _ = tx.send(files);
            });
            let Ok(files) = rx.recv_timeout(Duration::from_millis(180)) else {
                shell::launch(&dir);
                return;
            };
            let mut entries: Vec<Entry> = files
                .iter()
                .map(|f| {
                    let t: String = if f.1.chars().count() > 44 {
                        f.1.chars().take(43).chain(Some('…')).collect()
                    } else {
                        f.1.clone()
                    };
                    if f.3 {
                        Entry::named(t).gesture("›")
                    } else {
                        Entry::named(t)
                    }
                })
                .collect();
            if entries.is_empty() {
                entries.push(Entry::item("No files").enabled(false));
            }
            if !parents.is_empty() {
                entries.insert(0, Entry::item("Back").gesture("‹"));
            }
            entries.push(Entry::Sep);
            entries.push(Entry::item("Open in Explorer"));
            let anchor = self.menu_anchor(i);
            let n = entries.len();
            let chosen = self.popup(&entries, anchor, self.dpi);
            self.wake();
            let Some(c) = chosen else { return };
            if c == n - 1 {
                shell::launch(&dir);
                return;
            }
            if c == 0 && !parents.is_empty() {
                dir = parents.pop().unwrap();
                continue;
            }
            let Some(file) = files.get(c - usize::from(!parents.is_empty())) else { return };
            if !file.3 || parents.len() >= 16 {
                shell::launch(&file.2);
                return;
            }
            parents.push(dir);
            dir = file.2.clone();
        }
    }

    /// The Batteries tile was clicked: every device with its charge, like the macOS Batteries widget.
    pub(super) fn batteries_menu(&mut self, i: usize) {
        let (devs, _) = crate::wireless::devices();
        let mut entries: Vec<Entry> = devs.iter().map(|d| Entry::named(d.name.clone()).gesture(&d.status())).collect();
        if entries.is_empty() {
            entries.push(Entry::item("No wireless devices found").enabled(false));
        }
        entries.push(Entry::Sep);
        entries.push(Entry::item("Bluetooth & devices…"));
        let anchor = self.menu_anchor(i);
        let n = entries.len();
        let chosen = self.popup(&entries, anchor, self.dpi);
        self.wake();
        if chosen == Some(n - 1) {
            shell::launch("ms-settings:bluetooth");
        }
    }

    /// Fetch item `i`'s icon again (after its override changed) and redraw.
    pub(super) fn reload_icon(&mut self, i: usize) {
        let it = &self.items[i];
        let key = it.key.clone();
        let spec = it.launch.clone().or_else(|| it.exe.clone()).unwrap_or_default();
        let exe = it.exe.clone();
        let icon = self.app_icon(&key, &spec, exe.as_deref());
        if let Some(e) = self.icons.get_mut(&key) {
            e.1 = icon.clone();
        }
        self.items[i].icon = icon;
        self.drawn.clear();
        self.wake();
    }
}
