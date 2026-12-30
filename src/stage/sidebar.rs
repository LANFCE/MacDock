//! 侧栏展开、折叠、常驻空间判定与逐帧推进。几何和绘制分别由 layout、paint 负责。
use super::{
    cancel, contains, cursor, height, inset, overlaps, rect, timer, width, Rail, RowMotion, Scroll, Spring, CLOSE,
    EDGE, FOLLOW, ICONS_ONLY, LIMIT, RESTORE_CHECK, RETURN, SETTLE, SIDEBAR, START,
};
use crate::{gfx, shell};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

impl Rail {
    fn edge_unavailable(&self) -> bool {
        !self.open && self.sidebar_dirty && self.area == RECT::default()
    }

    pub(super) fn collapse(&mut self) {
        let retrying_edge = self.edge_unavailable();
        if let Some(o) = self.overlay.take() {
            unsafe {
                let _ = DestroyWindow(o);
            }
        }
        self.clear_previews();
        self.scroll = Scroll::default();
        self.badge_buf = None;
        self.spread = Spring::default();
        self.expanded = false;
        self.open = false;
        self.hot = None;
        let _ = self.finish_drag();
        self.icons.clear();
        self.page = 0;
        self.scratch = None;
        self.badge_bounds = [None; LIMIT];
        self.visible = 0;
        self.rows = RowMotion::default();
        self.cards = [None; LIMIT];
        self.painted = None;
        self.reveal = Spring::default();
        self.lift = Default::default();
        self.closing = false;
        self.animating = false;
        for t in [CLOSE, EDGE] {
            cancel(self.host, t);
        }
        self.area = rect(
            self.screen.left + inset(self.screen),
            self.screen.top + height(self.screen) / 4,
            self.px(4.).max(3),
            height(self.screen) / 2,
        );
        self.sidebar_dirty = false;
        if self.blocked {
            unsafe {
                let _ = ShowWindow(self.host, SW_HIDE);
            }
            return;
        }
        let submitted = gfx::Surface::new(width(self.area) as u32, height(self.area) as u32).is_some_and(|mut sf| {
            sf.bytes().fill(1);
            let h = height(self.area);
            crate::overview::panel(
                &mut sf.pixmap(),
                rect(0, h / 2 - self.px(26.), width(self.area), self.px(52.)),
                2.,
                [222, 237, 255, 117],
            );
            sf.try_present(self.host, self.area.left, self.area.top, 255)
        });
        // Win32 不会在提交失败时替换旧位图。收起后隐藏残留的大宿主，避免拦截其他窗口的点击。
        unsafe {
            let _ = ShowWindow(self.host, if submitted { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        if !submitted {
            // 空命中区表示边缘确实不可用，和收起期间的分组变化区分开。
            self.area = RECT::default();
            self.sidebar_dirty = true;
            if !retrying_edge && !self.host.is_invalid() {
                // 只请求一次延迟恢复。仍失败则等待下一次独立的侧栏事件。
                timer(self.host, SETTLE, 150);
            }
        }
    }
    pub(super) fn fold(&mut self) {
        self.hot = None;
        self.expanded = false;
        if self.arc() {
            // Preserve the current anchor when possible. Bring deep pages back
            // into the compact range while the cards are still moving.
            self.scroll.goal = self.scroll.at.min(2.);
        } else {
            self.page = 0;
            self.reset_scroll();
        }
    }
    pub(super) fn begin(&mut self) {
        if self.blocked || self.pending().is_some() || crate::desktop_slide::active() {
            return;
        }
        self.scan();
        if self.peek.is_none() && !self.groups.is_empty() {
            self.apply(false);
        }
        self.sync_sidebar();
    }
    pub(super) fn room(&self) -> bool {
        if !SIDEBAR.get()
            || self.blocked
            || !self.engaged
            || self.available() == 0
            || crate::desktop_slide::active()
            || crate::overview::awake()
        {
            return false;
        }
        let h = self.pitch() * self.compact_count() as i32;
        let zone = rect(
            self.screen.left + inset(self.screen),
            self.screen.top + (height(self.screen) - h) / 2,
            self.compact_width() + self.px(8.),
            h,
        );
        let obstructs = |hwnd: HWND| unsafe {
            let mut b = RECT::default();
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || GetWindowRect(hwnd, &mut b).is_err() {
                return false;
            }
            if IsZoomed(hwnd).as_bool() {
                return contains(self.screen, POINT { x: b.left + width(b) / 2, y: b.top + height(b) / 2 });
            }
            overlaps(zone, b)
        };
        // Query live geometry only on existing shell events. Parked groups
        // keep their old bounds, which must not obstruct the current group.
        if self.base() == 1 && self.groups[0].iter().any(|e| obstructs(e.id.0)) {
            return false;
        }
        let fg = unsafe { GetForegroundWindow() };
        crate::is_desktop(fg) || shell::window_pid(fg) == std::process::id() || !obstructs(fg)
    }
    pub(super) fn sidebar_needs_paint(&self, icons_only: bool) -> bool {
        if !self.open || self.closing || self.expanded || self.hot.is_some() || self.page != 0 || self.sidebar_dirty {
            return true;
        }
        let first = self.base();
        if self.first != first {
            return true;
        }
        let visible = self.groups.iter().skip(first).take(self.sidebar_capacity()).map(|g| g[0].id);
        if icons_only {
            // 图标模式没有 DWM 登记。按上次绘制的行判断，避免每次窗口位置变更都重画。
            !self.rows.ids.iter().flatten().copied().eq(visible)
        } else {
            let now = Instant::now();
            !self.sources.iter().copied().eq(visible) || self.thumbs.iter().any(|fan| fan.retry_due(now))
        }
    }

    pub(super) fn sync_sidebar(&mut self) {
        if self.blocked || self.drag.is_some() {
            return;
        }
        if self.open && self.intent.is_some() && !self.outside(cursor()) {
            // Keep the rail under the pointer for the next gesture, even
            // while the former foreground window still covers the rail.
            self.closing = false;
            self.paint();
            return;
        }
        if self.room() {
            if !self.sidebar_needs_paint(ICONS_ONLY.get()) {
                return;
            }
            self.fold();
            self.closing = false;
            self.open = true;
            cancel(self.host, CLOSE);
            self.animate();
        } else if self.edge_unavailable() {
            self.collapse();
        } else if self.open && !self.closing {
            self.fold();
            self.closing = true;
            self.animate();
        }
    }
    pub(super) fn outside(&self, p: POINT) -> bool {
        !contains(self.area, p) || (self.wide() && unsafe { WindowFromPoint(p) } != self.host)
    }
    pub(super) fn block(&mut self, blocked: bool) {
        if self.blocked == blocked {
            return;
        }
        self.blocked = blocked;
        self.intent = None;
        self.flight = None;
        self.follow = None;
        for t in [FOLLOW, START, RETURN, SETTLE, RESTORE_CHECK] {
            cancel(self.host, t);
        }
        self.collapse();
        if !blocked {
            timer(self.host, START, 150);
        }
    }
    pub(super) fn show(&mut self) {
        if self.blocked {
            return;
        }
        self.scan();
        if self.pending().is_none()
            && self.groups.first().is_some_and(|g| g[0].id.0 == unsafe { GetForegroundWindow() })
        {
            self.apply(false);
        }
        self.spread = Spring::default();
        self.expanded = false;
        self.closing = false;
        self.open = true;
        self.page = 0;
        self.reset_scroll();
        timer(self.host, CLOSE, 240);
        self.tick = Instant::now();
        self.animate();
    }
    pub(super) fn reset_scroll(&mut self) {
        let pos = if self.arc() && self.available() >= 3 { 1. } else { 0. };
        self.scroll = Scroll { at: pos, goal: pos, velocity: 0. };
    }
    // Accumulate all wheel impulses and the latest hit in the input pump.
    // Render once in this iteration's compositor frame, never once per message.
    pub(super) fn request_frame(&mut self) {
        if !self.animating {
            self.tick = Instant::now();
        }
        self.animating = true;
    }
    pub(super) fn animate(&mut self) {
        if !self.open {
            return;
        }
        let elapsed = self.tick.elapsed().as_secs_f32();
        // The first input after idle starts a new interval. In flight the
        // analytical springs integrate elapsed time, including missed frames.
        let dt = if !self.animating && elapsed > 0.12 { 0. } else { elapsed };
        self.tick = Instant::now();
        let snap = !crate::flyout::motion();
        let mut more = self.reveal.step(!self.closing, dt * 0.86, snap);
        if self.arc() {
            more |= self.scroll.step(dt, snap);
            more |= self.spread.step_spread(self.expanded, dt, snap);
            if !self.arc() {
                self.page = 0;
                self.reset_scroll();
            }
        }
        for (i, f) in self.lift.iter_mut().enumerate() {
            more |= f.step(!self.closing && self.hot == Some(i), dt * 0.87, snap);
        }
        if self.closing && self.reveal.v == 0. {
            self.collapse();
            return;
        }
        self.paint();
        if !self.closing && self.drag.is_none() && (self.arc() || self.rows.start.is_some()) {
            let next = self.index(cursor());
            if self.hot != next {
                self.hot = next;
                more = true;
            }
        }
        self.animating = self.open && (more || self.rows.start.is_some());
        if !self.animating {
            self.scratch = None;
        }
    }
}
