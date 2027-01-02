//! UI 线程是 App 的唯一所有者。窗口过程只推送事件，帧循环统一调度各区域。
use crate::windowing::fullscreen::{snapshot, FullscreenHistory};
use crate::{
    ai_usage, apps, badges, compat, config, desktop_slide, diagnostics, display, dock, dropfiles, fan, fly_ai,
    fly_battery, fly_cal, fly_cc, fly_settings, fly_tray, fly_widgets, fly_wifi, flyout, genie, gfx, hang, i18n,
    launchpad, menu, menubar, notes, overview, picker, pins, power, shell, snow, spotlight, stage, support, switcher,
    taskbar, update, widgets, winkey,
};

use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
mod instance;
mod standard_tray;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::Config;
use crate::dock::{Act, Dock, DockEv};

mod events;
use events::ev_kind;
#[cfg(test)]
pub(crate) use events::EVENTS;
pub(crate) use events::{push, Ev};

mod desktop;
pub(crate) use desktop::{class_of, desktop_raised, ensure_no_activate, is_desktop};

mod geometry;
mod hooks;
use hooks::{
    on_win_event, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, SHOW_DESKTOP,
    WINEVENT_SKIPOWNPROCESS,
};
pub(crate) use hooks::{system_desktop, toggle_desktop};

struct App {
    dock: Dock,
    secondary: Vec<Dock>,
    genie: Option<genie::Genie>,
    bar: Option<menubar::MenuBar>,
    fly: Option<flyout::Flyout>,
    /// the Settings window, which lives beside the drop-down flyouts
    win: Option<flyout::Flyout>,
    /// the window in win is Edit Widgets, not Settings
    win_widgets: bool,
    fullscreen: bool,
    bar_foreground: HWND,
    fs_history: FullscreenHistory,
    /// the menu bar is out of the way for a full-screen app (it stays up over one with MenuBarFullscreen)
    bar_away: bool,
    explorer_bar: Option<(HWND, u32)>,
    /// menu bar, widgets, Alt+Tab, Claude login as this process started them (changing them needs a restart)
    started: [bool; 4],
    desktop_pending: bool,
    desktop_exposed: bool,
}

mod actions;
mod displays;
mod panels;
mod settings;

mod dispatch;

impl App {
    fn awake(&self) -> bool {
        self.dock.awake
            || flyout::exiting()
            || stage::animating()
            || desktop_slide::active()
            || overview::awake()
            || overview::opening()
            || self.secondary.iter().any(|d| d.awake)
            || self.genie.as_ref().is_some_and(|g| g.busy())
            || self.fly.as_ref().is_some_and(|f| f.animating())
            || self.win.as_ref().is_some_and(|f| f.animating())
    }
}

fn destroy_dock(d: &mut Dock) {
    d.shutdown();
    dropfiles::unregister(d.hwnd);
    unsafe {
        let _ = DestroyWindow(d.hwnd);
    }
}

#[cfg(test)]
mod monitor_tests;

/// Start a fresh copy that waits for this one to quit (the caller then returns false to end the loop).
fn restart() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--restart");
    if stage::enabled() {
        cmd.arg("--stage");
    }
    cmd.spawn().is_ok()
}

/// Alt+Space opens Spotlight (macOS has Cmd+Space; Win+Space is taken by the keyboard layouts). A hotkey belongs to the
/// thread that registers it, so this runs on the main thread (at start and on each change), whose queue gets WM_HOTKEY.
/// Another app may already hold Alt+Space (Flow Launcher does): then the registration just fails and Spotlight is still on the menu bar.
fn set_spotlight_hotkey(on: bool) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_NOREPEAT, VK_SPACE,
    };
    unsafe {
        if on {
            RegisterHotKey(HWND::default(), HOTKEY_SPOTLIGHT, MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32).is_ok()
        } else {
            UnregisterHotKey(HWND::default(), HOTKEY_SPOTLIGHT).is_ok()
        }
    }
}

const HOTKEY_SPOTLIGHT: i32 = 1;
const HOTKEY_OVERVIEW: i32 = 2;
const HOTKEY_NOTICES: i32 = 3;

mod pump;

pub(crate) fn run() {
    if std::env::args_os().nth(1).is_some_and(|s| s == "--standard-tray") {
        standard_tray::run();
        return;
    }
    // Read-only standalone path. Never run startup recovery, load and
    // rewrite the profile, install hooks or start another Dock here.
    if std::env::args_os().nth(1).is_some_and(|v| v == "--diagnostics") {
        diagnostics::run();
        return;
    }
    if std::env::args_os().nth(1).is_some_and(|v| v == "--gpu-meter-pipe") {
        power::serve_gpu();
        return;
    }
    if std::env::args_os().any(|a| a == "--restore") {
        // escape hatch if the dock was killed while the taskbar was hidden
        taskbar::restore(true);
        genie::recover_saved_animation();
        return;
    }
    // no console in a windows-subsystem exe: keep the last panic where it can be read
    std::panic::set_hook(Box::new(|info| {
        hang::panic_report(info);
        taskbar::recover();
        genie::restore_system_animation();
    }));
    let restart = std::env::args_os().any(|a| a == "--restart");
    let Some(instance) = instance::Instance::acquire(restart) else {
        // Keep settings reachable even when both the Dock and menu bar are off.
        if std::env::args_os().any(|s| s == "--settings") {
            unsafe {
                if let Ok(h) = FindWindowW(w!("MacDockRs"), w!("Dock")) {
                    let _ = PostMessageW(
                        h,
                        WM_APP + 814,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            }
        }
        return;
    };
    stage::recover();
    let mut cfg = Config::load();
    stage::recover_interrupted(&mut cfg);
    dock::set_close_confirmation(cfg.confirm_close);

    gfx::set_material(cfg.glass);
    menubar::WINDOWS_LOGO.store(cfg.windows_logo, std::sync::atomic::Ordering::Relaxed);
    i18n::set(&cfg.language);
    gfx::load_fonts();
    gfx::set_interface_font(&cfg.interface_font);
    if diagnostics::integrity().is_ok_and(|rid| rid < 0x2000) {
        // Explorer refuses AppBars from a low-integrity process and %APPDATA% is read-only to it: this happens
        // when the exe sits in a folder with a Low Mandatory Label (e.g. a sandboxed build folder)
        unsafe {
            MessageBoxW(
                None,
                windows::core::PCWSTR(
                    shell::wide(i18n::t(
                        "MacDock is running at low integrity, so it cannot reserve screen space or save settings.

Copy macdock.exe to a normal folder (for example %LOCALAPPDATA%\\Programs\\MacDock) and start it from there.",
                    ))
                    .as_ptr(),
                ),
                w!("Dock"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::System::Ole::OleInitialize(None); // drag and drop onto the dock
    }
    // Dock 宿主就绪前不要隐藏系统任务栏。启动失败时仍处理上次异常退出留下的状态。
    let hwnd = match dock::try_create_window() {
        Ok(hwnd) => hwnd,
        Err(err) => {
            crate::platform::report_error("create primary Dock", &err);
            taskbar::recover();
            unsafe {
                let message = shell::wide(&format!("MacDock\n{err}"));
                MessageBoxW(None, windows::core::PCWSTR(message.as_ptr()), w!("Dock"), MB_OK | MB_ICONERROR);
            }
            return;
        }
    };
    if cfg.hide_taskbar {
        taskbar::hide();
    } else {
        taskbar::recover();
    }
    dropfiles::register(hwnd);
    // 可选宿主启动失败时保留用户偏好，运行状态以实际成功的对象为准。
    let genie = cfg.genie.then(genie::Genie::try_new).transpose().unwrap_or_else(|err| {
        crate::platform::report_error("create Genie overlay", err);
        None
    });
    let bar = cfg
        .menu_bar
        .then(menubar::try_create_window)
        .transpose()
        .unwrap_or_else(|err| {
            crate::platform::report_error("create menu bar", err);
            None
        })
        .map(|hwnd| {
            let mut b = menubar::MenuBar::new(hwnd, cfg.tray_icons, cfg.ai_usage, cfg.battery_percent);
            b.set_option(menubar::BarOpt::Ime, cfg.menu_bar_ime);
            b.set_opacity(cfg.menu_bar_opacity);
            b.appearance(cfg.bar_auto_hide, cfg.clock_seconds, false);
            b.set_solid_option(cfg.menu_bar_solid);
            b.set_reduce_motion(cfg.reduce_motion);
            b
        });
    if bar.is_some() && cfg.ai_usage {
        ai_usage::start(cfg.claude_limit_5h, cfg.claude_usage_oauth, || {});
    }
    let want_widgets = cfg.desktop_widgets;
    let want_switcher = cfg.app_switcher;
    let started = [bar.is_some(), want_widgets, want_switcher, cfg.claude_usage_oauth];
    let home = display::dock_monitor(config::DockEdge::parse(&cfg.dock_position));
    let mut app = App {
        dock: Dock::new(hwnd, cfg, home),
        secondary: Vec::new(),
        genie,
        bar,
        fly: None,
        win: None,
        win_widgets: false,
        fullscreen: false,
        bar_foreground: HWND::default(),
        fs_history: Default::default(),
        bar_away: false,
        explorer_bar: taskbar::explorer_taskbar(),
        desktop_pending: false,
        desktop_exposed: false,
        started,
    };
    app.apply_genie_timing();
    if app.dock.config().launchpad_style == "classic" {
        flyout::warm_backdrop(); // only the full-screen Launchpad draws over it (~8 MB at 1080p)
    }
    if let Some(b) = app.bar.as_mut() {
        b.start(); // reserve the top strip before the dock measures the work area
    }
    app.dock.start();
    app.reconcile_displays();
    if want_widgets {
        widgets::reduce_motion(app.dock.cfg.reduce_motion);
        widgets::set_appearance(
            app.dock.cfg.lyric_size,
            config::lyric_rgb(&app.dock.cfg.lyric_color),
            app.dock.cfg.stock_sat,
        );
        widgets::set_ice_refract(app.dock.cfg.dock_ice_refract as u32);
        widgets::start(); // after the bar and dock reserved their strips, so the work area is final
    }
    if want_switcher {
        switcher::set_backtick(app.dock.config().alt_backtick);
        switcher::start();
    }
    // Hover previews belong to Dock, independently of Alt+Tab.
    fan::start();
    picker::start();
    winkey::set(app.dock.cfg.win_spotlight || app.dock.cfg.win_launchpad);
    snow::sync(app.dock.config());

    hang::watch(hwnd);
    support::start();
    update::start(app.dock.cfg.update_check);
    stage::set_icons_only(app.dock.cfg.stage_icons_only);
    stage::set_sidebar(app.dock.cfg.stage_sidebar);
    dock::quick::startup(&mut app.dock);
    if app.dock.cfg.quick.trigger == 0 && (app.dock.cfg.stage_manager || std::env::args_os().any(|a| a == "--stage")) {
        stage::startup();
        app.dock.cfg.stage_manager = stage::enabled();
    }
    if std::env::args_os().any(|a| a == "--quick-editor") {
        app.open_settings();
        if let Some(w) = app.win.as_mut().filter(|_| !app.win_widgets) {
            w.quick_editor(dock::quick::editor_slots(&mut app.dock));
        }
    } else if std::env::args_os().any(|a| a == "--settings") {
        app.open_settings();
    }
    if let Some(g) = app.genie.as_mut() {
        g.start();
    }
    geometry::attach(app.dock.hwnd);
    app.update_fullscreen();
    let hooks: Vec<HWINEVENTHOOK> = [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MINIMIZESTART]
        .iter()
        .map(|&e| unsafe { SetWinEventHook(e, e, None, Some(on_win_event), 0, 0, WINEVENT_SKIPOWNPROCESS) })
        .collect();

    unsafe {
        if app.dock.cfg.spotlight_hotkey && !set_spotlight_hotkey(true) {
            app.dock.cfg.spotlight_unavailable();
            if let Some(w) = app.win.as_mut().filter(|_| !app.win_widgets) {
                w.sync_settings(&app.dock.cfg);
            }
        }
        // Optional target for Windows precision touchpad gesture mapping.
        use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_F3};
        let notices_key =
            RegisterHotKey(HWND::default(), HOTKEY_NOTICES, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, b'N' as u32).is_ok();
        let overview_key =
            RegisterHotKey(HWND::default(), HOTKEY_OVERVIEW, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_F3.0 as u32)
                .is_ok();
        pump::run(&mut app, overview_key, notices_key);
        // 消息泵已停止，先撤销按键接收目标，再销毁面板和窗口。
        winkey::shutdown();
        switcher::shutdown();
        notes::shutdown();
        widgets::shutdown();
        // 先停异步订阅，再提交面板中的编辑，防止写回触发新一轮工作。
        if let Some(win) = app.win.take() {
            win.shutdown();
        }
        if let Some(fly) = app.fly.take() {
            fly.shutdown();
        }
        flyout::finish_exit(None);
        desktop_slide::cancel();
        stage::off();
        overview::opening_frame(true);
        overview::close();
        geometry::attach(HWND::default());
        for h in hooks {
            let _ = UnhookWinEvent(h);
        }
        if let Some(g) = app.genie.as_mut() {
            g.stop();
        }
        if let Some(b) = app.bar.as_mut() {
            b.shutdown();
        }
        for d in &mut app.secondary {
            destroy_dock(d);
        }
        dock::quick::stop();
        app.dock.shutdown();
        dropfiles::unregister(hwnd);
        taskbar::restore(false);
        // 动画可能已在设置中关闭。仅当上次恢复时读取或系统调用失败才重试。
        genie::restore_system_animation();
        let _ = DestroyWindow(hwnd);
    }
    // Our own clean-up is done (taskbar back, AppBars removed, config saved as it changed), so end here without the
    // DLL detach a return from main runs. On 25 Nov 2026 a quit for an update left this thread spinning at 100% of
    // a core in user mode after main returned, unkillable ("no running instance of the task") and holding the
    // mutex, so neither the update nor any later start could run until a reboot. ExitProcess kills the other
    // threads before DLL_PROCESS_DETACH, and a graphics driver's detach waiting on one of them is the usual way
    // that happens. Release the mutex first so a restart waiting on it starts at once.
    drop(instance);
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
}
