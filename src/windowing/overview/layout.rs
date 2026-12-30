//! 概览窗口几何计算、网格排布、桌面缩略条布局与跨屏移动约束。

use super::*;

pub(super) fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}
pub(super) fn width(r: RECT) -> i32 {
    r.right - r.left
}
pub(super) fn height(r: RECT) -> i32 {
    r.bottom - r.top
}
pub(super) fn inside(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub(super) fn fit(box_: RECT, w: i32, h: i32) -> RECT {
    let k = (width(box_) as f64 / w.max(1) as f64).min(height(box_) as f64 / h.max(1) as f64);
    let (a, b) = ((w as f64 * k).round() as i32, (h as f64 * k).round() as i32);
    rect(box_.left + (width(box_) - a) / 2, box_.top + (height(box_) - b) / 2, a.max(1), b.max(1))
}

pub(super) fn opening_rect(a: RECT, b: RECT, progress: f32) -> RECT {
    let k = crate::gfx::reveal(progress);
    let mix = |s: i32, e: i32| (s as f32 + (e - s) as f32 * k).round() as i32;
    rect(mix(a.left, b.left), mix(a.top, b.top), mix(width(a), width(b)), mix(height(a), height(b)))
}

pub(super) fn grid(w: i32, h: i32, n: usize, u: i32) -> (usize, Vec<RECT>) {
    if n == 0 {
        return (1, Vec::new());
    }
    let head = 115 * u;
    let room = (h - head - 52 * u).max(1);
    let gap = 22 * u;
    let cols = (1..=n)
        .max_by_key(|&c| {
            let a = (w - 2 * gap) / c as i32 - gap;
            let b = room / n.div_ceil(c) as i32 - gap - 24 * u;
            (a.min(b * 16 / 10), -(c as i32 * n.div_ceil(c) as i32))
        })
        .unwrap();
    let cw = (w - 2 * gap) / cols as i32;
    let ch = room / n.div_ceil(cols) as i32;
    let cells = (0..n)
        .map(|i| {
            let row = i / cols;
            let count = (n - row * cols).min(cols) as i32;
            rect(
                (w - count * cw) / 2 + (i % cols) as i32 * cw + gap / 2,
                head + row as i32 * ch + gap / 2,
                (cw - gap).max(1),
                (ch - gap - 24 * u).max(1),
            )
        })
        .collect();
    (cols, cells)
}

// Reserve room for always-on-top strips such as lyrics. Leave their windows alone.
pub(super) fn control_center(screen: RECT, u: i32) -> i32 {
    let w = width(screen);
    let center = w / 2;
    if w < 1120 * u {
        return center;
    }
    unsafe {
        let mut current = GetTopWindow(HWND::default());
        for _ in 0..48 {
            let Ok(h) = current else { break };
            current = GetWindow(h, GW_HWNDNEXT);
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOPMOST.0 == 0 {
                break;
            }
            if !IsWindowVisible(h).as_bool() || shell::window_pid(h) == std::process::id() {
                continue;
            }
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_err()
                || height(r) > 240 * u
                || r.top >= screen.top + 100 * u
                || r.bottom <= screen.top + 10 * u
                || r.left >= screen.left + center + 176 * u
                || r.right <= screen.left + center - 176 * u
            {
                continue;
            }
            if r.left - screen.left > 400 * u {
                return 200 * u;
            }
            if screen.right - r.right > 400 * u {
                return w - 200 * u;
            }
        }
    }
    center
}

fn constrain_size(r: RECT, work: RECT) -> (i32, i32) {
    let factor =
        (width(work) as f64 / width(r).max(1) as f64).min(height(work) as f64 / height(r).max(1) as f64).min(1.);
    ((width(r) as f64 * factor).round() as i32, (height(r) as f64 * factor).round() as i32)
}

pub(super) fn move_monitor(h: HWND, pid: u32, point: POINT, origin: RECT) -> bool {
    let monitor = crate::display::at_point(point).rect;
    if !inside(monitor, point.x, point.y) || monitor == origin || pid == 0 || shell::window_pid(h) != pid {
        return false;
    }
    let (work, _) = crate::display::work_at(point);
    unsafe {
        let mut r = RECT::default();
        if IsIconic(h).as_bool() || IsZoomed(h).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        let (w, hgt) = constrain_size(r, work);
        if w < 1 || hgt < 1 {
            return false;
        }
        let left = (point.x - w / 2).clamp(work.left, work.right - w);
        let top = (point.y - hgt / 2).clamp(work.top, work.bottom - hgt);
        SetWindowPos(h, HWND::default(), left, top, w, hgt, SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER).is_ok()
    }
}

impl View {
    pub(super) fn strip(&mut self) {
        self.minis.clear();
        self.controls.retain(|(_, a)| matches!(a, Action::Page(_)));
        let u = self.scale;
        let mid = control_center(self.screen, u);
        let room = 2 * mid.min(width(self.screen) - mid) / u;
        let n = self.ids.len();
        if n == 0 {
            for (i, k) in [
                Action::Keys(&[0x5b, 0x11, 0x25]),
                Action::Keys(&[0x5b, 0x09]),
                Action::Keys(&[0x5b, 0x11, 0x27]),
                Action::New,
            ]
            .into_iter()
            .enumerate()
            {
                self.controls.push((rect(mid + (i as i32 * 76 - 144) * u, 29 * u, 66 * u, 44 * u), k));
            }
            return;
        }
        let count = ((room - 112) / 144).clamp(1, 8) as usize;
        let visible = n.min(count);
        self.first = self.first.min(n - visible);
        let left = mid - (visible as i32 * 144 + 44) * u / 2;
        if self.first > 0 {
            self.controls.push((rect(left - 34 * u, 30 * u, 30 * u, 40 * u), Action::Scroll(-1)));
        }
        for i in self.first..self.first + visible {
            let r = rect(left + (i - self.first) as i32 * 144 * u, 9 * u, 132 * u, 72 * u);
            self.controls.push((r, Action::Space(i)));
            for &(id, h, pid) in
                self.layout.iter().filter(|v| v.0 == self.ids[i]).take(5).collect::<Vec<_>>().into_iter().rev()
            {
                let mut b = RECT::default();
                unsafe {
                    if shell::window_pid(h) != pid || IsIconic(h).as_bool() || GetWindowRect(h, &mut b).is_err() {
                        continue;
                    }
                    let screen =
                        crate::display::at_point(POINT { x: (b.left + b.right) / 2, y: (b.top + b.bottom) / 2 }).rect;
                    let sx = |x: i32| {
                        r.left
                            + 4 * u
                            + ((x - screen.left).clamp(0, width(screen)) as i64 * 124 * u as i64
                                / width(screen).max(1) as i64) as i32
                    };
                    let sy = |y: i32| {
                        r.top
                            + 4 * u
                            + ((y - screen.top).clamp(0, height(screen)) as i64 * 64 * u as i64
                                / height(screen).max(1) as i64) as i32
                    };
                    let dst = rect(sx(b.left), sy(b.top), sx(b.right) - sx(b.left), sy(b.bottom) - sy(b.top));
                    if width(dst) < 2 || height(dst) < 2 {
                        continue;
                    }
                    let props = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: THUMB_FLAGS,
                        rcDestination: dst,
                        opacity: 255,
                        fVisible: true.into(),
                        ..Default::default()
                    };
                    let thumb = Thumb::register(self.hwnd, h).filter(|t| t.update(&props));
                    self.minis.push((id, dst, thumb));
                }
            }
        }
        let x = left + visible as i32 * 144 * u;
        self.controls.push((rect(x, 25 * u, 42 * u, 42 * u), Action::New));
        if self.first + visible < n {
            self.controls.push((rect(x + 46 * u, 30 * u, 30 * u, 40 * u), Action::Scroll(1)));
        }
    }

    pub(super) fn load(&mut self) {
        self.cards.clear();
        let base = self.page * self.cap;
        let end = (base + self.cap).min(self.windows.len());
        let wins = &mut self.windows[base..end];
        // Preserve proximity within each grid row, without changing page membership.
        let focus = wins.get(self.selected.saturating_sub(base)).map(|w| w.hwnd);
        let center = |w: &shell::AppWindow| {
            let mut r = RECT::default();
            unsafe {
                if IsIconic(w.hwnd).as_bool() || GetWindowRect(w.hwnd, &mut r).is_err() {
                    return (i32::MAX, i32::MAX);
                }
            }
            ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
        };
        let (columns, cells) = grid(width(self.screen), height(self.screen), wins.len(), self.scale);
        wins.sort_by_cached_key(|w| center(w).1);
        for row in wins.chunks_mut(columns) {
            row.sort_by_cached_key(|w| center(w).0);
        }
        if let Some(i) = wins.iter().position(|w| Some(w.hwnd) == focus) {
            self.selected = base + i;
        }
        self.cols = columns;
        for (win, cell) in wins.iter().zip(cells) {
            let mut start = RECT::default();
            let mut still = None;
            let mut image = None;
            let mut size = (16, 10);
            unsafe {
                if shell::window_pid(win.hwnd) == win.pid {
                    if !IsIconic(win.hwnd).as_bool() {
                        let _ = GetWindowRect(win.hwnd, &mut start);
                        if let Some(thumb) = Thumb::register(self.hwnd, win.hwnd) {
                            if let Ok(s) = DwmQueryThumbnailSourceSize(thumb.0) {
                                if s.cx > 0 && s.cy > 0 {
                                    size = (s.cx, s.cy);
                                    image = Some(thumb);
                                }
                            }
                        }
                    } else {
                        still = crate::genie::overview_picture(win.hwnd);
                        if let Some(p) = &still {
                            size = (p.width() as i32, p.height() as i32);
                        }
                    }
                }
            }
            let end = fit(cell, size.0, size.1);
            if width(start) < 1
                || height(start) < 1
                || start.left >= self.screen.right
                || start.right <= self.screen.left
                || start.top >= self.screen.bottom
                || start.bottom <= self.screen.top
            {
                start = rect((end.left + end.right) / 2, height(self.screen) - 20, 8, 6);
            } else {
                start = rect(start.left - self.screen.left, start.top - self.screen.top, width(start), height(start));
            }
            self.cards.push(Card { image, still, start, end });
        }
        // Redistribute horizontal whitespace around portrait and landscape windows.
        for row in self.cards.chunks_mut(columns) {
            let gap = 28 * self.scale;
            let span = row.iter().map(|c| width(c.end)).sum::<i32>() + gap * (row.len() - 1) as i32;
            if span + 2 * gap > width(self.screen) {
                continue;
            }
            let mut left = (width(self.screen) - span) / 2;
            for c in row {
                let w = width(c.end);
                c.end.left = left;
                c.end.right = left + w;
                left += w + gap;
            }
        }
        self.controls.clear();
        let (w, h, u) = (width(self.screen), height(self.screen), self.scale);
        self.strip();
        if self.windows.len() > self.cap {
            let center = w / 2;
            self.controls.extend([
                (rect(center - 114 * u, h - 46 * u, 40 * u, 32 * u), Action::Page(-1)),
                (rect(center + 74 * u, h - 46 * u, 40 * u, 32 * u), Action::Page(1)),
            ]);
        }
        self.draw();
    }
}

#[test]
fn expansion_geometry() {
    let a = rect(500, 900, 34, 34);
    let b = rect(-500, 40, 1200, 700);
    assert_eq!(opening_rect(a, b, 0.), a);
    assert_eq!(opening_rect(a, b, 1.), b);
    for i in 1..=240 {
        assert!(width(opening_rect(a, b, i as f32 / 240.)) >= width(opening_rect(a, b, (i - 1) as f32 / 240.)));
    }
}

#[test]
fn monitor_transfer_keeps_aspect_and_never_enlarges() {
    let work = rect(-1280, 0, 1280, 980);
    assert_eq!(constrain_size(rect(1024, 80, 1920, 1080), work), (1280, 720));
    assert_eq!(constrain_size(rect(100, 80, 480, 600), work), (480, 600));
}
