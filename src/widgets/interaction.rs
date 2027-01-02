//! 卡片命中、点击分派、拖动与位置写回。窗口消息和捕获入口由 window 处理。
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::layout::{magnet, snap_rect};
use super::{widget_data, Hit, Widgets, EDITING, RAISED, REDUCED, SNAP};
use crate::platform::capture::{owns_capture, release_if_owned};

impl Widgets {
    pub(super) fn minus(&self, x: f32, y: f32) -> bool {
        let u = self.u();
        EDITING.with(|e| e.get())
            && self.rects.first().is_some_and(|r| (x - r.0 - 10. * u).hypot(y - r.1 - 10. * u) <= 11. * u)
    }

    pub(super) fn tile_at(&self, px: f32, py: f32) -> Option<usize> {
        if self.minus(px, py) {
            return Some(0);
        }
        self.rects.iter().position(|&(x, y, w, h)| px >= x && px < x + w && py >= y && py < y + h)
    }

    fn spot_at(&self, px: f32, py: f32) -> Option<(usize, Hit)> {
        self.spots
            .iter()
            .find(|s| px >= s.r.0 && px < s.r.0 + s.r.2 && py >= s.r.1 && py < s.r.1 + s.r.3)
            .map(|s| (s.tile, s.hit))
    }

    /// A click (not a drag) at a client point.
    pub(super) fn click(&mut self, px: f32, py: f32) {
        if let Some((_, hit)) = self.spot_at(px, py) {
            match hit {
                Hit::Task(n, version) => {
                    widget_data::toggle_task(n, version);
                    self.render();
                }
                Hit::Media(b) => widget_data::media_cmd(b),
                Hit::Queue => {
                    let (_, global_lc, _) = super::current_appearance();
                    let hi = self
                        .cfg
                        .tiles
                        .first()
                        .filter(|t| t.accent != 0)
                        .map_or(global_lc, |t| Widgets::shade(t.color(), 0.36));
                    let (media, _) = widget_data::media(true);
                    let eff_op = super::effective_glass_opacity(self.cfg.glass_opacity);
                    super::queue_panel::toggle(self.card(), self.u(), &self.cfg.glass, eff_op, hi, media.as_ref());
                    self.render();
                }
            }
            return;
        }
        let Some(i) = self.tile_at(px, py) else { return };
        let tile = &self.cfg.tiles[i];
        match tile.kind.as_str() {
            "clock" | "digital_clock" => crate::shell::launch("ms-clock:"),
            "date" | "month" => crate::shell::launch("outlookcal:"),
            "battery" => crate::shell::launch("ms-settings:batterysaver"),
            "system" => crate::shell::launch("taskmgr.exe"),
            "storage" => crate::shell::launch("shell:MyComputerFolder"),
            "traffic" => crate::shell::launch("ms-settings:network-status"),
            "notes" => crate::notes::open(),
            "tasks" => widget_data::edit_file(&widget_data::tasks_path(), widget_data::tasks_header()),
            "stocks" => crate::push(crate::Ev::Settings(crate::fly_settings::Change::EditWidgets(self.index))),
            "weather" if !tile.text.trim().is_empty() => crate::shell::launch("bingweather:"),
            "weather" | "countdown" => {
                crate::push(crate::Ev::Settings(crate::fly_settings::Change::EditWidgets(self.index)))
            }
            _ => {}
        }
    }

    /// Follow the cursor once it has moved past a 4 px click slop (a click with a shaky hand stays a click).
    pub(super) fn drag_to_cursor(&mut self) {
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() {
            return;
        }
        let (dx, dy) = (p.x - self.drag_start.0, p.y - self.drag_start.1);
        if !self.drag_moved && dx.abs() <= 4 && dy.abs() <= 4 {
            return;
        }
        self.drag_moved = true;
        self.pos = (self.initial_pos.0 + dx, self.initial_pos.1 + dy);
        let free = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x12) < 0 };
        let (sx, sy) = if free { (0, 0) } else { SNAP.with(|n| snap_rect(self.card(), &n.borrow(), self.u())) };
        let radius = (9. * self.u()).round() as i32;
        let drop = !self.dragging || REDUCED.with(|v| v.get());
        self.pos.0 += magnet(sx, radius, drop);
        self.pos.1 += magnet(sy, radius, drop);
        if !free {
            let r = self.card();
            let (work, _) = crate::display::work_at(p);
            let pad = (12. * self.u()).round() as i32;
            let near = |a: i32, b: i32| [a, b].into_iter().find(|d| d.abs() <= pad).map_or(0, |d| magnet(d, pad, drop));
            if sx == 0 {
                self.pos.0 += near(work.left + pad - r.left, work.right - pad - r.right);
            }
            if sy == 0 {
                self.pos.1 += near(work.top + pad - r.top, work.bottom - pad - r.bottom);
            }
        }
        unsafe {
            let after = if RAISED.with(|r| r.get()) { HWND_TOPMOST } else { HWND_BOTTOM };
            let _ = SetWindowPos(self.hwnd, after, self.pos.0, self.pos.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        }
        // SetWindowPos reuses the already composited surface.
    }

    /// End a press: None if none was in progress, else whether it was a drag (then placed and saved).
    pub(super) fn end_drag(&mut self) -> Option<bool> {
        if !self.dragging {
            return None;
        }
        self.dragging = false;
        // 正常松手取最终位置。已转交捕获时保留最后一次拖动位置，切勿释放新控件的捕获。
        if owns_capture(self.hwnd) {
            self.drag_to_cursor();
            release_if_owned(self.hwnd);
        }
        let moved = std::mem::take(&mut self.drag_moved);
        if moved {
            self.snap_or_save_drag();
        } else if self.glass.is_none() {
            // A wallpaper change during a stationary press also needs a redraw.
            self.render();
        }
        Some(moved)
    }

    pub(super) fn snap_or_save_drag(&mut self) {
        let prev_position = self.cfg.position.clone();
        let prev_offset = self.cfg.offset;
        self.cfg.position = "custom".into();
        self.cfg.offset = Some(self.pos);
        self.place();
        self.cfg.offset = Some(self.pos);
        let expected_kind = self.cfg.tiles[0].kind.clone();
        let expected_origin = self.cfg.tiles[0].origin;
        if crate::widget_cfg::save_drag_position(self.index, &expected_kind, expected_origin, self.pos) {
            self.cfg.tiles[0].origin = Some(self.pos);
            // 换卡从 deck 重载，同组所有卡片都要使用刚提交的磁盘位置。
            for (_, card) in &mut self.deck {
                card.origin = Some(self.pos);
            }
        } else {
            // 写盘被冲突或锁拒绝时回滚内存与窗口位置，避免 UI 与磁盘分裂。
            self.cfg.position = prev_position;
            self.cfg.offset = prev_offset;
            self.place();
        }
        self.render();
    }
}
