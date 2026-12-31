//! 侧栏绘制与提交。几何和命中由 layout 计算，预览资源由 preview 管理。
use super::{
    card, height, inset, order_previews, rect, width, Entry, Fan, Pose, Rail, Scene, BANDS, ICONS_ONLY, LIMIT,
};
use crate::gfx;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

fn submit_badges(host: HWND, overlay: HWND, area: RECT, frame: &mut gfx::Surface, badges: &mut gfx::Surface) -> bool {
    if badges.try_present(overlay, area.left, area.top, 255) {
        // SAFETY: 叠加层由本侧栏在 UI 线程创建和释放，显示时不能抢占应用焦点。
        unsafe {
            if !IsWindowVisible(overlay).as_bool() {
                let _ = ShowWindow(overlay, SW_SHOWNOACTIVATE);
            }
        }
        return true;
    }

    // 独立图层失败时先隐藏旧图标，再把本帧的徽章合到已有主图。只补交一次，失败后等下一次事件。
    unsafe {
        let _ = ShowWindow(overlay, SW_HIDE);
    }
    frame.pixmap().draw_pixmap(
        0,
        0,
        badges.pixmap().as_ref(),
        &tiny_skia::PixmapPaint::default(),
        tiny_skia::Transform::identity(),
        None,
    );
    frame.try_present(host, area.left, area.top, 255)
}

#[test]
fn failed_badge_layer_blends_only_current_icons_into_the_host() {
    let mut frame = gfx::Surface::new(2, 1).unwrap();
    frame.bytes().copy_from_slice(&[1, 2, 3, 255, 4, 5, 6, 255]);
    let mut badges = gfx::Surface::new(2, 1).unwrap();
    badges.bytes().copy_from_slice(&[20, 30, 40, 255, 0, 0, 0, 0]);
    assert!(!submit_badges(HWND::default(), HWND::default(), RECT::default(), &mut frame, &mut badges));
    assert_eq!(frame.bytes(), [20, 30, 40, 255, 4, 5, 6, 255]);
}

impl Rail {
    pub(super) fn paint(&mut self) {
        self.paint_at(Instant::now());
    }
    pub(super) fn paint_at(&mut self, now: Instant) {
        if !self.open {
            return;
        }
        use crate::overview::{label, panel};
        let base = self.base();
        self.first = base;
        let count = self.groups.len() - base;
        let live = self.prepare_previews(count, ICONS_ONLY.get());
        let _probe = self.probe.begin(live);
        let previous_page = self.page;
        if self.wide() {
            if live && !self.flat && self.scene.is_none() && option_env!("MACDOCK_PUBLIC_DWM").is_none() {
                self.scene = unsafe { Scene::new(self.host) };
                self.flat = self.scene.is_none();
            }
            let end = count.saturating_sub(1) as f32;
            self.scroll.goal = self.scroll.goal.clamp(0., end);
            self.scroll.at = self.scroll.at.clamp(0., end);
            self.page = (self.scroll.at.round() as usize).saturating_sub(2);
        }
        let max = if self.arc() { LIMIT } else { self.sidebar_capacity() };
        self.visible = count.min(max);
        self.page = self.page.min(count.saturating_sub(self.visible));
        let entries = &self.groups[base + self.page..base + self.page + self.visible];
        let ids = std::array::from_fn(|i| entries.get(i).map(|g| g[0].id));
        let arc = self.arc();
        let paging = arc && self.rows.only_paging(&ids, previous_page, self.page);
        let continuing =
            arc && self.rows.start.is_some() && self.rows.ids[LIMIT - 1].is_some() && ids[LIMIT - 1].is_some();
        // Only the arc can have more rows than compact capacity. Comparing
        // host heights would also suppress a real deletion at high DPI.
        let folded = !arc
            && self.wide()
            && self.visible == self.compact_capacity() as usize
            && self.rows.ids[self.visible].is_some()
            && self.rows.ids[..self.visible] == ids[..self.visible];
        // 收起和反向展开只改变侧栏显隐，不能把正在重排的卡片瞬间吸到终点。
        let settling = self.rows.start.is_some() && (self.rows.ids == ids || folded);
        let glide = self.wide()
            && crate::flyout::motion()
            && (continuing
                || settling
                || (!self.closing && self.reveal.v > 0.95 && (!arc || (!self.expanded && !paging))));
        if folded || (continuing && self.rows.same_order(&ids, previous_page, self.page)) {
            self.rows.reframe(ids, &mut self.lift);
        } else if arc && glide && previous_page != self.page && self.rows.ids != ids {
            // Real reorder and page change in one frame. Convert the *old*
            // positions to the new page once, keeping both Axis velocities.
            let delta = previous_page as f32 - self.page as f32;
            for offset in &mut self.rows.offset {
                *offset += delta;
            }
        }
        self.rows.update(ids, now, glide, &mut self.lift);
        let mut cards = [None; LIMIT];
        if self.rows.start.is_some() {
            self.animating = true;
        }
        // The projected clip and transform depend on the source dimensions.
        // Keep DWM resources across reorders but refresh a resized source.
        let matches = |fan: &Fan, e: &Entry| {
            !fan.retry_due(now)
                && e.id.valid()
                && (fan.plane.is_none() || fan.source == (width(e.bounds), height(e.bounds)))
        };
        if live
            && (!self.sources.iter().copied().eq(entries.iter().map(|g| g[0].id))
                || self.thumbs.iter().zip(entries).any(|(t, g)| !matches(t, &g[0])))
        {
            let mut i = self.sources.len();
            while i > 0 {
                i -= 1;
                if !self.sources[i].valid()
                    || !entries.iter().any(|g| g[0].id == self.sources[i] && matches(&self.thumbs[i], &g[0]))
                {
                    self.sources.remove(i);
                    self.thumbs.remove(i);
                }
            }
            let wide = self.wide();
            let visible = entries.iter().map(|g| &g[0]).filter(|e| e.id.valid());
            order_previews(&mut self.sources, &mut self.thumbs, visible, |e| {
                // SAFETY: 场景由当前侧栏持有。attach 在登记前后都校验来源窗口。
                self.scene
                    .as_ref()
                    .and_then(|c| unsafe { c.attach(self.host, e) })
                    .or_else(|| Fan::new(self.host, e, wide))
                    .or_else(|| e.id.valid().then(|| Fan::deferred(now)))
            });
        }
        // Keep a bounded set of recently visible icons through row swaps.
        // Do not synchronously fetch the same icon whenever a window returns.
        if self.icons.len() > LIMIT * 2 {
            self.icons.retain(|(id, _)| entries.iter().any(|g| g[0].id == *id));
        }
        let wide = self.wide();
        let side = self.px(if wide { (44. * self.unit()).clamp(36., 50.) } else { 24. });
        for g in entries {
            let id = g[0].id;
            if self.icons.iter().any(|v| v.0 == id) || !id.valid() {
                continue;
            }
            let mut icon = 0;
            if wide {
                unsafe {
                    let _ = SendMessageTimeoutW(
                        id.0,
                        WM_GETICON,
                        WPARAM(ICON_BIG as usize),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        4,
                        Some(&mut icon),
                    );
                }
                if icon == 0 {
                    icon = unsafe { GetClassLongPtrW(id.0, GCLP_HICON) };
                }
            }
            if icon == 0 {
                icon = unsafe { GetClassLongPtrW(id.0, GCLP_HICONSM) };
            }
            if icon == 0 {
                icon = unsafe { GetClassLongPtrW(id.0, GCLP_HICON) };
            }
            if icon == 0 {
                unsafe {
                    let _ = SendMessageTimeoutW(
                        id.0,
                        WM_GETICON,
                        WPARAM(ICON_SMALL2 as usize),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        4,
                        Some(&mut icon),
                    );
                }
            }
            let size = side as u32;
            let sample = if wide { (size * 4).min(192).max(size) } else { size };
            let mut pix = gfx::icon_pixmap(HICON(icon as *mut _), sample);
            if sample > size {
                pix = pix.and_then(|src| {
                    let mut out = tiny_skia::Pixmap::new(size, size)?;
                    gfx::sample_icon(&src, &mut out, 0., 0., size as f32);
                    Some(out)
                });
            }
            self.icons.push((id, pix.or_else(|| gfx::monogram(&g[0].title, size))));
        }
        let h = if self.arc() { self.arc_h() } else { self.pitch() * self.visible.max(1) as i32 };
        let w = if self.arc() {
            ((564. * self.arc_scale()).ceil() as i32).max(self.compact_width())
        } else {
            self.compact_width()
        };
        let badge_w =
            if self.arc() { (140. * self.arc_scale()) as i32 + side } else { self.px(30. * self.unit()) + side };
        // DWM composites live previews above the host. Keep application icons on
        // a small click-through owned window, destroyed when the rail folds.
        if wide && self.overlay.is_none() {
            self.overlay = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    self.host,
                    None,
                    GetModuleHandleW(None).unwrap_or_default(),
                    None,
                )
                .ok()
            };
        }
        let mut badges = self.overlay.and_then(|_| {
            self.badge_buf
                .take()
                .filter(|b| b.w == badge_w as u32 && b.h == h as u32)
                .or_else(|| gfx::Surface::new(badge_w as u32, h as u32))
        });
        let mut badge_bounds = [None; LIMIT];
        if let Some(b) = badges.as_mut() {
            b.bytes().fill(0);
        }
        let area = rect(self.screen.left + inset(self.screen), self.screen.top + (height(self.screen) - h) / 2, w, h);
        let Some(mut sf) = self
            .scratch
            .take()
            .filter(|s| s.w == w as u32 && s.h == h as u32)
            .or_else(|| gfx::Surface::new(w as u32, h as u32))
        else {
            self.collapse();
            return;
        };
        if self.arc() {
            // Leave the outside of the arc click-through while keeping the
            // approach from the left edge and the gaps between cards navigable.
            let bytes = sf.bytes();
            bytes.fill(0);
            for (y, row) in bytes.chunks_exact_mut(w as usize * 4).enumerate() {
                let v = ((y as f32 / h as f32 - 0.5) * 2.).abs();
                let right = (w as f32 * (1. - 0.53 * v * v)) as usize;
                row[..right * 4].fill(1);
            }
        } else {
            sf.bytes().fill(1);
        }
        let mut pm = sf.pixmap();
        if !wide && self.page > 0 {
            label(&mut pm, "⌃", w / 2, self.px(5.), self.px(12.), w);
        }
        if count == 0 {
            panel(&mut pm, rect(5, h / 2 - 18, w - 10, 36), 16., [25, 29, 40, 220]);
            label(
                &mut pm,
                if crate::i18n::lang() == crate::i18n::Lang::ZhCn { "暂无可调度窗口" } else { "No windows" },
                w / 2,
                h / 2,
                13,
                w - 14,
            );
        }
        for (i, g) in self.groups.iter().skip(base + self.page).take(self.visible).enumerate() {
            let e = &g[0];
            let r = self.slot(i);
            let z = self.lift[i].v;
            let active = i + self.page == 0;
            let lean = if wide { 1. - 0.58 * z } else { 1. - 0.88 * z };
            let fan = self.sources.iter().position(|&id| id == e.id);
            let projected = fan.is_some_and(|j| self.thumbs[j].plane.is_some());
            let compact_d = (self.page + i) as f32 + self.rows.offset[i] - (self.compact_count() as f32 - 1.) * 0.5;
            let dist = if self.arc() { compact_d + (self.distance(i) - compact_d) * self.spread.v } else { compact_d };
            let tilt = if projected {
                -dist.clamp(-1.6, 1.6) * (4.5 + 4. * self.spread.v) * self.arc_scale() * lean
            } else {
                0.
            };
            let depth = if projected { (0.115 + 0.045 * dist.abs().min(2.)) * lean } else { 0. };
            let row_alpha = self.card_visibility(i);
            let card = self.flight.as_ref().map_or(1., |f| f.card_alpha(e.id));
            let reveal = row_alpha * card;
            let a = |alpha: f32| (alpha * reveal) as u8;
            let scale = (width(r) as f32 / width(e.bounds) as f32).min(height(r) as f32 / height(e.bounds) as f32);
            let tw = ((width(e.bounds) as f32 * scale) as i32).max(if wide { 44 } else { BANDS as i32 });
            let th = ((height(e.bounds) as f32 * scale) as i32).max(8);
            let dest =
                rect(if wide { r.left } else { r.left + (width(r) - tw) / 2 }, r.top + (height(r) - th) / 2, tw, th);
            // The item may be expanding or sliding when it is pressed. Sample
            // the actual fitted preview, in this display's flight coordinates.
            let relative =
                rect(dest.left + area.left - self.screen.left, dest.top + area.top - self.screen.top, tw, th);
            let previous = self.painted.and_then(|at| {
                self.cards
                    .iter()
                    .flatten()
                    .find(|(id, _)| *id == e.id)
                    .map(|(_, p)| (*p, now.duration_since(at).as_secs_f32()))
            });
            cards[i] = Some((e.id, Pose::observed(relative, reveal, previous)));
            let u = self.scale;
            let rendered = fan.is_some_and(|j| {
                let preview = &mut self.thumbs[j];
                let can_fallback = preview.plane.is_some() || preview.parts.len() > 1;
                let live = if wide && tw > 16 && th > 16 {
                    let pad = (2. * u).round().min(5.) as i32;
                    rect(dest.left + pad, dest.top + pad, tw - 2 * pad, th - 2 * pad)
                } else {
                    dest
                };
                preview.submit(
                    now,
                    |t| {
                        if let Some(plane) = &mut t.plane {
                            // SAFETY: 合成图层和尺寸都来自本张卡片登记的预览。
                            unsafe { plane.place(dest, t.source, tilt, depth, reveal).is_ok() }
                        } else {
                            t.show(live, lean, a(if active || wide { 255. } else { 228. + 27. * z }))
                        }
                    },
                    || if can_fallback { Fan::new(self.host, e, true) } else { None },
                )
            });
            // 若透视图层失效，背景和徽章也在同一帧切换到平面位置。
            let (tilt, depth) =
                if projected && fan.is_some_and(|j| self.thumbs[j].plane.is_none()) { (0., 0.) } else { (tilt, depth) };
            card::Backdrop { dest, scale: u, tilt, depth, wide, active, lift: z, reveal, lean, count: g.len() }
                .paint(&mut pm);
            if !wide && g.len() > 1 {
                let badge = self.px(16.);
                let bx = dest.right + self.px(5.);
                let by = dest.top - self.px(5.);
                panel(&mut pm, rect(bx - badge / 2, by - badge / 2, badge, badge), 8. * u, [35, 46, 68, a(235.)]);
                if reveal > 0.8 {
                    label(&mut pm, &g.len().to_string(), bx, by, self.px(10.), badge);
                }
            }
            if !rendered && reveal > 0.8 && tw > self.px(24.) {
                label(
                    &mut pm,
                    &e.title,
                    dest.left + tw / 2,
                    dest.top + th / 2,
                    self.px(if wide { 12. } else { 10. }),
                    tw - self.px(12.),
                );
            }
            if wide {
                let y = dest.bottom - tilt.round() as i32 - side * 3 / 4;
                if let Some(icon) = self.icons.iter().find(|v| v.0 == e.id).and_then(|v| v.1.as_ref()) {
                    let badge = row_alpha.max(self.reveal.v * (1. - card) * 0.78);
                    let ink = tiny_skia::PixmapPaint { opacity: badge, ..Default::default() };
                    let (x, limit) = if let Some(b) = badges.as_mut() {
                        let x = dest.left - side / 4;
                        b.pixmap().draw_pixmap(x, y, icon.as_ref(), &ink, tiny_skia::Transform::identity(), None);
                        (x, b.w as i32)
                    } else {
                        pm.draw_pixmap(dest.left, y, icon.as_ref(), &ink, tiny_skia::Transform::identity(), None);
                        (dest.left, w)
                    };
                    let mut bounds = rect(x, y, icon.width() as i32, icon.height() as i32);
                    bounds.right = bounds.right.min(limit);
                    badge_bounds[i] = Some((bounds, badge));
                }
                continue;
            }
            let cy = dest.bottom + self.px(6.);
            let cx = dest.left + self.px(5.);
            if let Some(icon) = self.icons.iter().find(|v| v.0 == e.id).and_then(|v| v.1.as_ref()) {
                pm.draw_pixmap(
                    cx - side / 2,
                    cy - side / 2,
                    icon.as_ref(),
                    &tiny_skia::PixmapPaint { opacity: reveal, ..Default::default() },
                    tiny_skia::Transform::identity(),
                    None,
                );
                badge_bounds[i] =
                    Some((rect(cx - side / 2, cy - side / 2, icon.width() as i32, icon.height() as i32), reveal));
            } else {
                panel(&mut pm, rect(cx - side / 2, cy - side / 2, side, side), 7. * u, [60, 119, 222, a(250.)]);
                panel(
                    &mut pm,
                    rect(cx - self.px(6.), cy - self.px(5.), self.px(12.), self.px(10.)),
                    2. * u,
                    [246, 248, 255, a(255.)],
                );
            }
            if active {
                panel(
                    &mut pm,
                    rect(cx - self.px(2.), cy + side / 2 + self.px(2.), self.px(4.), self.px(4.)),
                    2. * u,
                    [250, 252, 255, a(245.)],
                );
            }
            if z > 0.35 && reveal > 0.85 {
                let x = cx + side / 2 + self.px(4.);
                let limit = (dest.right - x).max(self.px(42.)).min(w - x - 2).max(1);
                let fade = ((z - 0.35) / 0.65).clamp(0., 1.);
                let y = cy + self.px(5. + 3. * (1. - fade));
                panel(&mut pm, rect(x, y - self.px(9.), limit, self.px(18.)), 9. * u, [15, 18, 27, a(207. * fade)]);
                if fade > 0.45 {
                    label(&mut pm, &e.title, x + limit / 2, y, self.px(10.), limit - self.px(6.));
                }
            }
        }
        if !wide && self.page + self.visible < count {
            label(&mut pm, "⌄", w / 2, h - self.px(6.), self.px(12.), w);
        }
        self.sidebar_dirty = !sf.try_present(self.host, area.left, area.top, 255);
        if self.sidebar_dirty {
            // 宿主仍显示上一帧。不能更新徽章位置、命中区域和动画起点，也不安排额外轮询。
            self.badge_buf = badges;
            return;
        }
        if let (Some(o), Some(b)) = (self.overlay, badges) {
            let mut b = b;
            self.sidebar_dirty = !submit_badges(self.host, o, area, &mut sf, &mut b);
            self.badge_buf = Some(b);
        } else if let Some(o) = self.overlay {
            // Surface allocation failed. The host fallback owns this frame.
            unsafe {
                let _ = ShowWindow(o, SW_HIDE);
            }
        }
        if self.scene.as_ref().is_some_and(|c| c.commit().is_err()) {
            self.flat = true;
            self.clear_previews();
            self.paint();
            return;
        }
        self.area = area;
        self.badge_bounds = badge_bounds;
        self.cards = cards;
        self.painted = Some(now);
        if self.intent.is_some()
            || self.rows.start.is_some()
            || self.spread.speed != 0.
            || self.scroll.velocity != 0.
            || self.reveal.speed != 0.
            || self.lift.iter().any(|l| l.speed != 0.)
        {
            self.scratch = Some(sf);
        }
        unsafe {
            let _ = ShowWindow(self.host, SW_SHOWNOACTIVATE);
        }
    }
}
