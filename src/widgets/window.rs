//! 组件窗口注册、Win32 消息分派、定时器和 UI 线程退出清理。
use crate::platform::capture::{owns_capture, release_if_owned, try_capture};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::widget_data::{self, WM_WIDGET_DATA};
use super::{
    each, layout_changed, refresh_wallpaper, reload, with, Act, WidgetMenu, Widgets, EDITING, PROBE_CARD, RAISED, SNAP,
    STARTED, STATE, TIMER_LAYOUT, TIMER_LIGHT, TIMER_LYRIC, TIMER_SKY, TIMER_TICK, TIMER_TRANSITION, TIMER_WALLPAPER,
    WALL_DELAYS, WINDOW_MOTION, WM_LEAVE_CARD,
};
use crate::platform::window::{layered, LayerKind};

fn client_xy(lp: LPARAM) -> (f32, f32) {
    ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32)
}

fn begin_press(h: HWND, x: f32, y: f32, p: POINT) {
    if !try_capture(h) {
        return;
    }
    SNAP.with(|n| {
        let mut neighbours = n.borrow_mut();
        neighbours.clear();
        each(|w| {
            if w.hwnd != h && !w.rects.is_empty() {
                neighbours.push(w.card());
            }
        });
    });
    let started = with(h, |w| {
        w.transition(true);
        w.finish_light();
        // 准备卡片时可能同步关闭窗口或转移捕获，只在仍持有时开始拖动。
        if !owns_capture(h) {
            return false;
        }
        w.minus_down = w.minus(x, y);
        w.dragging = true;
        w.drag_moved = false;
        w.drag_start = (p.x, p.y);
        w.initial_pos = w.pos;
        true
    });
    if started != Some(true) {
        release_if_owned(h);
    }
}

#[test]
#[ignore = "isolated desktop: transfer capture between two synthetic, hidden widget windows"]
fn widget_capture_handoff_live() {
    use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
    crate::platform::require_fixture_desktop();

    STARTED.set(true);
    assert!(resize_hosts(2, true, make_window));
    let (first, second) = STATE.with_borrow(|cards| (cards[0].hwnd, cards[1].hwnd));
    assert!(try_capture(second));
    begin_press(first, 10., 10., POINT::default());
    assert!(owns_capture(second));
    assert!(!with(first, |w| w.dragging).unwrap());
    assert!(release_if_owned(second));
    begin_press(first, 10., 10., POINT::default());
    assert!(owns_capture(first));
    assert!(with(first, |w| w.dragging).unwrap());
    // 仅测试代码模拟另一控件主动接管。首张卡片收到 WM_CAPTURECHANGED 时不能释放第二张的捕获。
    unsafe {
        SetCapture(second);
    }
    assert!(owns_capture(second));
    assert!(!with(first, |w| w.dragging).unwrap());
    assert!(release_if_owned(second));
    shutdown();
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_DESTROY if STARTED.get() => {
            widget_data::forget_notify(h);
            DESTROYED.with_borrow_mut(|closed| closed.push(h));
            finish_destroyed();
        }
        WM_TIMER if wp.0 == TIMER_LIGHT => {
            with(h, |w| w.light_tick());
            return LRESULT(0);
        }
        WM_LEAVE_CARD => {
            with(h, |w| w.pointer_light(None));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_TRANSITION => {
            with(h, |w| w.transition(false));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_SKY => {
            with(h, |w| {
                if !w.light.as_ref().is_some_and(|l| l.ticking) {
                    w.animate_sky(false);
                }
            });
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_LYRIC => {
            with(h, |w| w.render());
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_TICK => {
            each(|w| {
                if !w.rotate_stack() {
                    w.render();
                }
                if w.light.as_ref().is_some_and(|l| !l.ticking && l.last.elapsed().as_secs() >= 5) {
                    // Recover even if a popup or monitor change swallowed WM_MOUSELEAVE.
                    let mut p = POINT::default();
                    if GetCursorPos(&mut p).is_ok() && w.window_at(p) != w.hwnd {
                        w.finish_light();
                    } else if w.sky.is_none() && w.deck.len() < 2 {
                        w.surface = None;
                    }
                }
            });
            return LRESULT(0);
        }
        WM_WIDGET_DATA => {
            each(|w| w.render());
            return LRESULT(0);
        }
        WM_TIMER if matches!(wp.0, TIMER_WALLPAPER | TIMER_LAYOUT) && WINDOW_MOTION.with(|v| v.get()) => {
            // Keep the pending timer, including the final wallpaper refresh.
            // Do not suspend weather, pointer lighting or card transitions.
            SetTimer(h, wp.0, 220, None);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_WALLPAPER => {
            let _ = KillTimer(h, TIMER_WALLPAPER);
            let refresh = with(h, |w| {
                if w.wall_step >= WALL_DELAYS.len() {
                    return false;
                }
                w.wall_step += 1;
                if let Some(&delay) = WALL_DELAYS.get(w.wall_step) {
                    SetTimer(h, TIMER_WALLPAPER, delay, None);
                }
                true
            });
            if refresh == Some(true) {
                refresh_wallpaper();
            } else if refresh.is_none() {
                SetTimer(h, TIMER_WALLPAPER, 120, None);
            }
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_LAYOUT => {
            let _ = KillTimer(h, TIMER_LAYOUT);
            if layout_changed() {
                reload();
            }
            return LRESULT(0);
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            if msg == WM_SETTINGCHANGE && with(h, |w| w.primary) == Some(true) && wp.0 == 0x14
            /* SPI_SETDESKWALLPAPER */
            {
                // Coalesce duplicate notifications without starving the first sample.
                with(h, |w| {
                    if w.wall_step != 0 {
                        w.wall_step = 0;
                        if SetTimer(h, TIMER_WALLPAPER, WALL_DELAYS[0], None) == 0 {
                            w.wall_step = WALL_DELAYS.len();
                        }
                    }
                });
            }
            if (msg != WM_SETTINGCHANGE || wp.0 == SPI_SETWORKAREA.0 as usize)
                && with(h, |w| w.primary && !w.dragging) == Some(true)
            {
                SetTimer(h, TIMER_LAYOUT, 350, None);
            }
            return LRESULT(0);
        }
        WM_WINDOWPOSCHANGING if lp.0 != 0 => {
            // SAFETY: 此消息的非空 LPARAM 是 Win32 提供的可写 WINDOWPOS，仅在当前回调内借用。
            // stay on the desktop: never above another window (with show desktop on, above the desktop window)
            let p = &mut *(lp.0 as *mut WINDOWPOS);
            p.hwndInsertAfter = if RAISED.with(|r| r.get()) { HWND_TOPMOST } else { HWND_BOTTOM };
            p.flags &= !SWP_NOZORDER;
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16 as i32;
            if with(h, |w| w.scroll_stack(delta)) == Some(true) {
                return LRESULT(0);
            }
        }
        WM_LBUTTONDOWN => {
            let (x, y) = client_xy(lp);
            if with(h, |w| !w.dragging && w.tile_at(x, y).is_some()) == Some(true) {
                let mut p = POINT::default();
                if GetCursorPos(&mut p).is_ok() {
                    begin_press(h, x, y, p);
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            with(h, |w| {
                if w.dragging {
                    // the button came up where we never heard of it: end the drag here
                    if wp.0 & 0x0001 == 0 || !owns_capture(h) {
                        w.end_drag();
                    } else {
                        w.drag_to_cursor();
                    }
                } else {
                    w.pointer_light(Some(client_xy(lp)));
                }
            });
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            // a menu or Alt+Tab took the mouse mid-drag: drop the widget where it is
            with(h, |w| w.end_drag());
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if with(h, |w| w.end_drag()).flatten() == Some(false) {
                let (x, y) = client_xy(lp);
                if EDITING.with(|e| e.get()) {
                    if let Some(i) = with(h, |w| (w.minus_down && w.minus(x, y)).then_some(w.index)).flatten() {
                        let (cfg, baseline) = crate::widget_cfg::EditBaseline::load();
                        Widgets::apply_act(cfg, baseline, Act::Remove(i));
                    }
                } else {
                    with(h, |w| w.click(x, y));
                }
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let version = crate::widget_cfg::saves();
            let (cfg, baseline) = crate::widget_cfg::EditBaseline::load();
            if let Some((hwnd, dpi, index)) = with(h, |w| (w.hwnd, w.s as f64, w.index)) {
                let mut page = WidgetMenu::Root;
                while crate::widget_cfg::saves() == version {
                    let (entries, acts) = Widgets::build_context_menu(&cfg, index, page);
                    let chosen = crate::menu::popup(hwnd, &entries, crate::menu::Anchor::Point(p.x, p.y), dpi);
                    if crate::widget_cfg::saves() != version || with(h, |w| w.index) != Some(index) {
                        break;
                    }
                    match chosen.and_then(|n| acts.get(n).copied()).flatten() {
                        Some(Act::Page(next)) => page = next,
                        Some(Act::CopyNote) => {
                            crate::notes::copy_all(hwnd);
                            break;
                        }
                        Some(act) => {
                            Widgets::apply_act(cfg, baseline, act);
                            break;
                        }
                        None => break,
                    }
                }
            }
            return LRESULT(0);
        }
        WM_NCHITTEST => {
            // tiles take clicks; the margins and gaps fall through to the desktop
            let (sx, sy) = client_xy(lp);
            if let Some((_, r)) = PROBE_CARD.with(|slot| slot.get()).filter(|(hwnd, _)| *hwnd == h) {
                let inside = (r.left..r.right).contains(&(sx as i32)) && (r.top..r.bottom).contains(&(sy as i32));
                return LRESULT(if inside { HTCLIENT as isize } else { HTTRANSPARENT as isize });
            }
            let hit = with(h, |w| w.tile_at(sx - w.pos.0 as f32, sy - w.pos.1 as f32)).flatten();
            return LRESULT(if hit.is_some() { HTCLIENT as isize } else { HTTRANSPARENT as isize });
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

fn take_cards() -> Vec<Widgets> {
    if !STARTED.replace(false) {
        return Vec::new();
    }
    STATE.take()
}

thread_local! {
    static DESTROYED: std::cell::RefCell<Vec<HWND>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn has_media(cards: &[Widgets]) -> bool {
    cards.iter().any(|card| card.deck.iter().any(|(_, tile)| tile.kind == "now_playing"))
}

pub(super) fn sync_media() {
    let wanted = STATE.with_borrow(|cards| has_media(cards));
    let _ = widget_data::media(wanted);
}

pub(super) fn finish_destroyed() {
    if DESTROYED.with_borrow(Vec::is_empty) {
        return;
    }
    let removed = STATE.with(|state| {
        let mut cards = state.try_borrow_mut().ok()?;
        let closed = DESTROYED.take();
        let before = cards.len();
        cards.retain(|card| !closed.contains(&card.hwnd));
        if before == cards.len() {
            return None;
        }
        let promoted = cards.first_mut().filter(|card| !card.primary).map(|card| {
            card.primary = true;
            (card.hwnd, card.paused)
        });
        Some(promoted)
    });
    let Some(promoted) = removed else { return };
    if let Some((h, paused)) = promoted {
        widget_data::set_notify(h);
        if !paused {
            start_tick(h);
        }
    }
    sync_media();
}

pub(super) fn start_tick(h: HWND) {
    // SAFETY: 只由拥有该组件窗口的 UI 线程设置，销毁窗口时系统撤销计时器。
    if unsafe { SetTimer(h, TIMER_TICK, super::TICK_MS, None) } == 0 {
        crate::platform::report_error("start widget timer", windows::core::Error::from_win32());
    }
}

/// 创建和销毁均可同步进入 wndproc，期间不能借用 STATE。
pub(super) fn resize_hosts(count: usize, paused: bool, create: impl Fn(usize, bool) -> Option<Widgets>) -> bool {
    let Some((kept, retired)) = STATE.with(|state| {
        let mut cards = state.try_borrow_mut().ok()?;
        let kept = cards.len().min(count);
        Some((kept, cards.split_off(kept)))
    }) else {
        return false;
    };
    if kept == 0 {
        widget_data::set_notify(HWND::default());
    }
    for card in retired.into_iter().rev() {
        destroy_owned(card.hwnd);
    }
    for index in kept..count {
        let Some(card) = create(index, paused) else { break };
        let h = card.hwnd;
        let accepted = STARTED.get()
            && STATE.with_borrow_mut(|cards| {
                if cards.len() != index {
                    return false;
                }
                cards.push(card);
                true
            });
        if !accepted {
            destroy_owned(h);
            return false;
        }
    }
    STARTED.get()
}

fn destroy_owned(h: HWND) {
    // SAFETY: 再次验证线程与类名，避免误销毁复用的 HWND。
    unsafe {
        if GetWindowThreadProcessId(h, None) != windows::Win32::System::Threading::GetCurrentThreadId() {
            return;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(h, &mut class) as usize;
        if class[..len].iter().copied().eq("MacDockWidgets".encode_utf16()) {
            if let Err(error) = DestroyWindow(h) {
                crate::platform::report_error("destroy widget", error);
            }
        }
    }
}

#[test]
#[ignore = "isolated desktop: synthetic widgets, no real Explorer gesture"]
fn desktop_layer_recovery_live() {
    use super::set_raised;
    crate::platform::require_fixture_desktop();
    STARTED.set(true);
    assert!(resize_hosts(2, true, make_window));
    let (card, empty) = STATE.with_borrow_mut(|cards| {
        cards[0].cfg.tiles = vec![crate::widget_cfg::Tile::new("clock")];
        cards[1].cfg.tiles.clear();
        (cards[0].hwnd, cards[1].hwnd)
    });
    unsafe {
        let before = GetForegroundWindow();
        set_raised(true);
        let raised = || {
            IsWindowVisible(card).as_bool()
                && !IsIconic(card).as_bool()
                && GetWindowLongPtrW(card, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0
        };
        assert!(raised());
        let _ = ShowWindow(card, SW_HIDE);
        assert!(!raised());
        set_raised(true);
        assert!(raised(), "late shell hide must not win against desktop reconciliation");
        assert!(!IsWindowVisible(empty).as_bool(), "do not expose a blank widget host");
        assert_eq!(GetForegroundWindow(), before);
        set_raised(false);
        assert_eq!(GetWindowLongPtrW(card, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize, 0);
        assert!(IsWindowVisible(card).as_bool());
    }
    shutdown();
}

#[test]
fn failed_hosts_do_not_create_slots_or_consume_media() {
    STARTED.set(true);
    assert!(resize_hosts(3, true, |_, _| None));
    assert!(STATE.with_borrow(Vec::is_empty));
    assert!(resize_hosts(3, true, |index, paused| {
        (index == 0).then(|| Widgets::blank(index, HWND::default(), paused))
    }));
    STATE.with_borrow(|cards| {
        assert_eq!(cards.len(), 1);
        assert!(!has_media(cards));
    });
    assert_eq!(take_cards().len(), 1);
}

#[test]
#[ignore = "run alone: permanently shuts down the widget worker in this test process"]
fn hidden_widget_primary_handoff_live() {
    STARTED.set(true);
    assert!(resize_hosts(2, true, make_window));
    let (first, second) = STATE.with_borrow(|cards| (cards[0].hwnd, cards[1].hwnd));
    widget_data::set_notify(first);
    // 同步销毁发生在借用期间。消息返回后只能有一个新的主窗口。
    with(first, |_| unsafe { DestroyWindow(first).unwrap() }).unwrap();
    assert!(with(first, |_| ()).is_none());
    assert!(with(second, |w| w.primary && w.paused).unwrap());
    assert!(resize_hosts(2, true, make_window));
    let last = STATE.with_borrow(|cards| cards[1].hwnd);
    shutdown();
    shutdown();
    assert!(!STARTED.get());
    assert!(STATE.with_borrow(Vec::is_empty));
    unsafe {
        assert!(!IsWindow(second).as_bool());
        assert!(!IsWindow(last).as_bool());
    }
}

/// 仅由消息泵返回后的 UI 线程调用。先取消投递、移出可重入状态，再销毁 HWND。
pub(crate) fn shutdown() {
    super::queue_panel::close_now();
    widget_data::shutdown();
    for card in take_cards() {
        destroy_owned(card.hwnd);
    }
}

#[test]
fn taking_cards_is_idempotent_and_does_not_start_widgets() {
    assert!(take_cards().is_empty());
    assert!(!STARTED.get());
    STARTED.set(true);
    STATE.set(vec![Widgets::blank(0, HWND::default(), false)]);
    assert_eq!(take_cards().len(), 1);
    assert!(!STARTED.get());
    assert!(take_cards().is_empty());
}

/// 未配置卡片时不注册窗口类。下一次 reload 仍可重试创建失败的宿主。
pub(crate) fn start() {
    STARTED.set(true);
    reload();
}

pub(super) fn make_window(index: usize, paused: bool) -> Option<Widgets> {
    // SAFETY: 类名、标题和回调均为静态。构造时收到的同步消息允许查不到尚未登记的 HWND。
    let result = unsafe { layered(w!("MacDockWidgets"), w!("MacDock Widgets"), Some(wndproc), LayerKind::Desktop) };
    match result {
        Ok(hwnd) => Some(Widgets::blank(index, hwnd, paused)),
        Err(error) => {
            crate::platform::report_error("create widget window", error);
            None
        }
    }
}

#[test]
fn hidden_widget_hosts_reuse_the_desktop_class_without_topmost() {
    // 不调用 start 或 reload，避免读取壁纸和用户桌面。两个窗口自始至终隐藏。
    for index in 0..2 {
        let card = make_window(index, true).unwrap();
        let h = card.hwnd;
        unsafe {
            let visible = IsWindowVisible(h).as_bool();
            let style = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
            DestroyWindow(h).unwrap();
            assert!(!visible);
            assert!(style.contains(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE));
            assert!(!style.contains(WS_EX_TOPMOST) && !style.contains(WS_EX_TRANSPARENT));
        }
    }
}
