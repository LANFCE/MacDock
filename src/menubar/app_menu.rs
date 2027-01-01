//! 菜单栏应用上下文菜单、原生 Win32 菜单读取与系统/应用菜单动作分发。

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::system_actions::{at_login, confirm, key, update_login, with_power_privilege, PowerAction};
use super::{BarAct, Extra, Item, MenuBar, H, VK_CONTROL, VK_F11, VK_LWIN, VK_SHIFT};
use crate::menu::{self, Entry};
use crate::shell;
use crate::{push, Ev};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AppMenu {
    #[default]
    Generic,
    Chromium,
    Firefox,
    Code,
    Files,
}

impl AppMenu {
    pub(super) fn detect(exe: &str) -> Self {
        match exe.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase().as_str() {
            "msedge.exe" | "chrome.exe" | "brave.exe" | "vivaldi.exe" | "chromium.exe" => Self::Chromium,
            "firefox.exe" => Self::Firefox,
            "code.exe" | "code - insiders.exe" | "cursor.exe" | "antigravity.exe" | "windsurf.exe" => Self::Code,
            "explorer.exe" => Self::Files,
            _ => Self::Generic,
        }
    }
    pub(super) fn titles(self) -> &'static [&'static str] {
        match self {
            Self::Chromium | Self::Firefox => &["History", "Bookmarks", "Tabs"],
            Self::Code => &["Go", "Terminal"],
            Self::Files => &["Go", "Tabs"],
            Self::Generic => &[],
        }
    }
    fn commands(self, name: &str) -> Option<Vec<(Entry, Do)>> {
        if !self.titles().contains(&name) {
            return None;
        }
        let zh = crate::i18n::lang() == crate::i18n::Lang::ZhCn;
        let row = |cn: &str, en: &str, gesture: &str, keys: &'static [u8]| {
            (Entry::named(if zh { cn } else { en }).gesture(gesture), Do::Keys(keys))
        };
        let sep = || (Entry::Sep, Do::None);
        let mut rows = Vec::new();
        match name {
            "History" => {
                rows.push(row("后退", "Back", "Alt+←", &[0x12, 0x25]));
                rows.push(row("前进", "Forward", "Alt+→", &[0x12, 0x27]));
                rows.push(row("重新加载", "Reload", "Ctrl+R", &[VK_CONTROL, b'R']));
                rows.push(sep());
                rows.push(row("浏览历史记录", "History", "Ctrl+H", &[VK_CONTROL, b'H']));
                rows.push(row("下载记录", "Downloads", "Ctrl+J", &[VK_CONTROL, b'J']));
                rows.push(row(
                    "重新打开关闭的标签页",
                    "Reopen closed tab",
                    "Ctrl+Shift+T",
                    &[VK_CONTROL, VK_SHIFT, b'T'],
                ));
            }
            "Bookmarks" => {
                rows.push(row("将此页加入书签", "Bookmark this page", "Ctrl+D", &[VK_CONTROL, b'D']));
                rows.push(row(
                    "显示或隐藏书签栏",
                    "Toggle bookmarks bar",
                    "Ctrl+Shift+B",
                    &[VK_CONTROL, VK_SHIFT, b'B'],
                ));
                if self == Self::Chromium {
                    rows.push(row("管理书签", "Manage bookmarks", "Ctrl+Shift+O", &[VK_CONTROL, VK_SHIFT, b'O']));
                }
            }
            "Tabs" => {
                rows.push(row("新建标签页", "New tab", "Ctrl+T", &[VK_CONTROL, b'T']));
                rows.push(row("下一个标签页", "Next tab", "Ctrl+Tab", &[VK_CONTROL, 9]));
                rows.push(row("上一个标签页", "Previous tab", "Ctrl+Shift+Tab", &[VK_CONTROL, VK_SHIFT, 9]));
                rows.push(sep());
                rows.push(row("关闭当前标签页", "Close current tab", "Ctrl+W", &[VK_CONTROL, b'W']));
            }
            "Go" if self == Self::Files => {
                rows.push(row("后退", "Back", "Alt+←", &[0x12, 0x25]));
                rows.push(row("前进", "Forward", "Alt+→", &[0x12, 0x27]));
                rows.push(row("上一级文件夹", "Up one level", "Alt+↑", &[0x12, 0x26]));
                rows.push(sep());
                rows.push(row("前往地址栏", "Address bar", "Ctrl+L", &[VK_CONTROL, b'L']));
                rows.push(row("搜索此文件夹", "Search folder", "Ctrl+F", &[VK_CONTROL, b'F']));
            }
            "Go" => {
                rows.push(row("快速打开文件", "Quick open", "Ctrl+P", &[VK_CONTROL, b'P']));
                rows.push(row("转到行", "Go to line", "Ctrl+G", &[VK_CONTROL, b'G']));
                rows.push(row("转到定义", "Go to definition", "F12", &[0x7B]));
                rows.push(sep());
                rows.push(row("命令面板", "Command palette", "Ctrl+Shift+P", &[VK_CONTROL, VK_SHIFT, b'P']));
                rows.push(row("全局搜索", "Find in files", "Ctrl+Shift+F", &[VK_CONTROL, VK_SHIFT, b'F']));
                rows.push(row("关闭当前编辑器", "Close editor", "Ctrl+W", &[VK_CONTROL, b'W']));
            }
            "Terminal" => {
                rows.push(row("显示或隐藏终端", "Toggle terminal", "Ctrl+\u{60}", &[VK_CONTROL, 0xC0]));
                rows.push(row("新建终端", "New terminal", "Ctrl+Shift+\u{60}", &[VK_CONTROL, VK_SHIFT, 0xC0]));
            }
            _ => return None,
        }
        Some(rows)
    }
}
pub(super) fn bar_caption(name: &'static str) -> &'static str {
    if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
        match name {
            "History" => "历史记录",
            "Bookmarks" => "书签",
            "Tabs" => "标签页",
            "Go" => "前往",
            "Terminal" => "终端",
            _ => crate::i18n::t(name),
        }
    } else {
        crate::i18n::t(name)
    }
}

#[test]
fn contextual_menus_follow_executable() {
    for (exe, names) in [
        (r"C:\Program Files\Edge\MSedge.exe", &["History", "Bookmarks", "Tabs"][..]),
        ("Code.exe", &["Go", "Terminal"][..]),
        ("explorer.exe", &["Go", "Tabs"][..]),
        ("unknown.exe", &[][..]),
    ] {
        let app = AppMenu::detect(exe);
        assert_eq!(app.titles(), names);
        for &title in names {
            assert!(!app.commands(title).unwrap().is_empty());
        }
    }
    assert!(AppMenu::Files.commands("Terminal").is_none());
    assert!(AppMenu::Generic.commands("Tabs").is_none());
}

impl MenuBar {
    // -------------------------------------------------------------- menus

    pub(super) fn show_menu(&mut self, mut i: usize) -> Option<BarAct> {
        let mut session = menu::BarSession::default();
        let mut path = Vec::new();
        loop {
            let (entries, acts) = if path.is_empty() {
                self.menu_entries(self.slots[i].item)
            } else if matches!(self.slots[i].item, Item::Logo) {
                Self::weather_rows(self.effect)
            } else {
                let Item::Menu(name) = self.slots[i].item else { return None };
                let Some(rows) = native_level(self.target, name, &path) else {
                    path.pop();
                    continue;
                };
                split(rows)
            };
            self.end_light();
            self.open = Some(i);
            self.dirty = true;
            self.render();
            let neighbour = |x| {
                self.slot_at(x)
                    .is_some_and(|n| n != i && matches!(self.slots[n].item, Item::Logo | Item::App | Item::Menu(_)))
            };
            let result = menu::bar_popup(
                &mut session,
                self.hwnd,
                &entries,
                self.px(self.slots[i].x),
                self.px(H) + 2,
                self.dpi,
                &neighbour,
            );
            self.open = None;
            self.hover = None;
            self.dirty = true;
            if let menu::MenuResult::Step(right) = result {
                path.clear();
                let n = self.slots.len();
                for _ in 0..n {
                    i = if right { (i + 1) % n } else { (i + n - 1) % n };
                    if matches!(self.slots[i].item, Item::Logo | Item::App | Item::Menu(_)) {
                        break;
                    }
                }
                continue;
            }
            if let menu::MenuResult::BarClick(x) = result {
                path.clear();
                if let Some(next) = self.slot_at(x).filter(|&next| next != i) {
                    if matches!(self.slots[next].item, Item::Logo | Item::App | Item::Menu(_)) {
                        i = next;
                        continue;
                    }
                    drop(session);
                    crate::ensure_no_activate(self.hwnd);
                    self.render();
                    return self.click(next);
                }
            }
            let action = match result {
                menu::MenuResult::Chosen(row) => match acts.into_iter().nth(row)? {
                    Do::Child(index, label) => {
                        path.push((index, label));
                        continue;
                    }
                    Do::Parent => {
                        path.pop();
                        continue;
                    }
                    action => Some(action),
                },
                _ => None,
            };
            drop(session);
            crate::ensure_no_activate(self.hwnd);
            self.render();
            return action.and_then(|a| self.run(a));
        }
    }

    fn menu_entries(&mut self, item: Item) -> (Vec<Entry>, Vec<Do>) {
        let app = self.display_app_name().to_string();
        if let Item::Menu(name) = item {
            if self.target_ok() {
                if let Some(rows) = native_menu(self.target, name) {
                    return split(rows);
                }
                if let Some(rows) = self.profile.commands(name) {
                    return split(rows);
                }
            }
        }
        match item {
            Item::Logo => self.system_menu(),
            Item::App => split(vec![
                (Entry::item(crate::i18n::fill("Hide {}", &app)), Do::HideApp),
                (Entry::item("Hide Others"), Do::HideOthers),
                (Entry::Sep, Do::None),
                (Entry::item(crate::i18n::fill("Quit {}", &app)), Do::QuitApp),
            ]),
            Item::Menu("File") => split(vec![
                (Entry::item("New Window").gesture("Ctrl+N"), Do::Keys(&[VK_CONTROL, b'N'])),
                (Entry::item("New Tab").gesture("Ctrl+T"), Do::Keys(&[VK_CONTROL, b'T'])),
                (Entry::item("Open…").gesture("Ctrl+O"), Do::Keys(&[VK_CONTROL, b'O'])),
                (Entry::Sep, Do::None),
                (Entry::item("Save").gesture("Ctrl+S"), Do::Keys(&[VK_CONTROL, b'S'])),
                (Entry::item("Save As…").gesture("Ctrl+Shift+S"), Do::Keys(&[VK_CONTROL, VK_SHIFT, b'S'])),
                (Entry::item("Print…").gesture("Ctrl+P"), Do::Keys(&[VK_CONTROL, b'P'])),
                (Entry::Sep, Do::None),
                (Entry::item("Close Window").gesture("Alt+F4"), Do::CloseWindow),
            ]),
            Item::Menu("Edit") => split(vec![
                (Entry::item("Undo").gesture("Ctrl+Z"), Do::Keys(&[VK_CONTROL, b'Z'])),
                (Entry::item("Redo").gesture("Ctrl+Y"), Do::Keys(&[VK_CONTROL, b'Y'])),
                (Entry::Sep, Do::None),
                (Entry::item("Cut").gesture("Ctrl+X"), Do::Keys(&[VK_CONTROL, b'X'])),
                (Entry::item("Copy").gesture("Ctrl+C"), Do::Keys(&[VK_CONTROL, b'C'])),
                (Entry::item("Paste").gesture("Ctrl+V"), Do::Keys(&[VK_CONTROL, b'V'])),
                (Entry::item("Select All").gesture("Ctrl+A"), Do::Keys(&[VK_CONTROL, b'A'])),
                (Entry::Sep, Do::None),
                (Entry::item("Find…").gesture("Ctrl+F"), Do::Keys(&[VK_CONTROL, b'F'])),
                (Entry::Sep, Do::None),
                (Entry::item("Emoji & Symbols").gesture("Win+."), Do::Keys(&[VK_LWIN, 0xBE])),
            ]),
            Item::Menu("View") => split(vec![
                (Entry::item("Enter Full Screen").gesture("F11"), Do::Keys(&[VK_F11])),
                (Entry::Sep, Do::None),
                (Entry::item("Zoom In").gesture("Ctrl+="), Do::Keys(&[VK_CONTROL, 0xBB])),
                (Entry::item("Zoom Out").gesture("Ctrl+-"), Do::Keys(&[VK_CONTROL, 0xBD])),
                (Entry::item("Actual Size").gesture("Ctrl+0"), Do::Keys(&[VK_CONTROL, b'0'])),
            ]),
            Item::Menu("Window") => {
                let mut rows = vec![
                    (Entry::item("Minimize").gesture("Win+↓"), Do::Minimize),
                    (Entry::item("Zoom"), Do::Zoom),
                    (Entry::Sep, Do::None),
                    (Entry::item("Move to Left Half").gesture("Win+←"), Do::Keys(&[VK_LWIN, 0x25])),
                    (Entry::item("Move to Right Half").gesture("Win+→"), Do::Keys(&[VK_LWIN, 0x27])),
                    (Entry::Sep, Do::None),
                    (Entry::item("Mission Control"), Do::Overview),
                    (Entry::item("通知中心").gesture("Ctrl+Alt+N"), Do::Notifications),
                    (Entry::item("Show Desktop").gesture("Win+D"), Do::KeysNow(&[VK_LWIN, b'D'])),
                    (Entry::item("New Desktop").gesture("Win+Ctrl+D"), Do::KeysNow(&[VK_LWIN, VK_CONTROL, b'D'])),
                    (Entry::item("Previous Desktop").gesture("Win+Ctrl+←"), Do::KeysNow(&[VK_LWIN, VK_CONTROL, 0x25])),
                    (Entry::item("Next Desktop").gesture("Win+Ctrl+→"), Do::KeysNow(&[VK_LWIN, VK_CONTROL, 0x27])),
                ];
                if self.target_ok() {
                    let pid = shell::window_pid(self.target);
                    let windows = self.shell.app_windows();
                    for (n, w) in windows.iter().filter(|w| w.pid == pid && !w.title.is_empty()).take(8).enumerate() {
                        if n == 0 {
                            rows.push((Entry::Sep, Do::None));
                        }
                        let title: String = w.title.chars().take(48).collect();
                        rows.push((Entry::named(title).checked(w.hwnd == self.target), Do::Raise(w.hwnd, pid)));
                    }
                }
                split(rows)
            }
            Item::Menu(_) => split(vec![
                (Entry::item(crate::i18n::fill("{} Help", &app)).gesture("F1"), Do::Keys(&[0x70])),
                (Entry::item("Windows Tips"), Do::Launch("ms-get-started:")),
            ]),
            _ => unreachable!("only menu titles have entries"),
        }
    }

    fn system_menu(&self) -> (Vec<Entry>, Vec<Do>) {
        Self::system_rows(self.auto_hide_dock, self.dock_hidden)
    }

    fn system_rows(auto_hide_dock: bool, dock_hidden: bool) -> (Vec<Entry>, Vec<Do>) {
        split(vec![
            (Entry::item("About This PC"), Do::Launch("ms-settings:about")),
            (Entry::Sep, Do::None),
            (Entry::item("System Settings…"), Do::Launch("ms-settings:")),
            (Entry::item("Edit Widgets…"), Do::Widgets),
            (Entry::item("Rain & Snow").gesture("›"), Do::Child(0, String::new())),
            (Entry::item("Microsoft Store…"), Do::Launch("ms-windows-store:")),
            (Entry::Sep, Do::None),
            (Entry::item("Force Quit…").gesture("Ctrl+Shift+Esc"), Do::Launch("taskmgr.exe")),
            (Entry::Sep, Do::None),
            (Entry::item("Sleep"), Do::Sleep),
            (Entry::item("Restart…"), Do::Restart),
            (Entry::item("Shut Down…"), Do::ShutDown),
            (Entry::Sep, Do::None),
            (Entry::item("Lock Screen").gesture("Win+L"), Do::Lock),
            (Entry::Sep, Do::None),
            (Entry::item("Automatically Hide Dock").checked(auto_hide_dock).enabled(!dock_hidden), Do::AutoHide),
            (Entry::item("Open Dock at Login").checked(at_login()), Do::Login),
            (Entry::item("Dock Settings…"), Do::Settings),
            (Entry::item("Quit Dock"), Do::Quit),
        ])
    }

    fn weather_rows(effect: usize) -> (Vec<Entry>, Vec<Do>) {
        let mut rows = vec![(Entry::item("‹  Rain & Snow"), Do::Parent), (Entry::Sep, Do::None)];
        for (n, label) in crate::fly_settings::EFFECT_NAMES.iter().enumerate() {
            rows.push((Entry::item(*label).checked(effect == n), Do::Effect(n)));
        }
        split(rows)
    }

    pub(crate) fn dock_menu(owner: HWND, c: &crate::config::Config, at: menu::Anchor, dpi: f64) -> Option<BarAct> {
        use crate::fly_settings::EFFECTS;
        let mut weather = false;
        loop {
            let (entries, acts) = if weather {
                Self::weather_rows(EFFECTS.iter().position(|&s| s == c.precipitation).unwrap_or(0))
            } else {
                Self::system_rows(c.auto_hide, c.dock_hidden)
            };
            let (work, _) = crate::display::cursor_work_area();
            let scale = menu::fit_height(&entries, dpi, work.bottom - work.top);
            let index = menu::popup(owner, &entries, at, scale)?;
            match acts.into_iter().nth(index)? {
                Do::Child(..) => weather = true,
                Do::Parent => weather = false,

                action => return Self::run_system(owner, action),
            }
        }
    }

    pub(super) fn target_ok(&self) -> bool {
        !self.target.0.is_null()
            && unsafe { IsWindow(self.target) }.as_bool()
            && self.target_pid != 0
            && shell::window_pid(self.target) == self.target_pid
    }

    fn run(&mut self, d: Do) -> Option<BarAct> {
        match d {
            Do::None | Do::Child(..) | Do::Parent => {}
            Do::Native(hwnd, pid, name, index, id, label, path) => {
                // Native File > Exit must have the same guard as the Dock.
                let command = label.split('\t').next().unwrap_or("").replace('&', "").to_lowercase();
                if ["exit", "quit", "退出", "結束", "关闭所有", "close all"].iter().any(|s| command.starts_with(s))
                {
                    let app = self.display_app_name();
                    if !confirm(
                        self.hwnd,
                        &crate::i18n::fmt!("Run {command} for {app}?", "确定对 {app} 执行“{command}”吗？"),
                    ) {
                        return None;
                    }
                }
                // Recheck identity, command and enabled state after the popup.
                if hwnd == self.target && self.target_ok() && shell::window_pid(hwnd) == pid {
                    if let Some(rows) = native_level(hwnd, name, &path) {
                        if matches!(rows.get(index), Some((_, Do::Native(_, _, _, _, now, text, _))) if *now == id && *text == label)
                        {
                            unsafe {
                                let _ = PostMessageW(hwnd, WM_COMMAND, WPARAM(id as usize), LPARAM(0));
                            }
                        }
                    }
                }
            }
            Do::Keys(k) => {
                // hand focus back to the app the user was in, then send it the shortcut
                if self.target_ok() {
                    shell::activate(self.target);
                    if unsafe { GetForegroundWindow() } == self.target {
                        key(k);
                    }
                }
            }
            Do::Raise(h, pid) => {
                if pid != 0 && shell::window_pid(h) == pid {
                    shell::activate(h);
                }
            }
            Do::Overview => return Some(BarAct::Overview),
            Do::Notifications => {
                return Some(BarAct::Flyout(Extra::Notifications, unsafe { GetSystemMetrics(SM_CXSCREEN) } - 10))
            }
            Do::KeysNow(k) => key(k),

            Do::HideApp | Do::QuitApp | Do::HideOthers => {
                if self.target_ok() {
                    let pid = shell::window_pid(self.target);
                    let others = matches!(d, Do::HideOthers);
                    let wins: Vec<_> = self
                        .shell
                        .app_windows()
                        .into_iter()
                        .filter(|w| (w.pid != pid) == others)
                        .map(|w| w.hwnd)
                        .collect();
                    if matches!(d, Do::QuitApp) {
                        if crate::dock::confirm_close_all(self.hwnd, self.display_app_name(), wins.len()) {
                            for h in wins {
                                if shell::window_pid(h) == pid {
                                    shell::close(h);
                                }
                            }
                        }
                    } else {
                        crate::genie::remember_hidden(&wins);
                        crate::genie::minimize_all(&wins);
                    }
                }
            }
            Do::CloseWindow => {
                if self.target_ok() {
                    shell::close(self.target);
                }
            }
            Do::Minimize => {
                if self.target_ok() {
                    shell::minimize(self.target);
                }
            }
            Do::Zoom => {
                if self.target_ok() {
                    let cmd = if unsafe { IsZoomed(self.target) }.as_bool() { SC_RESTORE } else { SC_MAXIMIZE };
                    unsafe {
                        let _ = PostMessageW(self.target, WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0));
                    }
                }
            }

            other => return Self::run_system(self.hwnd, other),
        }
        None
    }

    fn run_system(owner: HWND, d: Do) -> Option<BarAct> {
        match d {
            Do::Launch(t) => shell::launch(t),
            Do::Sleep => unsafe {
                if let Err(err) = with_power_privilege(|| {
                    if SetSuspendState(false, false, false).as_bool() {
                        Ok(())
                    } else {
                        Err(windows::core::Error::from_win32())
                    }
                }) {
                    let msg: Vec<u16> =
                        format!("Windows 未能进入睡眠。\n{err}").encode_utf16().chain(Some(0)).collect();
                    MessageBoxW(
                        owner,
                        windows::core::PCWSTR(msg.as_ptr()),
                        w!("Dock"),
                        MB_OK | MB_ICONWARNING | MB_TOPMOST,
                    );
                }
            },
            Do::Restart => PowerAction::Restart.run(owner),
            Do::ShutDown => PowerAction::ShutDown.run(owner),
            Do::Lock => unsafe {
                let _ = LockWorkStation();
            },
            Do::AutoHide => return Some(BarAct::ToggleAutoHide),
            Do::Login => {
                if update_login(owner).is_err() {
                    let msg = shell::wide(crate::i18n::t(
                        "Windows could not update this startup entry. Check Startup apps or your organization policy.",
                    ));
                    unsafe {
                        MessageBoxW(owner, windows::core::PCWSTR(msg.as_ptr()), w!("Dock"), MB_OK | MB_ICONWARNING);
                    }
                }
            }
            Do::Widgets => push(Ev::Settings(crate::fly_settings::Change::EditWidgets(usize::MAX))),
            Do::Effect(n) => {
                push(Ev::Settings(crate::fly_settings::Change::Set(crate::fly_settings::Key::Snow, n as f64, true)))
            }
            Do::Settings => return Some(BarAct::OpenSettings),

            Do::Quit => {
                if crate::dock::confirm_exit(owner) {
                    return Some(BarAct::Quit);
                }
            }
            _ => return None,
        }
        None
    }

    // -------------------------------------------------------------- layout and drawing
}

fn menu_title(text: &str, name: &str) -> bool {
    let title = text.split(['(', '（']).next().unwrap_or("").replace('&', "");
    let title = title.trim();
    title.eq_ignore_ascii_case(name)
        || matches!(
            (title, name),
            ("文件" | "檔案", "File")
                | ("编辑" | "編輯", "Edit")
                | ("查看" | "视图" | "檢視", "View")
                | ("窗口" | "視窗", "Window")
                | ("帮助" | "說明", "Help")
        )
}

#[test]
fn native_menu_mnemonics() {
    assert!(menu_title("&File", "File"));
    assert!(menu_title("编辑(&E)", "Edit"));
    assert!(!menu_title("File History", "File"));
}

#[test]
fn reads_win32_commands_without_executing_them() {
    unsafe {
        let root = CreateMenu().unwrap();
        let file = CreatePopupMenu().unwrap();
        AppendMenuW(root, MF_POPUP, file.0 as usize, w!("&File")).unwrap();
        AppendMenuW(file, MF_STRING | MF_CHECKED, 7, w!("&Open\tCtrl+O")).unwrap();
        AppendMenuW(file, MF_SEPARATOR, 0, None).unwrap();
        AppendMenuW(file, MF_STRING | MF_GRAYED, 8, w!("Save")).unwrap();
        let sub = CreatePopupMenu().unwrap();
        AppendMenuW(sub, MF_STRING, 12, w!("Document")).unwrap();
        AppendMenuW(file, MF_POPUP, sub.0 as usize, w!("Recent")).unwrap();
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            None,
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            100,
            100,
            None,
            root,
            None,
            None,
        )
        .unwrap();
        let rows = native_menu(hwnd, "File").unwrap();
        assert!(native_menu(hwnd, "Edit").is_none());
        assert!(matches!(rows[3].1, Do::Child(3, _)));
        let child = native_level(hwnd, "File", &[(3, "Recent".into())]).unwrap();
        assert!(matches!(child[0].1, Do::Parent));
        assert!(matches!(child[1].1, Do::Native(_, _, _, 1, 12, _, _)));
        assert!(native_level(hwnd, "File", &[(3, "Changed".into())]).is_none());
        DestroyWindow(hwnd).unwrap();
        assert!(
            matches!(&rows[0], (Entry::Item { text, gesture, checked: true, .. }, Do::Native(_, _, _, 0, 7, _, _)) if text == "Open" && gesture == "Ctrl+O")
        );
        assert!(matches!(rows[1], (Entry::Sep, Do::None)));
        assert!(matches!(rows[2], (Entry::Item { enabled: false, .. }, Do::None)));
    }
}

// Only inspect a submenu when requested. Revalidate every ancestor on dispatch.
fn native_menu(hwnd: HWND, name: &'static str) -> Option<Vec<(Entry, Do)>> {
    native_level(hwnd, name, &[])
}

fn native_level(hwnd: HWND, name: &'static str, path: &[(i32, String)]) -> Option<Vec<(Entry, Do)>> {
    unsafe {
        let root = GetMenu(hwnd);
        if root.0.is_null() {
            return None;
        }
        let text = |m, i| {
            let mut buf = [0u16; 256];
            let n = GetMenuStringW(m, i, Some(&mut buf), MF_BYPOSITION);
            (n > 0 && n < 255).then(|| String::from_utf16_lossy(&buf[..n as usize]))
        };
        let pos = (0..GetMenuItemCount(root).min(32))
            .find(|&i| text(root, i as u32).is_some_and(|s| menu_title(&s, name)))?;
        if GetMenuState(root, pos as u32, MF_BYPOSITION) & (MF_DISABLED.0 | MF_GRAYED.0) != 0 {
            return Some(vec![(Entry::item(name).enabled(false), Do::None)]);
        }
        let mut menu = GetSubMenu(root, pos);
        if menu.0.is_null() || path.len() > 8 {
            return None;
        }
        for (i, label) in path {
            let state = GetMenuState(menu, *i as u32, MF_BYPOSITION);
            if state & (MF_DISABLED.0 | MF_GRAYED.0) != 0 || text(menu, *i as u32)? != *label {
                return None;
            }
            menu = GetSubMenu(menu, *i);
            if menu.0.is_null() {
                return None;
            }
        }
        let count = GetMenuItemCount(menu);
        if !(1..=20).contains(&count) {
            return None;
        }
        let pid = shell::window_pid(hwnd);
        let mut rows = Vec::new();
        if let Some((_, parent)) = path.last() {
            rows.push((Entry::named(parent.replace('&', "")).gesture("‹"), Do::Parent));
        }
        for i in 0..count {
            let state = GetMenuState(menu, i as u32, MF_BYPOSITION);
            if state == u32::MAX {
                return None;
            }
            if state & MF_POPUP.0 != 0 {
                let label = text(menu, i as u32)?;
                let enabled = path.len() < 8 && state & (MF_DISABLED.0 | MF_GRAYED.0) == 0;
                rows.push((
                    Entry::named(label.replace('&', "")).gesture("›").enabled(enabled),
                    if enabled { Do::Child(i, label) } else { Do::None },
                ));
                continue;
            }
            if state & MF_OWNERDRAW.0 != 0 {
                return None;
            }
            if state & MF_SEPARATOR.0 != 0 {
                rows.push((Entry::Sep, Do::None));
                continue;
            }
            let id = GetMenuItemID(menu, i);
            if !(1..=65535).contains(&id) {
                return None;
            }
            let raw = text(menu, i as u32)?;
            let (label, keys) = raw.split_once('\t').unwrap_or((&raw, ""));
            let enabled = state & (MF_DISABLED.0 | MF_GRAYED.0) == 0;
            let entry = Entry::named(label.replace("&&", "\0").replace('&', "").replace('\0', "&"))
                .gesture(keys)
                .checked(state & MF_CHECKED.0 != 0)
                .enabled(enabled);
            rows.push((
                entry,
                if enabled { Do::Native(hwnd, pid, name, rows.len(), id, raw, path.to_vec()) } else { Do::None },
            ));
        }
        Some(rows)
    }
}

enum Do {
    Widgets,
    Effect(usize),
    Notifications,
    Overview,
    Native(HWND, u32, &'static str, usize, u32, String, Vec<(i32, String)>),
    Raise(HWND, u32),
    Child(i32, String),
    Parent,
    None,
    Keys(&'static [u8]),
    KeysNow(&'static [u8]),
    Launch(&'static str),
    HideApp,
    HideOthers,
    QuitApp,
    CloseWindow,
    Minimize,
    Zoom,
    Sleep,
    Restart,
    ShutDown,
    Lock,
    AutoHide,

    Login,
    Settings,

    Quit,
}

#[test]
fn dock_system_routes() {
    let (rows, acts) = MenuBar::system_rows(false, false);
    assert_eq!(rows.len(), acts.len());
    assert_eq!(menu::fit_height(&rows, 1.5, 1080), 1.5);
    assert!(menu::fit_height(&rows, 2., 720) < 2.);
    let checks: [fn(&Do) -> bool; 8] = [
        |a| matches!(a, Do::ShutDown),
        |a| matches!(a, Do::Restart),
        |a| matches!(a, Do::Sleep),
        |a| matches!(a, Do::Lock),
        |a| matches!(a, Do::Widgets),
        |a| matches!(a, Do::Child(..)),
        |a| matches!(a, Do::Launch("ms-settings:")),
        |a| matches!(a, Do::Quit),
    ];
    for f in checks {
        assert_eq!(acts.iter().filter(|a| f(a)).count(), 1);
    }
    let (_, weather) = MenuBar::weather_rows(0);
    assert!(matches!(weather.first(), Some(Do::Parent)));
    assert_eq!(weather.len(), crate::fly_settings::EFFECT_NAMES.len() + 2);
}
#[test]
#[ignore]
fn dock_menu_preview() {
    crate::i18n::set("zh-CN");
    let (rows, _) = MenuBar::system_rows(false, false);
    menu::preview_at(&rows, "target/system-menu.png");
    crate::i18n::set("en");
    let (rows, _) = MenuBar::system_rows(false, false);
    menu::preview_at(&rows, "target/system-menu-en.png");
}

fn split(v: Vec<(Entry, Do)>) -> (Vec<Entry>, Vec<Do>) {
    v.into_iter().unzip()
}
