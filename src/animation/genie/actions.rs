//! 管理被隐藏窗口的身份及动画结束时的最小化、还原和聚焦顺序。
use super::*;

// Hide uses minimize, but only windows visible before Hide should reappear.
static HIDDEN: Mutex<Vec<(isize, u32)>> = Mutex::new(Vec::new());

pub(crate) fn remember_hidden(wins: &[HWND]) {
    if let Ok(mut saved) = HIDDEN.lock() {
        saved.retain(|&(h, pid)| unsafe { IsIconic(hwnd_of(h)).as_bool() } && shell::window_pid(hwnd_of(h)) == pid);
        for &h in wins {
            if !unsafe { IsIconic(h) }.as_bool() {
                let key = (h.0 as isize, shell::window_pid(h));
                if key.1 != 0 && !saved.contains(&key) {
                    saved.push(key);
                }
            }
        }
    }
}

pub(crate) fn take_hidden(wins: &[HWND]) -> Vec<HWND> {
    let Ok(mut saved) = HIDDEN.lock() else { return Vec::new() };
    let mut result = Vec::new();
    for &h in wins {
        if let Some(i) = saved.iter().position(|&(key, _)| key == h.0 as isize) {
            let (_, pid) = saved.swap_remove(i);
            if unsafe { IsIconic(h) }.as_bool() && pid == shell::window_pid(h) {
                result.push(h);
            }
        }
    }
    result
}

#[test]
fn hide_keeps_previously_minimized_windows_out_of_restore() {
    unsafe {
        let make = |style| {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                style,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let a = make(WS_OVERLAPPEDWINDOW);
        let b = make(WS_OVERLAPPEDWINDOW | WS_MINIMIZE);
        let wins = [a, b];
        remember_hidden(&wins);
        SetWindowLongW(a, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_MINIMIZE).0 as i32);
        let result = take_hidden(&wins);
        let again = take_hidden(&wins);
        DestroyWindow(a).unwrap();
        DestroyWindow(b).unwrap();
        assert_eq!(result, [a]);
        assert!(again.is_empty());
    }
}

pub(crate) fn minimize_all(wins: &[HWND]) {
    for &w in wins {
        shell::minimize(w);
    }
}

/// `minimized` is front first. They come back from the back, each put on top of the one before, so they
/// stack the way the genie drew them (Windows may refuse to activate a restored window, leaving it behind).
pub(crate) fn restore_all(front: HWND, minimized: &[HWND]) {
    restore_batch(front, minimized, shell::FocusRequest::claim());
}

fn restore_batch(front: HWND, minimized: &[HWND], focus: shell::FocusRequest) {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};
    for (i, &w) in minimized.iter().enumerate().rev() {
        if minimized[..i].contains(&w) {
            continue;
        }
        if !focus.current() {
            // A newer selection owns foreground and Z order. Preserve the
            // requested restore unless Stage has since parked this window.
            if !crate::stage::parked(w) && unsafe { IsIconic(w) }.as_bool() {
                unsafe {
                    let _ = ShowWindowAsync(w, SW_SHOWNOACTIVATE);
                }
            }
            continue;
        }
        shell::restore(w);
        if focus.current() {
            unsafe {
                let _ = SetWindowPos(w, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
    if !focus.current() || front.is_invalid() {
        return;
    }
    // The first restore may still be queued when we reach the foreground window.
    if !minimized.contains(&front) {
        shell::restore(front);
    }
    if focus.current() {
        shell::focus_window(front);
    }
}

pub(super) fn owners(windows: impl IntoIterator<Item = HWND>) -> Vec<(HWND, u32)> {
    windows.into_iter().map(|w| (w, shell::window_pid(w))).filter(|v| v.1 != 0).collect()
}

/// Commit only commands belonging to windows that survived the animation.
#[derive(Clone)]
pub(super) enum Then {
    Nothing,
    Minimize(Vec<(HWND, u32)>),
    Restore(Vec<(HWND, u32)>, shell::FocusRequest),
}

impl Then {
    pub(super) fn run(self) {
        match self {
            Then::Nothing => {}
            Then::Minimize(w) => {
                for (h, pid) in w {
                    if pid != 0 && shell::window_pid(h) == pid && !crate::stage::parked(h) {
                        shell::minimize(h);
                    }
                }
            }
            Then::Restore(wins, focus) => {
                let live: Vec<_> = wins
                    .into_iter()
                    .filter_map(|(h, pid)| (pid != 0 && shell::window_pid(h) == pid).then_some(h))
                    .collect();
                if let Some(&front) = live.first() {
                    restore_later(front, live, focus);
                }
            }
        }
    }
}

pub(crate) fn restore_async(front: HWND, minimized: Vec<HWND>) {
    restore_later(front, minimized, shell::FocusRequest::claim());
}

// Check again across the thread hop. The GUI can have taken another request
// and the OS can have recycled one of the HWNDs while the worker was queued.
pub(super) fn restore_later(front: HWND, minimized: Vec<HWND>, focus: shell::FocusRequest) {
    let f = (front.0 as isize, shell::window_pid(front));
    let m: Vec<_> = minimized.iter().map(|&h| (h.0 as isize, shell::window_pid(h))).collect();
    let spawned = std::thread::Builder::new().name("genie-restore".into()).spawn(move || {
        let live = |(key, pid)| {
            let h = hwnd_of(key);
            (pid != 0 && shell::window_pid(h) == pid).then_some(h)
        };
        let m: Vec<_> = m.into_iter().filter_map(live).collect();
        if let Some(h) = live(f).or_else(|| m.first().copied()) {
            restore_batch(h, &m, focus);
        }
    });
    if spawned.is_err() {
        restore_batch(front, &minimized, focus);
    }
}
