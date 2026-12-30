//! #41：仅显式选择兼容侧键时，允许已经显示的轮盘在中心松开后继续点选。
use super::*;
static OWNER: AtomicIsize = AtomicIsize::new(0);
static SOURCE: AtomicIsize = AtomicIsize::new(0);
thread_local! {static PAIRED:Cell<u32>=const{Cell::new(0)};}

pub(super) fn should_pin(trigger: u8, msg: u32, shown: bool, moved: bool, tap: bool) -> bool {
    matches!(trigger, 7 | 8) && matches!(msg, RAW_END | END | TAP) && shown && !moved && !tap
}
pub(super) fn arm(h: HWND, source: HWND) {
    SOURCE.store(source.0 as isize, Ordering::Relaxed);
    OWNER.store(h.0 as isize, Ordering::Release);
}
pub(super) fn clear(h: HWND) {
    let _ = OWNER.compare_exchange(h.0 as isize, 0, Ordering::AcqRel, Ordering::Acquire);
}

fn pair(msg: u32) -> Option<(u32, u32)> {
    match msg {
        WM_LBUTTONDOWN => Some((PICK, WM_LBUTTONUP)),
        WM_RBUTTONDOWN => Some((CANCEL, WM_RBUTTONUP)),
        WM_MBUTTONDOWN => Some((CANCEL, WM_MBUTTONUP)),
        WM_XBUTTONDOWN => Some((CANCEL, WM_XBUTTONUP)),
        _ => None,
    }
}

// SAFETY: 仅在非负 nCode 的 WH_MOUSE_LL 回调内读取系统提供的临时结构。
pub(super) unsafe fn intercept(h: isize, button: u32, msg: u32, l: LPARAM) -> bool {
    let pending = PAIRED.get();
    let active = h != 0 && OWNER.load(Ordering::Acquire) == h;
    if !active && pending == 0 {
        return false;
    }
    let e = &*(l.0 as *const MSLLHOOKSTRUCT);
    if e.flags & LLMHF_INJECTED != 0 || (matches!(msg, WM_XBUTTONUP | WM_XBUTTONDOWN) && e.mouseData >> 16 != button) {
        return false;
    }
    // 确认消息早于抬键被消费时，仍只吞掉自己已接管的配对抬键。
    if pending != 0 && pending == msg {
        PAIRED.set(0);
        return true;
    }
    if !active || pending != 0 {
        return false;
    }
    if msg != WM_MOUSEWHEEL && pair(msg).is_none() {
        return false;
    }
    if GetForegroundWindow().0 as isize != SOURCE.load(Ordering::Relaxed) {
        clear(HWND(h as _));
        let _ = PostMessageW(HWND(h as _), CANCEL, WPARAM(0), LPARAM(0));
        return false;
    }
    if msg == WM_MOUSEWHEEL {
        return SCROLL_OWNER.load(Ordering::Relaxed) == h
            && PostMessageW(HWND(h as _), SCROLL, WPARAM((e.mouseData >> 16) as i16 as usize), LPARAM(0)).is_ok();
    }
    let Some((action, up)) = pair(msg) else { return false };
    if PostMessageW(HWND(h as _), action, WPARAM(pack(e.pt)), LPARAM(0)).is_err() {
        return false;
    }
    PAIRED.set(up);
    clear(HWND(h as _));
    true
}

#[test]
fn click_pick_is_opt_in_and_preserves_cancel_and_tap() {
    for k in 0..=8 {
        assert_eq!(should_pin(k, RAW_END, true, false, false), k >= 7);
        assert!(!should_pin(k, END, true, true, false));
        assert!(!should_pin(k, TAP, true, false, true));
        assert!(!should_pin(k, TAP, false, false, false));
        assert!(!should_pin(k, PICK, true, false, false));
        assert_eq!(Prefs::read(Prefs::read(json!({"trigger":k})).json()).trigger, k);
    }
    assert_eq!(binding(7), binding(5));
    assert_eq!(binding(8), binding(6));
    assert_eq!(pair(WM_LBUTTONDOWN), Some((PICK, WM_LBUTTONUP)));
    assert_eq!(pair(WM_XBUTTONDOWN), Some((CANCEL, WM_XBUTTONUP)));
    assert_eq!(pair(WM_LBUTTONUP), None);
}
