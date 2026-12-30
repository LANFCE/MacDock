//! Inline IME for the three search fields. Do not touch password prompts or
//! other windows that share this thread's default input context.
use super::{FlyEv, Ui};
use std::{borrow::Cow, cell::RefCell};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    UI::{
        Input::{Ime::*, KeyboardAndMouse::GetFocus},
        WindowsAndMessaging::*,
    },
};

#[derive(Default)]
struct Input {
    owner: HWND,
    active: bool,
    lists: u32,
    text: String,
    cursor: usize,
    high: Option<u16>,
    anchor: (f32, f32, f32),
    pixels: Option<RECT>,
}
thread_local! {static FIELD:RefCell<Input>=RefCell::default();}
pub(super) fn attach(owner: HWND) {
    FIELD.replace(Input { owner, ..Default::default() });
}
pub(super) fn detach(h: HWND) {
    if owns(h) {
        FIELD.replace(Input::default());
    }
}
fn owns(h: HWND) -> bool {
    !h.is_invalid() && FIELD.with_borrow(|s| s.owner == h)
}

pub(crate) fn append(query: &str, commit: &str, limit: usize) -> String {
    let mut out = query.to_owned();
    out.extend(commit.chars().filter(|c| !c.is_control()).take(limit.saturating_sub(query.chars().count())));
    out
}
pub(crate) fn inline(query: &str) -> Cow<'_, str> {
    FIELD.with_borrow(
        |s| {
            if s.text.is_empty() {
                Cow::Borrowed(query)
            } else {
                Cow::Owned(format!("{query}{}", s.text))
            }
        },
    )
}

// Use the field's content coordinates. The live transform can change during
// the Launchpad zoom, even when the composition string has not changed.
pub(crate) fn caret(ui: &mut Ui, query: &str, x: f32, mid: f32, em: f32, end: f32) {
    FIELD.with_borrow_mut(|s| {
        if s.owner.is_invalid() {
            return;
        }
        let mut pos = end;
        if !s.text.is_empty() && end > 0. {
            let start = ui.text_w(query, em, 400).min(end);
            let advance = ui.text_w(&s.text[..s.cursor], em, 400);
            pos = (start + advance).min(end);
            if end > start {
                ui.fill(x + start, mid + 0.56 * em, end - start, 1., 0.5, (56, 154, 251, 224));
            }
        }
        s.anchor = (x + pos, mid, em);
    });
}

fn pixels((x, y, h): (f32, f32, f32), (scale, ox, oy): (f32, f32, f32)) -> RECT {
    let left = ((x + ox) * scale).round() as i32;
    let cy = (y + oy) * scale;
    let half = h * 0.68 * scale;
    RECT { left, top: (cy - half).floor() as i32, right: left + 2, bottom: (cy + half).ceil() as i32 }
}
pub(super) fn placed(h: HWND, view: (f32, f32, f32)) {
    if !owns(h) {
        return;
    }
    let changed = FIELD.with_borrow_mut(|s| {
        let current = pixels(s.anchor, view);
        let moved = s.pixels != Some(current);
        s.pixels = Some(current);
        s.active && moved
    });
    if changed {
        position(h);
    }
}

struct Context(HWND, HIMC);
impl Context {
    fn get(h: HWND) -> Option<Self> {
        let c = unsafe { ImmGetContext(h) };
        (!c.is_invalid()).then(|| Self(h, c))
    }
    fn read(&self, kind: IME_COMPOSITION_STRING) -> Option<String> {
        unsafe {
            let n = ImmGetCompositionStringW(self.1, kind, None, 0);
            if !(0..=8192).contains(&n) || n % 2 != 0 {
                return None;
            }
            if n == 0 {
                return Some(String::new());
            }
            let mut v = vec![0u16; n as usize / 2];
            let used = ImmGetCompositionStringW(self.1, kind, Some(v.as_mut_ptr().cast()), n as u32);
            if !(0..=n).contains(&used) || used % 2 != 0 {
                return None;
            }
            String::from_utf16(&v[..used as usize / 2]).ok()
        }
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            let _ = ImmReleaseContext(self.0, self.1);
        }
    }
}
// st-cx 在 #12 指出搜索窗与同线程的其他输入框可能共享上下文。
// IMM 设置候选位置会同步发出新的 WM_IME_NOTIFY，递归调用不再重复设置。
thread_local! {
    static POSITIONING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct Positioning;
impl Positioning {
    fn enter() -> Option<Self> {
        if POSITIONING.replace(true) {
            None
        } else {
            Some(Self)
        }
    }
}
impl Drop for Positioning {
    fn drop(&mut self) {
        POSITIONING.set(false);
    }
}

fn candidate_lists(mask: u32) -> u32 {
    // IMM 只接受下标 0..=3。有些输入法不传列表位，此时定位主候选窗。
    (mask & 0x0f).max(1)
}

fn focused(h: HWND) -> bool {
    // SAFETY: GetFocus 只查当前输入队列。查询和 IMM 调用期间均不借用 FIELD。
    owns(h) && unsafe { GetFocus() } == h
}

fn position(h: HWND) {
    let Some((area, mask)) = FIELD.with_borrow(|s| s.pixels.map(|area| (area, candidate_lists(s.lists)))) else {
        return;
    };
    if !focused(h) {
        return;
    }
    let Some(_guard) = Positioning::enter() else { return };
    let Some(c) = Context::get(h) else { return };
    let p = POINT { x: area.left, y: area.top };
    // SAFETY: Context 在当前线程按 HWND 成对获取与释放，栈上表单在同步调用返回前有效。
    unsafe {
        let _ = ImmSetCompositionWindow(
            c.1,
            &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, ..Default::default() },
        );
        for i in 0..4 {
            if mask & (1 << i) == 0 {
                continue;
            }
            if !focused(h) {
                break;
            }
            let _ = ImmSetCandidateWindow(
                c.1,
                &CANDIDATEFORM { dwIndex: i, dwStyle: CFS_EXCLUDE, ptCurrentPos: p, rcArea: area },
            );
        }
    }
}
fn cursor(text: &str, units: i32) -> usize {
    if units < 0 {
        return text.len();
    }
    let mut n = 0;
    for (offset, c) in text.char_indices() {
        n += c.len_utf16();
        if n > units as usize {
            return offset;
        }
    }
    text.len()
}
fn redraw(h: HWND, commit: String) {
    crate::push(crate::Ev::Fly(h.0 as isize, FlyEv::Ime(commit)));
}
fn cancel(h: HWND) {
    let refresh = FIELD.with_borrow_mut(|s| {
        s.active = false;
        s.lists = 0;
        s.high = None;
        s.cursor = 0;
        !std::mem::take(&mut s.text).is_empty()
    });
    if refresh {
        redraw(h, String::new());
    }
}
fn partial(h: HWND, flags: u32) -> Option<LRESULT> {
    if flags == 0 {
        cancel(h);
        return Some(LRESULT(0));
    }
    let c = Context::get(h)?;
    let commit = if flags & GCS_RESULTSTR.0 != 0 { c.read(GCS_RESULTSTR)? } else { String::new() };
    let text = if flags & GCS_COMPSTR.0 != 0 {
        c.read(GCS_COMPSTR).unwrap_or_default()
    } else if !commit.is_empty() {
        String::new()
    } else {
        FIELD.with_borrow(|s| s.text.clone())
    };
    let units = unsafe { ImmGetCompositionStringW(c.1, GCS_CURSORPOS, None, 0) };
    drop(c);
    let pos = cursor(&text, units);
    FIELD.with_borrow_mut(|s| {
        s.active = true;
        s.text = text;
        s.cursor = pos;
    });
    redraw(h, commit);
    Some(LRESULT(0))
}
fn character(high: &mut Option<u16>, unit: u16) -> Option<char> {
    if (0xd800..=0xdbff).contains(&unit) {
        *high = Some(unit);
        return None;
    }
    if let Some(a) = high.take().filter(|_| (0xdc00..=0xdfff).contains(&unit)) {
        return char::decode_utf16([a, unit]).next()?.ok();
    }
    char::from_u32(unit as u32)
}
pub(super) unsafe fn message(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !matches!(
        msg,
        WM_IME_SETCONTEXT
            | WM_IME_STARTCOMPOSITION
            | WM_IME_COMPOSITION
            | WM_IME_ENDCOMPOSITION
            | WM_IME_NOTIFY
            | WM_KEYDOWN
            | WM_CHAR
            | WM_KILLFOCUS
            | WM_SETFOCUS
            | WM_INPUTLANGCHANGE
    ) || !owns(h)
    {
        return None;
    }
    match msg {
        WM_IME_SETCONTEXT if wp.0 != 0 => {
            // Only suppress the legacy composition box, never the candidates.
            let lp = LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
            return Some(DefWindowProcW(h, msg, wp, lp));
        }
        WM_IME_STARTCOMPOSITION => {
            FIELD.with_borrow_mut(|s| s.active = true);
            position(h);
            return Some(LRESULT(0));
        }
        WM_IME_COMPOSITION => return partial(h, lp.0 as u32),
        WM_IME_ENDCOMPOSITION | WM_KILLFOCUS => cancel(h),
        WM_SETFOCUS | WM_INPUTLANGCHANGE => position(h),
        WM_IME_NOTIFY if matches!(wp.0 as u32, IMN_OPENCANDIDATE | IMN_CHANGECANDIDATE) => {
            if focused(h) {
                FIELD.with_borrow_mut(|s| s.lists |= candidate_lists(lp.0 as u32));
                position(h);
            }
        }
        WM_IME_NOTIFY if wp.0 as u32 == IMN_CLOSECANDIDATE => {
            FIELD.with_borrow_mut(|s| s.lists &= !candidate_lists(lp.0 as u32));
        }
        WM_KEYDOWN if FIELD.with_borrow(|s| s.active) => return Some(DefWindowProcW(h, msg, wp, lp)),
        WM_CHAR => {
            let ch = FIELD.with_borrow_mut(|s| character(&mut s.high, wp.0 as u16));
            if let Some(c) = ch.filter(|c| !c.is_control() || !FIELD.with_borrow(|s| s.active)) {
                crate::push(crate::Ev::Fly(h.0 as isize, FlyEv::Char(c)));
            }
            return Some(LRESULT(0));
        }
        _ => {}
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_does_not_change_search_or_run_commands() {
        let a = HWND(11 as *mut _);
        let b = HWND(12 as *mut _);
        attach(a);
        let query = "测";
        FIELD.with_borrow_mut(|s| {
            s.text = "shi".into();
            s.active = true;
            s.cursor = 2;
        });
        assert_eq!(inline(query), "测shi");
        cancel(a);
        assert_eq!(inline(query), query);
        assert_eq!(append(query, "试\r\n\t\u{8}😊ok", 3), "测试😊");
        assert_eq!(append(query, "试", 1), "测");
        attach(b);
        detach(a);
        assert!(owns(b) && !owns(a));
        detach(b);
        assert!(!owns(b));
    }
    #[test]
    fn ime_client_coordinates_and_utf16_boundaries() {
        // PR 12 zoom fixture, expressed in this renderer's scaled offsets.
        let zoom = pixels((80., 10., 18.), (1.9, 20. + 20. / 1.9, 10. + 10. / 1.9));
        assert_eq!(zoom.left, 210);
        assert_eq!((zoom.top + zoom.bottom) / 2, 48);
        for dpi in [0.8, 1., 1.25, 1.5, 1.75, 2., 2.5, 3.] {
            for z in [0.935, 0.975, 1., 1.08] {
                let pos = pixels((335., 19., 18.), (dpi * z, 18., 11.));
                assert!((pos.left as f32 - 353. * dpi * z).abs() <= 0.5);
                assert!((pos.top as f32) < 30. * dpi * z && pos.bottom as f32 > 30. * dpi * z);
            }
        }
        let mut high = None;
        assert_eq!(character(&mut high, 0xd83d), None);
        assert_eq!(character(&mut high, 0xde00), Some('😀'));
        assert_eq!(character(&mut high, 0xdc08), None);
        assert_eq!(character(&mut high, 0xd83d), None);
        assert_eq!(character(&mut high, '字' as u16), Some('字'));
        let s = "中😀ab";
        for (n, i) in [(0, 0), (1, 3), (2, 3), (3, 7), (4, 8), (5, 9), (-1, 9)] {
            assert_eq!(cursor(s, n), i);
        }
    }

    #[test]
    fn candidate_masks_and_nested_notifies_do_not_reenter() {
        for (hint, expected) in [(0, 1), (2, 2), (5, 5), (16, 1), (0xffff, 15)] {
            assert_eq!(candidate_lists(hint), expected);
        }
        let first = Positioning::enter().unwrap();
        assert!(Positioning::enter().is_none());
        assert!(Positioning::enter().is_none());
        drop(first);
        assert!(Positioning::enter().is_some());
        let h = HWND(23 as *mut _);
        attach(h);
        FIELD.with_borrow_mut(|s| s.lists = 0b1111);
        unsafe {
            message(h, WM_IME_NOTIFY, WPARAM(IMN_CLOSECANDIDATE as usize), LPARAM(0b0101));
        }
        assert_eq!(FIELD.with_borrow(|s| s.lists), 0b1010);
        cancel(h);
        assert_eq!(FIELD.with_borrow(|s| s.lists), 0);
        detach(h);
    }

    #[test]
    #[ignore = "Windows IMM readback on a dedicated test window"]
    fn ime_native_anchor_live() {
        unsafe {
            let h = super::super::create_window(false).unwrap();
            SetWindowPos(h, None, 20, 40, 650, 420, SWP_NOZORDER | SWP_NOACTIVATE).unwrap();
            attach(h);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(h);
            assert_eq!(GetFocus(), h);
            let context = Context::get(h).expect("no Windows input context");
            for dpi in [1., 1.25, 1.5, 1.75, 2., 3.] {
                FIELD.with_borrow_mut(|s| s.anchor = (123., 32., 17.));
                let view = (dpi, 10., 8.);
                placed(h, view);
                let expected = pixels((123., 32., 17.), view);
                SendMessageW(h, WM_IME_STARTCOMPOSITION, WPARAM(0), LPARAM(0));
                let mut result = CANDIDATEFORM::default();
                let read = ImmGetCandidateWindow(context.1, 0, &mut result).as_bool();
                println!(
                    "scale={dpi} read={read} mode={} position={:?} exclusion={:?}",
                    result.dwStyle, result.ptCurrentPos, result.rcArea
                );
                assert!(read && result.dwStyle == CFS_EXCLUDE);
                assert_eq!(result.ptCurrentPos.x, expected.left);
                assert_eq!(result.rcArea, expected);
                for (notification, bits, expected_mask) in [
                    (IMN_OPENCANDIDATE, 2, 2),
                    (IMN_CHANGECANDIDATE, 4, 6),
                    (IMN_CLOSECANDIDATE, 6, 0),
                    (IMN_CHANGECANDIDATE, 0, 1),
                ] {
                    SendMessageW(h, WM_IME_NOTIFY, WPARAM(notification as usize), LPARAM(bits));
                    assert_eq!(FIELD.with_borrow(|s| s.lists), expected_mask);
                }
                let count = crate::EVENTS.with_borrow(|q| q.len());
                SendMessageW(h, WM_KEYDOWN, WPARAM(27), LPARAM(0));
                SendMessageW(h, WM_CHAR, WPARAM(13), LPARAM(0));
                assert_eq!(crate::EVENTS.with_borrow(|q| q.len()), count);
                SendMessageW(h, WM_IME_ENDCOMPOSITION, WPARAM(0), LPARAM(0));
                assert!(!FIELD.with_borrow(|s| s.active));
            }
            drop(context);
            DestroyWindow(h).unwrap();
            assert!(!owns(h));
        }
    }
}
