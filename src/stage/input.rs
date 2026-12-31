//! 接收切换器投递、桌面点击和侧栏消息。在窗口过程里只保留投递时坐标，交互由 UI 线程分发。
use super::{
    activate_stage, cancel, contains, cursor, enabled, split, timer, Id, Rail, Scroll, CLOSE, EDGE, FOLLOW, LIMIT,
    RAILS, RESTORE_CHECK, RETURN, SETTLE, START,
};
use crate::shell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
pub(crate) static TRACK_TAP: AtomicBool = AtomicBool::new(false);
static SERIAL: AtomicUsize = AtomicUsize::new(0);
static CHECKING: AtomicBool = AtomicBool::new(false);
// The keyboard switcher runs on a different UI thread. Keep the selection
// in-process, post only a wakeup, and consume the newest request on the rail.
pub(super) const PICK: u32 = WM_APP + 76;
struct Pick {
    window: usize,
    owner: u32,
    focus: shell::FocusRequest,
}
static PICKS: std::sync::Mutex<(usize, Option<Pick>)> = std::sync::Mutex::new((0, None));

pub(super) fn pick_host(h: HWND) {
    *PICKS.lock().unwrap_or_else(|e| e.into_inner()) = (h.0 as usize, None);
}
pub(crate) fn from_switcher(h: HWND) -> bool {
    if !TRACK_TAP.load(Ordering::Relaxed) {
        return false;
    }
    let owner = shell::window_pid(h);
    if !Id(h, owner).marked() {
        return false;
    }
    let mut route = PICKS.lock().unwrap_or_else(|e| e.into_inner());
    let host = HWND(route.0 as _);
    if host.is_invalid() || (route.1.is_none() && unsafe { PostMessageW(host, PICK, WPARAM(0), LPARAM(0)) }.is_err()) {
        return false;
    }
    route.1 = Some(Pick { window: h.0 as usize, owner, focus: shell::FocusRequest::claim() });
    true
}
fn take_pick(h: HWND) {
    let pick = {
        let mut route = PICKS.lock().unwrap_or_else(|e| e.into_inner());
        if route.0 != h.0 as usize {
            return;
        }
        route.1.take()
    };
    let Some(pick) = pick else {
        return;
    };
    let id = Id(HWND(pick.window as _), pick.owner);
    if !pick.focus.current() || !id.valid() {
        return;
    }
    if !activate_stage(id, Some(pick.focus), || None) && pick.focus.current() && id.valid() {
        // The app may have changed its own window state while the key was down.
        shell::restore(id.0);
        if pick.focus.current() && id.valid() {
            shell::focus_window(id.0);
        }
    }
}
const WALLPAPER: u32 = WM_APP + 75;
thread_local! {
    static DOWN: std::cell::Cell<Option<(POINT, Instant)>> = const { std::cell::Cell::new(None) };
}

// UI 线程关闭或更换消息窗口时，同时作废异步命中结果和未完成的按下手势。
pub(super) fn cancel_tap() {
    SERIAL.fetch_add(1, Ordering::Relaxed);
    DOWN.take();
}

#[test]
fn cancel_tap_expires_both_pressed_point_and_pending_result() {
    let serial = SERIAL.load(Ordering::Relaxed);
    DOWN.set(Some((POINT::default(), Instant::now())));
    cancel_tap();
    assert!(DOWN.get().is_none());
    assert_ne!(serial, SERIAL.load(Ordering::Relaxed));
}

fn desktop_surface(p: POINT) -> bool {
    unsafe {
        let h = WindowFromPoint(p);
        crate::is_desktop(GetAncestor(h, GA_ROOT))
            && matches!(crate::class_of(h).as_str(), "SysListView32" | "SHELLDLL_DefView" | "WorkerW" | "Progman")
    }
}
// SAFETY: 调用线程已初始化 COM，辅助功能对象只在本次调用内使用并于反初始化前释放。
pub(super) unsafe fn blank(p: POINT) -> bool {
    use windows::Win32::UI::Accessibility::{AccessibleObjectFromPoint, ROLE_SYSTEM_LIST};
    if !desktop_surface(p) {
        return false;
    }
    let h = WindowFromPoint(p);
    if crate::class_of(h) != "SysListView32" {
        return true;
    }
    let mut obj = None;
    let mut child = windows::core::VARIANT::default();
    if AccessibleObjectFromPoint(p, &mut obj, &mut child).is_err() {
        return false;
    }
    // 只接受桌面列表自身，子项或命中失败都不能触发桌面切换。
    i32::try_from(&child) == Ok(CHILDID_SELF as i32)
        && obj.and_then(|o| o.get_accRole(&child).ok()).and_then(|v| i32::try_from(&v).ok())
            == Some(ROLE_SYSTEM_LIST as i32)
}
pub(super) fn click(a: POINT, b: POINT, ms: u128) -> bool {
    ms < 500 && a.x.abs_diff(b.x) < 4 && a.y.abs_diff(b.y) < 4
}
pub(crate) fn tap(p: POINT, down: bool) {
    if !enabled() {
        return;
    }
    let seq = SERIAL.fetch_add(1, Ordering::Relaxed) + 1;
    if down {
        DOWN.set(desktop_surface(p).then(|| (p, Instant::now())));
        return;
    }
    let Some((a, t)) = DOWN.take() else {
        return;
    };
    if !click(a, p, t.elapsed().as_millis())
        || !desktop_surface(p)
        || [VK_SHIFT, VK_CONTROL, VK_MENU].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
    {
        return;
    }
    let Some(host) = RAILS.with(|v| {
        v.borrow().iter().find(|r| !r.blocked && r.engaged && contains(r.screen, p)).map(|r| r.host.0 as usize)
    }) else {
        return;
    };
    if CHECKING.swap(true, Ordering::Acquire) {
        return;
    }
    // Explorer accessibility providers can stall. Keep both UI and input threads free.
    if std::thread::Builder::new()
        .spawn(move || unsafe {
            use windows::Win32::System::Com::*;
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() {
                let ok = blank(p) && (a == p || blank(a));
                CoUninitialize();
                if ok && t.elapsed().as_millis() < 650 && SERIAL.load(Ordering::Relaxed) == seq {
                    let _ = PostMessageW(HWND(host as *mut _), WALLPAPER, WPARAM(seq), LPARAM(0));
                }
            }
            CHECKING.store(false, Ordering::Release);
        })
        .is_err()
    {
        CHECKING.store(false, Ordering::Release);
    }
}

// SAFETY: 注册于 Stage 边缘窗口，仅在所属 UI 线程接收系统分发的窗口消息，异步事件不持有消息内存。
pub(super) unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        crate::genie::WM_HOOK_DOWN | crate::genie::WM_STAGE_UP => {
            crate::push(crate::Ev::StageTap(wp.0 as i32, lp.0 as i32, msg == crate::genie::WM_HOOK_DOWN));
            return LRESULT(0);
        }
        PICK | WALLPAPER | WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_TIMER
        | WM_CAPTURECHANGED | WM_MOUSELEAVE => {
            // Keep the position from delivery, even if the pointer has moved by dispatch.
            let point = match msg {
                WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEWHEEL => {
                    let mut p = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
                    if msg != WM_MOUSEWHEEL && !windows::Win32::Graphics::Gdi::ClientToScreen(h, &mut p).as_bool() {
                        return LRESULT(0);
                    }
                    Some(p)
                }
                _ => None,
            };
            crate::push(crate::Ev::Stage(h, msg, wp.0, point));
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

#[test]
fn missing_host_cannot_take_or_complete_a_drag() {
    let mut rail = Rail::for_host(
        HWND::default(),
        crate::display::Display {
            id: Default::default(),
            rect: super::rect(0, 0, 720, 1280),
            scale: 1.,
            primary: true,
        },
    );
    let id = Id(HWND::default(), 1);
    let point = POINT::default();
    rail.begin_drag(id, point);
    assert!(rail.drag.is_none());
    rail.drag = Some((id, point));
    assert!(rail.finish_drag().is_none());
    assert!(rail.drag.is_none());
}

#[test]
fn stale_slot_cannot_select_or_split_a_different_group() {
    let mut rail = Rail::for_host(
        HWND::default(),
        crate::display::Display {
            id: Default::default(),
            rect: super::rect(0, 0, 1920, 1080),
            scale: 1.,
            primary: true,
        },
    );
    let entry = |n: u32| super::Entry {
        id: Id(HWND(n as usize as *mut _), n),
        bounds: super::rect(0, 0, 800, 600),
        title: n.to_string(),
        app: n.to_string(),
        layout: None,
    };
    let current = entry(2).id;
    rail.groups = vec![vec![entry(1)], vec![entry(2), entry(3)]];
    rail.visible = 1;
    rail.reveal.v = 1.;
    rail.rows.opacity[0] = 1.;
    rail.rows.ids[0] = Some(current);
    let slot = rail.slot(0);
    let point = POINT { x: (slot.left + slot.right) / 2, y: (slot.top + slot.bottom) / 2 };
    assert_eq!(rail.index(point), Some(0));

    for old in [None, Some(entry(1).id), Some(Id(current.0, 99))] {
        rail.cards[0] = old.map(|id| (id, super::Pose::new(slot)));
        assert!(rail.presented_target(point).is_none());
        assert!(!rail.split_presented(point));
        assert_eq!(rail.groups[1].len(), 2);
    }
    rail.cards[0] = Some((current, super::Pose::new(slot)));
    let picked = rail.presented_target(point).unwrap();
    let mut switched = rail.groups.clone();
    assert!(super::select(&mut switched, picked, false));
    assert_eq!(switched[0][0].id, current);
    assert_eq!(switched[0][1].id, entry(3).id);
    assert!(rail.split_presented(point));
    assert_eq!(rail.groups[1][0].id, current);
    assert_eq!(rail.groups[2][0].id, entry(3).id);
}

#[test]
#[ignore = "only on the private desktop created by tools/overdrive/isolate.py"]
fn capture_ownership_live() {
    crate::platform::require_fixture_desktop();
    let screen = crate::display::Display::primary();
    let mut rail = Rail::new(screen).unwrap();
    let other = Rail::new(screen).unwrap();
    let id = Id(rail.host, std::process::id());
    rail.open = true;
    rail.area = rail.screen;
    rail.visible = 1;
    rail.reveal.v = 1.;
    rail.rows.opacity[0] = 1.;
    rail.rows.ids[0] = Some(id);
    let slot = rail.slot(0);
    let point =
        POINT { x: rail.area.left + (slot.left + slot.right) / 2, y: rail.area.top + (slot.top + slot.bottom) / 2 };

    // SAFETY: 两个测试窗口都属于当前隔离桌面和线程。只切换捕获，不移动指针或模拟鼠标输入。
    unsafe {
        assert!(GetCapture().is_invalid());
        rail.cards[0] = Some((Id(other.host, id.1), super::Pose::new(slot)));
        rail.event_at(WM_LBUTTONDOWN, 0, Some(point));
        assert!(rail.drag.is_none() && GetCapture().is_invalid());
        rail.cards[0] = Some((id, super::Pose::new(slot)));
        rail.event_at(WM_LBUTTONDOWN, 0, Some(point));
        assert_eq!(GetCapture(), rail.host);
        rail.event_at(WM_CAPTURECHANGED, 0, Some(point));
        assert_eq!(rail.drag, Some((id, point)));
        rail.collapse();
        assert!(rail.drag.is_none() && GetCapture().is_invalid());

        rail.begin_drag(id, point);
        SetCapture(other.host);
        assert_eq!(GetCapture(), other.host);
        assert!(rail.finish_drag().is_none());
        rail.begin_drag(id, point);
        assert!(rail.drag.is_none());
        rail.collapse();
        assert_eq!(GetCapture(), other.host);
        ReleaseCapture().unwrap();

        rail.begin_drag(id, point);
        assert_eq!(rail.finish_drag(), Some((id, point)));
        assert!(GetCapture().is_invalid());
    }
}

impl Rail {
    fn presented_target(&self, point: POINT) -> Option<Id> {
        // 新行可能已经排好，但宿主提交失败时用户看到的仍是旧卡片。只接受同一窗口及进程。
        let slot = self.index(point)?;
        let shown = self.cards[slot]?.0;
        self.rows.ids[slot].filter(|id| *id == shown)
    }

    fn split_presented(&mut self, point: POINT) -> bool {
        self.presented_target(point).is_some_and(|id| split(&mut self.groups, id))
    }

    fn begin_drag(&mut self, id: Id, point: POINT) {
        self.drag = None;
        if crate::platform::capture::try_capture(self.host) {
            if self.wide() {
                self.scroll.goal = self.scroll.at;
                self.scroll.velocity = 0.;
            }
            self.drag = Some((id, point));
        }
    }

    pub(super) fn finish_drag(&mut self) -> Option<(Id, POINT)> {
        let drag = self.drag.take()?;
        crate::platform::capture::release_if_owned(self.host).then_some(drag)
    }

    #[cfg(test)]
    pub(super) fn event(&mut self, msg: u32, wp: usize) {
        self.event_at(msg, wp, None);
    }
    pub(super) fn event_at(&mut self, msg: u32, wp: usize, point: Option<POINT>) {
        if self.blocked {
            return;
        }
        let p = point.unwrap_or_else(cursor);
        match msg {
            WALLPAPER
                if wp == SERIAL.load(Ordering::Relaxed)
                    && crate::is_desktop(unsafe { GetForegroundWindow() })
                    && !crate::desktop_slide::active()
                    && !crate::desktop_raised()
                    && !crate::overview::awake() =>
            {
                self.scan();
                self.wallpaper(true);
            }
            WM_MOUSEMOVE => {
                // 移动消息排队期间侧栏可能已离开指针，别用迟到的事件反转收起动画。
                if self.closing && self.drag.is_none() && self.outside(p) {
                    return;
                }
                cancel(self.host, CLOSE);
                unsafe {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.host,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                }
                if !self.open {
                    timer(self.host, EDGE, 90);
                } else {
                    let hot = self.index(p);
                    if self.hot != hot || self.closing {
                        if hot.is_some() && self.arc() {
                            self.expanded = true;
                        }
                        self.closing = false;
                        self.hot = hot;
                        self.request_frame();
                    }
                }
            }
            WM_MOUSELEAVE => {
                cancel(self.host, EDGE);
                if self.drag.is_none() && self.open {
                    timer(self.host, CLOSE, 95);
                }
            }
            WM_TIMER => {
                cancel(self.host, wp);
                match wp {
                    START => self.begin(),
                    SETTLE => self.sync_sidebar(),
                    RESTORE_CHECK => {
                        if let Some(f) = &mut self.flight {
                            f.waiting = false;
                        }
                    }
                    RETURN if self.peek.is_none() && self.engaged && !self.blocked && self.drag.is_none() => {
                        if self.groups.first().is_some_and(|g| g.iter().all(|e| !e.id.valid()))
                            && crate::is_desktop(unsafe { GetForegroundWindow() })
                            && !crate::desktop_slide::active()
                            && !crate::desktop_slide::recent()
                        {
                            self.scan();
                            if self.groups.first().is_some_and(|g| g[0].id.marked()) {
                                self.apply(true);
                            }
                            if self.open {
                                self.paint();
                            }
                        }
                    }
                    EDGE if !self.open && !self.outside(p) => self.show(),
                    CLOSE if self.open && self.drag.is_none() && self.outside(p) => self.sync_sidebar(),
                    FOLLOW => self.follow(),
                    _ => {}
                }
            }
            WM_LBUTTONDOWN => {
                if !self.open {
                    self.show();
                    return;
                }
                if !self.wide() && p.y < self.area.top + self.px(9.) && self.page > 0 {
                    self.page -= 1;
                    self.paint();
                    return;
                }
                if !self.wide() && p.y >= self.area.bottom - self.px(9.) && self.page + self.visible < self.available()
                {
                    self.page += 1;
                    self.paint();
                    return;
                }
                if let Some(id) = self.presented_target(p) {
                    self.begin_drag(id, p);
                }
            }
            WM_LBUTTONUP => {
                if let Some((id, start)) = self.finish_drag() {
                    // A moving card may have left the press coordinates by release.
                    let Some(i) = self.rows.ids.iter().position(|v| *v == Some(id)) else {
                        return;
                    };
                    if p.x >= self.area.right && contains(self.screen, p) {
                        self.choose(id, true, i);
                    } else if self.index(p) == Some(i) || (start.x.abs_diff(p.x) < 4 && start.y.abs_diff(p.y) < 4) {
                        self.choose(id, unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0, i);
                    }
                    if !contains(self.area, p) {
                        timer(self.host, CLOSE, 320);
                    }
                }
            }
            WM_CAPTURECHANGED => {
                // 旧释放通知可能晚于下一次按下才出队，不能取消新手势。
                if crate::platform::capture::owns_capture(self.host) {
                    return;
                }
                self.drag = None;
                if self.open && !contains(self.area, p) {
                    timer(self.host, CLOSE, 320);
                }
            }
            WM_RBUTTONUP if self.open => {
                if self.split_presented(p) {
                    if self.pending().is_none() {
                        self.apply(true);
                    }
                    self.paint();
                }
            }
            WM_MOUSEWHEEL if self.open && self.drag.is_none() => {
                if self.wide() {
                    let count = self.available();
                    if count == 0 {
                        return;
                    }
                    if !self.arc() {
                        let anchor = self.index_before_expand(p).min(count - 1);
                        // Start on page zero so a fourth-card wheel gesture cannot
                        // drop the top compact card before the arc has opened.
                        let start = if count > LIMIT { anchor.min(2) } else { anchor };
                        self.scroll = Scroll { at: start as f32, goal: anchor as f32, velocity: 0. };
                    }
                    self.expanded = true;
                    self.scroll.wheel((wp >> 16) as i16, count);
                    self.closing = false;
                    self.hot = None;
                    self.request_frame();
                    return;
                }
                let old = self.page;
                self.page = if (wp >> 16) as i16 > 0 {
                    old.saturating_sub(1)
                } else {
                    (old + 1).min(self.available().saturating_sub(self.visible))
                };
                if self.page != old {
                    self.paint();
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn event(h: HWND, msg: u32, wp: usize, point: Option<POINT>) {
    if msg == PICK {
        take_pick(h);
        return;
    }
    RAILS.with(|v| {
        if let Some(r) = v.borrow_mut().iter_mut().find(|r| r.host == h) {
            r.event_at(msg, wp, point);
        }
    });
}
