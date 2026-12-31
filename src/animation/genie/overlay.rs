//! 管理覆层表面、GPU 降级和每帧图像提交。窗口动作由播放状态决定。
use super::*;

impl Genie {
    /// Make sure the surface covers `area` (screen pixels).
    pub(super) fn ensure_surface(&mut self, area: R) {
        let area = area.grow(2.0); // fractional placement and edge antialiasing
        if !self.gpu_tried {
            self.gpu_tried = true;
            match Gpu::new() {
                Ok(g) => self.gpu = Some(g),
                Err(e) => {
                    self.defer_gpu_retry();
                    log(&format!("GPU genie unavailable, using the CPU: {e}"));
                }
            }
        }
        if let Some(g) = self.gpu.as_mut() {
            if let Some(r) = &self.gpu_area {
                if r.x <= area.x && r.y <= area.y && r.right() >= area.right() && r.bottom() >= area.bottom() {
                    return;
                }
            }
            let a = R { x: area.x.floor(), y: area.y.floor(), w: area.w.ceil() + 2.0, h: area.h.ceil() + 2.0 };
            match g.set_area(a.x as i32, a.y as i32, a.w as u32, a.h as u32) {
                Ok(()) => {
                    self.gpu_area = Some(a);
                    return;
                }
                Err(e) => self.gpu_failed(&e),
            }
        }
        if let Some((_, r)) = &self.surface {
            if r.x <= area.x && r.y <= area.y && r.right() >= area.right() && r.bottom() >= area.bottom() {
                return;
            }
        }
        let a = R { x: area.x.floor(), y: area.y.floor(), w: area.w.ceil() + 2.0, h: area.h.ceil() + 2.0 };
        self.surface = Surface::new(a.w as u32, a.h as u32).map(|s| (s, a));
    }

    /// Render the mesh at progress p and push only its bounding box to the overlay.
    // Avoid retrying inside a gesture or repeatedly loading a broken driver.
    pub(super) fn defer_gpu_retry(&mut self) {
        self.retry_gpu_at = Some(Instant::now() + Duration::from_secs(60));
        self.warmed_at = None;
        crate::gfx::release_idle_device();
    }

    /// Finish the current gesture on the CPU after device loss.
    pub(super) fn gpu_failed(&mut self, e: &windows::core::Error) {
        log(&format!("GPU genie failed, falling back to the CPU: {e}"));
        let visible = self.gpu.as_ref().is_some_and(|g| unsafe { IsWindowVisible(g.hwnd).as_bool() });
        self.gpu = None;
        self.defer_gpu_retry();
        if let Some(a) = self.gpu_area.take() {
            self.surface = Surface::new(a.w as u32, a.h as u32).map(|s| (s, a));
        }
        if visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// The window that shows the animation: the GPU overlay when that path works, else the layered one.
    pub(super) fn overlay(&self) -> HWND {
        self.gpu.as_ref().map_or(self.hwnd, |g| g.hwnd)
    }

    /// Returns (raster ms, present ms); on the GPU path both are CPU time spent submitting.
    // UpdateLayeredWindow copies the pixels. Drop the staging DIB immediately.
    // Keep this click-through cover visible across GPU creation and swap-chain resize.
    pub(super) fn cover(&self, img: &Pixmap, rect: R) -> bool {
        if !self.upload_cover(img, rect) {
            return false;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        true
    }

    pub(super) fn upload_cover(&self, img: &Pixmap, rect: R) -> bool {
        let (w, h) = (rect.w as u32, rect.h as u32);
        if w == 0 || h == 0 || w as u64 * h as u64 > 9_000_000 {
            return false;
        }
        let Some(mut sf) = Surface::new(w, h) else { return false };
        if (w, h) == (img.width(), img.height()) {
            sf.pixmap().data_mut().copy_from_slice(img.data());
        } else {
            sf.pixmap().draw_pixmap(
                0,
                0,
                img.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                tiny_skia::Transform::from_scale(w as f32 / img.width() as f32, h as f32 / img.height() as f32),
                None,
            );
        }
        sf.present(self.hwnd, rect.x as i32, rect.y as i32);
        let mut actual = RECT::default();
        unsafe {
            GetWindowRect(self.hwnd, &mut actual).is_ok()
                && actual.left == rect.x as i32
                && actual.top == rect.y as i32
                && actual.right - actual.left == w as i32
                && actual.bottom - actual.top == h as i32
        }
    }

    // Cache monitor/DPI geometry at admission. Every window shares the same progress.
    pub(super) fn draw_set(
        &mut self,
        set: &[Item],
        looks: &[Look],
        p: f64,
        icon: R,
        alpha: f64,
        pour: Pour,
    ) -> (f64, f64) {
        let Some(front) = set.last() else { return (0., 0.) };
        let (img, win) = (&front.img, front.win);
        let alpha = if set.len() == 1 && is_contour(img) { alpha * (0.20 + 0.42 * p) } else { alpha };
        if let (Some(g), Some(a)) = (self.gpu.as_mut(), self.gpu_area) {
            let t0 = Instant::now();
            let shape = |i: usize| shape_toward(set[i].win.grow(looks[i].margin as f64), icon, p, pour);
            let submitted = if set.len() == 1 {
                g.draw_many(&[(img, shape(0).as_slice(), looks[0])], (a.x, a.y), alpha as f32, pour != Pour::Down)
            } else {
                let rows: Vec<_> = (0..set.len()).map(shape).collect();
                let meshes: Vec<_> =
                    rows.iter().enumerate().map(|(i, r)| (&set[i].img, r.as_slice(), looks[i])).collect();
                g.draw_many(&meshes, (a.x, a.y), alpha as f32, pour != Pour::Down)
            };
            match submitted {
                Ok(()) => return (0.0, t0.elapsed().as_secs_f64() * 1e3),
                Err(e) => self.gpu_failed(&e),
            }
        }
        let rows = shape_toward(win, icon, p, pour);
        let Some((sf, area)) = self.surface.as_mut() else { return (0.0, 0.0) };
        let (mut l, mut r, mut t, mut b) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        if pour == Pour::Down {
            for &(a, c, _) in &rows {
                l = l.min(a);
                r = r.max(c);
            }
            (t, b) = (rows[0].2, rows[ROWS].2);
        } else {
            for &(top, bot, x) in &rows {
                t = t.min(top);
                b = b.max(bot);
                l = l.min(x);
                r = r.max(x);
            }
        }
        // bounding box in surface pixels, one pixel of slack for the antialiased edges
        // Surface 始终非空。即使边界落在画布外，保留的一个像素也不能跨入下一行。
        let x0 = ((l - area.x).floor() as i32).saturating_sub(1).clamp(0, sf.w as i32 - 1);
        let y0 = ((t - area.y).floor() as i32).saturating_sub(1).clamp(0, sf.h as i32 - 1);
        let x1 = ((r - area.x).ceil() as i32).saturating_add(1).clamp(0, sf.w as i32);
        let y1 = ((b - area.y).ceil() as i32).saturating_add(1).clamp(0, sf.h as i32);
        let (bw, bh) = ((x1 - x0).max(1), (y1 - y0).max(1));
        let stride = sf.w as usize;
        let (dw, dh) = (sf.w as isize, sf.h as isize);
        let start = (y0 as usize * stride + x0 as usize) * 4;
        let bytes = sf.bytes();
        let t0 = Instant::now();
        if pour == Pour::Down {
            if !raster(
                &mut bytes[start..],
                stride,
                area.x + x0 as f64,
                area.y + y0 as f64,
                bw as usize,
                bh as usize,
                &rows,
                img,
            ) {
                log("CPU genie raster rejected an invalid surface");
                return (0., 0.);
            }
        } else {
            let (win_s, icon_s) = shaped_pair(win, icon, pour);
            let shaped = shape(win_s, icon_s, p);
            let (mut sl, mut sr) = (f64::MAX, f64::MIN);
            for &(a, c, _) in &shaped {
                sl = sl.min(a);
                sr = sr.max(c);
            }
            let (st, sb) = (shaped[0].2.min(shaped[ROWS].2), shaped[0].2.max(shaped[ROWS].2));
            let Some((sw, sh, mut tmp)) = raster_scratch(sr - sl, sb - st) else {
                log("CPU genie could not allocate the side animation surface");
                return (0., 0.);
            };
            let (sox, soy) = (sl - 1.0, st - 1.0);
            if !raster(&mut tmp, sw, sox, soy, sw, sh, &shaped, img) {
                log("CPU genie raster rejected an invalid side animation surface");
                return (0., 0.);
            }
            for py in 0..sh {
                for px in 0..sw {
                    let si = (py * sw + px) * 4;
                    if tmp[si + 3] == 0 {
                        continue;
                    }
                    let (sx, sy) = match pour {
                        Pour::Left => (-(soy + py as f64), sox + px as f64),
                        _ => (soy + py as f64, sox + px as f64),
                    };
                    let dx = (sx - area.x).floor() as isize;
                    let dy = (sy - area.y).floor() as isize;
                    if dx < 0 || dy < 0 || dx >= dw || dy >= dh {
                        continue;
                    }
                    let di = (dy as usize * stride + dx as usize) * 4;
                    if di + 4 <= bytes.len() {
                        bytes[di..di + 4].copy_from_slice(&tmp[si..si + 4]);
                    }
                }
            }
        }
        let t1 = Instant::now();
        let a8 = (alpha.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        sf.present_part_alpha(self.hwnd, ((area.x as i32) + x0, (area.y as i32) + y0), (x0, y0), bw, bh, a8);
        ((t1 - t0).as_secs_f64() * 1e3, t1.elapsed().as_secs_f64() * 1e3)
    }

    pub(super) fn arrive(&mut self, a: &mut Anim) {
        if a.restore {
            std::mem::replace(&mut a.done, Then::Nothing).run();
        } else if a.initial_restore {
            // Restore took these snapshots out of the cache. Return them once, not on every click.
            for it in &a.items {
                if !same_owner(it.h, it.pid) {
                    continue;
                }
                let snap = Snap { pid: it.pid, cold: false, img: it.img.clone(), rect: it.win, at: Instant::now() };
                self.persist(hwnd_of(it.h), &snap);
                self.snaps.insert(it.h, snap);
            }
            self.prune();
        }
        a.finished = Some(Instant::now());
    }

    pub(super) fn reset_overlay(&mut self) {
        self.group = None;
        self.clear_prime();
        self.capture = None;
        self.pending.clear();
        self.minimizes.clear();
        self.retry_gpu_at = None;
        self.stack_batch.clear();
        self.disarm();
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_DISARM);
            let _ = KillTimer(self.hwnd, TIMER_PENDING);
        }
        if let Some(mut a) = self.anim.take() {
            if a.finished.is_none() {
                std::mem::replace(&mut a.started, Then::Nothing).run();
                self.arrive(&mut a);
            }
        }
        while let Some(job) = self.restores.pop_front() {
            let focus = job.focus;
            let wins = job.live();
            if let Some(&front) = wins.first() {
                restore_later(front, wins, focus);
            }
        }
        self.hide_overlay();
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_COOL);
        }
        self.gpu = None;
        self.gpu_tried = false;
        self.warmed_at = None;
        crate::gfx::release_idle_device();
    }

    pub(super) fn hide_cover(&self) {
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool() {
                return;
            }
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            // SW_HIDE retains the layered window's backing bitmap. Replace it
            // only after the compositor has taken over or the gesture ended.
            if let Some(mut blank) = Surface::new(1, 1) {
                blank.bytes().fill(0);
                blank.present_alpha(self.hwnd, 0, 0, 0);
            }
        }
    }

    pub(super) fn hide_overlay(&mut self) {
        self.last_overlay = Instant::now();
        self.hide_cover();
        unsafe {
            if let Some(g) = self.gpu.as_mut() {
                let _ = ShowWindow(g.hwnd, SW_HIDE);
                g.release_texture();
                g.release_buffers();
                SetTimer(self.hwnd, TIMER_COOL, 1650, None);
            }
        }
        self.gpu_area = None; // set_area rebuilds the buffers for the next animation
        self.surface = None;
    }
}
