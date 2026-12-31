//! 跟踪按下、拖动、释放与命中。松开时按同一布局核对触点。
use super::*;

impl Dock {
    // -------------------------------------------------------------- input

    pub(super) fn cursor(&self) -> (f64, f64) {
        let read = || {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            p
        };
        #[cfg(test)]
        let p = self.test_cursor.unwrap_or_else(read);
        #[cfg(not(test))]
        let p = read();
        (p.x as f64 / self.dpi - self.win_x(), p.y as f64 / self.dpi - self.win_y())
    }

    pub(super) fn item_at(&self, x: f64) -> Option<usize> {
        let g = self.gap() / 2.0;
        self.items.iter().position(|i| !i.leaving && x >= i.x - g && x < i.x + i.size * i.wide + g)
    }

    fn index_of(&self, key: &str) -> Option<usize> {
        self.items.iter().position(|i| i.key == key)
    }

    pub(super) fn show_status(&self) -> bool {
        self.cfg.dock_status && !self.cfg.menu_bar && !self.edge().vertical()
    }
    pub(super) fn controls(&self) -> Option<controls::Layout> {
        if self.edge().vertical() || self.fullscreen {
            return None;
        }
        let rest = (self.win_w - self.width(|_| 1.)) * 0.5 - self.along_pad();
        let zoom = self.profile.zoom.unwrap_or(self.cfg.magnify);
        // Keep both groups fixed even when an end icon is magnified.
        let reserve = self.b() * (1.13 * (zoom - 1.).max(0.) + 0.65);
        let free = (rest - reserve).min(self.plate_left).min(self.win_w - self.plate_left - self.plate_w);
        let cy = self.win_h - self.bottom_gap() - self.plate_h() * 0.5;
        let weights = self.panels.widths.unwrap_or(self.cfg.right_actions.map(|on| on as u8 as f32));
        controls::Layout::for_dock(self.win_w, cy, self.plate_h(), free, weights, self.show_status()).map(|l| {
            l.music_controls(self.cfg.music_controls)
                .expanded(self.panels.media.is_some())
                .extend(self.panels.wing())
                .lift(self.panels.lift())
        })
    }

    pub(super) fn music_clock(&mut self, active: bool) {
        if active == self.panels.beat_timer {
            return;
        }
        unsafe {
            if active {
                self.panels.beat_timer = SetTimer(self.hwnd, TIMER_MUSIC, 62, None) != 0;
            } else {
                let _ = KillTimer(self.hwnd, TIMER_MUSIC);
                self.panels.beat_timer = false;
            }
        }
    }

    pub(super) fn control_at(&self, p: (f64, f64)) -> Option<controls::Button> {
        if self.hide > 0.1 || self.hidden || self.dragging {
            return None;
        }
        let (dx, dy) = self.slide_offset();
        self.control_in(self.controls()?, p.0 - dx, p.1 - dy)
    }

    pub(super) fn control_in(&self, l: controls::Layout, x: f64, y: f64) -> Option<controls::Button> {
        if self.panels.media.as_ref().is_some_and(|m| crate::widget_data::netease(&m.source)) && l.over_heart(x, y) {
            return Some(controls::Button::Heart);
        }
        l.hit(x, y).filter(|&b| {
            let index = b as u8;
            index >= 3 || self.panels.media.as_ref().is_some_and(|m| m.can(index))
        })
    }

    #[cfg(test)]
    pub(crate) fn aim_apps(&mut self) {
        self.refresh(true);
        self.fit_window();
        self.hide = 0.;
        self.peek(3.);
        for _ in 0..24 {
            self.last_t = self.clock.elapsed().as_secs_f64() - 0.016;
            self.frame_at((-100., -100.));
        }
        let it = self.items.iter().find(|i| i.launch.as_deref() == Some(APPS_ITEM)).unwrap();
        let (x, y, w, h) = self.icon_screen(it.x, it.size);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            // 非活动桌面不能操作用户的物理鼠标。只为当前测试窗口提供屏幕位置。
            self.test_cursor = Some(POINT { x: ((x + w / 2.) * self.dpi) as i32, y: ((y + h / 2.) * self.dpi) as i32 });
        }
    }

    pub(super) fn cancel_press(&mut self) {
        if self.pressed.is_none() && self.control_press.is_none() && !self.dragging {
            return;
        }
        if let (Some(key), Some(origin)) = (self.pressed.take(), self.drag_origin.take()) {
            if let Some(i) = self.index_of(&key) {
                let pinned = self.items[i].pinned();
                // Restore only the live item, never resurrect a closed window.
                let dest = self
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, it)| it.reorderable() && it.pinned() == pinned)
                    .min_by_key(|(j, _)| j.abs_diff(origin))
                    .map_or(i, |(j, _)| j);
                for it in &mut self.items[i.min(dest)..=i.max(dest)] {
                    it.displaced = true;
                }
                let it = self.items.remove(i);
                self.items.insert(dest, it);
            }
        }
        self.control_press = None;
        self.dragging = false;
        self.drag_out = false;
        crate::platform::capture::release_if_owned(self.hwnd);
        self.wake();
    }

    pub(super) fn on_down(&mut self) {
        previews_hide();
        let p = self.cursor();
        self.press_pt = p;
        self.control_press = self.control_at(p);
        // Do not fire an invisible transport button on a fast click into the title.
        let (dx, dy) = self.slide_offset();
        if self.controls().is_some_and(|l| l.over_song(p.0 - dx, p.1 - dy)) && !self.panels.ready() {
            self.control_press = None;
            self.wake();
            return;
        }
        if self.control_press.is_some() {
            self.pressed = None;
            if !crate::platform::capture::try_capture(self.hwnd) {
                self.control_press = None;
            }
            self.wake();
            return;
        }
        self.pressed = self.item_at(self.along(p.0, p.1)).map(|i| self.items[i].key.clone());
        self.dragging = false;
        self.drag_out = false;
        if self.pressed.is_some() && !crate::platform::capture::try_capture(self.hwnd) {
            self.pressed = None;
        }
        self.wake();
    }

    /// Called every frame while an item is pressed: start a drag, follow it, reorder pinned items.
    pub(super) fn track_drag(&mut self) {
        let Some(key) = self.pressed.clone() else { return };
        let Some(from) = self.index_of(&key) else {
            self.cancel_press();
            return;
        };
        let (mx, my) = self.cursor();
        self.drag_to(&key, from, mx, my);
    }
    pub(super) fn drag_to(&mut self, key: &str, from: usize, mx: f64, my: f64) {
        if !self.dragging {
            let (dx, dy) = ((mx - self.press_pt.0).abs(), (my - self.press_pt.1).abs());
            if self.items[from].reorderable() && (dx > 8.0 || dy > 8.0) {
                self.drag_origin = Some(from);
                self.dragging = true;
            } else {
                return;
            }
        }
        self.drag_x = self.along(mx, my);
        let (px, py, pw, _) = self.plate_box();
        self.drag_out = self.items[from].pinned()
            && match self.edge() {
                DockEdge::Bottom => my < py - 60.0,
                DockEdge::Left => mx > px + pw + 60.0,
                DockEdge::Right => mx < px - 60.0,
            };
        // reorder as the dragged icon passes a neighbour's centre
        if self.drag_out {
            return;
        }
        let mut dest = from;
        for oi in 0..self.items.len() {
            let other = &self.items[oi];
            if oi == from || !other.reorderable() || other.pinned() != self.items[from].pinned() {
                continue;
            }
            let c = other.slot_x + other.size / 2.0;
            let dead_zone = (other.size * 0.075).min(4.);
            if (oi > from && self.drag_x > c + dead_zone) || (oi < from && self.drag_x < c - dead_zone) {
                if oi.abs_diff(from) > dest.abs_diff(from) {
                    dest = oi;
                }
            }
        }
        if from != dest {
            for item in &mut self.items[from.min(dest)..=from.max(dest)] {
                item.displaced = item.key != key;
            }
            let it = self.items.remove(from);
            self.items.insert(dest, it);
        }
    }

    pub(super) fn on_up(&mut self) -> Option<Act> {
        self.drag_origin = None;
        crate::platform::capture::release_if_owned(self.hwnd);
        if let Some(button) = self.control_press.take() {
            let p = self.cursor();
            if self.control_at(p) == Some(button) && (p.0 - self.press_pt.0).hypot(p.1 - self.press_pt.1) < 8. {
                if button == controls::Button::System {
                    use crate::menubar::Extra::*;
                    let layout = self.controls()?;
                    let top =
                        ((self.win_y() + self.win_h - self.bottom_gap() - self.plate_h()) * self.dpi).round() as i32;
                    let choices = [Calendar, Notifications, Tray, Wifi, Battery, ControlCenter];
                    let i = layout.segment(p.0);
                    if i != layout.segment(self.press_pt.0) {
                        return None;
                    }
                    if i == controls::MENU_SEGMENT {
                        return self.show_system_menu(Anchor::Above(((self.win_x() + p.0) * self.dpi) as i32, top));
                    }
                    let index = if layout.compact_status() {
                        let entries = [
                            "Calendar",
                            "Notification Center",
                            "Background apps",
                            "Network status",
                            "Battery",
                            "System controls",
                        ]
                        .map(Entry::item);
                        self.popup(&entries, Anchor::Above(((self.win_x() + p.0) * self.dpi) as i32, top), self.dpi)?
                    } else {
                        i
                    };
                    let center_x = ((self.win_x() + layout.segment_center(index)) * self.dpi).round() as i32;
                    self.wake();
                    return Some(Act::DockPanel { kind: choices[index], center_x, top });
                }
                self.panels.skip(button);
                button.run(self.panels.media.as_ref());
            }
            self.wake();
            return None;
        }
        let key = self.pressed.take()?;
        self.wake();
        let idx = self.index_of(&key)?;
        if self.dragging {
            self.dragging = false;
            if self.drag_out {
                self.unpin(idx);
            } else {
                let item = &mut self.items[idx];
                item.x = self.drag_x - item.size * 0.5;
                item.shift_velocity = 0.;
                item.displaced = true;
                if !item.pinned() {
                    return None;
                }
                self.cfg.pinned =
                    self.items.iter().filter(|i| i.pinned() && !i.leaving).filter_map(|i| i.launch.clone()).collect();
                self.persist();
            }
            return None;
        }
        let (mx, my) = self.cursor();
        let outside = match self.edge() {
            DockEdge::Bottom => my < 0.0 || my > self.win_h + 2.0,
            DockEdge::Left | DockEdge::Right => mx < 0.0 || mx > self.win_w + 2.0 || my < 0.0 || my > self.win_h + 2.0,
        };
        if outside || self.item_at(self.along(mx, my)) != Some(idx) {
            return None;
        }
        // Shift+click on a running app: another window of it, as on the Windows taskbar
        if shift_down() && self.items[idx].is_app() && self.items[idx].running() {
            self.open_new_window(idx);
            return None;
        }
        if self.items[idx].folder && shift_down() {
            self.downloads_menu(idx);
            return None;
        }
        self.click(idx)
    }

    /// The pointer is on this icon, or on the plate beside it (where the context menu finds it too).
    pub(super) fn hit_item(&self, i: usize, mx: f64, my: f64) -> bool {
        if self.items[i].size <= 0.5 {
            return false;
        }
        let (px, py, pw, ph) = self.plate_box();
        let (ix, iy) = self.icon_xy(self.items[i].x, self.items[i].size, 0.0);
        let on_icon = match self.edge() {
            DockEdge::Bottom => my >= iy - 4.0,
            DockEdge::Left => mx <= ix + self.items[i].size + 4.0,
            DockEdge::Right => mx >= ix - 4.0,
        };
        let on_plate = match self.edge() {
            DockEdge::Bottom => my >= py - 4.0 && my <= py + ph + 4.0,
            DockEdge::Left => mx >= px - 4.0 && mx <= px + pw + 4.0,
            DockEdge::Right => mx >= px - 4.0 && mx <= px + pw + 4.0,
        };
        on_icon || on_plate
    }

    /// The app under the pointer, on its icon or on the plate beside it (where the context menu finds it too).
    pub(super) fn app_under_pointer(&self) -> Option<usize> {
        let (mx, my) = self.cursor();
        self.item_at(self.along(mx, my))
            .filter(|&i| self.hit_item(i, mx, my))
            .filter(|&i| self.items[i].is_app() && !self.items[i].leaving)
    }

    /// Files dropped on an icon: open them with that app, or put them in the Recycle Bin on the Trash.
    pub(super) fn pin_slot(&self, x: f64) -> usize {
        self.items.iter().filter(|it| it.pinned() && !it.leaving && x >= it.slot_x + it.size * 0.5).count()
    }

    pub(super) fn drop_files(&mut self, files: &[String], x: i32, y: i32, trash: bool) {
        self.wake();
        let (mx, my) = (x as f64 / self.dpi - self.win_x(), y as f64 / self.dpi - self.win_y());
        let (ox, oy) = self.slide_offset();
        let Some(i) = self.item_at(self.along(mx - ox, my - oy)) else { return };
        let it = &mut self.items[i];
        if trash != it.trash {
            return;
        }
        if it.trash {
            crate::dropfiles::recycle(files);
            return;
        }
        if it.stack || it.batteries || it.folder || it.launch.as_deref() == Some(APPS_ITEM) {
            return;
        }
        let aumid = it.aumid.clone().or_else(|| {
            it.launch
                .as_deref()
                .filter(|l| {
                    l.len() > 17 && l.is_char_boundary(17) && l[..17].eq_ignore_ascii_case("shell:AppsFolder\\")
                })
                .map(|l| l[17..].to_string())
        });
        let target = it.exe.clone().or_else(|| it.launch.clone());
        crate::dropfiles::open_with(target.as_deref(), aumid.as_deref(), files);
        if !it.running() {
            it.launching = true;
        }
    }
}
