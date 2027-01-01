//! 壁纸失效和实时捕获调度。异步采集资源由 backdrop 管理。
use super::*;

impl Dock {
    /// Read the desktop again, cheaply, and rebuild the glass only if it changed.
    pub(super) fn reload_frost_if_changed(&mut self, sig: u64) -> bool {
        // Checked every 5 s. Rendering the desktop to compare costs ~40 ms per dock, so do it only when the
        // wallpaper's fingerprint moved, and every 12th check anyway (1 min) for a live wallpaper app drawing on
        // the desktop, which changes no fingerprint (#13: the glass kept an old picture for minutes).
        if sig == self.wall_sig.0 && self.wall_sig.1 < 12 {
            self.wall_sig.1 += 1;
            return false;
        }
        // just moved: look once more next time too, in case this render caught the new picture mid fade
        self.wall_sig = (sig, if sig == self.wall_sig.0 { 0 } else { 12 });
        let fh = (240.0 * self.screen_h / self.screen_w).round().max(1.0) as u32;
        let now = gfx::wallpaper_on(Some(self.display.rect), 240, fh);
        let changed = now.as_ref().map(|p| p.data()) != self.frost.as_ref().map(|p| p.data());
        if changed {
            self.load_frost();
        }
        changed
    }

    pub(crate) fn check_wallpaper(&mut self, sig: u64) {
        if !self.hidden && !self.awake && self.reload_frost_if_changed(sig) {
            tell_wallpaper_changed(self.hwnd);
        }
    }

    pub(super) fn load_frost(&mut self) {
        if self.cfg.dock_hidden {
            return;
        }
        // 240 px wide: light enough blur that the wallpaper still reads through the glass, as on macOS
        let fh = (240.0 * self.screen_h / self.screen_w).round().max(1.0) as u32;
        let frost = gfx::wallpaper_on(Some(self.display.rect), 240, fh);
        let gw = (self.screen_w * self.dpi / 2.0).round().max(1.0) as u32;
        let gh = (self.screen_h * self.dpi / 2.0).round().max(1.0) as u32;
        let Some(mut glass) = gfx::wallpaper_on(Some(self.display.rect), gw, gh) else {
            // Keep the last good pair while Explorer is restarting.
            if self.glass.is_none() && frost.is_some() {
                self.frost = frost;
                self.drawn.clear();
                self.wake();
            }
            return;
        };
        // Keep original sampling density, discard the rest of the monitor after cropping.
        let sx = (self.screen_w * self.dpi) as f32 / gw as f32;
        let sy = (self.screen_h * self.dpi) as f32 / gh as f32;
        let band = ((self.plate_h() + self.bottom_gap() + 96.).max(240.) * self.dpi / 2.).ceil() as u32;
        let (x, y, w, h) = match self.edge() {
            DockEdge::Bottom => (0, gh.saturating_sub(band), gw, gh.min(band)),
            DockEdge::Left => (0, 0, gw.min(band), gh),
            DockEdge::Right => (gw.saturating_sub(band), 0, gw.min(band), gh),
        };
        self.glass_map = (sx, sy, 0., 0.);
        if let Some(mut crop) = Pixmap::new(w, h) {
            let span = w as usize * 4;
            for (j, row) in crop.data_mut().chunks_exact_mut(span).enumerate() {
                let pos = ((j + y as usize) * gw as usize + x as usize) * 4;
                row.copy_from_slice(&glass.data()[pos..pos + span]);
            }
            glass = crop;
            self.glass_map = (sx, sy, x as f32 * sx, y as f32 * sy);
        }
        if !self.cfg.dock_ice_glass {
            gfx::blur(&mut glass, 1.0);
        }
        self.glass = Some(glass);
        self.frost = frost;
        // Allocator addresses can be reused after a wallpaper change.
        self.wall_strip = None;
        self.behind = None;
        self.glass_layer = None;
        self.backdrop_gen += 1;
        self.drawn.clear();
        self.wake();
    }

    /// Take in what changed behind the plate; repaint only when the strip under it really changed.
    pub(super) fn backdrop_tick(&mut self) {
        let (frames, layout) = std::mem::take(&mut self.bd_due);
        if layout && self.tracks_maximized() {
            self.update_maximized(self.cached_maximized());
        }
        self.bd_last = self.clock.elapsed().as_secs_f64();
        let Some(b) = self.backdrop.as_mut().filter(|_| self.cfg.live_glass) else { return };
        if frames {
            b.handled(false);
        }
        if layout {
            b.handled(true);
        }
        // Layout still tracks maximization above. A parked lens has nothing to recheck.
        if self.hidden || b.region() == Default::default() {
            return;
        }
        if layout {
            unsafe { SetTimer(self.hwnd, TIMER_BACKDROP_RECHECK, 100, None) };
        }
        // Explorer briefly uncovers unrelated windows while changing Z order.
        // Never create GPU capture sessions for these intermediate layouts.
        if crate::desktop_slide::active() && !b.has_pixels() {
            unsafe {
                SetTimer(self.hwnd, TIMER_BACKDROP_RECHECK, 180, None);
            }
            return;
        }
        let ch = b.update(b.region());
        if ch {
            self.backdrop_gen += 1;
            self.wake();
        }
    }
}
