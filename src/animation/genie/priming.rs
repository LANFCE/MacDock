//! 按下最小化按钮前的预热与取消。仅在标识和位置仍匹配时使用预抓取。
use super::*;

impl Genie {
    // Arm before the expensive grab. Even a release during capture queues cleanup.
    pub(super) fn clear_prime(&mut self) {
        if self.prime.take().is_some_and(|p| p.staged) && !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            if let Some(mut blank) = Surface::new(1, 1) {
                blank.bytes().fill(0);
                blank.present_alpha(self.hwnd, 0, 0, 0);
            }
        }
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_PRIME);
        }
    }

    pub(super) fn prime_caption(&mut self, x: i32, y: i32) {
        if self.paused || self.busy() || self.armed.is_some() || self.prime.is_some() || crate::desktop_slide::active()
        {
            return;
        }
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() || h != GetAncestor(WindowFromPoint(windows::Win32::Foundation::POINT { x, y }), GA_ROOT) {
                return;
            }
            let pid = shell::window_pid(h);
            if pid == 0 || pid == std::process::id() || IsIconic(h).as_bool() {
                return;
            }
            let Some(r) = window_rect(h) else { return };
            if (r.right - r.left) as i64 * (r.bottom - r.top) as i64 > 9_000_000 {
                return;
            }
            if SetTimer(self.hwnd, TIMER_PRIME, 700, None) == 0 {
                return;
            }
            let pixels = Arc::new(Mutex::new(None));
            let out = Arc::downgrade(&pixels);
            let button = Arc::new(Mutex::new(None));
            let verified = button.clone();
            let overlay = self.hwnd.0 as isize;
            let key = h.0 as isize;
            let at = Instant::now();
            if std::thread::Builder::new()
                .name("caption-frame".into())
                .spawn(move || {
                    if GetForegroundWindow() != hwnd_of(key) || out.strong_count() == 0 {
                        return;
                    }
                    let target = hwnd_of(key);
                    if crate::qq::native_transition(target) {
                        return;
                    }
                    let mut outer = RECT::default();
                    if GetWindowRect(target, &mut outer).is_err() {
                        return;
                    }
                    let scale = windows::Win32::UI::HiDpi::GetDpiForWindow(target).max(96) as i32;
                    let region = caption_interior(outer, scale, |x, y| minimize_hit(target, x, y));
                    *verified.lock().unwrap() = region;
                    if out.strong_count() == 0 || GetForegroundWindow() != target {
                        return;
                    }
                    let img = grab(r, SNAP_W);
                    if region.is_none() && GetWindowLongPtrW(target, GWL_STYLE) & WS_MAXIMIZEBOX.0 as isize != 0 {
                        if let Some(area) = img.as_ref().and_then(|im| visual_caption(im, r, scale)) {
                            *verified.lock().unwrap() = Some(area);
                        }
                    }
                    if GetForegroundWindow() == hwnd_of(key) && !IsIconic(hwnd_of(key)).as_bool() {
                        if let Some(slot) = out.upgrade() {
                            *slot.lock().unwrap() = img;
                            let _ = PostMessageW(hwnd_of(overlay), WM_CAPTION_READY, WPARAM(0), LPARAM(0));
                        }
                    }
                })
                .is_err()
            {
                self.clear_prime();
                return;
            }
            self.prime = Some(CaptionFrame { hwnd: h, pid, bounds: r, at, pixels, button, staged: false });
        }
    }

    pub(super) fn stage_caption(&mut self) {
        let Some(p) = &self.prime else { return };
        if p.staged
            || self.busy()
            || self.armed.is_some()
            || p.at.elapsed().as_millis() > 600
            || unsafe { IsWindowVisible(self.hwnd).as_bool() || GetForegroundWindow() != p.hwnd }
        {
            return;
        }
        let r = p.bounds;
        let slot = p.pixels.clone();
        let Ok(image) = slot.try_lock() else { return };
        let Some(img) = image.as_ref() else { return };
        let staged = self.upload_cover(
            img,
            R { x: r.left as f64, y: r.top as f64, w: (r.right - r.left) as f64, h: (r.bottom - r.top) as f64 },
        );
        if let Some(p) = &mut self.prime {
            p.staged = staged;
        }
    }

    pub(super) fn prime_valid(&self, h: HWND, r: RECT) -> bool {
        self.prime.as_ref().is_some_and(|p| {
            p.hwnd == h
                && p.bounds == r
                && p.at.elapsed().as_millis() < 700
                && unsafe { GetForegroundWindow() } == h
                && p.pid == shell::window_pid(h)
        })
    }

    fn primed_pixels(&mut self, h: HWND, r: RECT) -> Option<(Pixmap, bool)> {
        if !self.prime_valid(h, r) {
            self.clear_prime();
            return None;
        }
        let p = self.prime.take()?;
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_PRIME);
        }
        let image = p.pixels.try_lock().ok()?.take()?;
        if p.staged {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        Some((image, p.staged))
    }

    pub(super) fn maybe_arm(&mut self, x: i32, y: i32) {
        if self.anim.is_some() || self.armed.is_some() || self.paused {
            return;
        }
        unsafe {
            let pt = windows::Win32::Foundation::POINT { x, y };
            let h = GetAncestor(WindowFromPoint(pt), GA_ROOT);
            let pid = shell::window_pid(h);
            if pid == 0 || pid == std::process::id() {
                return;
            }
            let verified = self.prime.as_ref().is_some_and(|p| {
                p.hwnd == h
                    && p.button
                        .try_lock()
                        .ok()
                        .and_then(|b| *b)
                        .is_some_and(|b| (b.left..b.right).contains(&x) && (b.top..b.bottom).contains(&y))
                    && window_rect(h).is_some_and(|r| self.prime_valid(h, r))
            });
            if !verified && !minimize_hit(h, x, y) {
                return;
            }
            if crate::qq::native_transition(h) {
                return;
            }
            ARM_X.store(x, Ordering::Relaxed);
            ARM_Y.store(y, Ordering::Relaxed);
            ARMED_FOR.store(h.0 as isize, Ordering::Release);
            let key = h.0 as isize;
            if SetTimer(self.hwnd, TIMER_DISARM, 450, None) != 0 {
                let mut shown = false;
                if let Some(r) = window_rect(h) {
                    let frame = self.primed_pixels(h, r).or_else(|| screen_frame(r, SNAP_W, Some((h, self.hwnd))));
                    if let Some((img, visible)) = frame {
                        let rect = R {
                            x: r.left as f64,
                            y: r.top as f64,
                            w: (r.right - r.left) as f64,
                            h: (r.bottom - r.top) as f64,
                        };
                        if !same_owner(key, pid) {
                            self.disarm();
                            return;
                        }
                        shown = visible || self.cover(&img, rect);
                        self.store_for(key, pid, img, rect);
                    }
                }
                if let Some(s) = self.snapshot(key) {
                    if shown || (!is_contour(&s.img) && self.cover(&s.img, s.rect)) {
                        self.armed = Some((key, s.img.clone(), s.rect));
                        self.disarm_at = Some(Instant::now() + Duration::from_millis(450));
                        return;
                    }
                }
                if shown {
                    self.hide_overlay();
                }
                let _ = KillTimer(self.hwnd, TIMER_DISARM);
            }
            ARMED_FOR.store(0, Ordering::Relaxed);
        }
    }

    pub(super) fn disarm(&mut self) {
        ARMED_FOR.store(0, Ordering::Relaxed);
        self.disarm_at = None;
        if self.armed.take().is_some() && self.anim.is_none() {
            self.hide_overlay();
        }
    }
}
