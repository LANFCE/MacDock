//! 帧时钟、反向操作与淡出。图像准备和真实窗口操作分别由其他子模块完成。
use super::*;

impl Genie {
    /// One window; both rects in screen pixels. False if the overlay is busy.
    pub(super) fn play(
        &mut self,
        key: isize,
        img: Arc<Pixmap>,
        win: R,
        icon: R,
        restore: bool,
        started: Then,
        done: Then,
        pour: Pour,
    ) -> bool {
        let pid = shell::window_pid(hwnd_of(key));
        self.play_set(vec![Item { h: key, pid, img, win }], icon, restore, started, done, pour)
    }

    /// Several windows, back to front. Minimizing, the front one leaves first; restoring, it arrives last, so
    /// it ends up on top.
    pub(super) fn play_set(
        &mut self,
        items: Vec<Item>,
        icon: R,
        restore: bool,
        started: Then,
        done: Then,
        pour: Pour,
    ) -> bool {
        if items.is_empty() || items.iter().any(|it| it.h != 0 && !same_owner(it.h, it.pid)) {
            return false;
        }
        if self.anim.as_ref().is_some_and(|a| a.finished.is_some()) {
            // the last one is only dissolving into its window: cut that short rather than skip this one
            self.anim = None;
            self.hide_overlay();
        }
        if self.anim.is_some() {
            return false;
        }
        if self.prime.is_some() {
            self.clear_prime();
        }
        let n = items.len();
        if self.retry_gpu_at.is_some_and(|at| Instant::now() >= at) {
            self.retry_gpu_at = None;
            self.gpu_tried = false;
        }
        if self.warmed_at.is_none() {
            self.warm_device();
        }
        let front = items.last().unwrap();
        let prepared =
            !restore && n == 1 && self.armed.as_ref().is_some_and(|a| a.0 == front.h && Arc::ptr_eq(&a.1, &front.img));
        if !prepared {
            self.disarm();
        } else {
            self.armed = None;
            ARMED_FOR.store(0, Ordering::Relaxed);
        }
        // Dock 和标题栏都在建立交换链之前铺好首帧。真实窗口的
        // SC_MINIMIZE 只能在该帧已可用之后发出，禁止先露出桌面。
        let dock = matches!(started, Then::Minimize(_));
        let covered = prepared || (!restore && !is_contour(&front.img) && self.cover(&front.img, front.win));
        // Size MSAA and both swap buffers for the actual mesh, not a 300% shadow
        // around the entire monitor and the Dock icon. Maximized windows are flat.
        let looks: Vec<_> = items.iter().map(|it| look_of(it.win)).collect();
        let area = items.iter().zip(&looks).fold(icon, |a, (it, k)| frame_bounds(a, it.win, k.margin as f64));
        let mut a = Anim {
            head: Playhead::new(),
            waiting_surface: None,
            dock_cover: dock && covered,
            initial_restore: restore,
            reverse_windows: if restore {
                Vec::new()
            } else {
                let mut live: Vec<_> =
                    items.iter().rev().filter(|it| it.pid != 0).map(|it| (hwnd_of(it.h), it.pid)).collect();
                if let Then::Minimize(wins) = &started {
                    for &(h, pid) in wins {
                        if !live.iter().any(|v| v.0 == h) && !unsafe { IsIconic(h) }.as_bool() {
                            live.push((h, pid));
                        }
                    }
                }
                live
            },
            items,
            looks,
            icon,
            pour,
            restore,
            duration: if restore { self.secs.1 } else { self.secs.0 },
            frame: if prepared { 1 } else { 0 },
            start: Instant::now(),
            vsync: None,
            started,
            done,
            finished: None,
            shown: None,
            stats: Stats::default(),
        };
        if !self.gpu_tried && crate::gfx::d3d_pending() {
            // 刚唤醒时不阻塞消息泵，也不提前收走窗口。反向点击仍可撤销。
            a.waiting_surface = Some(area);
        } else if !self.begin_surface(&mut a, area) {
            self.hide_overlay();
            return false;
        }
        self.anim = Some(a);
        true
    }

    fn begin_surface(&mut self, a: &mut Anim, area: R) -> bool {
        // 异步创建设备期间应用可以先行恢复。由调用方兑现原请求，避免再叠一份缩略图。
        if a.initial_restore
            && a.restore
            && a.items.iter().any(|it| {
                it.h != 0 && unsafe { !IsIconic(hwnd_of(it.h)).as_bool() && IsWindowVisible(hwnd_of(it.h)).as_bool() }
            })
        {
            return false;
        }
        let setup = Instant::now();
        self.ensure_surface(area);
        let setup_ms = setup.elapsed().as_secs_f64() * 1000.;
        let p0 = if a.initial_restore { 1. } else { 0. };
        let (raster, submit) = self.draw_set(&a.items, &a.looks, p0, a.icon, 1., a.pour);
        if self.gpu.is_none() && self.surface.is_none() {
            return false;
        }
        a.stats.upload = self.gpu.as_ref().map_or(0., |g| g.upload_ms);
        if diagnostics() {
            log(&format!("setup {setup_ms:.2}ms first raster {raster:.2} submit {submit:.2}"));
        }
        // SAFETY: 只显示当前 UI 线程拥有且已成功绘制的覆盖窗口，不激活。
        unsafe {
            let _ = ShowWindow(self.overlay(), SW_SHOWNOACTIVATE);
        }
        true
    }

    /// 在已有的前台、移动结束通知上交接，不给动画帧增加窗口扫描。
    pub(super) fn accept_external_restore(&mut self, h: HWND) {
        let Some(a) = self.anim.as_ref() else { return };
        if !a.initial_restore || !a.restore || a.finished.is_some() {
            return;
        }
        let key = h.0 as isize;
        if !a.items.iter().any(|it| it.h == key && same_owner(key, it.pid))
            || unsafe { IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() }
        {
            return;
        }
        // 单窗口已自行恢复，无须再次争取焦点。成组操作仍需兑现其它窗口的恢复请求。
        let pending = match &a.done {
            Then::Restore(wins, _) if wins.iter().any(|&(w, _)| w != h) => Some(a.done.clone()),
            _ => None,
        };
        self.finish_dissolve(Some(key));
        if let Some(done) = pending {
            done.run();
        }
    }

    pub(super) fn finish_dissolve(&mut self, target: Option<isize>) {
        let Some(a) = self.anim.take() else { return };
        // Only the front image is needed for an immediate second click.
        // Drop the others without resampling a whole group on the frame thread.
        if let Some(it) =
            a.items.into_iter().rev().find(|it| target.is_none_or(|k| k == it.h) && same_owner(it.h, it.pid))
        {
            self.snaps.insert(it.h, Snap { pid: it.pid, cold: false, img: it.img, rect: it.win, at: Instant::now() });
        }
        self.hide_overlay();
        self.prune();
    }

    pub(crate) fn reverse_click(&mut self, wins: &[HWND]) -> bool {
        // 快速反向只能撤销同一进程的意图。等待期间句柄可能已交给其他程序。
        if self.group.as_ref().is_some_and(|g| wins.contains(&g.front) && same_owner(g.front.0 as isize, g.pid)) {
            self.group = None;
            return true;
        }
        if let Some(n) =
            self.minimizes.iter().position(|j| j.dock && wins.contains(&j.h) && same_owner(j.h.0 as isize, j.pid))
        {
            self.minimizes.remove(n);
            return true;
        }
        // A second toggle while waiting cancels that request, not the active window.
        if let Some(n) = self
            .restores
            .iter()
            .position(|j| j.wins.iter().any(|&(h, pid)| wins.contains(&h) && same_owner(h.0 as isize, pid)))
        {
            self.restores.remove(n);
            return true;
        }
        let Some(a) = self.anim.as_mut() else { return false };
        if !a.items.iter().any(|it| wins.contains(&hwnd_of(it.h)) && same_owner(it.h, it.pid)) {
            return false;
        }
        if a.finished.is_some() {
            // A click during the dissolve belongs to the newly visible window.
            // Keep its image for the next minimize, even before foreground capture.
            if a.restore {
                if a.items.iter().any(|it| unsafe { IsIconic(hwnd_of(it.h)) }.as_bool()) {
                    return true;
                }
                self.finish_dissolve(None);
            }
            return false;
        }
        a.head.backwards = !a.head.backwards;
        a.restore = !a.restore;
        if a.restore {
            let focus = shell::FocusRequest::claim();
            if let Then::Restore(_, token) = &mut a.done {
                *token = focus;
            } else {
                a.done = Then::Restore(a.reverse_windows.clone(), focus);
            }
        }
        // The real windows stay minimized until a restore reaches its endpoint.
        // If a click cancels a minimize before it even starts, leave the real windows alone.
        if a.frame < 3 && a.restore && matches!(a.started, Then::Minimize(_)) {
            self.anim = None;
            self.stack_batch.clear();
            self.hide_overlay();
        }
        true
    }

    pub(super) fn defer_minimize(&mut self, h: HWND, icon: R, pour: Pour, dock: bool) -> bool {
        let pid = shell::window_pid(h);
        if pid == 0 || self.paused {
            return false;
        }
        if let Some(j) = self.minimizes.iter_mut().find(|j| j.h == h && j.pid == pid) {
            j.dock &= dock;
            return true;
        }
        if self.minimizes.len() >= 4 {
            return false;
        }
        self.minimizes.push_back(WaitingMinimize { h, pid, icon, pour, dock, at: Instant::now(), group: Vec::new() });
        true
    }

    /// Called once per display frame while busy. Frame 1: our first frame is on screen; frame 3: it has been
    /// composed, so the real window may now vanish under it and the motion starts.
    pub(crate) fn frame(&mut self) {
        if let Some(mut group) = self.group.take() {
            loop {
                match group.rx.try_recv() {
                    Ok(Some(img)) => group.images.push(img),
                    Ok(None) => continue,
                    Err(std::sync::mpsc::TryRecvError::Empty)
                        if group.started.elapsed() < Duration::from_millis(24) =>
                    {
                        self.group = Some(group);
                        return;
                    }
                    Err(_) => break,
                }
            }
            if !self.paused
                && self.anim.is_none()
                && group.pid != 0
                && shell::window_pid(group.front) == group.pid
                && unsafe { GetForegroundWindow() } == group.front
            {
                let open: Vec<_> = group
                    .windows
                    .into_iter()
                    .filter_map(|(w, pid)| {
                        (pid != 0
                            && shell::window_pid(w) == pid
                            && unsafe { IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() })
                        .then_some(w)
                    })
                    .collect();
                if open.contains(&group.front) {
                    // A moved or resized foreground window needs its current geometry.
                    if self.snapshot(group.front.0 as isize).is_some_and(|s| {
                        window_rect(group.front).is_some_and(|r| {
                            (r.left, r.top, r.right - r.left, r.bottom - r.top)
                                != (s.rect.x as i32, s.rect.y as i32, s.rect.w as i32, s.rect.h as i32)
                        })
                    }) {
                        self.capture(group.front, true);
                    }
                    group.images.retain(|(id, _, r)| {
                        window_rect(hwnd_of(*id)).is_some_and(|b| {
                            (b.left, b.top, b.right - b.left, b.bottom - b.top)
                                == (r.x as i32, r.y as i32, r.w as i32, r.h as i32)
                        })
                    });
                    self.finish_group(group.front, open, group.icon, group.pour, group.started, group.images);
                }
            }
        }
        if !self.restores.is_empty() && self.anim.as_ref().is_none_or(|a| !a.restore && a.finished.is_some()) {
            while let Some(job) = self.restores.pop_front() {
                let (icon, pour, focus) = (job.icon, job.pour, job.focus);
                let wins = job.live();
                if let Some(&front) = wins.first() {
                    log("starting queued restore");
                    self.restore_with(front, wins, icon, pour, focus);
                    break;
                }
            }
        }
        if !self.minimizes.is_empty() && self.anim.as_ref().is_none_or(|a| a.finished.is_some()) {
            while let Some(job) = self.minimizes.pop_front() {
                let h = job.h;
                if shell::window_pid(h) != job.pid {
                    continue;
                }
                let iconic = unsafe { IsIconic(h) }.as_bool();
                if job.dock {
                    if iconic || unsafe { GetForegroundWindow() } != h {
                        continue;
                    }
                    let mut wins = vec![h];
                    for (other, pid) in job.group {
                        if pid != 0
                            && shell::window_pid(other) == pid
                            && unsafe { IsWindowVisible(other).as_bool() && !IsIconic(other).as_bool() }
                        {
                            wins.push(other);
                        }
                    }
                    self.minimize_from_dock(h, wins, job.icon, job.pour);
                } else {
                    if !iconic {
                        continue;
                    }
                    // A 500 ms animation can span more than 850 ms of wall time
                    // when compositor stalls are clipped by the playhead.
                    if job.at.elapsed()
                        > Duration::from_secs_f64((self.secs.0.max(self.secs.1) * 4. + 0.5).clamp(2.5, 5.))
                    {
                        log("expired stale minimize after prolonged stall");
                        continue;
                    }
                    let key = h.0 as isize;
                    if self.snapshot(key).is_none() && self.capture.as_ref().is_some_and(|c| c.0 == key) {
                        if let Some((img, rect)) = self.take_ready(key, job.pid) {
                            self.store_for(key, job.pid, img, rect);
                        } else if job.at.elapsed() < Duration::from_millis(90) {
                            self.minimizes.push_front(job);
                            break;
                        } else {
                            self.capture = None; // ignore any late completion for this request
                        }
                    }
                    self.on_minimize_start(h, job.icon, job.pour);
                }
                break;
            }
        }
        let Some(mut a) = self.anim.take() else { return };
        if let Some(area) = a.waiting_surface.take() {
            if crate::gfx::d3d_pending() && a.start.elapsed() < Duration::from_millis(350) {
                a.waiting_surface = Some(area);
                self.anim = Some(a);
                return;
            }
            if diagnostics() {
                log(&format!("device wait {:.2}ms", a.start.elapsed().as_secs_f64() * 1000.));
            }
            if !self.begin_surface(&mut a, area) {
                // 即使两条渲染路径都不可用，仍须兑现已接受的窗口动作。
                std::mem::replace(&mut a.started, Then::Nothing).run();
                self.arrive(&mut a);
                self.hide_overlay();
                return;
            }
        }
        if let Some(f) = a.finished {
            if !a.restore {
                self.hide_overlay(); // already inside the icon
                return;
            }
            // wait (without blocking) until the window is out of the dock, let it paint, then dissolve
            if a.shown.is_none() {
                let out = a.items.iter().all(|it| it.h == 0 || unsafe { !IsIconic(hwnd_of(it.h)).as_bool() });
                if (out || f.elapsed().as_secs_f64() > RESTORE_WAIT_MAX) && diagnostics() {
                    log(&format!("restore visible={} after {:.2}ms", out, f.elapsed().as_secs_f64() * 1000.));
                }
                if out || f.elapsed().as_secs_f64() > RESTORE_WAIT_MAX {
                    a.shown = Some(Instant::now());
                }
            }
            let fade = a.shown.map_or(-1.0, |s| s.elapsed().as_secs_f64() - RESTORE_PAINT);
            if fade >= RESTORE_FADE {
                self.anim = Some(a);
                self.finish_dissolve(None);
                return;
            }
            if fade > 0.0 {
                self.draw_set(&a.items, &a.looks, 0., a.icon, 1. - smooth(fade / RESTORE_FADE), a.pour);
            }
            self.anim = Some(a);
            return;
        }
        a.frame += 1;
        if a.frame == 3 {
            if self.gpu.is_some() && !a.dock_cover {
                self.hide_cover();
            }
            LOOP.with(|c| c.set((0.0, 0.0, 0)));
            if matches!(a.started, Then::Minimize(_)) {
                self.batch_sent = Some(Instant::now());
            }
            std::mem::replace(&mut a.started, Then::Nothing).run();
            a.start = Instant::now();
            a.vsync = next_vblank().map(|(v, _)| (v, v));
        }
        let elapsed = match (a.frame >= 3, a.vsync) {
            (false, _) => 0.0,
            (true, Some((first, last))) => match next_vblank() {
                Some((v, per)) => {
                    // never repeat or reverse a refresh step, even if DWM's clock hiccups
                    let v = if a.frame > 3 && v < last + per * 0.5 { last + per } else { v };
                    a.vsync = Some((first, v));
                    v - first
                }
                None => {
                    a.vsync = None;
                    a.start.elapsed().as_secs_f64()
                }
            },
            (true, None) => a.start.elapsed().as_secs_f64(),
        };
        let cpu_start = diagnostics().then(Instant::now);
        let (arrived, p) = group_progress(&mut a.head, elapsed, a.duration, a.initial_restore);
        let (rt, pt) = self.draw_set(&a.items, &a.looks, p, a.icon, 1., a.pour);
        // 真窗口最小化跨过一次合成刷新后，GPU 已经提交首个运动帧。
        // CPU 路径直接复用同一个分层窗口，不能对它执行 SW_HIDE。
        if a.frame == 4 && a.dock_cover && self.gpu.is_some() {
            self.hide_cover();
        }
        if a.frame > 3 && diagnostics() {
            let st = &mut a.stats;
            let now = Instant::now();
            st.cpu_ms += cpu_start.map_or(0., |t| now.duration_since(t).as_secs_f64() * 1000.);
            if let Some(g) = self.gpu.as_ref() {
                st.present_wait += g.present_ms;
                st.upload += g.upload_ms;
            }
            if let Some(l) = st.last {
                let g = (now - l).as_secs_f64() * 1e3;
                if st.gaps.len() < 2048 {
                    st.gaps.push(g);
                }
                st.frames += 1;
                st.gap_sum += g;
                st.gap_max = st.gap_max.max(g);
            }
            st.last = Some(now);
            st.raster += rt;
            st.present += pt;
        }
        if arrived {
            self.arrive(&mut a);
            let st = &mut a.stats;
            if st.frames > 0 {
                st.gaps.sort_unstable_by(f64::total_cmp);
                let pct = |p: usize| st.gaps[(st.gaps.len() * p).div_ceil(100) - 1];
                let budget = next_vblank().map_or(0., |(_, p)| p * 1000.);
                log(&format!(
                    "p50/p95/p99 {:.2}/{:.2}/{:.2} ms, budget {budget:.2} ms, over {}/{}",
                    pct(50),
                    pct(95),
                    pct(99),
                    st.gaps.iter().filter(|&&v| v > budget).count(),
                    st.gaps.len()
                ));
                let n = st.frames as f64;
                let avg = st.gap_sum / n;
                log(&format!(
                    "frame wall {:.3}ms Present call {:.3}ms upload calls total {:.3}ms",
                    st.cpu_ms / (n + 1.),
                    st.present_wait / (n + 1.),
                    st.upload
                ));
                log(&format!(
                    "{} {}x {:.0}x{:.0}: {} frames, interval avg {avg:.1} ms max {:.1} ms, raster {:.2} ms, present {:.2} ms, dock {:.2} ms, flush {:.2} ms, on battery {}",
                    if a.restore { "restore" } else { "minimize" }, a.items.len(), a.items.last().map_or(0.0, |i| i.win.w), a.items.last().map_or(0.0, |i| i.win.h), st.frames, st.gap_max,
                    st.raster / (n + 1.0), st.present / (n + 1.0), LOOP.with(|c| { let (d, _, k) = c.get(); d / k.max(1) as f64 }), LOOP.with(|c| { let (_, f, k) = c.get(); f / k.max(1) as f64 }), on_battery()
                ));
            }
        }
        self.anim = Some(a);
    }
}
