//! 显示帧与 Win32 消息循环。空闲时在 GetMessageW 阻塞，活动时为消息泵保留时限。
use super::*;

/// 空闲唤醒和连续帧取出的消息遵守同一组快捷键优先级。
fn dispatch(msg: &MSG, config: &Config, overview_key: bool, notices_key: bool) {
    if msg.message == WM_TIMER && msg.wParam.0 == geometry::TIMER {
        geometry::timer(msg.hwnd);
    }
    if msg.message == WM_HOTKEY {
        let id = msg.wParam.0;
        if id == HOTKEY_SPOTLIGHT as usize {
            push(Ev::Spotlight);
        } else if id == winkey::SPOTLIGHT_TAP {
            if config.win_launchpad {
                push(Ev::WinApps)
            } else if config.win_spotlight {
                push(Ev::Spotlight)
            }
        } else if overview_key && id == HOTKEY_OVERVIEW as usize && !shell::exclusive_fullscreen() {
            overview::open();
        } else if notices_key && id == HOTKEY_NOTICES as usize {
            push(Ev::Notices);
        }
    }
    hang::mark(hang::DISPATCH, msg.message, msg.hwnd.0 as isize);
    // SAFETY: msg 由当前 UI 线程的 GetMessageW 或 PeekMessageW 取得，且不是 WM_QUIT。
    unsafe {
        let _ = TranslateMessage(msg);
        DispatchMessageW(msg);
    }
}

#[test]
fn only_registered_and_enabled_keys_dispatch_the_expected_action() {
    let mut cfg = Config::default();
    let send = |id: usize, cfg: &Config, notices: bool| {
        let msg = MSG { message: WM_HOTKEY, wParam: windows::Win32::Foundation::WPARAM(id), ..MSG::default() };
        dispatch(&msg, cfg, false, notices);
        EVENTS.with_borrow_mut(|queue| queue.pop())
    };
    assert!(send(HOTKEY_NOTICES as usize, &cfg, false).is_none());
    assert!(matches!(send(HOTKEY_NOTICES as usize, &cfg, true), Some(Ev::Notices)));
    assert!(send(HOTKEY_OVERVIEW as usize, &cfg, true).is_none());
    assert!(matches!(send(HOTKEY_SPOTLIGHT as usize, &cfg, false), Some(Ev::Spotlight)));
    cfg.win_launchpad = false;
    cfg.win_spotlight = false;
    assert!(send(winkey::SPOTLIGHT_TAP, &cfg, false).is_none());
    cfg.win_spotlight = true;
    assert!(matches!(send(winkey::SPOTLIGHT_TAP, &cfg, false), Some(Ev::Spotlight)));
    cfg.win_launchpad = true;
    assert!(matches!(send(winkey::SPOTLIGHT_TAP, &cfg, false), Some(Ev::WinApps)));
    assert!(send(usize::MAX, &cfg, true).is_none());
}

/// 仅由主线程调用。两类热键均仅在注册成功后响应。
pub(super) fn run(app: &mut App, overview_key: bool, notices_key: bool) {
    // SAFETY: 所有窗口与 MSG 均由本线程拥有。处理 Win32 消息时不借用事件队列。
    unsafe {
        let mut msg = MSG::default();
        let dispatch_app = |msg: &MSG, app: &mut App| {
            if msg.hwnd == app.dock.hwnd && desktop::settled(msg) {
                // 复用全屏扫描的合并机制和动画延迟上限。
                geometry::request();
                app.desktop_pending = true;
            }
            dispatch(msg, &app.dock.cfg, overview_key, notices_key);
        };
        let mut scans = Vec::new();
        let mut batch = Vec::new();
        'run: loop {
            let animating =
                stage::transitioning() || desktop_slide::active() || app.genie.as_ref().is_some_and(|g| g.busy());
            widgets::window_motion(animating);
            // Run before blocking in GetMessage after the last animation frame.
            if app.desktop_pending && !animating && !app.genie.as_ref().is_some_and(|g| g.cover_armed()) {
                app.desktop_pending = false;
                app.keep_over_desktop(GetForegroundWindow());
            }
            if !scans.is_empty() && !animating {
                for source in scans.drain(..) {
                    if source == app.dock.hwnd || app.secondary.iter().any(|d| d.hwnd == source) {
                        push(Ev::Dock(source, DockEv::Refresh));
                    }
                }
            }
            if !app.awake() && events::empty() && !geometry::wait_if_pending(animating) {
                // asleep: block until something happens
                hang::mark(hang::IDLE, 0, 0);
                if !crate::platform::messages::next(&mut msg) {
                    break;
                }
                dispatch_app(&msg, app);
            }
            // Do not let a flood of window messages monopolize a display frame.
            // Never drop input or timer messages: resume the pump on the next frame.
            let pumping = app.awake().then(std::time::Instant::now);
            // Let a pending caption press prepare the overlay before draining
            // unrelated paint/timer messages. Keep the event order intact.
            while !events::caption_pending() && PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                dispatch_app(&msg, app);
                if pumping.is_some_and(|t| t.elapsed().as_micros() >= 1800) || geometry::due(animating) {
                    break;
                }
            }
            while events::take_batch(&mut batch) {
                for e in batch.drain(..) {
                    // 只有刷新请求才需要判断是否延迟枚举。前一事件可能刚启动或打断动画。
                    if let Ev::Dock(source, DockEv::Refresh) = &e {
                        if stage::transitioning()
                            || desktop_slide::active()
                            || app.genie.as_ref().is_some_and(|g| g.busy())
                        {
                            if !scans.contains(source) {
                                scans.push(*source);
                            }
                            continue;
                        }
                    }
                    let kind = ev_kind(&e);
                    hang::event(kind);
                    hang::mark(hang::EVENT, kind, 0);
                    if !app.handle(e) {
                        break 'run;
                    }
                }
            }
            if geometry::due(
                stage::transitioning() || desktop_slide::active() || app.genie.as_ref().is_some_and(|g| g.busy()),
            ) {
                app.update_fullscreen();
            }
            if app.desktop_pending
                && !desktop_slide::active()
                && !app.genie.as_ref().is_some_and(|g| g.busy() || g.cover_armed())
            {
                app.desktop_pending = false;
                app.keep_over_desktop(GetForegroundWindow());
            }
            if app.awake() {
                let t0 = std::time::Instant::now();
                hang::mark(hang::FRAME, 0, 0);
                if app.dock.awake {
                    app.dock.frame();
                }
                for d in &mut app.secondary {
                    if d.awake {
                        d.frame();
                    }
                }
                // an opening or moving flyout steps with the screen too
                for f in [app.fly.as_mut(), app.win.as_mut()].into_iter().flatten() {
                    if f.animating() {
                        f.anim_tick();
                    }
                }
                if overview::opening() {
                    overview::opening_frame(
                        app.fullscreen || overview::awake() || app.genie.as_ref().is_some_and(|g| g.busy()),
                    );
                }
                if desktop_slide::active() {
                    desktop_slide::frame(app.fullscreen || overview::awake());
                }
                if flyout::exiting() {
                    flyout::exit_frame();
                }
                if stage::animating() {
                    stage::frame();
                }
                overview::frame();
                let t1 = std::time::Instant::now();
                hang::mark(hang::GENIE, 0, 0);
                if let Some(g) = app.genie.as_mut() {
                    g.frame();
                }
                let t2 = std::time::Instant::now();
                hang::mark(hang::FLUSH, 0, 0);
                #[cfg(test)]
                snapshot::metrics::frame(t0);
                if DwmFlush().is_err() {
                    // Disconnected / changing displays must not spin the UI thread.
                    let _ = MsgWaitForMultipleObjectsEx(None, 8, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                }
                genie::loop_times((t1 - t0).as_secs_f64() * 1e3, t2.elapsed().as_secs_f64() * 1e3);
            }
        }
    }
}
