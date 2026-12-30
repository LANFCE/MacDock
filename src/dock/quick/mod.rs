//! Optional radial app picker. Only the overlay owns a timer, only during a gesture/fade.

pub(crate) mod editor;
mod gesture;
mod layout;
mod paint;
mod slots;
#[cfg(test)]
mod tests;

use gesture::{valid_window, Gesture, Lists, Target};
#[cfg(test)]
use layout::{direction, step, Layout};
#[cfg(test)]
use paint::{action_label, backdrop, Preview};
#[cfg(test)]
use slots::assign;
use slots::{conflict, valid, SlotIcons};
pub use slots::{edit, editor_slots, stage_blocked};
#[cfg(test)]
use windows::Win32::Foundation::RECT;

use super::{best_pinned_match, groups, Dock, Item};
#[cfg(test)]
use crate::gfx;
use crate::shell;
#[cfg(test)]
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
#[cfg(test)]
use std::{f32::consts::FRAC_PI_4, time::Instant};
use windows::core::w;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const BEGIN: u32 = WM_APP + 871;
const END: u32 = BEGIN + 1;
const CANCEL: u32 = BEGIN + 2;
const HOT: i32 = 742;
const SCROLL: u32 = BEGIN + 3;
const TAP: u32 = BEGIN + 4;
const RAW_END: u32 = BEGIN + 5;
const PICK: u32 = BEGIN + 6;
mod click_pick;
use std::sync::atomic::{AtomicIsize, Ordering};
static SCROLL_OWNER: AtomicIsize = AtomicIsize::new(0);
static HELD: AtomicIsize = AtomicIsize::new(0);
// The listener never waits on the UI thread. A fast return to center cancels
// even if it happened entirely between two animation frames.
fn is_tap(still: bool, origin: POINT, p: POINT, start: u32, end: u32) -> bool {
    still && near(origin, p) && end.wrapping_sub(start) <= 165
}
unsafe extern "system" fn keyboard_scroll(c: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if c >= 0 && w.0 as u32 == WM_MOUSEWHEEL {
        let h = SCROLL_OWNER.load(Ordering::Relaxed);
        let e = &*(l.0 as *const MSLLHOOKSTRUCT);
        if h != 0
            && e.flags & LLMHF_INJECTED == 0
            && PostMessageW(HWND(h as _), SCROLL, WPARAM((e.mouseData >> 16) as i16 as usize), LPARAM(0)).is_ok()
        {
            return LRESULT(1);
        }
    }
    CallNextHookEx(HHOOK::default(), c, w, l)
}
thread_local! {static PRESS:Cell<(POINT,u32,bool)>=Cell::new((POINT::default(),0,false));}
fn pack(p: POINT) -> usize {
    (p.x as u32 as usize) | ((p.y as u32 as usize) << 32)
}
fn unpack(v: usize) -> POINT {
    POINT { x: v as i32, y: (v >> 32) as i32 }
}
fn near(p: POINT, q: POINT) -> bool {
    p.x.abs_diff(q.x) <= 8 && p.y.abs_diff(q.y) <= 8
}
const KEYS: [&str; crate::config::quick::TRIGGER_COUNT] = [
    "Off",
    "Ctrl + Shift + F9",
    "Ctrl + Shift + Q",
    "Ctrl + Alt + F8",
    "Ctrl + Shift + Space",
    "XButton1",
    "XButton2",
    "Click1",
    "Click2",
];
fn tr(en: &'static str, zh: &'static str) -> &'static str {
    if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
        zh
    } else {
        en
    }
}
pub fn label(k: u8) -> &'static str {
    match k {
        5 => tr("Mouse side 1", "鼠标侧键 1"),
        6 => tr("Mouse side 2", "鼠标侧键 2"),
        7 => tr("Side 1 · click to pick", "侧键 1 · 松开后点选"),
        8 => tr("Side 2 · click to pick", "侧键 2 · 松开后点选"),
        _ => KEYS.get(k as usize).copied().unwrap_or("Off"),
    }
}
fn binding(k: u8) -> (HOT_KEY_MODIFIERS, u32) {
    (
        MOD_CONTROL | MOD_NOREPEAT | if k == 3 { MOD_ALT } else { MOD_SHIFT },
        match k {
            1 => VK_F9.0 as u32,
            2 => b'Q' as u32,
            3 => VK_F8.0 as u32,
            4 => VK_SPACE.0 as u32,
            5 | 7 => VK_XBUTTON1.0 as u32,
            6 | 8 => VK_XBUTTON2.0 as u32,
            _ => 0,
        },
    )
}
pub use crate::config::quick::Prefs;

thread_local! {
 static STATE:RefCell<Option<Wheel>>=const{RefCell::new(None)};
 static ABORT:Cell<bool>=const{Cell::new(false)};
 static ACTIVE:Cell<(isize,u32)>=const{Cell::new((0,0))};
 static SIDE:Cell<(isize,u32,bool)>=const{Cell::new((0,0,false))};
}
pub fn startup(d: &mut Dock) {
    let prefs = d.cfg.quick.clone();
    if prefs.trigger != 0 && !install(d, &prefs) {
        d.cfg.quick_unavailable();
        conflict(d.hwnd);
    }
}
pub fn disable(d: &mut Dock) {
    stop();
    d.cfg.quick_chosen();
    d.cfg.quick.trigger = 0;
    d.persist();
}
pub fn foreground(h: HWND) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(w) = state.as_mut() else { return };
        if h == w.h || h.0.is_null() {
            return;
        }
        let pid = shell::window_pid(h);
        if pid == 0 || pid == std::process::id() {
            return;
        }
        w.history.retain(|&(old, _)| old != h);
        w.history.insert(0, (h, pid));
        w.history.truncate(48);
    });
}
pub fn stop() {
    STATE.with(|s| {
        s.borrow_mut().take();
    });
}
pub fn event(h: HWND, m: u32, w: usize) {
    STATE.with(|s| {
        if let Some(wheel) = s.borrow_mut().as_mut().filter(|a| a.h == h) {
            wheel.event(m, w)
        }
    });
}
fn install(d: &mut Dock, p: &Prefs) -> bool {
    let mut pins = Vec::new();
    let mut indices = [None; 8];
    let mut prefs = p.clone();
    let mut icons = SlotIcons::default();
    for (i, s) in prefs.seed(&d.cfg.pinned).iter().enumerate() {
        if valid(s) {
            indices[i] = Some(pins.len());
            pins.push(icons.item(d, s));
        }
    }
    STATE.with(|st| {
        let mut old = st.borrow_mut();
        if let Some(w) = old.as_mut().filter(|w| w.trigger == p.trigger) {
            w.hide();
            w.tap = p.tap;
            w.pins = pins;
            w.indices = indices;
            return true;
        }
        let Some(mut wheel) = Wheel::new(p.trigger, pins, indices) else {
            return false;
        };
        wheel.tap = p.tap;
        *old = Some(wheel);
        true
    })
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_HOTKEY | WM_TIMER | BEGIN | END | SCROLL | TAP | RAW_END | PICK | CANCEL | WM_DISPLAYCHANGE
        | WM_CANCELMODE | WM_POWERBROADCAST => {
            crate::push(crate::Ev::Quick(h, m, w.0));
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(h, m, w, l),
    }
}
unsafe extern "system" fn keyboard(c: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if c >= 0 {
        let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let (h, vk) = ACTIVE.get();
        if h != 0 {
            let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let esc = k.vkCode == VK_ESCAPE.0 as u32;
            if esc || (down && k.vkCode == VK_TAB.0 as u32) || (!down && k.vkCode == vk) {
                if esc || down {
                    ABORT.set(true);
                }
                let _ = PostMessageW(HWND(h as _), if esc || down { CANCEL } else { END }, WPARAM(0), LPARAM(0));
                if esc {
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), c, w, l)
}
// Run the side-button hook on an otherwise idle message thread. Never consume
// a button-up without having claimed its down, or any injected input.
unsafe extern "system" fn mouse(c: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if c >= 0 {
        let (h, button, held) = SIDE.get();
        let m = w.0 as u32;
        if click_pick::intercept(h, button, m, l) {
            return LRESULT(1);
        }
        if held || m == WM_XBUTTONDOWN {
            let e = &*(l.0 as *const MSLLHOOKSTRUCT);
            if e.flags & LLMHF_INJECTED == 0 {
                let (origin, start, still) = PRESS.get();
                if held
                    && still
                    && (!near(origin, e.pt) || matches!(m, WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_RBUTTONDOWN))
                {
                    PRESS.set((origin, start, false));
                }
                let post = |msg| PostMessageW(HWND(h as _), msg, WPARAM(pack(e.pt)), LPARAM(0)).is_ok();
                if held && m == WM_MOUSEWHEEL && SCROLL_OWNER.load(Ordering::Relaxed) == h {
                    let delta = (e.mouseData >> 16) as i16;
                    if PostMessageW(HWND(h as _), SCROLL, WPARAM(delta as usize), LPARAM(0)).is_ok() {
                        return LRESULT(1);
                    }
                }
                if held && matches!(m, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
                    post(CANCEL);
                }
                if e.mouseData >> 16 == button {
                    if m == WM_XBUTTONDOWN && !held {
                        PRESS.set((e.pt, e.time, true));
                        HELD.store(h, Ordering::Release);
                        if post(BEGIN) {
                            SIDE.set((h, button, true));
                            return LRESULT(1);
                        }
                        HELD.store(0, Ordering::Release);
                    } else if m == WM_XBUTTONUP && held {
                        let raw = HELD.swap(0, Ordering::AcqRel) == h;
                        let tap = is_tap(still, origin, e.pt, start, e.time);
                        SIDE.set((h, button, false));
                        post(if tap {
                            TAP
                        } else if raw {
                            RAW_END
                        } else {
                            END
                        });
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), c, w, l)
}
fn watch_side(h: HWND, button: u32) -> Option<u32> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let dest = h.0 as isize;
    std::thread::Builder::new()
        .name("quick-side".into())
        .spawn(move || unsafe {
            SIDE.set((dest, button, false));
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), GetModuleHandleW(None).unwrap_or_default(), 0)
            else {
                return;
            };
            if tx.send(windows::Win32::System::Threading::GetCurrentThreadId()).is_ok() {
                while crate::platform::messages::next(&mut msg) {}
            }
            let _ = UnhookWindowsHookEx(hook);
        })
        .ok()?;
    rx.recv_timeout(std::time::Duration::from_secs(1)).ok()
}

fn cursor() -> Option<POINT> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).ok()? };
    Some(p)
}
fn down(k: u32) -> bool {
    unsafe { GetAsyncKeyState(k as i32) < 0 }
}

struct Wheel {
    h: HWND,
    trigger: u8,
    side: Option<u32>,
    tap: bool,
    pins: Vec<Item>,
    indices: [Option<usize>; 8],
    history: Vec<(HWND, u32)>,
    groups: groups::Groups,
    shell: shell::Shell,
    gesture: Option<Gesture>,
}
impl Drop for Wheel {
    fn drop(&mut self) {
        self.hide();
        let _ = HELD.compare_exchange(self.h.0 as isize, 0, Ordering::AcqRel, Ordering::Acquire);
        unsafe {
            if let Some(t) = self.side {
                let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0));
            } else {
                let _ = UnregisterHotKey(self.h, HOT);
            }
            let _ = DestroyWindow(self.h);
        }
    }
}
impl Wheel {
    fn new(trigger: u8, pins: Vec<Item>, indices: [Option<usize>; 8]) -> Option<Self> {
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            let class = w!("MacDockQuickRing");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: class,
                hInstance: inst.into(),
                ..Default::default()
            });
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                class,
                w!("Quick Switcher"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                inst,
                None,
            )
            .ok()?;
            let (mods, key) = binding(trigger);
            let side = if trigger >= 5 { watch_side(h, if key == VK_XBUTTON1.0 as u32 { 1 } else { 2 }) } else { None };
            if (trigger >= 5 && side.is_none()) || (trigger < 5 && RegisterHotKey(h, HOT, mods, key).is_err()) {
                let _ = DestroyWindow(h);
                return None;
            }
            Some(Self {
                h,
                trigger,
                side,
                tap: false,
                pins,
                indices,
                history: Vec::new(),
                groups: Default::default(),
                shell: Default::default(),
                gesture: None,
            })
        }
    }
    fn hide(&mut self) {
        click_pick::clear(self.h);
        if let Some(mut g) = self.gesture.take() {
            SCROLL_OWNER.store(0, Ordering::Relaxed);
            unsafe {
                g.disarm();
                let _ = KillTimer(self.h, 1);
                let _ = ShowWindow(self.h, SW_HIDE);
            }
        }
    }
    fn windows(&mut self) -> Lists {
        let wins = self.shell.app_windows();
        let roots = self.groups.resolve(&wins, &self.pins);
        let mut result: Lists = Default::default();
        for (w, r) in wins.iter().zip(&roots) {
            if let Some(j) =
                best_pinned_match(&self.pins, w).or_else(|| r.as_ref().and_then(|v| groups::owner(&self.pins, v)))
            {
                let id = (w.hwnd, w.pid);
                if valid_window(w.hwnd, w.pid) && !result[j].contains(&id) {
                    result[j].push(id);
                }
            }
        }
        for list in &mut result {
            list.sort_by_key(|id| self.history.iter().position(|v| v == id).unwrap_or(usize::MAX));
        }
        self.indices.map(|idx| idx.map(|i| std::mem::take(&mut result[i])).unwrap_or_default())
    }
    fn snapshot(&mut self) -> [Option<Target>; 8] {
        self.windows().map(|list| list.first().copied())
    }
}
