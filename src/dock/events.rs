//! 消费排队的窗口事件，将跨功能操作交给 App。
use super::*;

pub(super) fn current_pick(items: &[Item], target: HWND, expected: u32, actual: u32) -> bool {
    expected != 0
        && expected == actual
        && !target.0.is_null()
        && items.iter().any(|it| !it.leaving && it.wins.iter().any(|w| w.hwnd == target && w.pid == expected))
}

impl Dock {
    // -------------------------------------------------------------- events

    pub(crate) fn library_start(&mut self, spec: &str) {
        if !self.cfg.reduce_motion
            && (spec.starts_with(r"shell:AppsFolder\") || spec.to_ascii_lowercase().ends_with(".exe"))
        {
            self.library_launch = Some((spec.to_owned(), Instant::now()));
        }
    }
    pub(crate) fn on_foreground(&mut self, h: HWND) {
        if !h.0.is_null() {
            self.last_app = h;
            if (self.library_launch.is_some() || self.items.iter().any(|it| it.launching))
                && shell::window_pid(h) != std::process::id()
            {
                self.refresh(false);
            }
            self.update_badges();
        }
    }

    pub(crate) fn handle(&mut self, e: DockEv) -> Option<Act> {
        match e {
            DockEv::Wake => self.wake(),
            DockEv::Settings => return Some(Act::OpenSettings),
            DockEv::Volume(d) => {
                if !self.hidden && !self.dragging && !self.menu_up {
                    crate::sysctl::wheel_volume(d);
                }
            }
            DockEv::Down => self.on_down(),
            DockEv::CancelPress => {
                // An Up from the previous click may have queued this message
                // before a new Down acquired capture again.
                if !crate::platform::capture::owns_capture(self.hwnd) {
                    self.cancel_press();
                }
            }
            DockEv::Up => return self.on_up(),
            DockEv::RightUp => return self.context_menu(),
            DockEv::Refresh => {
                if self.retry_paint.is_some() {
                    self.wake();
                }
                if self.show_status() && !self.hidden && self.panels.update_status() {
                    self.wake();
                }
                // Keep event-driven updates immediate, stagger periodic scans when idle.
                if !self.hidden {
                    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
                    let mut info =
                        LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
                    unsafe {
                        let idle = GetLastInputInfo(&mut info).as_bool()
                            && windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(info.dwTime)
                                > 12000;
                        // A periodic refresh may have queued a wake without any pixel change.
                        // UpdateLayeredWindow retains the last frame independently of the DIB.
                        if self.last_paint.elapsed().as_millis() >= 1500 && !self.dragging && self.hovered.is_none() {
                            self.surface = None;
                            self.over = None;
                            self.label = None;
                            // The compositor retains the final frame. The next change
                            // rebuilds these intermediates from the unchanged source.
                            self.wall_strip = None;
                            self.behind = None;
                            self.glass_layer = None;
                            // Retain only the two small glass patches for control-only frames.
                        }
                        let deep = idle
                            && windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(info.dwTime)
                                > 60000;
                        if idle && !self.awake && self.hovered.is_none() && !self.dragging {
                            for item in &mut self.items {
                                item.sample = None;
                            }
                        }
                        if idle && self.icons.len() > self.items.len() {
                            self.icons.retain(|k, _| self.items.iter().any(|it| &it.key == k));
                        }
                        let ms = match (idle, deep, self.main_dock()) {
                            (_, true, true) => 4600,
                            (_, true, false) => 5300,
                            (true, _, true) => 3300,
                            (true, _, false) => 3850,
                            _ => 900,
                        };
                        SetTimer(self.hwnd, TIMER_REFRESH, ms, None);
                    }
                }
                let dark = crate::sysctl::system_dark();
                if self.system_dark != dark {
                    self.system_dark = dark;
                    self.drawn.clear();
                    self.wake();
                }
                if self.main_dock() && self.cfg.hide_taskbar {
                    taskbar::ensure_hidden();
                }
                if !self.hidden {
                    crate::ensure_no_activate(self.hwnd);
                    self.refresh(false);
                    // safety net for window changes no event told us about
                    ev(self.hwnd, DockEv::BackdropRecheck);
                }
            }
            DockEv::Toasts => self.poll_toasts(),
            DockEv::TrashReady => return self.trash_click.ready(self.click_foreground()),
            DockEv::PinFiles(files, x, y) => {
                let (ox, oy) = self.slide_offset();
                let pos = self.along(x as f64 / self.dpi - self.win_x() - ox, y as f64 / self.dpi - self.win_y() - oy);
                let slot = self.pin_slot(pos);
                if crate::pins::relocate(&mut self.cfg.pinned, slot, files) {
                    self.persist();
                    self.refresh(true);
                    self.wake();
                }
            }
            DockEv::DragFiles(on, pin) => {
                self.pin_drag = pin;
                if on && !self.drag_files {
                    previews_hide(); // a fan or picker left open is no place to drop files
                }
                self.drag_files = on;
                self.spring = None; // each drag springs afresh, even over the icon the last one ended on
                if !on {
                    crate::dropfiles::set_zones(self.hwnd, Vec::new());
                }
                self.wake();
            }
            DockEv::DropFiles(files, x, y, trash) => self.drop_files(&files, x, y, trash),
            DockEv::FanPick(v, pid) => {
                let h = HWND(v as *mut _);
                if !current_pick(&self.items, h, pid, shell::window_pid(h)) {
                    return None;
                }
                // a minimized one comes back out of the icon with the genie; one on screen just comes forward
                if unsafe { IsIconic(h) }.as_bool() {
                    return Some(Act::Restore { front: h, minimized: vec![h] });
                }
                shell::activate(h);
            }
            DockEv::Edge => {
                // Reuse a single primary timer. Require Ctrl and a dwell so
                // clicking Close or moving between screens cannot trigger it.
                if self.display.primary {
                    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LBUTTON};
                    let mut p = POINT::default();
                    let r = self.display.rect;
                    let active = !self.fullscreen
                        && !self.dragging
                        && !self.menu_up
                        && unsafe {
                            GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
                                && GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0
                                && GetCursorPos(&mut p).is_ok()
                        };
                    let side = active.then(|| top_corner(r, p)).flatten();
                    match (&mut self.corner, side) {
                        (Some((right, since, fired)), Some(s)) if *right == s => {
                            if !*fired && since.elapsed() >= Duration::from_millis(360) {
                                *fired = true;
                                if !s {
                                    return Some(Act::OpenLaunchpad);
                                }
                                crate::push(crate::Ev::Spotlight);
                            }
                        }
                        _ => self.corner = side.map(|s| (s, Instant::now(), false)),
                    }
                }
                if self.fullscreen {
                    if self.hidden && self.cfg.dock_over_fullscreen && !self.cfg.dock_hidden && self.at_bottom_edge() {
                        self.fullscreen_edge(true, shell::exclusive_fullscreen());
                    }
                    return None;
                }
                if !self.slides_away() || self.hidden {
                    return None;
                }
                if (self.hide > 0.0 && self.at_bottom_edge()) || (self.hide < 1.0 && !self.awake) {
                    self.wake();
                }
            }
            DockEv::MiddleUp => {
                if let Some(i) = self.app_under_pointer() {
                    self.open_new_window(i);
                }
            }
            DockEv::WorkAreaChanged => {
                if self.edge().vertical() && !self.cfg.dock_hidden {
                    unsafe {
                        SetTimer(self.hwnd, TIMER_WORKAREA, 420, None);
                    }
                }
            }
            DockEv::WorkAreaSettled => {
                if !self.cfg.dock_hidden {
                    // A work-area change leaves the wallpaper fingerprint unchanged.
                    // Drop the pre-reservation desktop bitmap, then sample the new strip.
                    gfx::forget_desktop();
                    gfx::wallpaper_probe(|| {
                        self.load_frost();
                        crate::widgets::work_area_settled();
                    });
                }
            }
            DockEv::Wallpaper => {
                // Windows says so as the new wallpaper starts to fade in: what is drawn now is still mostly the
                // old one, so look again a few times while it settles
                gfx::forget_desktop();
                self.load_frost();
                self.wall_settle = 4;
                unsafe { SetTimer(self.hwnd, TIMER_WALLPAPER_SETTLE, 700, None) };
            }
            DockEv::WallpaperSettle => {
                gfx::forget_desktop();
                let _ = self.reload_frost_if_changed(gfx::wallpaper_sig());
                self.wall_settle = self.wall_settle.saturating_sub(1);
                if self.wall_settle == 0 {
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_WALLPAPER_SETTLE);
                    }
                }
            }
            DockEv::WallpaperCheck => {} // grouped by App::handle
            DockEv::BackdropFirst => {
                // A new window's first frame must not queue behind video pacing.
                if self.bd_timer {
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_BACKDROP);
                    }
                    self.bd_timer = false;
                }
                self.bd_due.0 = true;
                self.backdrop_tick();
            }
            DockEv::Backdrop(layout) => {
                if layout {
                    self.bd_due.1 = true;
                } else {
                    self.bd_due.0 = true;
                }
                // Short bursts for geometry changes only. Video keeps the low steady cap.
                let fps = if self.bd_due.1 { 60.0 } else { BACKDROP_FPS };
                if layout && self.bd_timer {
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_BACKDROP);
                    }
                    self.bd_timer = false;
                }
                let wait = self.bd_last + 1.0 / fps - self.clock.elapsed().as_secs_f64();
                if wait <= 0.0 {
                    self.backdrop_tick();
                } else if !self.bd_timer {
                    // until the timer fires, the capture thread posts nothing more (its pending flag stays set)
                    self.bd_timer = true;
                    unsafe { SetTimer(self.hwnd, TIMER_BACKDROP, (wait * 1000.0).ceil() as u32, None) };
                }
            }
            DockEv::BackdropRecheck => {
                if crate::desktop_slide::active() {
                    unsafe {
                        SetTimer(self.hwnd, TIMER_BACKDROP_RECHECK, 180, None);
                    }
                    return None;
                }
                if let Some(b) = self.backdrop.as_mut().filter(|_| self.cfg.live_glass) {
                    if self.hidden || b.region() == Default::default() {
                        return None;
                    }
                    let mut redraw = b.update(b.region());
                    if let Some(until) = self.bd_seed_until.take().filter(|_| !redraw) {
                        // An intervening window event may have brought the recheck forward.
                        let remaining = until.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            redraw = true;
                        } else {
                            self.bd_seed_until = Some(until);
                            unsafe {
                                SetTimer(self.hwnd, TIMER_BACKDROP_RECHECK, remaining.as_millis().max(1) as u32, None);
                            }
                        }
                    }
                    if redraw {
                        self.backdrop_gen += 1;
                        self.wake();
                    }
                }
            }
            DockEv::BackdropTick => {
                if self.bd_timer {
                    self.bd_timer = false;
                    self.backdrop_tick();
                }
            }
            DockEv::BackdropReady => {
                if let Some(b) = self.backdrop.as_mut().filter(|_| self.cfg.live_glass) {
                    if b.take() && !self.hidden {
                        self.backdrop_gen += 1;
                        self.wake();
                    }
                }
            }
            DockEv::Flash(h) => self.wants_attention(HWND(h as *mut _)),
            // Windows sends a burst while monitors come and go: settle first
            DockEv::DisplayChanged => unsafe {
                SetTimer(self.hwnd, TIMER_DISPLAY, 400, None);
            },
            DockEv::DisplaySettled => {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_DISPLAY);
                }
                // 两种预览都使用旧的物理锚点。由主 Dock 各关闭一次，再重建显示器布局。
                previews_hide();
                // The owner refreshes every monitor once after topology reconciliation.
            }
            DockEv::AppBar(ABN_POSCHANGED) => {
                if !self.cfg.auto_hide {
                    self.reserve();
                }
            }
            DockEv::AppBar(ABN_FULLSCREENAPP) => return Some(Act::Fullscreen),
            DockEv::AppBar(_) => {}
        }
        None
    }
}
