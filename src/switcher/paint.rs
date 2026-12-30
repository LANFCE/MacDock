//! 切换器玻璃背景生成、选中标签排版与分层窗口渲染。

use super::*;

pub(super) struct Icon {
    pub(super) name: String,
    pub(super) src: String, // what the icon is loaded from: shell:AppsFolder\aumid or the exe
    pub(super) exe: Option<String>, // tried when `src` gives nothing
    pub(super) pm: Option<Pixmap>,
    pub(super) px: u32,    // the size `pm` was made at, 0 before the first load came back
    pub(super) asked: u32, // the size last asked of the loader
}

pub(super) struct IconJob {
    pub(super) key: String,
    pub(super) src: String,
    pub(super) exe: Option<String>,
    pub(super) px: u32,
}

fn paint(rgb: (u8, u8, u8), a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(rgb.2, rgb.1, rgb.0, a)); // BGRA surfaces
    p.anti_alias = true;
    p
}

/// Shadow + frosted dark glass for a panel at `pos`, `size` (`panel` inside it): what is on screen there
/// now, blurred hard, or plain dark glass without `capture` (or when the capture fails). Runs on its own
/// thread from the moment Alt+Tab is pressed (see Switcher::spawn_glass).
pub(super) fn build_glass(
    pos: (i32, i32),
    size: (u32, u32),
    s: f32,
    panel: (f32, f32, f32, f32),
    capture: bool,
) -> Option<Pixmap> {
    let (w, h) = size;
    let under = match capture.then(|| gfx::capture_screen(pos.0, pos.1, w, h)).flatten() {
        Some(mut p) => {
            gfx::blur(&mut p, 30.0 * s);
            p
        }
        None => {
            let mut p = Pixmap::new(w, h)?;
            p.fill(Color::from_rgba8(0x30, 0x30, 0x30, 0xFF));
            p
        }
    };
    let mut pm = Pixmap::new(w, h)?;
    let (x, y, pw, ph) = panel;
    let r = RADIUS * s;
    if let Some(path) = gfx::rrect(x, y + 6.0 * s, pw, ph, r) {
        if let Some((sh, ox, oy)) = gfx::shadow(&path, 18.0 * s, (0, 0, 0, 0x60)) {
            pm.draw_pixmap(ox as i32, oy as i32, sh.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
    let (g, gx, gy) = gfx::panel_glass(&under, x, y, pw, ph, r, 12. * s)?;
    pm.draw_pixmap(gx, gy, g.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    gfx::panel_sheen(&mut pm.as_mut(), x, y, pw, ph, r);
    gfx::dock_edge(&mut pm.as_mut(), Transform::identity(), (x, y, pw, ph), r, 1.);
    Some(pm)
}

/// The thread that loads icons, so a new app (or a new icon size) never holds up Alt+Tab: a shell icon can
/// take tens of ms, and one of an exe on a drive that went away much longer. Results go to LOADED.
pub(super) fn icon_loader() -> Option<mpsc::Sender<IconJob>> {
    let (tx, rx) = mpsc::channel::<IconJob>();
    if let Err(err) = std::thread::Builder::new().name("switcher-icons".into()).spawn(move || {
        let _com = crate::platform::com::sta();
        while let Ok(j) = rx.recv() {
            let pm = shell::icon(&j.src, j.px)
                .or_else(|| j.exe.as_deref().and_then(|e| shell::icon(e, j.px)))
                .map(|p| crate::tile::native(p, j.px));
            LOADED.lock().unwrap_or_else(|e| e.into_inner()).push((j.key, j.px, pm));
            let _ = post_checked(WM_SW_ICON, 0, 0);
        }
    }) {
        crate::platform::report_error("start switcher icon loader", err);
        return None;
    }
    Some(tx)
}

/// The animation clock: while ANIMATING, a thread that waits for each display frame (DwmFlush) and posts
/// WM_SW_FRAME, one at a time. The switcher thread itself never blocks on the display, so keys, the mouse
/// and its timers are seen between frames.
pub(super) fn pacer() -> Option<std::thread::Thread> {
    if STOPPING.load(Ordering::Acquire) {
        return None;
    }
    let mut slot = PACER.lock().unwrap_or_else(|e| e.into_inner());
    if STOPPING.load(Ordering::Acquire) {
        return None;
    }
    if let Some((_, thread)) = slot.as_ref() {
        return Some(thread.clone());
    }
    // 每个 pacer 线程持有独立退出标志，防止 shutdown 后立刻重启时旧线程误继续运行。
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    match std::thread::Builder::new().name("switcher-pacer".into()).spawn(move || loop {
        while !ANIMATING.load(Ordering::Relaxed) && !stop_flag.load(Ordering::Acquire) {
            std::thread::park();
        }
        if stop_flag.load(Ordering::Acquire) {
            break;
        }
        if unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(Duration::from_millis(8));
        }
        if stop_flag.load(Ordering::Acquire) {
            break;
        }
        if ANIMATING.load(Ordering::Relaxed) && !FRAME_QUEUED.swap(true, Ordering::Relaxed) {
            // 投递失败必须复位标志并停止动画，避免 pacer 空转或后续淡入卡死。
            if !post_checked(WM_SW_FRAME, 0, 0) {
                FRAME_QUEUED.store(false, Ordering::Relaxed);
                ANIMATING.store(false, Ordering::Relaxed);
            }
        }
    }) {
        Ok(handle) => {
            let thread = handle.thread().clone();
            *slot = Some((stop, thread.clone()));
            Some(thread)
        }
        Err(err) => {
            crate::platform::report_error("start switcher pacer", err);
            None
        }
    }
}

impl Switcher {
    /// The selected app's name, made once per selection (and panel width) rather than every frame. With one
    /// app the panel is barely wider than its icon, so a long name is cut to fit first: the room to place it
    /// in must come out positive, and one that is not is a panic (`min > max`, 25 Nov 2026).
    pub(super) fn ensure_label(&mut self) {
        let Some(a) = self.apps.get(self.sel) else {
            self.label = None;
            return;
        };
        if self.label.as_ref().is_some_and(|(k, w, _)| *k == a.key && *w == self.size.0) {
            return;
        }
        let (_, _, pw, _) = self.panel();
        let font = Font { face: gfx::ui_face(), px: (14.0 * self.s).round() as i32, weight: 600 };
        let (_, t) = fit_name(&a.name, font, (pw - 24.0 * self.s).max(1.0));
        self.label = Some((a.key.clone(), self.size.0, t));
    }

    /// Everything over the glass: the selection square, the icons, the selected app's name under the square.
    pub(super) fn draw(&self, pm: &mut PixmapMut, now: Instant) {
        let s = self.s;
        let cell = self.cell;
        let inset = cell * CELL_PAD / (ICON + 2.0 * CELL_PAD);
        let target = cell - 2.0 * inset;
        let sx = self.highlight_x(now);
        let sy = self.cell_origin(self.sel).1;
        if let Some(p) = gfx::rrect(
            sx + 2.0 * s,
            sy + 2.0 * s,
            cell - 4.0 * s,
            cell - 4.0 * s,
            20.0 * s * cell / ((ICON + 2.0 * CELL_PAD) * s),
        ) {
            pm.fill_path(&p, &paint((222, 238, 255), 0x45), FillRule::Winding, Transform::identity(), None);
            pm.stroke_path(
                &p,
                &paint((255, 255, 255), 105),
                &tiny_skia::Stroke { width: s, ..Default::default() },
                Transform::identity(),
                None,
            );
        }
        for (i, a) in self.apps.iter().enumerate().skip(self.first).take(self.vis) {
            let (cx, cy) = self.cell_origin(i);
            match self.icons.get(&a.icon).and_then(|ic| ic.pm.as_ref()) {
                Some(ic) => {
                    let proximity = (1. - ((cx - sx) / cell).abs()).max(0.);
                    let k = target * (0.94 + 0.12 * proximity) / ic.width().max(ic.height()) as f32;
                    let (iw, ih) = (ic.width() as f32 * k, ic.height() as f32 * k);
                    let (x, y) = (cx + (cell - iw) / 2.0, cy + (cell - ih) / 2.0);
                    if (k - 1.0).abs() < 0.02 {
                        // made at this size: pixel for pixel, sharper and cheaper than a resample
                        pm.draw_pixmap(
                            x.round() as i32,
                            y.round() as i32,
                            ic.as_ref(),
                            &PixmapPaint::default(),
                            Transform::identity(),
                            None,
                        );
                    } else {
                        let t = Transform::from_row(k, 0.0, 0.0, k, x, y);
                        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
                        pm.draw_pixmap(0, 0, ic.as_ref(), &paint, t, None);
                    }
                }
                None => {
                    // still loading, or the app has no icon: a faint tile keeps its place
                    if let Some(p) = gfx::rrect(cx + inset, cy + inset, target, target, target * 0.225) {
                        pm.fill_path(&p, &paint((255, 255, 255), 0x18), FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
        }
        if let Some((_, _, Some(t))) = &self.label {
            let (px, _, pw, _) = self.panel();
            let x = layout::name_x(sx + cell / 2.0, t.width() as f32, px, pw, s);
            let y = sy + cell + (NAME_H * s - t.height() as f32) / 2.0;
            pm.draw_pixmap(
                x.round() as i32,
                y.round() as i32,
                t.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
    }

    /// One frame straight into the window's surface: the glass copied in, the rest drawn over it.
    pub(super) fn render(&mut self) {
        if !self.shown {
            return;
        }
        let Some(glass) = self.glass.as_ref() else { return };
        if (glass.width(), glass.height()) != self.size {
            return; // built for another layout; show() and quit_selected() rebuild it with the layout
        }
        if self.surface.as_ref().is_none_or(|sf| (sf.w, sf.h) != self.size) {
            self.surface = Surface::new(self.size.0, self.size.1);
        }
        let Some(mut sf) = self.surface.take() else { return };
        sf.bytes().copy_from_slice(glass.data());
        self.ensure_label();
        let now = Instant::now();
        self.draw(&mut sf.pixmap(), now);
        sf.present_alpha(self.hwnd, self.pos.0, self.pos.1, self.alpha(now));
        self.surface = Some(sf);
        if self.animating(now) {
            if !ANIMATING.swap(true, Ordering::Relaxed) {
                if let Some(thread) = pacer() {
                    thread.unpark();
                } else {
                    ANIMATING.store(false, Ordering::Relaxed);
                }
            }
        } else {
            ANIMATING.store(false, Ordering::Relaxed);
        }
    }

    /// Start building the glass for the current layout on a thread of its own: by the time the panel shows
    /// (SHOW_DELAY_MS later) it is ready, instead of the capture and blur (~40 ms) coming after the delay.
    pub(super) fn spawn_glass(&mut self) {
        let (pos, size, s, panel) = (self.pos, self.size, self.s, self.panel());
        let (tx, rx) = mpsc::channel();
        self.glass = None;
        self.glass_job = match std::thread::Builder::new().name("switcher-glass".into()).spawn(move || {
            let _ = tx.send(build_glass(pos, size, s, panel, true));
        }) {
            Ok(_) => Some(rx),
            Err(err) => {
                crate::platform::report_error("start switcher glass builder", err);
                None
            }
        };
    }

    pub(super) fn show(&mut self, fade: bool) {
        if self.shown || self.apps.is_empty() {
            return;
        }
        if self.glass.as_ref().is_none_or(|g| (g.width(), g.height()) != self.size) {
            self.glass = match self.glass_job.take() {
                Some(rx) => rx.recv_timeout(GLASS_WAIT).ok().flatten(),
                None => build_glass(self.pos, self.size, self.s, self.panel(), true),
            };
        }
        if self.glass.as_ref().is_none_or(|g| (g.width(), g.height()) != self.size) {
            self.glass = build_glass(self.pos, self.size, self.s, self.panel(), false);
        }
        self.shown = true;
        self.shown_at = (fade && crate::flyout::motion()).then(Instant::now);
        self.slide = None;
        self.render();
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}
