//! 窗口快照的更新、淘汰与磁盘缓存。只接受与当前捕获请求匹配的结果。
use super::*;

impl Genie {
    pub(super) fn snapshot(&self, key: isize) -> Option<&Snap> {
        self.snaps.get(&key).filter(|s| same_owner(key, s.pid))
    }

    pub(super) fn take_snapshot(&mut self, key: isize) -> Option<Snap> {
        self.snaps.remove(&key).filter(|s| same_owner(key, s.pid))
    }

    /// Off the UI thread unless `sync` (the dock or a minimize button is about to minimize it).
    pub(super) fn capture(&mut self, h: HWND, sync: bool) {
        // Desktop transitions expose intermediate windows and wallpaper. Neither
        // is a useful source for a subsequent minimize. Preserve synchronous clicks.
        if !sync && (crate::desktop_slide::active() || crate::is_desktop(h)) {
            return;
        }
        // A newly exposed window may be minimized before the previous pour ends.
        // Only read that window's own pixels while the overlay covers the screen.
        let window_only = self.anim.is_some() || self.armed.is_some();
        if window_only
            && (sync
                || self.snapshot(h.0 as isize).is_some()
                || self.anim.as_ref().is_some_and(|a| a.items.iter().any(|i| i.h == h.0 as isize)))
        {
            return;
        }
        unsafe {
            if self.paused
                || h.0.is_null()
                || (self.capture.is_some() && !sync)
                || !IsWindowVisible(h).as_bool()
                || IsIconic(h).as_bool()
            {
                return;
            }
        }
        let pid = shell::window_pid(h);
        if pid == 0 || pid == std::process::id() {
            return;
        }
        let Some(r) = window_rect(h) else { return };
        let rect = R { x: r.left as f64, y: r.top as f64, w: (r.right - r.left) as f64, h: (r.bottom - r.top) as f64 };
        if sync {
            if let Some(img) = grab(r, SNAP_W) {
                // A quick release may have removed the window during the screen read.
                // In that case keep the last foreground image instead of the desktop.
                if !unsafe { IsIconic(h) }.as_bool() || self.snapshot(h.0 as isize).is_none() {
                    self.store_for(h.0 as isize, pid, img, rect);
                }
            }
            return;
        }
        let slot = Arc::new(Mutex::new(None));
        let out = slot.clone();
        self.capture_id = self.capture_id.wrapping_add(1);
        let id = self.capture_id;
        self.capture_pid = pid;
        self.capture_window_only = window_only;
        self.capture_at = Instant::now();
        let ov = self.hwnd.0 as isize;
        let rr = (r.left, r.top, r.right, r.bottom);
        let key = h.0 as isize;
        if std::thread::Builder::new()
            .name("snapshot".into())
            .spawn(move || {
                // Only the background fallback is bounded by area. Button and Dock
                // captures still use the full SNAP_W budget.
                let pixels = (rr.2 - rr.0).max(1) as f64 * (rr.3 - rr.1).max(1) as f64;
                let limit = ((rr.2 - rr.0) as f64 * (720000. / pixels).sqrt()).round() as i32;
                let img = periodic_image(
                    key,
                    RECT { left: rr.0, top: rr.1, right: rr.2, bottom: rr.3 },
                    limit.clamp(1, SNAP_W),
                    window_only,
                );
                if let Ok(mut g) = out.lock() {
                    *g = img;
                }
                unsafe {
                    let _ = PostMessageW(hwnd_of(ov), WM_CAPTURED, WPARAM(id), LPARAM(0));
                }
            })
            .is_ok()
        {
            self.capture = Some((h.0 as isize, rect, slot));
        }
    }

    // A completed worker can be ahead of its WM_CAPTURED in the UI queue.
    // Use only this window's fresh image and never wait on its worker.
    pub(super) fn take_ready(&mut self, key: isize, pid: u32) -> Option<(Pixmap, R)> {
        let (target, rect, slot) = self.capture.as_ref()?;
        if key != *target
            || pid == 0
            || pid != self.capture_pid
            || self.capture_at.elapsed() > Duration::from_millis(750)
        {
            return None;
        }
        let rect = *rect;
        let img = slot.try_lock().ok()?.take()?;
        self.capture = None;
        Some((img, rect))
    }

    pub(super) fn captured(&mut self, id: usize) {
        if id != self.capture_id {
            return;
        }
        let Some((h, rect, slot)) = self.capture.take() else { return };
        if self.capture_pid == 0
            || shell::window_pid(hwnd_of(h)) != self.capture_pid
            || self.snaps.get(&h).is_some_and(|s| s.pid == self.capture_pid && s.at >= self.capture_at)
        {
            return;
        }
        if self.minimizes.iter().any(|j| !j.dock && j.h == hwnd_of(h) && j.pid == self.capture_pid)
            && self.capture_at.elapsed() < Duration::from_millis(750)
            && self.snapshot(h).is_none()
        {
            if let Some(img) = slot.lock().ok().and_then(|mut g| g.take()) {
                self.store_for(h, self.capture_pid, img, rect);
            }
            return;
        }
        // A newer synchronous capture may already have started a pour.
        // A late background grab must never replace its restore image.
        if (!self.capture_window_only && (self.busy() || self.armed.is_some()))
            || unsafe { IsIconic(hwnd_of(h)) }.as_bool()
            || unsafe { GetForegroundWindow() } != hwnd_of(h)
        {
            return;
        }
        let img = slot.lock().ok().and_then(|mut g| g.take());
        if let Some(img) = img {
            self.store_for(h, self.capture_pid, img, rect);
        }
    }

    #[cfg(test)]
    pub(super) fn store(&mut self, h: isize, img: Pixmap, rect: R) {
        self.store_for(h, shell::window_pid(hwnd_of(h)), img, rect);
    }

    pub(super) fn store_for(&mut self, h: isize, pid: u32, img: Pixmap, rect: R) {
        if self.paused || !same_owner(h, pid) {
            return;
        }
        self.snaps.insert(h, Snap { pid, cold: false, img: Arc::new(img), rect, at: Instant::now() });
        self.stack.retain(|&key, (pid, _)| same_owner(key, *pid));
        self.stores += 1;
        self.prune();
    }

    /// A minimized window can't be captured again, so its snapshot is the only way to animate it back: keep
    /// those (the newest in memory, all on disk) and evict only snapshots of windows still on screen.
    pub(super) fn prune(&mut self) {
        let gone: Vec<isize> = self.snaps.iter().filter_map(|(&k, s)| (!same_owner(k, s.pid)).then_some(k)).collect();
        for k in gone {
            self.snaps.remove(&k);
            forget(k);
        }
        for want_iconic in [false, true] {
            let mut v: Vec<(isize, Instant)> = self
                .snaps
                .iter()
                .filter(|(&k, _)| unsafe { IsIconic(hwnd_of(k)) }.as_bool() == want_iconic)
                .map(|(&k, s)| (k, s.at))
                .collect();
            let (max, budget) =
                if want_iconic { (MAX_MINIMIZED, SNAP_BYTES_MINIMIZED) } else { (MAX_SNAPS, SNAP_BYTES_ON_SCREEN) };
            v.sort_by_key(|x| std::cmp::Reverse(x.1)); // newest first
            if !want_iconic {
                for (k, _) in v.iter().skip(1) {
                    // Avoid copying a full desktop on the frame thread. Shared
                    // snapshots are in flight and will be reconsidered later.
                    if self
                        .snaps
                        .get(k)
                        .is_some_and(|s| s.img.width() >= OLD_SNAP_W * 2 && Arc::strong_count(&s.img) == 1)
                    {
                        if let Some(mut s) = self.snaps.remove(k) {
                            s.img = Arc::new(crate::gfx::shrink(Arc::unwrap_or_clone(s.img), OLD_SNAP_W));
                            self.snaps.insert(*k, s);
                        }
                    }
                }
            }
            let mut used = 0usize;
            for (i, (k, _)) in v.iter().enumerate() {
                used += self.snaps.get(k).map_or(0, |s| s.img.data().len());
                if i > 0 && (i >= max || used > budget) {
                    self.snaps.remove(k);
                }
            }
        }
    }

    pub(super) fn persist(&self, h: HWND, s: &Snap) {
        if is_contour(&s.img) {
            return;
        }
        if !same_owner(h.0 as isize, s.pid) {
            return;
        }
        let pid = s.pid;
        let r = s.rect;
        let hv = h.0 as isize;
        let file =
            format!("{}\\{hv}_{pid}_{}_{}_{}_{}.png", snap_dir(), r.x as i32, r.y as i32, r.w as i32, r.h as i32);
        queue_write(WriteJob { key: hv, pid, file, img: s.img.clone() });
    }

    /// Snapshot of a minimized window from disk (the hwnd may have been reused: the pid must still match).
    pub(super) fn load_persisted(&self, h: HWND) -> Option<Snap> {
        let hv = h.0 as isize;
        let pid = shell::window_pid(h);
        if pid == 0 {
            return None;
        }
        for f in snap_files(hv) {
            let name = f.file_stem()?.to_string_lossy().into_owned();
            let p: Vec<&str> = name.split('_').collect();
            if p.len() != 6 {
                continue;
            }
            let n: Vec<f64> = p[2..].iter().filter_map(|s| s.parse().ok()).collect();
            if n.len() != 4 || p[1].parse::<u32>().ok() != Some(pid) {
                continue;
            }
            let img = crate::gfx::image_file(&f.to_string_lossy(), 4096)?;
            if !same_owner(hv, pid) {
                return None;
            }
            return Some(Snap {
                pid,
                cold: false,
                img: Arc::new(img),
                rect: R { x: n[0], y: n[1], w: n[2], h: n[3] },
                at: Instant::now(),
            });
        }
        None
    }

    /// On start: delete snapshots of windows that are gone or no longer minimized.
    pub(super) fn clean_persisted(&self) {
        let Ok(dir) = std::fs::read_dir(snap_dir()) else { return };
        for f in dir.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if name == "encoding.part" {
                let _ = std::fs::remove_file(f.path());
                continue;
            }
            if !name.ends_with(".png") {
                continue;
            }
            let p: Vec<&str> = name.trim_end_matches(".png").split('_').collect();
            if p.len() != 6 || !p.iter().all(|s| s.parse::<i64>().is_ok()) {
                continue;
            }
            let keep = p.len() == 6
                && match (p[0].parse::<isize>(), p[1].parse::<u32>()) {
                    (Ok(h), Ok(pid)) => {
                        let live = unsafe { IsWindow(hwnd_of(h)).as_bool() && IsIconic(hwnd_of(h)).as_bool() };
                        live && shell::window_pid(hwnd_of(h)) == pid
                    }
                    _ => false,
                };
            if !keep {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}
