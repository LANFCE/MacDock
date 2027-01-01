//! 将固定项、运行窗口和最近打开记录合并为 Dock 项。
use super::*;

impl Dock {
    // -------------------------------------------------------------- items

    /// The shell icon for an item, put on a squircle tile when tiles are on (fetched big, tiled at draw size).
    pub(super) fn app_icon(&self, key: &str, spec: &str, exe: Option<&str>) -> Option<Rc<Pixmap>> {
        // A display change reloads every icon of every dock on the UI thread, and a slow shell lookup or PNG
        // decode there made the dock stop answering (hang.log, 4 Dec 2026). Same inputs, same pixels: reuse them.
        // Both displays share active icons.
        let over = self.cfg.icon_overrides.get(key).and_then(|v| v.as_str()).map(String::from);
        let ck = (spec.to_lowercase(), exe.map(str::to_lowercase), over, self.icon_px(), self.cfg.icon_tiles);
        if let Some(pm) = icon_cache::fetch(&ck) {
            return Some(pm);
        }
        let pm = self.app_icon_uncached(key, spec, exe)?;
        icon_cache::put(ck, pm.clone());
        Some(pm)
    }

    fn app_icon_uncached(&self, key: &str, spec: &str, exe: Option<&str>) -> Option<Rc<Pixmap>> {
        let px = self.icon_px();
        if spec != APPS_ITEM && !self.cfg.icon_overrides.contains_key(key) {
            if let Some(icon) = crate::icon_adjustments::render(spec, exe, px) {
                return Some(Rc::new(icon));
            }
        }
        if spec == APPS_ITEM && !self.cfg.icon_overrides.contains_key(key) {
            return apps_icon().and_then(|raw| tile::make(&raw, px)).map(Rc::new);
        }
        // a picked icon is drawn as it is (already shaped, e.g. a macOS-style PNG), only trimmed and fitted
        if let Some(path) = self.cfg.icon_overrides.get(key).and_then(|v| v.as_str()) {
            let lower = path.to_lowercase();
            let raw = if lower.ends_with(".exe") || lower.ends_with(".dll") || lower.ends_with(".lnk") {
                shell::icon(path, 256)
            } else {
                gfx::image_file(path, 256)
            };
            if let Some(t) = raw.and_then(|r| tile::fit(&r, px)) {
                return Some(Rc::new(t));
            }
        }
        // a pinned folder shows its own folder icon as it is, like the Downloads stack beside the Trash
        if exe.is_none() && !spec.to_lowercase().starts_with("shell:") && std::path::Path::new(spec).is_dir() {
            return shell::icon(spec, px).map(Rc::new);
        }
        let ask = px.max(256);
        let raw = shell::icon(spec, ask).or_else(|| exe.and_then(|e| shell::icon(e, ask)))?;
        if self.cfg.icon_tiles {
            if let Some(t) = tile::make(&raw, px) {
                return Some(Rc::new(t));
            }
        }
        Some(Rc::new(tile::native(raw, px)))
    }

    pub(super) fn pinned_item(&mut self, spec: &str) -> Item {
        let key = format!("pin:{}", spec.to_lowercase());
        let mut it = Item::new(key.clone(), String::new(), None, 1.0);
        it.launch = Some(spec.to_string());
        if spec == APPS_ITEM {
            it.name = "Apps".to_string();
            it.icon = self.app_icon(&key, spec, None);
            return it;
        }
        if std::path::Path::new(spec).is_dir() {
            it.folder = true;
        } else {
            let id = crate::pins::Identity::read(spec);
            it.aumid = id.id;
            it.exe = id.exe;
            it.profile_directory = id.profile;
        }
        let (name, icon) = self.icons.get(&key).cloned().unwrap_or_else(|| {
            let mut name = shell::display_name(spec)
                .unwrap_or_else(|| shell::friendly_name(it.exe.as_deref(), it.aumid.as_deref(), spec));
            if it.exe.is_some() && name.to_lowercase().ends_with(".exe") {
                name = shell::friendly_name(it.exe.as_deref(), None, &name);
            }
            let icon = self.app_icon(&key, spec, it.exe.as_deref());
            (name, icon)
        });
        self.icons.insert(key, (name.clone(), icon.clone()));
        it.name = name;
        it.icon = icon;
        it
    }

    fn running_item(&mut self, key: String, w: &AppWindow) -> Item {
        let src = match (&w.aumid, &w.exe) {
            (Some(a), _) => format!("shell:AppsFolder\\{a}"),
            (None, Some(e)) => e.clone(),
            _ => String::new(),
        };
        let (name, icon) = self.icons.get(&key).cloned().unwrap_or_else(|| {
            let name = shell::friendly_name(w.exe.as_deref(), w.aumid.as_deref(), &w.title);
            let icon = self.app_icon(&key, &src, w.exe.as_deref());
            (name, icon)
        });
        self.icons.insert(key.clone(), (name.clone(), icon.clone()));
        let mut it = Item::new(key, name, icon, 0.0);
        it.aumid = w.aumid.clone();
        it.exe = w.exe.clone();
        it.launch = if w.aumid.is_some() { Some(src) } else { w.exe.clone() };
        it
    }

    pub(super) fn refresh(&mut self, initial: bool) {
        if self.dragging && !initial {
            return;
        }
        if initial {
            self.drawn.clear();
        }
        let wins = self.shell.app_windows();
        // Reuse the shell's filtered current-desktop list, including on secondary docks.
        if self.tracks_maximized() {
            self.update_maximized(wins.iter().any(|w| self.maximized_here(w.hwnd)));
        }
        if self.library_launch.as_ref().is_some_and(|j| j.1.elapsed().as_secs() > 10) {
            self.library_launch = None;
        }
        if let Some((spec, _)) = &self.library_launch {
            if let Some(w) = wins.iter().find(|w| {
                w.hwnd == unsafe { GetForegroundWindow() }
                    && (w.exe.as_ref().is_some_and(|e| eq_ic(e, spec))
                        || w.aumid
                            .iter()
                            .chain(w.window_aumid.iter())
                            .any(|a| eq_ic(spec, &format!(r"shell:AppsFolder\{a}"))))
            }) {
                if !self.items.iter().any(|it| it.wins.iter().any(|o| o.hwnd == w.hwnd))
                    && !self.hidden
                    && !self.fullscreen
                    && !self.cfg.reduce_motion
                    && self.cfg.launch_expand
                {
                    if let Some(it) = self
                        .items
                        .iter()
                        .find(|i| i.match_score(w).is_some())
                        .or_else(|| self.items.iter().find(|i| i.launch.as_deref() == Some(APPS_ITEM)))
                    {
                        let (x, y, a, b) = self.icon_screen(it.x, it.size);
                        let d = self.dpi;
                        crate::overview::expand(
                            w.hwnd,
                            w.pid,
                            windows::Win32::Foundation::RECT {
                                left: (x * d) as i32,
                                top: (y * d) as i32,
                                right: ((x + a) * d) as i32,
                                bottom: ((y + b) * d) as i32,
                            },
                        );
                    }
                }
                self.library_launch = None;
            }
        }
        let old_order: Vec<String> = self.items.iter().map(|i| i.key.clone()).collect();
        let mut old: HashMap<String, Item> = self.items.drain(..).map(|i| (i.key.clone(), i)).collect();

        let mut next: Vec<Item> = Vec::new();
        for spec in self.cfg.pinned.clone() {
            let key = format!("pin:{}", spec.to_lowercase());
            if next.iter().any(|i| i.key == key) {
                continue;
            }
            let mut it = old.remove(&key).unwrap_or_else(|| self.pinned_item(&spec));
            it.wins.clear();
            next.push(it);
        }
        let pinned_n = next.len();

        // recent apps: an unpinned app that was running and is gone joins the front of the list
        let mut cur: HashMap<String, serde_json::Value> = HashMap::new();
        // Only the original pins participate in matching, and their indices
        // stay fixed while recent items are appended.
        let roots = self.groups.resolve(&wins, &next);
        let owners: Vec<_> = wins
            .iter()
            .zip(&roots)
            .map(|(w, root)| {
                best_pinned_match(&next, w).or_else(|| root.as_ref().and_then(|r| groups::owner(&next, r)))
            })
            .collect();
        for ((actual, root), owner) in wins.iter().zip(&roots).zip(&owners) {
            let w = root.as_ref().unwrap_or(actual);
            if owner.is_some() {
                continue;
            }
            let key = format!("run:{}", running_identity(w));
            if cur.contains_key(&key) {
                continue;
            }
            let rec = self.running_now.remove(&key).unwrap_or_else(|| {
                let launch = match (&w.aumid, &w.exe) {
                    (Some(a), _) => Some(format!("shell:AppsFolder\\{a}")),
                    (None, Some(e)) => Some(e.clone()),
                    _ => None,
                };
                serde_json::json!({
                    "Key": key, "Launch": launch, "Exe": w.exe, "Aumid": w.aumid,
                    "Name": shell::friendly_name(w.exe.as_deref(), w.aumid.as_deref(), &w.title),
                })
            });
            cur.insert(key, rec);
        }
        let quit: Vec<serde_json::Value> =
            self.running_now.drain().map(|(_, r)| r).filter(|r| r["Launch"].is_string()).collect();
        self.running_now = cur;
        if self.main_dock() {
            let pinned_l: Vec<String> = self.cfg.pinned.iter().map(|p| p.to_lowercase()).collect();
            let before = self.cfg.recent.clone();
            for r in quit {
                self.cfg.recent.retain(|x| x["Key"] != r["Key"]);
                self.cfg.recent.insert(0, r);
            }
            self.cfg.recent.retain(|x| {
                let Some(launch) = x["Launch"].as_str() else { return false };
                !pinned_l.contains(&launch.to_lowercase())
                    && crate::apps::recent_window(x)
                    && !groups::covered(&next, x)
            });
            self.cfg.recent.truncate(3);
            if self.cfg.recent != before {
                self.persist();
            }
        }
        if self.cfg.show_recents {
            for r in self.cfg.recent.clone() {
                let Some(key) = r["Key"].as_str().map(String::from) else { continue };
                if groups::covered(&next[..pinned_n], &r) || next.iter().any(|i| i.key == key) {
                    continue;
                }
                let mut it = old.remove(&key).unwrap_or_else(|| self.recent_item(&r));
                it.wins.clear();
                next.push(it);
            }
        }

        // Filter after computing recent history. Crossing monitors is not a quit.
        for ((w, owner), root) in wins.into_iter().zip(owners).zip(roots) {
            if self.profile.local {
                use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
                if unsafe { MonitorFromWindow(w.hwnd, MONITOR_DEFAULTTONEAREST) } != self.display.id {
                    continue;
                }
            }
            if let Some(owner) = owner {
                next[owner].wins.push(w);
                continue;
            }
            let app = root.as_ref().unwrap_or(&w);
            let key = format!("run:{}", running_identity(app));
            if let Some(existing) = next.iter_mut().find(|i| i.key == key) {
                existing.wins.push(w);
                continue;
            }
            let mut it = old.remove(&key).unwrap_or_else(|| self.running_item(key, app));
            // A profile AppID identifies a window, but is not necessarily a
            // launchable shell target. Use the same shortcut for drawing and
            // "Keep in Dock". Do not alter the running window's grouping key.
            if let Some(pin) = app
                .exe
                .as_deref()
                .zip(app.window_aumid.as_deref())
                .and_then(|(exe, id)| crate::pins::profiles::running_link(exe, id))
            {
                if it.launch.as_ref() != Some(&pin.path) {
                    if let Some(icon) = self.app_icon(&it.key, &pin.path, app.exe.as_deref()) {
                        it.icon = Some(icon);
                    }
                    it.launch = Some(pin.path);
                    it.profile_directory = Some(pin.directory);
                    self.drawn.clear();
                }
            } else if it.profile_directory.take().is_some() {
                // A previously matched pin disappeared, changed target or
                // became ambiguous. Stop using the old shortcut immediately.
                let original = self.running_item(it.key.clone(), app);
                it.launch = original.launch;
                it.icon = original.icon;
                self.drawn.clear();
            }
            it.wins.clear();
            it.wins.push(w);
            next.push(it);
        }
        // running apps keep the order they first appeared in instead of reshuffling by focus
        let pos = |k: &str| old_order.iter().position(|o| o == k).unwrap_or(usize::MAX);
        next[pinned_n..].sort_by_key(|i| pos(&i.key));

        // Trash (empty ↔ full) and the Downloads folder come from a worker, re-read every ~30 s
        let configured = if self.cfg.downloads_stack { self.cfg.extra_str("DownloadsFolder") } else { None };
        let fresh = shell_tiles(configured, self.icon_px(), Duration::from_secs(28), self.tiles_seen, initial);
        let tiles_new = fresh.is_some();
        if let Some(t) = fresh {
            self.tiles_seen = t.gen;
            self.dl_dir = t.downloads;
            self.dl_icon = t.downloads_icon.map(Rc::new);
            self.trash_icon = t.trash_icon.map(Rc::new);
            self.wake();
        }
        let mut trash = old.remove("trash").unwrap_or_else(|| {
            let mut t = Item::new("trash".into(), "Recycle Bin".into(), self.trash_icon.clone(), 1.0);
            t.trash = true;
            t.launch = Some(TRASH.into());
            t
        });
        if tiles_new && self.trash_icon.is_some() {
            trash.icon = self.trash_icon.clone();
        }
        self.refreshes += 1;
        // wireless batteries: a tile before Downloads while a device is there to show
        crate::wireless::want(self.cfg.dock_batteries && !self.cfg.dock_hidden);
        if self.cfg.dock_batteries {
            let (devs, gen) = crate::wireless::devices();
            if !devs.is_empty() {
                let px = self.icon_px();
                let mut b = old.remove("batteries").unwrap_or_else(|| {
                    let mut b = Item::new("batteries".into(), String::new(), None, 1.0);
                    b.batteries = true;
                    b
                });
                let square = self.edge().vertical();
                if b.icon.is_none() || self.batt_drawn != (gen, px, square) {
                    // a side dock keeps one square slot; the wide chip is only for the bottom edge
                    b.wide = if square { 1.0 } else { batteries::card_wide(&devs) };
                    b.icon =
                        if square { batteries::square(px, &devs) } else { batteries::card(px, &devs) }.map(Rc::new);
                    b.name = batteries::label(&devs);
                    self.batt_drawn = (gen, px, square);
                    self.wake();
                }
                next.push(b);
            }
        }
        if self.cfg.downloads_stack {
            if let Some(dir) = self.dl_dir.clone() {
                let mut d = old.remove("downloads").unwrap_or_else(|| {
                    let mut d = Item::new("downloads".into(), "Downloads".into(), self.dl_icon.clone(), 1.0);
                    d.stack = true;
                    d
                });
                if tiles_new && self.dl_icon.is_some() {
                    d.icon = self.dl_icon.clone();
                }
                d.launch = Some(dir);
                next.push(d);
            }
        }
        // A single divider separates apps from Downloads, batteries and Trash.
        let tail = next.len();
        next.push(trash);
        for it in &mut next {
            it.sep_before = false;
        }

        let first_tail = next[..tail].iter().position(|i| i.batteries || i.stack).unwrap_or(tail);
        next[first_tail].sep_before = first_tail > 0;

        for it in &mut next {
            it.leaving = false;
            if initial {
                it.presence = 1.0;
                it.presence_velocity = 0.;
            }
            // an app asked for another window may be one that only ever has one: it stops bouncing sooner
            let patience = if it.wins_at_launch > 0 { 2.5 } else { 10.0 };
            if it.launching
                && (it.wins.len() > it.wins_at_launch || it.launch_started.elapsed().as_secs_f64() > patience)
            {
                if !initial
                    && !self.cfg.reduce_motion
                    && self.cfg.launch_expand
                    && !self.hidden
                    && !self.fullscreen
                    && it.wins.len() > it.wins_at_launch
                    && it.launch_started.elapsed().as_secs_f64() <= patience
                {
                    if let Some(win) = it
                        .wins
                        .iter()
                        .find(|w| w.hwnd == unsafe { GetForegroundWindow() } && !it.ring.contains(&(w.hwnd.0 as isize)))
                    {
                        let (x, y, w, h) = self.icon_screen(it.x, it.size);
                        let d = self.dpi;
                        crate::overview::expand(
                            win.hwnd,
                            win.pid,
                            windows::Win32::Foundation::RECT {
                                left: (x * d).round() as i32,
                                top: (y * d).round() as i32,
                                right: ((x + w) * d).round() as i32,
                                bottom: ((y + h) * d).round() as i32,
                            },
                        );
                    }
                }
                it.launching = false;
            }
            let now: Vec<isize> = it.wins.iter().map(|w| w.hwnd.0 as isize).collect();
            update_ring(&mut it.ring, &now);
        }
        // items that vanished shrink away in place before they are dropped
        for (i, key) in old_order.iter().enumerate() {
            if let Some(mut gone) = old.remove(key) {
                gone.leaving = true;
                gone.wins.clear();
                let at = i.min(next.len() - 1);
                next.insert(at, gone);
            }
        }
        self.items = next;
        if self.icons.len() > self.items.len() + 16 {
            self.icons.retain(|key, _| self.items.iter().any(|it| &it.key == key));
        }

        let sig: String = self
            .items
            .iter()
            .map(|i| {
                format!(
                    "{}{}{}{}|",
                    i.key,
                    if i.running() { "*" } else { "" },
                    if i.leaving { "-" } else { "" },
                    if i.launching { "^" } else { "" }
                )
            })
            .collect();
        if sig != self.sig {
            self.sig = sig;
            self.fit_icons();
            self.fit_window();
            self.wake();
        }
        self.update_badges();
        if self.items.iter().any(|i| i.launching) {
            self.wake();
        }
    }
}
