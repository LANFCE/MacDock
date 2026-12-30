//! 每帧推进动画与悬停状态，按需提交图像。
use super::*;

impl Dock {
    // -------------------------------------------------------------- frame

    pub(crate) fn frame(&mut self) {
        self.frame_at(self.cursor())
    }

    pub(super) fn frame_at(&mut self, point: (f64, f64)) {
        self.frame_with_capture(point, gfx::capture_screen);
    }

    pub(super) fn frame_with_capture(&mut self, (mx, my): (f64, f64), capture: EdgeCapture) {
        if self.hidden {
            self.awake = false;
            return;
        }
        if self.pressed.is_some() {
            self.track_drag();
        }
        let t = self.clock.elapsed().as_secs_f64();
        let elapsed = (t - self.last_t).max(0.);
        let dt = elapsed.min(0.05);
        // Don't interpolate a sweep across a compositor stall.
        if elapsed > 0.1 {
            self.sweep_from = None;
            self.last_cross = None;
            self.glint_velocity = 0.;
        }
        self.last_t = t;
        let now = Instant::now();

        let (b, gap, plate_h, mag) =
            (self.b(), self.gap(), self.plate_h(), self.profile.zoom.unwrap_or(self.cfg.magnify));
        let edge = self.edge();
        let side = edge.vertical();
        let span = if side { self.win_h } else { self.win_w };
        let pointer = self.along(mx, my);
        self.control_hover = self.control_at((mx, my));
        let pointer_panel =
            self.controls().filter(|_| self.hide < 0.1 && !self.hidden && !self.dragging).and_then(|l| {
                let (dx, dy) = self.slide_offset();
                l.light_at(mx - dx, my - dy)
            });
        self.panels.point(pointer_panel);
        let (sx, sy) = self.slide_offset();
        self.panels.proximity(
            self.controls().filter(|_| !self.cfg.reduce_motion && self.hide < 0.1 && !self.hidden && !self.dragging),
            mx - sx,
            my - sy,
        );
        self.panels.inside = self.hide < 0.1
            && !self.hidden
            && !self.dragging
            && self.controls().is_some_and(|l| l.over_song(mx - sx, my - sy));
        let plate_bottom = self.win_h - self.bottom_gap();
        let plate_top = plate_bottom - plate_h;
        let tallest = self.items.iter().map(|i| i.size).fold(b, f64::max);
        let (px0, _, pw0, _) = self.plate_box();
        let mut hovering = self.hide < 0.5
            && pointer >= self.plate_left
            && pointer <= self.plate_left + self.plate_w
            && match edge {
                DockEdge::Bottom => my >= plate_bottom - icon_pad(edge) - tallest - 6.0 && my <= self.win_h + 2.0,
                DockEdge::Left => mx >= px0 - 6.0 && mx <= px0 + pw0 + tallest + 6.0,
                DockEdge::Right => mx >= px0 - tallest - 6.0 && mx <= px0 + pw0 + 6.0,
            };
        if self.dragging {
            hovering = match edge {
                DockEdge::Bottom => my >= plate_top - 70.0,
                DockEdge::Left => mx <= px0 + pw0 + 70.0,
                DockEdge::Right => mx >= px0 - 70.0,
            };
        }

        let cross = match edge {
            DockEdge::Bottom => my,
            DockEdge::Left => -mx,
            DockEdge::Right => mx,
        };
        let toward = (cross - self.last_cross.replace(cross).unwrap_or(cross)) / dt.max(0.004);
        let boost = if self.hide > 0. && !self.fullscreen { (toward / 900.).clamp(0., 1.) } else { 0. };
        let kh = self.cfg.ease(elapsed.min(1.), 13.0 + 8. * boost, self.cfg.hide_speed);
        // up over a full-screen app, the dock slides away again like an auto-hiding one, whatever the setting
        let slides = self.slides_away() || self.fullscreen;
        let was_retracted = self.hide >= 1.0 && slides && !self.fullscreen;
        let mut show = true;
        if slides {
            let near = hovering
                || self.panels.inside
                || self.control_hover.is_some()
                || self.control_press.is_some()
                || self.dragging
                || self.pressed.is_some()
                || self.at_bottom_edge()
                || previews_open();
            if near {
                self.last_near = now;
            }
            // linger a moment after the pointer leaves, like macOS
            show = (now < self.peek_until && !self.fullscreen)
                || near
                || now_secs(now, self.last_near) < self.cfg.hide_delay_ms / 1000.0;
            self.hide = approach(self.hide, if show { 0.0 } else { 1.0 }, kh);
        } else {
            self.hide = approach(self.hide, 0.0, kh);
        }

        // magnification targets come from the resting layout so they don't feed back on themselves
        let rest_w = self.width(|_| 1.0) + self.along_pad() * 2.0;
        let mut x = (span - rest_w) / 2.0 + self.along_pad();
        let r = (b + gap) * 3.;
        let mut shift = 0.0;
        let kp = self.cfg.ease(dt, 9.0, 1.0);
        let presence_step = (dt, 32., if self.cfg.reduce_motion { 0. } else { (-dt * 32.).exp() });
        let lit = hovering && !self.cfg.reduce_motion && !self.dragging;
        let light_goal = if lit { 1. } else { 0. };
        if self.cfg.reduce_motion {
            self.glint_power = 0.;
        }
        self.glint_power = approach(self.glint_power, light_goal, 1. - (-dt * if lit { 34. } else { 14. }).exp());
        let previous = self.sweep_from.take();
        let prev = previous.unwrap_or(pointer);
        let continuous = lit && previous.is_some() && (pointer - prev).abs() < r;
        let speed = self.cfg.magnify_speed.clamp(0.1, 3.);
        if lit {
            self.sweep_from = Some(pointer);
            if continuous {
                let x = self.glint.unwrap_or(prev);
                self.glint = Some(track_center(x, &mut self.glint_velocity, prev, pointer, dt, 86. * speed.sqrt()));
            } else {
                self.glint_velocity = 0.;
                self.glint = Some(pointer);
            }
        } else if self.glint_power == 0. {
            self.glint = None;
            self.glint_velocity = 0.;
        }
        self.tracking_time = if continuous { (self.tracking_time + dt * speed).min(0.14) } else { 0. };
        let fraction = self.tracking_time / 0.14;
        let sync = fraction * fraction * (3. - 2. * fraction);
        let focus = self.glint.unwrap_or(pointer);
        let sweep = if continuous { prev - pointer } else { 0. };
        // Avoid text rasterization and rapidly switching labels during a pass.
        // Hit testing and clicks still use the actual cursor.
        self.label_hold = if !lit {
            0.
        } else if self.glint_velocity.abs() > b * 5.5 {
            0.055
        } else {
            (self.label_hold - dt).max(0.)
        };
        let omega = if hovering { 58.0 } else { 34.0 } * speed;
        let step = (dt, omega, if self.cfg.reduce_motion { 0. } else { (-dt * omega).exp() });
        let steps = if sweep == 0. { 1 } else { (dt * 240.).ceil().clamp(1., 12.) as usize };
        let sub = dt / steps as f64;
        let substep = if steps == 1 { step } else { (sub, omega, (-omega * sub).exp()) };
        let mut settled = sweep == 0.
            && !self.dragging
            && self.pressed.is_none()
            && self.glint_power == light_goal
            && (!lit || self.glint == Some(pointer));
        let fg = unsafe { GetForegroundWindow() };
        let fg_root = unsafe { GetAncestor(fg, GA_ROOTOWNER) };
        for it in &mut self.items {
            if it.sep_before {
                x += gap + 1.0;
            }
            let center = x + b * it.wide * it.presence / 2.0;
            x += (b * it.wide + gap) * it.presence;
            let mut target = 1.0;
            if hovering && it.wide <= 1.0 {
                target += (mag - 1.) * wave(pointer - center, r);
            }
            // Split expansion around the pointer. Near the first and last
            // icon there are fewer neighbours to balance the extra width.
            shift += focus_offset(center - pointer, b, b + gap, target, it.presence);
            let scale = if it.wide <= 1. && sync >= 1. {
                it.scale_velocity = 0.;
                1. + (mag - 1.) * wave(focus - center, r)
            } else {
                let entering = if sweep != 0. && it.wide <= 1. {
                    follow_wave(it.scale, &mut it.scale_velocity, pointer - center, sweep, r, mag - 1., steps, substep)
                } else {
                    glide(it.scale, target, &mut it.scale_velocity, step)
                };
                if sync > 0. && it.wide <= 1. {
                    entering + (1. + (mag - 1.) * wave(focus - center, r) - entering) * sync
                } else {
                    entering
                }
            };
            it.scale = scale.clamp(1., mag.max(1.));
            it.presence =
                glide(it.presence, if it.leaving { 0. } else { 1. }, &mut it.presence_velocity, presence_step)
                    .clamp(0., 1.);
            if it.attention || it.attention_pending {
                // stop once the user goes to the app (or its windows are gone), or after a few bounces like macOS
                // does for a request, unless set to keep going until the app is opened (#32)
                let timed_out =
                    !self.cfg.attention_repeat && it.attention_started.elapsed().as_secs_f64() > ATTENTION_CYCLE * 5.0;
                // a dialog of the app in front counts as the app (it is left out of `wins`)
                if it.wins.is_empty() || it.wins.iter().any(|w| w.hwnd == fg || w.hwnd == fg_root) {
                    it.acknowledge();
                } else if timed_out || self.cfg.reduce_motion {
                    it.attention = false;
                }
            }
            if it.scale != target
                || (it.presence != if it.leaving { 0. } else { 1. })
                || (it.launching && self.cfg.launch_bounce)
                || it.attention
                || it.bounce_t > 0.0
            {
                settled = false;
            }
        }
        self.items.retain(|i| !(i.leaving && i.presence < 0.02));

        let content_w = self.width(|i| i.scale);
        let base_width = content_w + self.along_pad() * 2.;
        let insert = self.pin_drag && hovering && !self.item_at(pointer).is_some_and(|i| self.items[i].trash);
        let slot = if insert { self.pin_slot(pointer) } else { 0 };
        let wanted = if insert { (b + gap).min((span - base_width - 6.).max(0.)) } else { 0. };
        self.pin_space = if self.cfg.reduce_motion {
            wanted
        } else {
            glide(self.pin_space, wanted, &mut self.pin_velocity, presence_step).max(0.)
        };
        settled &= self.pin_space == wanted;
        self.plate_w = base_width + self.pin_space;
        let margin = (span - self.plate_w) / 2.0;
        let room = margin.max(0.0).min(b * 0.65);
        let goal = shift.clamp(-room, room);
        self.focus_shift = glide(self.focus_shift, goal, &mut self.focus_velocity, step).clamp(-room, room);
        settled &= self.focus_shift == goal;
        self.plate_left = margin + self.focus_shift;
        // A temporary change in magnification must not drop the player subscription.
        let wants_music = self.cfg.music_controls && !self.edge().vertical() && !self.fullscreen && self.win_w >= 360.;
        self.panels.sync(self.hwnd, wants_music);
        let animate_music = !self.cfg.reduce_motion
            && !self.hidden
            && self.hide < 0.1
            && self.controls().is_some_and(|l| l.wave_visible())
            && self.panels.media.as_ref().is_some_and(|s| s.playing);
        self.music_clock(animate_music);
        let beat = if animate_music { (t * 16.) as u64 } else { 0 };
        self.panels.beat = beat;
        settled &= !self.panels.resize(self.cfg.right_actions, dt as f32, self.cfg.reduce_motion);
        settled &= !self.panels.advance(dt as f32, self.control_hover, self.control_press, self.cfg.reduce_motion);

        // place icons left to right
        let dots_on = self.cfg.window_dots;
        self.hovered = None;
        self.seps.clear();
        let mut x = self.plate_left + self.along_pad() + self.pin_space * 0.5;
        let mut passed = 0;
        let mut marker = false;
        for (idx, it) in self.items.iter_mut().enumerate() {
            if it.sep_before {
                self.seps.push(x + 0.5);
                x += gap + 1.0;
            }
            let size = b * it.scale * it.presence;
            it.slot_x = x;
            let after = passed >= slot;
            if insert && after && !marker {
                self.seps.push(x - gap * 0.5);
                marker = true;
            }
            if it.pinned() && !it.leaving {
                passed += 1;
            }
            let delta = if insert {
                if after {
                    self.pin_space * 0.5
                } else {
                    -self.pin_space * 0.5
                }
            } else {
                0.
            };
            let target_x = x + delta;
            if insert {
                it.displaced = true;
            }
            if it.displaced {
                it.x = if self.cfg.reduce_motion {
                    it.shift_velocity = 0.;
                    target_x
                } else {
                    spring_slot(it.x, target_x, &mut it.shift_velocity, dt)
                };
                it.displaced = it.x != target_x || it.shift_velocity.abs() >= 1.;
                settled &= !it.displaced;
            } else {
                it.x = x;
            }
            it.size = size;
            if it.attention || it.attention_bounce {
                let prev = it.bounce_t % ATTENTION_CYCLE;
                it.bounce_t += dt;
                it.attention_bounce = true;
                let cur = it.bounce_t % ATTENTION_CYCLE;
                if !it.attention && cur < prev {
                    it.bounce_t = 0.0;
                    it.attention_bounce = false;
                }
            } else if (it.launching && self.cfg.launch_bounce) || it.bounce_t > 0.0 {
                let prev = it.bounce_t % LAUNCH_PERIOD;
                // Once the window appears finish the current arc, without another hop.
                it.bounce_t += dt * if it.launching || it.folder { 1. } else { 1.45 };
                let cur = it.bounce_t % LAUNCH_PERIOD;
                if !it.launching && cur < prev {
                    it.bounce_t = 0.0;
                }
            }
            let want = if it.running() { 1.0 } else { 0.0 };
            it.dot = approach(it.dot, want, kp);
            if it.dot != want {
                settled = false;
            }
            let dots = if dots_on { it.wins.len().clamp(1, MAX_DOTS) as f64 } else { 1.0 };
            it.dots = approach(it.dots, dots, kp);
            if it.dots != dots {
                settled = false;
            }
            if hovering && !self.dragging && pointer >= x - gap / 2.0 && pointer < x + size * it.wide + gap / 2.0 {
                self.hovered = Some(idx);
            }
            x += (b * it.scale * it.wide + gap) * it.presence;
        }

        if self.drag_files {
            // where dropped files can go, in screen px (magnified icons rise above the plate)
            use crate::dropfiles::Zone;
            let (d, wx, wy) = (self.dpi, self.win_x(), self.win_y());
            let (ox, oy) = self.slide_offset();
            let (px, py, pw, ph) = self.plate_box();
            let edge = self.edge();
            let outer = match edge {
                DockEdge::Bottom => py + ph,
                DockEdge::Left => px,
                DockEdge::Right => px + pw,
            };
            let win_h = self.win_h;
            let mut zones: Vec<_> = self
                .items
                .iter()
                .filter(|it| {
                    !it.leaving
                        && !it.stack
                        && !it.folder
                        && (it.trash || it.launch.is_some() || it.exe.is_some() || it.aumid.is_some())
                })
                .map(|it| {
                    let g = gap / 2.0;
                    let cross = crate::config::icon_cross(edge, outer, icon_pad(edge), it.size, 0.0);
                    let (ix, iy) = match edge {
                        DockEdge::Bottom => (it.x, cross),
                        DockEdge::Left | DockEdge::Right => (cross, it.x),
                    };
                    let (l, t, r, btm) = match edge {
                        DockEdge::Bottom => (it.x - g, iy - 8.0, it.x + it.size + g, win_h),
                        DockEdge::Left => (px, it.x - g, ix + it.size + 8.0, it.x + it.size + g),
                        DockEdge::Right => (ix - 8.0, it.x - g, px + pw, it.x + it.size + g),
                    };
                    (
                        ((wx + l + ox) * d).round() as i32,
                        ((wy + t + oy) * d).round() as i32,
                        ((wx + r + ox) * d).round() as i32,
                        ((wy + btm + oy) * d).round() as i32,
                        if it.trash { Zone::Trash } else { Zone::Open },
                    )
                })
                .collect();
            if self.pin_drag {
                zones.push((
                    ((wx + px + ox) * d).round() as i32,
                    ((wy + py + oy) * d).round() as i32,
                    ((wx + px + pw + ox) * d).round() as i32,
                    ((wy + py + ph + oy) * d).round() as i32,
                    Zone::Pin,
                ));
                for z in &mut zones {
                    if z.4 == Zone::Open {
                        z.4 = Zone::Pin;
                    }
                }
            }
            crate::dropfiles::set_zones(self.hwnd, zones);
        }

        if self.cfg.attention_repeat && self.items.iter().any(|i| i.attention) {
            self.peek(ATTENTION_CYCLE); // an auto-hidden dock stays up while an app waits, not bouncing out of sight
        }
        if self.drag_files {
            if !self.pin_drag {
                self.spring_tick();
            } // no fan while files are held: they could not be dropped on it
        } else {
            self.spring = None;
            self.fan_tick(plate_bottom);
        }
        self.snow.weather(
            crate::snow::active(&self.cfg) && !side,
            !side && !self.cfg.reduce_motion && self.cfg.precipitation == "weather",
            now,
        );
        if crate::snow::active(&self.cfg) && !side {
            let p = crate::dock_snow::Plate {
                left: self.plate_left as f32,
                top: plate_top as f32,
                width: self.plate_w as f32,
                radius: plate_radius(edge) as f32,
            };
            let near = mx >= self.plate_left - 24.0
                && mx <= self.plate_left + self.plate_w + 24.0
                && my >= plate_top - 40.0
                && my <= self.win_h + 2.0;
            if near && self.hide < 0.5 && !self.dragging && self.pressed.is_none() {
                self.snow.brush(mx as f32, my as f32, p);
            } else {
                self.snow.pointer_left();
            }
            self.snow.step(dt as f32, self.win_h as f32, now);
            if self.snow.falling() {
                settled = false;
            }
        }
        // growing back runs on a slow timer, so the dock can sleep in between
        let grow = self.snow.melting || (crate::snow::active(&self.cfg) && !side && self.snow.growing());
        if grow != self.snow.timer {
            self.snow.timer = grow;
            unsafe {
                if grow {
                    SetTimer(self.hwnd, TIMER_SNOW, crate::dock_snow::GROW_MS, None);
                } else {
                    let _ = KillTimer(self.hwnd, TIMER_SNOW);
                }
            }
        }
        let want =
            if !self.pin_drag && self.hovered.is_some() && self.label_hold == 0. && !self.menu_up && !previews_open() {
                1.0
            } else {
                0.0
            };
        self.label_alpha = approach(self.label_alpha, want, 1.0 - (-dt * 22.0).exp());
        if self.label_alpha != want {
            settled = false;
        }

        // Auto-hide and hide-on-maximize leave the HWND alive for edge input.
        // Keep every frame through the slide, then retire the live capture once.
        if self.hide >= 1.0 {
            if let Some(b) = &mut self.backdrop {
                b.clear();
            }
        }
        self.render(plate_top, plate_bottom, (was_retracted && self.hide < 1.0).then_some(capture));

        // slid all the way out under a full-screen app: the window goes too, so nothing of ours is left over it
        if self.fullscreen && !show && self.hide >= 1.0 {
            self.conceal();
            return;
        }
        // nothing moving and the pointer is away: stop ticking until something wakes us
        // Normal auto-hide can wait on TIMER_EDGE. A fullscreen reveal must
        // keep ticking until it retracts, even with a long custom delay.
        let hide_target = if show { 0.0 } else { 1.0 };
        if settled && !self.fullscreen && self.hide == hide_target && !hovering && self.items.iter().all(|i| !i.leaving)
        {
            self.awake = false; // sleep in GetMessage until the pointer, a timer or a launch wakes us
                                // No live window below this dock: the compositor already owns the
                                // result. Discard full-width planes, keeping the small optical layer.
            if !self.panels.beat_timer
                && (!self.cfg.live_glass || !self.backdrop.as_ref().is_some_and(|b| b.has_pixels()))
            {
                self.surface = None;
                self.over = None;
                self.behind = None;
                self.wall_strip = None;
            }
        }
    }

    /// Spring loading, as the Windows taskbar and macOS do: files held over a running app's icon for a moment
    /// bring its front window up (out of the icon if minimized), so they can be dropped into it. Raised, not
    /// activated: the drag's source keeps the focus until the drop. Once per stay on the icon.
    fn spring_tick(&mut self) {
        let cand = self.hovered.filter(|&i| !self.items[i].leaving && !self.items[i].wins.is_empty());
        let Some(i) = cand else {
            self.spring = None;
            return;
        };
        let key = self.items[i].key.clone();
        match &mut self.spring {
            Some((k, since, done)) if *k == key => {
                if *done || since.elapsed().as_secs_f64() < SPRING_DWELL {
                    return;
                }
                *done = true;
            }
            _ => {
                self.spring = Some((key, Instant::now(), false));
                return;
            }
        }
        // the app's windows are in z-order: the first one on screen, else the last one used
        let wins = &self.items[i].wins;
        let h = wins.iter().find(|w| unsafe { !IsIconic(w.hwnd).as_bool() }).unwrap_or(&wins[0]).hwnd;
        shell::bring_up(h); // restores a minimized one too, without activating it
    }

    /// Rest on an app with two or more windows and they fan out above its icon (once per visit).
    fn fan_tick(&mut self, _plate_bottom: f64) {
        let cand = self
            .hovered
            .filter(|_| {
                self.cfg.window_fan && !self.menu_up && !self.dragging && self.pressed.is_none() && self.hide < 0.05
            })
            .filter(|&i| !self.items[i].leaving && self.items[i].wins.len() >= 2);
        let Some(i) = cand else {
            self.fan_hover = None;
            return;
        };
        let key = self.items[i].key.clone();
        match &mut self.fan_hover {
            Some((k, since, done)) if *k == key => {
                if *done || since.elapsed().as_secs_f64() < FAN_DWELL {
                    return;
                }
                *done = true;
            }
            _ => {
                self.fan_hover = Some((key, Instant::now(), false));
                return;
            }
        }
        let it = &self.items[i];
        // the picker, unless its thread is not running (then the fan, rather than nothing)
        let picker = self.cfg.window_preview != "fan" && crate::picker::running();
        if if picker { crate::picker::open_for(&it.key) } else { crate::fan::open_for(&it.key) } {
            return;
        }
        let d = self.dpi;
        let (sx, sy, w, h) = self.icon_screen(it.x, it.size);
        let (ox, oy) = self.slide_offset();
        let anchor = windows::Win32::Foundation::RECT {
            left: ((sx + ox) * d).round() as i32,
            top: ((sy + oy) * d).round() as i32,
            right: ((sx + ox + w) * d).round() as i32,
            bottom: ((sy + oy + h) * d).round() as i32,
        };
        let mut wins: Vec<_> = it
            .wins
            .iter()
            .filter(|w| w.pid != 0 && shell::window_pid(w.hwnd) == w.pid)
            .map(|w| (w.hwnd.0 as isize, w.pid, w.title.clone()))
            .collect();
        if wins.len() < 2 {
            previews_hide();
            return;
        }
        if picker {
            // in the order the windows turned up, so each keeps its place from one look to the next
            wins.sort_by_key(|w| it.ring.iter().position(|h| *h == w.0).unwrap_or(usize::MAX));
        }
        let request = crate::fan::Request {
            key: it.key.clone(),
            wins,
            icon: it.icon.as_deref().cloned(),
            anchor,
            monitor: self.display.rect,
            scale: d as f32,
            motion: !self.cfg.reduce_motion,
            dock: self.hwnd.0 as isize,
            side: match self.edge() {
                DockEdge::Left => 1,
                DockEdge::Right => -1,
                DockEdge::Bottom => 0,
            },
        };
        if picker {
            crate::fan::hide();
            crate::picker::show(request);
        } else {
            crate::picker::hide();
            crate::fan::show(request);
        }
    }
}
