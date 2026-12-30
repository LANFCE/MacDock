//! 将窗口最小化和恢复请求转为单个或成组的播放任务。
use super::*;

fn recent_dock_minimize(sent: Option<Instant>, now: Instant) -> bool {
    sent.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(800))
}

#[test]
fn echo_guard_expires_before_an_independent_minimize() {
    let t = Instant::now();
    assert!(!recent_dock_minimize(None, t));
    assert!(recent_dock_minimize(Some(t), t + Duration::from_millis(650)));
    assert!(!recent_dock_minimize(Some(t), t + Duration::from_secs(1)));
}

impl Genie {
    /// A window started minimizing (title bar, keyboard, anything): fly its snapshot into the dock.
    pub(crate) fn on_minimize_start(&mut self, h: HWND, icon: R, pour: Pour) {
        ARMED_FOR.store(0, Ordering::Relaxed);
        let key = h.0 as isize;
        let pid = shell::window_pid(h);
        if pid == 0 {
            self.disarm();
            return;
        }
        if crate::qq::native_transition(h) {
            return;
        }
        let in_batch = match self.stack_batch.iter().position(|&id| id == (key, pid)) {
            Some(i) => {
                self.stack_batch.swap_remove(i);
                true
            }
            None => false,
        };
        // A failed capture has no Item but still receives MINIMIZESTART.
        // 自己提交的请求也会产生系统事件。驱动冷启或应用线程繁忙时，
        // 事件可能在动画结束后才到，甚至发生在首帧抓取失败的回退路径。
        if in_batch
            && (self.anim.as_ref().is_some_and(|a| !a.initial_restore)
                || recent_dock_minimize(self.batch_sent, Instant::now()))
        {
            return;
        }
        if self.anim.as_ref().is_some_and(|a| a.items.iter().any(|it| it.h == key && it.pid == pid)) {
            if !self.anim.as_ref().is_some_and(|a| a.restore && a.finished.is_some()) {
                return; // already flying
            }
            self.finish_dissolve(Some(key));
        }
        if self.anim.as_ref().is_some_and(|a| a.finished.is_none()) {
            if !self.defer_minimize(h, icon, pour, false) {
                log("minimize queue unavailable");
            }
            return;
        }
        if self.snaps.get(&key).is_none_or(|s| s.pid != pid) {
            if let Some((img, rect)) = self.take_ready(key, shell::window_pid(h)) {
                self.store_for(key, pid, img, rect);
            }
        }
        if self.snaps.get(&key).is_none_or(|s| s.pid != pid) {
            if self.capture.as_ref().is_some_and(|c| c.0 == key)
                && self.capture_pid == shell::window_pid(h)
                && self.defer_minimize(h, icon, pour, false)
            {
                return;
            }
            if !self.paused {
                if let Some(s) = window_contour(h) {
                    log("minimize using window contour");
                    self.snaps.insert(key, s);
                    self.prune();
                }
            }
        }
        let Some(s) = self.snaps.get_mut(&key).filter(|s| s.pid == pid && same_owner(key, pid)) else {
            log(&format!("minimize without snapshot: {}", describe(h)));
            self.disarm();
            return;
        };
        s.at = Instant::now();
        let (img, rect) = (s.img.clone(), s.rect);
        if !in_batch {
            self.stack_seq += 1;
            self.stack.insert(key, (pid, self.stack_seq));
        }
        if !self.play(key, img, rect, icon, false, Then::Nothing, Then::Nothing, pour) {
            self.disarm();
        }
        // Snapshot persistence can contend with the encoder. Submit the visual first.
        if let Some(s) = self.snaps.get(&key) {
            self.persist(h, s);
        }
    }

    /// Minimize started by the dock: put the fresh snapshot on screen first, then minimize under it.
    /// Every open window of the app gets its own genie: the front one from the screen, the others (covered,
    /// at least in part) read from DWM with PrintWindow. A window that cannot be read just minimizes.
    pub(crate) fn minimize_from_dock(&mut self, h: HWND, wins: Vec<HWND>, icon: R, pour: Pour) {
        if crate::qq::native_transition(h) {
            minimize_all(&wins);
            return;
        }
        if self.anim.as_ref().is_some_and(|a| a.finished.is_some()) {
            self.finish_dissolve(Some(h.0 as isize));
        }
        if self.anim.is_some() && self.defer_minimize(h, icon, pour, true) {
            if let Some(job) = self.minimizes.iter_mut().find(|j| j.h == h && j.dock && same_owner(h.0 as isize, j.pid))
            {
                job.group = wins.iter().copied().filter(|w| *w != h).map(|w| (w, shell::window_pid(w))).collect();
            }
            return;
        }
        self.group = None;
        let capture = Instant::now();
        self.capture(h, true);
        let open: Vec<HWND> = wins
            .iter()
            .copied()
            .filter(|&w| unsafe { IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() })
            .collect();
        let others: Vec<isize> = open.iter().filter(|&&w| w != h).map(|w| w.0 as isize).collect();
        if !self.paused {
            let missing: Vec<_> = others
                .iter()
                .copied()
                .filter(|k| {
                    !self.snapshot(*k).is_some_and(|s| {
                        !s.cold
                            && !is_contour(&s.img)
                            && s.at.elapsed() < Duration::from_millis(120)
                            && window_rect(hwnd_of(*k)).is_some_and(|r| {
                                (r.left, r.top, r.right - r.left, r.bottom - r.top)
                                    == (s.rect.x as i32, s.rect.y as i32, s.rect.w as i32, s.rect.h as i32)
                            })
                    })
                })
                .collect();
            if !missing.is_empty() && open.contains(&h) && unsafe { GetForegroundWindow() } == h {
                self.group = Some(PendingGroup {
                    front: h,
                    pid: shell::window_pid(h),
                    windows: open.iter().map(|&w| (w, shell::window_pid(w))).collect(),
                    icon,
                    pour,
                    started: Instant::now(),
                    rx: start_grabs(&missing),
                    images: Vec::new(),
                });
                return;
            }
        }
        self.finish_group(h, open, icon, pour, capture, Vec::new());
    }

    pub(super) fn finish_group(
        &mut self,
        h: HWND,
        open: Vec<HWND>,
        icon: R,
        pour: Pour,
        capture: Instant,
        images: Vec<GrabResult>,
    ) {
        let mut got: HashMap<isize, (Arc<Pixmap>, R)> =
            images.into_iter().map(|(k, img, r)| (k, (Arc::new(img), r))).collect();
        for &w in &open {
            let k = w.0 as isize;
            if got.contains_key(&k) {
                continue;
            }
            let Some(s) = self.snapshot(k) else { continue };
            // DWM 可见边界与 Win32 含透明边框的外框都是合法的抓图来源。
            // 只接受与其中一个精确一致的快照，不能把移动前的画面顶上来。
            let matches = |r: RECT| {
                (r.left as f64, r.top as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64)
                    == (s.rect.x, s.rect.y, s.rect.w, s.rect.h)
            };
            let same = window_rect(w).is_some_and(matches)
                || (w == h && {
                    let mut outer = RECT::default();
                    // SAFETY: 仅使用查询成功时完整写入的本地矩形。
                    unsafe { GetWindowRect(w, &mut outer).is_ok() && matches(outer) }
                });
            if same && (w != h || (!s.cold && !is_contour(&s.img))) {
                got.insert(k, (s.img.clone(), s.rect));
            }
        }
        if diagnostics() {
            log(&format!("batch capture {:.2}ms", capture.elapsed().as_secs_f64() * 1000.));
        }
        // back to front, the window in front last
        let stacking = front_first(&open);
        let mut order = stacking.clone();
        order.retain(|&w| w != h);
        order.reverse();
        order.push(h);
        let mut items = Vec::new();
        for w in order {
            let k = w.0 as isize;
            if let Some((img, rect)) = got.remove(&k) {
                let pid = shell::window_pid(w);
                if pid == 0 {
                    continue;
                }
                let snap = Snap { pid, cold: false, img: img.clone(), rect, at: Instant::now() };
                self.snaps.insert(k, snap);
                items.push(Item { h: k, pid, img, win: rect });
            }
        }
        self.stack_batch.clear();
        self.batch_sent = None;
        for w in stacking.into_iter().rev() {
            self.stack_seq += 1;
            let pid = shell::window_pid(w);
            if pid == 0 {
                continue;
            }
            self.stack.insert(w.0 as isize, (pid, self.stack_seq));
            self.stack_batch.push((w.0 as isize, pid));
        }
        // 前台抓取无效时不能把不相干的后方窗口瞬移到前台。
        let ready = items.last().is_some_and(|it| it.h == h.0 as isize);
        if !ready
            || !self.play_set(items, icon, false, Then::Minimize(owners(open.iter().copied())), Then::Nothing, pour)
        {
            self.batch_sent = Some(Instant::now());
            minimize_all(&open);
        } else if diagnostics() {
            let status = if self.anim.as_ref().is_some_and(|a| a.waiting_surface.is_some()) {
                "waiting for device"
            } else {
                "first show"
            };
            log(&format!("minimize admitted to {status} {:.2}ms", capture.elapsed().as_secs_f64() * 1000.));
        }
        // 将编码排队放在首帧提交之后。
        for &w in &open {
            if let Some(s) = self.snapshot(w.0 as isize) {
                self.persist(w, s);
            }
        }
        self.prune();
    }

    /// Plays the window coming out of the dock, then restores it. Restores at once if there is no snapshot.
    /// Every minimized window of the app comes out with its own genie, the front one last (on top).
    pub(crate) fn restore(&mut self, front: HWND, minimized: Vec<HWND>, icon: R, pour: Pour) {
        if crate::qq::native_transition(front) {
            restore_async(front, minimized);
            return;
        }
        self.restore_with(front, minimized, icon, pour, shell::FocusRequest::claim());
    }

    pub(super) fn restore_with(
        &mut self,
        front: HWND,
        minimized: Vec<HWND>,
        icon: R,
        pour: Pour,
        focus: shell::FocusRequest,
    ) {
        self.group = None;
        if let Some(a) = self.anim.as_mut().filter(|a| a.finished.is_none()) {
            let requested = if minimized.is_empty() { std::slice::from_ref(&front) } else { &minimized };
            if requested.iter().all(|h| a.items.iter().any(|it| it.h == h.0 as isize && same_owner(it.h, it.pid)))
                && requested.len() == a.items.len()
            {
                if !a.restore {
                    self.reverse_click(requested);
                } else if let Then::Restore(_, token) = &mut a.done {
                    *token = focus;
                }
                return;
            }
            self.restores.retain_mut(|job| {
                job.wins.retain(|&(win, pid)| same_owner(win.0 as isize, pid));
                !job.wins.is_empty()
            });
            for job in &mut self.restores {
                if job.wins.iter().any(|&(h, pid)| requested.contains(&h) && shell::window_pid(h) == pid) {
                    job.focus = focus;
                }
            }
            let wins: Vec<_> = requested
                .iter()
                .copied()
                .filter(|h| !self.restores.iter().any(|j| j.wins.iter().any(|entry| entry.0 == *h)))
                .map(|h| (h, shell::window_pid(h)))
                .filter(|v| v.1 != 0)
                .collect();
            if !wins.is_empty() {
                self.restores.push_back(WaitingRestore { wins, icon, pour, focus });
                log("queued restore behind active animation");
            }
            return;
        }
        self.minimizes.retain(|j| j.h != front && !minimized.contains(&j.h));
        // back to front as they went into the dock (unknown ones at the back); the front one returns last and
        // gets the focus. restore_all brings them back in this same order, each on top of the one before.
        let admitted = Instant::now();
        let mut order = Vec::with_capacity(minimized.len());
        for h in minimized {
            if !order.contains(&h) {
                order.push(h);
            }
        }
        if order.is_empty() {
            order.push(front);
        }
        // 排序前每个窗口只核验一次，避免在比较器里反复查询 Win32。
        for &w in &order {
            let key = w.0 as isize;
            if self.stack.get(&key).is_some_and(|&(pid, _)| !same_owner(key, pid)) {
                self.stack.remove(&key);
            }
        }
        order.sort_by_key(|w| self.stack.get(&(w.0 as isize)).map_or(0, |&(_, rank)| rank));
        for w in &order {
            self.stack.remove(&(w.0 as isize));
        }
        self.stack_batch.clear();
        let front = *order.last().unwrap();
        let then = Then::Restore(owners(order.iter().rev().copied()), focus);
        let mut items = Vec::new();
        for w in order {
            let key = w.0 as isize;
            let snap = match self.take_snapshot(key) {
                Some(s) if is_contour(&s.img) => None,
                Some(s) if s.cold => self.load_persisted(w).or(Some(s)),
                Some(s) => Some(s),
                None => self.load_persisted(w),
            };
            forget(key);
            match snap {
                Some(s) => items.push(Item { h: key, pid: s.pid, img: s.img, win: s.rect }),
                None => log(&format!("restore without snapshot: {}", describe(w))),
            }
        }
        if items.is_empty() && !self.paused {
            if let Some(s) = window_contour(front) {
                items.push(Item { h: front.0 as isize, pid: s.pid, img: s.img, win: s.rect });
            }
        }
        if items.is_empty() {
            then.run();
            return;
        }
        if !self.play_set(items, icon, true, Then::Nothing, then.clone(), pour) {
            log("restore could not start after admission");
            then.run();
        } else if diagnostics() {
            let status = if self.anim.as_ref().is_some_and(|a| a.waiting_surface.is_some()) {
                "waiting for device"
            } else {
                "first show"
            };
            log(&format!("restore admitted to {status} {:.2}ms", admitted.elapsed().as_secs_f64() * 1000.));
        }
    }
}
