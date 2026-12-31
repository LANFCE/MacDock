//! UI 线程唯一的位置事件合并器。首个事件确定截止时间，后续事件不会推迟它。
use std::cell::Cell;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

pub(crate) const TIMER: usize = 0x464D;
const PERIOD: Duration = Duration::from_millis(45);
const MAX_DELAY: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Default)]
struct Gate {
    first: Option<Instant>,
    armed: bool,
}

impl Gate {
    fn mark(&mut self, now: Instant) -> bool {
        if self.first.is_some() {
            return false;
        }
        self.first = Some(now);
        true
    }

    fn due(self, now: Instant, busy: bool) -> bool {
        self.first.is_some_and(|first| now.duration_since(first) >= if busy { MAX_DELAY } else { PERIOD })
    }
}

thread_local! {
    static HOOK: Cell<Option<windows::Win32::UI::Accessibility::HWINEVENTHOOK>> = const { Cell::new(None) };
    static HOST: Cell<HWND> = Cell::new(HWND::default());
    static GATE: Cell<Gate> = Cell::new(Gate::default());
}

pub(crate) fn attach(host: HWND) {
    consume();
    if let Some(hook) = HOOK.take() {
        unsafe {
            let _ = windows::Win32::UI::Accessibility::UnhookWinEvent(hook);
        }
    }
    HOST.set(host);
    retry_hook();
}

// 仅 UI 线程注册，生产环境唯一的位置事件入口。返回本次刷新是否需要补发背景通知。
pub(crate) fn retry_hook() -> bool {
    if HOST.get().is_invalid() || HOOK.get().is_some() {
        return false;
    }
    unsafe {
        let hook = windows::Win32::UI::Accessibility::SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(super::on_win_event),
            0,
            0,
            WINEVENT_SKIPOWNPROCESS,
        );
        if !hook.is_invalid() {
            HOOK.set(Some(hook));
        }
    }
    true
}

pub(crate) fn changed(h: HWND) {
    #[cfg(test)]
    crate::windowing::fullscreen::snapshot::metrics::hook();
    let host = HOST.get();
    if host.is_invalid() || GATE.get().first.is_some() {
        return;
    }
    // 只处理顶层窗口。常规前台窗口也会影响 Stage 的常驻侧栏。
    if unsafe { GetAncestor(h, GA_ROOT) } != h {
        return;
    }
    request();
}

pub(super) fn request() {
    let host = HOST.get();
    let mut gate = GATE.get();
    if host.is_invalid() || !gate.mark(Instant::now()) {
        return;
    }
    // SAFETY: 仅 UI 线程在主 Dock 的 HWND 上持有此计时器，退出前解除。
    gate.armed = unsafe { SetTimer(host, TIMER, PERIOD.as_millis() as u32, None) } != 0;
    GATE.set(gate);
    if !gate.armed {
        // 唤醒 GetMessage，改由循环中的有界等待处理；队列满时本就有消息待处理。
        unsafe {
            let _ = PostMessageW(host, WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
}

pub(crate) fn timer(host: HWND) {
    if HOST.get() == host {
        let mut gate = GATE.get();
        if gate.armed {
            unsafe {
                let _ = KillTimer(host, TIMER);
            }
            gate.armed = false;
            GATE.set(gate);
        }
    }
}

pub(crate) fn due(busy: bool) -> bool {
    GATE.get().due(Instant::now(), busy)
}

// 仅在本应阻塞的空闲分支调用。计时器失败或旧 WM_TIMER 提早到达时不丢尾帧。
pub(crate) fn wait_if_pending(busy: bool) -> bool {
    let gate = GATE.get();
    let Some(first) = gate.first else { return false };
    let delay = (if busy { MAX_DELAY } else { PERIOD }).saturating_sub(first.elapsed());
    if delay.is_zero() {
        return true;
    }
    if gate.armed {
        return false;
    }
    unsafe { MsgWaitForMultipleObjectsEx(None, delay.as_millis() as u32 + 1, QS_ALLINPUT, MWMO_INPUTAVAILABLE).0 != 0 }
}

pub(crate) fn consume() -> bool {
    let prev = GATE.take();
    if prev.armed {
        unsafe {
            let _ = KillTimer(HOST.get(), TIMER);
        }
    }
    prev.first.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn burst_is_bounded_and_does_not_lose_the_tail() {
        let mut g = Gate::default();
        let t = Instant::now();
        let mut fired = vec![];
        for ms in 0..1000 {
            let now = t + Duration::from_millis(ms);
            g.mark(now);
            if g.due(now, false) {
                fired.push(ms);
                g = Gate::default();
            }
        }
        assert_eq!(fired.len(), 21);
        assert!(g.due(t + Duration::from_millis(1045), false));
    }

    #[test]
    fn animation_defers_but_cannot_starve_geometry() {
        let t = Instant::now();
        let mut g = Gate::default();
        g.mark(t);
        assert!(!g.due(t + PERIOD, true));
        assert!(g.due(t + PERIOD, false));
        assert!(g.due(t + MAX_DELAY, true));
        GATE.set(g);
        assert!(consume());
        assert!(!consume());
        assert!(!due(false));
    }
}
#[cfg(test)]
mod live {
    use super::*;
    use crate::runtime::geometry;
    use crate::windowing::fullscreen::snapshot::{metrics, scan};
    use windows::Win32::Foundation::HWND;
    /// 仅由隔离桌面运行器调用。测试借用 STATIC，不触碰用户窗口和配置。
    #[test]
    #[ignore = "requires isolated Windows desktop"]
    fn timer_live() {
        use std::time::{Duration, Instant};
        use windows::{core::w, Win32::Foundation::HINSTANCE};
        assert!(std::env::var("OD_TEST_DESKTOP").is_ok_and(|s| s.starts_with("ODStage_")));
        unsafe {
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Geometry"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                HWND::default(),
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
            .unwrap();
            geometry::attach(h);
            assert!(!geometry::retry_hook(), "missing WinEvent hook");
            metrics::take();
            let emit = || crate::runtime::on_win_event(Default::default(), EVENT_OBJECT_LOCATIONCHANGE, h, 0, 0, 0, 0);
            for _ in 0..1000 {
                emit();
            }
            let start = Instant::now();
            let mut msg = MSG::default();
            while !PeekMessageW(&mut msg, h, WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                assert!(start.elapsed() < Duration::from_secs(2));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(msg.wParam.0, geometry::TIMER);
            geometry::timer(h);
            while !geometry::due(false) {
                assert!(start.elapsed() < Duration::from_secs(2));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(geometry::consume());
            assert!(!geometry::consume());
            assert!(scan(None, &mut Default::default()).unwrap().owners().all(|o| o.hwnd != h));
            let c = metrics::take();
            assert_eq!((c.hooks, c.scans.len(), c.moves), (1000, 1, 0));
            emit();
            assert!(geometry::consume()); // 前台事件已处理
            geometry::timer(h); // 旧队列中的定时器不能重开扫描
            assert!(!geometry::due(false));
            emit();
            geometry::attach(HWND::default());
            assert!(!geometry::consume());
            DestroyWindow(h).unwrap();
        }
    }
}
