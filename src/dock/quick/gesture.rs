//! 快捷应用轮盘手势状态机、事件处理、窗口有效性校验、看门狗与钩子解除。

use std::sync::atomic::Ordering;
use std::time::Instant;

use tiny_skia::Pixmap;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsWindow, IsWindowVisible, SetCursorPos, SetTimer, SetWindowsHookExW, ShowWindow,
    UnhookWindowsHookEx, HHOOK, SW_SHOWNOACTIVATE, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_HOTKEY, WM_TIMER,
};

use super::layout::{direction, step, Layout};
use super::paint::Preview;
use super::{
    binding, cursor, down, keyboard, keyboard_scroll, unpack, Wheel, ABORT, ACTIVE, BEGIN, END, HELD, HOT, RAW_END,
    SCROLL, SCROLL_OWNER, TAP,
};
use crate::{gfx, shell, stage};

pub(super) type Target = (HWND, u32);
pub(super) type Lists = [Vec<Target>; 8];
#[derive(Default)]
pub(super) struct Browse {
    pub(super) windows: Lists,
    pub(super) index: usize,
    pub(super) remainder: i32,
    pub(super) changed: Option<Instant>,
    pub(super) preview: Option<Preview>,
    pub(super) detail: Option<Pixmap>,
    pub(super) attempted: bool,
    pub(super) moved: bool,
    pub(super) pinned: bool,
    pub(super) light: (f32, f32),
    pub(super) shown: bool,
    pub(super) scroll_hook: Option<HHOOK>,
    pub(super) opened: f32,
    pub(super) checked: Option<Instant>,
}

pub(super) struct Gesture {
    pub(super) browse: Browse,
    pub(super) pos: Layout,
    pub(super) origin: POINT,
    pub(super) source: HWND,
    pub(super) start: Instant,
    pub(super) fade: Option<Instant>,
    pub(super) selected: Option<usize>,
    pub(super) last: Instant,
    pub(super) weights: [f32; 8],
    pub(super) glass: Option<Pixmap>,
    pub(super) surface: gfx::Surface,
    pub(super) labels: [Option<Pixmap>; 8],
    pub(super) running: [bool; 8],
    pub(super) targets: [Option<(HWND, u32)>; 8],
    pub(super) hook: HHOOK,
}

pub(super) fn gesture_expired(start: Instant, last: Instant, now: Instant) -> bool {
    // 首次显示前的准备时间不能触发丢失释放事件的保护。
    now.saturating_duration_since(start).as_secs() >= 15
        || now.saturating_duration_since(last.max(start)).as_millis() > 800
}

#[test]
fn gesture_watchdog_excludes_slow_setup_but_still_cancels_lost_input() {
    use std::time::Duration;
    let before = Instant::now();
    let start = before + Duration::from_secs(2);
    assert!(!gesture_expired(start, before, start + Duration::from_millis(15)));
    assert!(!gesture_expired(start, start, start + Duration::from_millis(800)));
    assert!(gesture_expired(start, start, start + Duration::from_millis(801)));
    let end = start + Duration::from_secs(15);
    assert!(gesture_expired(start, end, end));
}

pub(super) fn valid_window(h: HWND, pid: u32) -> bool {
    pid != 0 && unsafe { IsWindow(h).as_bool() && IsWindowVisible(h).as_bool() } && shell::window_pid(h) == pid
}
pub(super) fn gfx_motion() -> bool {
    crate::flyout::motion()
}
impl Gesture {
    pub(super) fn disarm(&mut self) {
        if self.hook.0.is_null() {
            return;
        }
        let c = self.pos.center();
        unsafe {
            if let Some(hook) = self.browse.scroll_hook.take() {
                let _ = UnhookWindowsHookEx(hook);
            }
            let _ = UnhookWindowsHookEx(self.hook);
            self.hook = HHOOK::default();
            ACTIVE.set((0, 0));
            if (c.x, c.y) != (self.origin.x, self.origin.y) {
                let _ = SetCursorPos(self.origin.x, self.origin.y);
            }
        }
    }
}

impl Wheel {
    pub(super) fn begin(&mut self, origin: POINT, source: HWND) -> Option<Gesture> {
        if self.tap && self.side.is_some() && !source.0.is_null() {
            let id = (source, shell::window_pid(source));
            self.history.retain(|v| *v != id);
            self.history.insert(0, id);
            self.history.truncate(48);
        }
        let pos = Layout::at(origin)?;
        let n = pos.size;
        let surface = gfx::Surface::new(n, n)?;

        let center = pos.center();
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), GetModuleHandleW(None).ok()?, 0).ok()? };
        ACTIVE.set((self.h.0 as isize, binding(self.trigger).1));
        ABORT.set(false);
        let moved = (center.x, center.y) != (origin.x, origin.y);
        if moved && self.side.is_some() {
            let _ = HELD.compare_exchange(self.h.0 as isize, 0, Ordering::AcqRel, Ordering::Acquire);
        }
        // Only relocate a clipped origin. Restore it on exit so every direction is reachable.
        if moved && unsafe { SetCursorPos(center.x, center.y) }.is_err() {
            unsafe {
                let _ = UnhookWindowsHookEx(hook);
            }
            ACTIVE.set((0, 0));
            return None;
        }
        let windows = self.windows();
        let targets = std::array::from_fn(|i| windows[i].first().copied());
        let running = targets.map(|a| a.is_some());
        let scroll_hook = if self.side.is_none() {
            unsafe {
                SetWindowsHookExW(WH_MOUSE_LL, Some(keyboard_scroll), GetModuleHandleW(None).unwrap_or_default(), 0)
                    .ok()
            }
        } else {
            None
        };
        // 枚举窗口和挂钩可能很慢。手势的起点与首帧时钟应当一致。
        let now = Instant::now();
        let mut g = Gesture {
            pos,
            origin,
            source,
            start: now,
            fade: None,
            selected: None,
            last: now,
            weights: [0.; 8],
            glass: None,
            browse: Browse { windows, scroll_hook, ..Default::default() },
            surface,
            labels: Default::default(),
            running,
            targets,
            hook,
        };
        if unsafe { SetTimer(self.h, 1, 15, None) } == 0 {
            g.disarm();
            return None;
        }
        Some(g)
    }
    pub(super) fn event(&mut self, msg: u32, wp: usize) {
        let key = binding(self.trigger).1;
        if msg == BEGIN || (msg == WM_HOTKEY && wp == HOT as usize) {
            if self.gesture.as_ref().is_some_and(|g| g.fade.is_none()) || stage::enabled() || down(VK_ESCAPE.0 as u32) {
                return;
            }
            self.hide();
            let Some(p) = (if msg == BEGIN { Some(unpack(wp)) } else { cursor() }) else {
                return;
            };
            let fg = unsafe { GetForegroundWindow() };
            self.gesture = self.begin(p, fg);
            if let Some(g) = self.gesture.as_mut().filter(|_| msg != BEGIN) {
                g.browse.shown = true;
                g.paint(&self.pins, &self.indices, self.h, Instant::now());
                unsafe {
                    let _ = ShowWindow(self.h, SW_SHOWNOACTIVATE);
                }
            }
            return;
        }
        let Some(g) = &mut self.gesture else { return };
        if msg == super::PICK && !g.browse.pinned {
            return;
        }
        if g.browse.pinned && matches!(msg, END | RAW_END | TAP) {
            return;
        }
        let release = matches!(msg, END | RAW_END | TAP | super::PICK);
        if !release && !matches!(msg, WM_TIMER | SCROLL) {
            self.hide();
            return;
        }
        let now = Instant::now();
        if let Some(end) = g.fade {
            if end.elapsed().as_millis() >= 65 || !gfx_motion() {
                self.hide();
            } else {
                g.paint(&self.pins, &self.indices, self.h, now);
            }
            return;
        }
        let pointer = if release && self.side.is_some() { Some(unpack(wp)) } else { cursor() };
        // 轮滚消息已经归属高亮应用。切换桌面期间 GetCursorPos 可能暂时不可用，
        // 此时只允许浏览现有选择，不能推算新方向、提交应用或跳过焦点校验。
        if pointer.is_none() && (msg != SCROLL || g.selected.is_none()) {
            self.hide();
            return;
        }
        if ABORT.get()
            || stage::enabled()
            || g.source != unsafe { GetForegroundWindow() }
            || gesture_expired(g.start, g.last, now)
            || down(VK_ESCAPE.0 as u32)
            || (!g.browse.pinned && (down(VK_LBUTTON.0 as u32) || down(VK_RBUTTON.0 as u32)))
        {
            self.hide();
            return;
        }
        let c = if matches!(msg, RAW_END | TAP) { g.origin } else { g.pos.center() };
        let p = pointer.unwrap_or(c);
        let old = g.selected;
        // A queued scroll belongs to the highlighted app, not a later pointer position.
        if msg != SCROLL {
            g.selected = direction((p.x - c.x) as f32 / g.pos.s, (p.y - c.y) as f32 / g.pos.s, old);
        }
        // A lost release (desktop switch, timeout) must cancel, not select.
        if !release && self.side.is_none() && !down(key) && g.start.elapsed().as_millis() > 120 {
            self.hide();
            return;
        }
        let b = &mut g.browse;
        b.moved |= g.selected.is_some();
        let mut refreshed = false;
        if let Some(i) = g.selected {
            if old != g.selected || msg == SCROLL || b.checked.is_none_or(|t| t.elapsed().as_millis() > 300) {
                b.checked = Some(now);
                let list = &mut b.windows[i];
                let len = list.len();
                list.retain(|&(h, p)| valid_window(h, p));
                if len != list.len() {
                    b.index = list.iter().position(|v| Some(*v) == g.targets[i]).unwrap_or(0);
                    b.preview = None;
                    b.attempted = false;
                    b.detail = None;
                    refreshed = true;
                }
            }
        }
        let count = g.selected.map_or(0, |i| b.windows[i].len());
        if old != g.selected {
            b.index = 0;
            b.remainder = 0;
            b.changed = Some(now);
            b.preview = None;
            b.detail = None;
            b.attempted = false;
        }
        if self.side.is_some() || b.scroll_hook.is_some() {
            SCROLL_OWNER.store(if count > 1 && !release { self.h.0 as isize } else { 0 }, Ordering::Relaxed);
        }
        if msg == SCROLL && count > 1 {
            b.index = step(b.index, &mut b.remainder, wp as i16, count);
            b.preview = None;
            b.detail = None;
            b.attempted = false;
            b.changed = None;
        }
        if let Some(i) = g.selected {
            g.targets[i] = b.windows[i].get(b.index).copied();
        }
        if release {
            let pick = g.selected.filter(|&i| self.indices[i].is_some());
            let tap = msg == TAP && self.tap && !b.moved && self.side.is_some();
            if super::click_pick::should_pin(self.trigger, msg, b.shown, b.moved, tap) {
                b.pinned = true;
                g.last = now;
                super::click_pick::arm(self.h, g.source);
                return;
            }
            super::click_pick::clear(self.h);
            let shown = b.shown && b.opened > 0.05;
            b.preview = None;
            g.disarm();
            g.fade = Some(now);
            if tap {
                let src = g.source;
                let wins = self.shell.app_windows();
                let current = wins.iter().find(|w| w.hwnd == src);
                let other = |w: &shell::AppWindow| {
                    w.hwnd != src
                        && current.is_none_or(|cur| {
                            if let (Some(a), Some(b)) = (&cur.aumid, &w.aumid) {
                                a != b
                            } else if let (Some(a), Some(b)) = (&cur.exe, &w.exe) {
                                !a.eq_ignore_ascii_case(b)
                            } else {
                                cur.pid != w.pid
                            }
                        })
                };
                let prev = self
                    .history
                    .iter()
                    .copied()
                    .find(|&(h, p)| {
                        h != src && wins.iter().any(|w| w.hwnd == h && w.pid == p && other(w)) && valid_window(h, p)
                    })
                    .or_else(|| wins.iter().find(|w| other(w) && valid_window(w.hwnd, w.pid)).map(|w| (w.hwnd, w.pid)));
                if let Some((h, _)) = prev.filter(|_| !ABORT.get() && unsafe { GetForegroundWindow() } == src) {
                    shell::activate(h);
                }
            }
            if let Some(i) = pick {
                let was_running = g.running[i];
                let source = g.source;
                // Reuse the just-validated MRU window. Re-enumerate only for
                // a closed or previously absent target, never on pointer motion.
                let target = g.targets[i].filter(|&(h, pid)| valid_window(h, pid)).or_else(|| self.snapshot()[i]);
                if ABORT.get() || unsafe { GetForegroundWindow() } != source {
                    return;
                }
                if let Some((h, pid)) = target {
                    if valid_window(h, pid) {
                        shell::activate(h);
                    }
                } else if !was_running {
                    if let Some(spec) = self.indices[i].and_then(|j| self.pins[j].launch.as_deref()) {
                        shell::launch(spec);
                    }
                }
            }
            if !shown {
                self.hide();
            }
            return;
        }
        if !b.shown && g.start.elapsed().as_millis() < 48 && g.selected.is_none() {
            g.last = now;
            return;
        }
        let first = !b.shown;
        let mut dirty = first || msg == SCROLL || refreshed;
        if !first && !b.attempted && b.changed.is_none_or(|t| t.elapsed().as_millis() >= 145) {
            b.attempted = true;
            b.preview = g.selected.and_then(|i| g.targets[i]).and_then(|id| Preview::show(self.h, id, g.pos));
            dirty = true;
        }
        let dx = (p.x - c.x) as f32;
        let dy = (p.y - c.y) as f32;
        let len = dx.hypot(dy).max(26. * g.pos.s);
        let aim = if pointer.is_none() {
            b.light
        } else if g.selected.is_some() {
            (dx / len, dy / len)
        } else {
            (0., 0.)
        };
        let a = if gfx_motion() { 1. - (-g.last.elapsed().as_secs_f32() * 32.).exp() } else { 1. };
        if (aim.0 - b.light.0).hypot(aim.1 - b.light.1) > 0.009 {
            b.light.0 += (aim.0 - b.light.0) * a;
            b.light.1 += (aim.1 - b.light.1) * a;
            dirty = true;
        }
        if first {
            b.shown = true;
            g.start = now;
        }
        if dirty
            || old != g.selected
            || g.start.elapsed().as_millis() < 150
            || g.weights
                .iter()
                .enumerate()
                .any(|(i, &w)| (w - if Some(i) == g.selected { 1. } else { 0. }).abs() > 0.005)
        {
            g.paint(&self.pins, &self.indices, self.h, now);
            if first {
                unsafe {
                    let _ = ShowWindow(self.h, SW_SHOWNOACTIVATE);
                }
            }
        } else {
            g.last = now;
        }
    }
}
