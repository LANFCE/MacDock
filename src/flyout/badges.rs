//! Red unread badges for dock icons (port of Badges.cs). Windows keeps app badges inside its taskbar (not
//! readable while it is hidden), so the count comes from two places apps do expose: a "(N) " prefix in a
//! window title (WhatsApp Web, Gmail, many chat apps) and toasts still waiting in the Action Center that
//! arrived after the app was last in front.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};

use windows::core::{s, w};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

/// 括号前缀是通用格式。无空格、方括号和中文全角形式只对聊天客户端开放，
/// 避免把普通文档名、项目编号、年份误报为消息。
pub fn from_title(title: &str, chat: bool) -> u32 {
    let title = title.trim_start();
    let prefix = if chat {
        ["微信", "腾讯QQ", "QQ", "WeChat", "Weixin"]
            .into_iter()
            .find_map(|name| title.strip_prefix(name).map(str::trim_start))
    } else {
        None
    };
    let s = prefix.unwrap_or(title);
    let (rest, end) = match s.as_bytes().first() {
        Some(b'(') => (&s[1..], ')'),
        Some(b'[') if chat => (&s[1..], ']'),
        _ if chat && s.starts_with('（') => (&s['（'.len_utf8()..], '）'),
        _ => return 0,
    };
    let len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=4).contains(&len) {
        return 0;
    }
    let after = &rest[len..];
    let Some(tail) = after.strip_prefix('+').unwrap_or(after).strip_prefix(end) else { return 0 };
    if (!chat && !tail.starts_with([' ', '\t'])) || (prefix.is_some() && !tail.trim().is_empty()) {
        return 0;
    }
    rest[..len].parse().unwrap_or(0)
}

#[test]
fn chat_titles_accept_localized_counts_without_treating_numbers_as_alerts() {
    for (s, n) in [("(12)微信", 12), ("（23）微信", 23), ("[4] QQ", 4), ("QQ(99+)", 99), ("微信 （42）", 42)]
    {
        assert_eq!(from_title(s, true), n);
        assert_eq!(from_title(s, false), 0);
    }
    assert_eq!(from_title("(99+) Inbox", false), 99);
    for s in ["(0) QQ", "(12345) 微信", "WeChat (8) backup", "（x）", "2026", "(3]"] {
        assert_eq!(from_title(s, true), 0);
    }
}

// ---------- Action Center toasts (%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db)

type Open = unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type Close = unsafe extern "C" fn(*mut c_void) -> c_int;
type Busy = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type Prepare = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int;
type Step = unsafe extern "C" fn(*mut c_void) -> c_int;
type Finalize = unsafe extern "C" fn(*mut c_void) -> c_int;
type ColText = unsafe extern "C" fn(*mut c_void, c_int) -> *const c_char;
type ColI64 = unsafe extern "C" fn(*mut c_void, c_int) -> i64;

/// App id (AUMID) and arrival time (FILETIME UTC) of every toast in the Action Center.
/// winsqlite3.dll ships with Windows; loaded at run time so the build needs no import library.
pub(crate) fn toasts() -> Option<Vec<(String, i64)>> {
    read_rows(false).map(|rows| rows.into_iter().map(|n| (n.app, n.at)).collect())
}

fn decorate(rows: &mut [Notice]) {
    // 只在面板线程加载名称和图标。COM 失败时仍可显示来自数据库的文本。
    let com = crate::platform::com::sta();
    let mut groups = HashMap::new();
    let mut names = HashMap::new();
    let mut icons = HashMap::new();
    for n in rows {
        let next = groups.len();
        n.group = *groups.entry(n.app.clone()).or_insert(next);
        let name = names.entry(n.app.clone()).or_insert_with(|| {
            let fallback = n.app.split('!').next().unwrap_or("").rsplit(['\\', '.']).next().unwrap_or("");
            if com.is_err() || n.app.contains(['/', '\\', ':']) {
                fallback.to_owned()
            } else {
                crate::shell::friendly_name(None, Some(&n.app), fallback)
            }
        });
        if com.is_ok() && !n.app.contains(['/', '\\', ':']) && (icons.len() < 16 || icons.contains_key(&n.app)) {
            n.icon = icons
                .entry(n.app.clone())
                .or_insert_with(|| {
                    crate::shell::icon(&format!(r"shell:AppsFolder\{}", n.app), 72).map(std::sync::Arc::new)
                })
                .clone();
        }
        n.app.clone_from(name);
    }
}

// 区分一次成功的空结果与系统通知库暂时繁忙，避免一次失败把红点清空。
fn read_rows(details: bool) -> Option<Vec<Notice>> {
    let mut list = Vec::new();
    let db_path = format!(
        "{}\\Microsoft\\Windows\\Notifications\\wpndatabase.db",
        std::env::var("LOCALAPPDATA").unwrap_or_default()
    );
    if !std::path::Path::new(&db_path).exists() {
        return None;
    }
    unsafe {
        static DLL: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
        let lib = windows::Win32::Foundation::HMODULE(*DLL.get_or_init(|| {
            LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_or(0, |m| m.0 as isize)
        }) as _);
        if lib.is_invalid() {
            return None;
        }
        macro_rules! f {
            ($name:expr, $t:ty) => {
                match GetProcAddress(lib, $name) {
                    Some(p) => std::mem::transmute::<unsafe extern "system" fn() -> isize, $t>(p),
                    None => return None,
                }
            };
        }
        let open: Open = f!(s!("sqlite3_open_v2"), Open);
        let close: Close = f!(s!("sqlite3_close"), Close);
        let busy: Busy = f!(s!("sqlite3_busy_timeout"), Busy);
        let prepare: Prepare = f!(s!("sqlite3_prepare_v2"), Prepare);
        let step: Step = f!(s!("sqlite3_step"), Step);
        let finalize: Finalize = f!(s!("sqlite3_finalize"), Finalize);
        let col_text: ColText = f!(s!("sqlite3_column_text"), ColText);
        let col_i64: ColI64 = f!(s!("sqlite3_column_int64"), ColI64);

        let Ok(path) = CString::new(db_path) else { return None };
        let mut db = std::ptr::null_mut();
        if open(path.as_ptr(), &mut db, 1 /* READONLY */, std::ptr::null()) != 0 {
            if !db.is_null() {
                close(db);
            }
            return None;
        }
        busy(db, 200);
        let fields = if details { ", substr(cast(n.Payload as text),1,16384)" } else { "" };
        let tail = if details { " order by n.ArrivalTime desc limit 60" } else { "" };
        let sql=CString::new(format!("select h.PrimaryId,n.ArrivalTime{fields} from Notification n join NotificationHandler h on h.RecordId=n.HandlerId where n.Type='toast'{tail}")).unwrap();
        let mut st = std::ptr::null_mut();
        let mut status = -1;
        if prepare(db, sql.as_ptr(), -1, &mut st, std::ptr::null_mut()) == 0 {
            loop {
                status = step(st);
                if status != 100 {
                    break;
                }
                let t = col_text(st, 0);
                if !t.is_null() {
                    let app = CStr::from_ptr(t).to_string_lossy().into_owned();
                    let payload = if details { col_text(st, 2) } else { std::ptr::null() };
                    let lines =
                        if payload.is_null() { vec![] } else { text_nodes(&CStr::from_ptr(payload).to_string_lossy()) };
                    list.push(Notice { group: 0, raw_app: app.clone(), app, at: col_i64(st, 1), lines, icon: None });
                }
            }
            finalize(st);
        }
        close(db);
        if status != 101 {
            return None;
        }
    }
    Some(list)
}

// ---------- when each app was last looked at, so toasts already seen don't keep a badge up

// Read the toast text only while the notification panel is open. No links,
// images, markup, or commands from a notification are executed or persisted.
#[derive(Default)]
struct Notice {
    group: usize,
    app: String,
    raw_app: String,
    at: i64,
    lines: Vec<String>,
    icon: Option<std::sync::Arc<tiny_skia::Pixmap>>,
}

#[derive(Default)]
struct ClearedState {
    cleared_at: i64,
    dismissed: Vec<(i64, String)>,
}

fn cleared_path() -> String {
    format!("{}\\notifications-cleared.json", crate::config::dir())
}

fn cleared_store() -> &'static std::sync::Mutex<ClearedState> {
    static STORE: std::sync::OnceLock<std::sync::Mutex<ClearedState>> = std::sync::OnceLock::new();
    STORE.get_or_init(|| {
        let mut st = ClearedState::default();
        if !cfg!(test) {
            if let Ok(text) = std::fs::read_to_string(cleared_path()) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) {
                    st.cleared_at = v["cleared_at"].as_i64().unwrap_or(0);
                    if let Some(arr) = v["dismissed"].as_array() {
                        for item in arr {
                            if let (Some(at), Some(app)) = (item[0].as_i64(), item[1].as_str()) {
                                st.dismissed.push((at, app.to_owned()));
                            }
                        }
                    }
                }
            }
        }
        std::sync::Mutex::new(st)
    })
}

fn save_cleared(st: &ClearedState) {
    if cfg!(test) {
        return;
    }
    let _ = std::fs::create_dir_all(crate::config::dir());
    let arr: Vec<serde_json::Value> = st.dismissed.iter().map(|(at, a)| serde_json::json!([at, a])).collect();
    let v = serde_json::json!({ "cleared_at": st.cleared_at, "dismissed": arr });
    if let Ok(j) = serde_json::to_string(&v) {
        let _ = std::fs::write(cleared_path(), j);
    }
}

fn is_cleared(st: &ClearedState, at: i64, raw_app: &str, app: &str) -> bool {
    if st.cleared_at > 0 && at <= st.cleared_at {
        return true;
    }
    st.dismissed.iter().any(|(t, a)| *t == at && (a == raw_app || a == app))
}

/// Returns `Some(true)` when at least one notification is not yet cleared, or `None` if the DB is busy.
pub fn has_unread() -> Option<bool> {
    let list = toasts()?;
    if list.is_empty() {
        return Some(false);
    }
    let st = cleared_store().lock().unwrap_or_else(|e| e.into_inner());
    Some(list.iter().any(|(app, at)| !is_cleared(&st, *at, app, app)))
}

fn text_nodes(xml: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = xml;
    while let Some((_, part)) = rest.split_once("<text") {
        rest = part;
        if !part.starts_with([' ', '>', '\t', '\n', '\r']) {
            continue;
        }
        let Some((_, body)) = part.split_once('>') else { break };
        let Some((content, tail)) = body.split_once("</text>") else { break };
        rest = tail;
        let text = content
            .trim()
            .trim_start_matches("<![CDATA[")
            .trim_end_matches("]]>")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&");
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            out.push(text.chars().take(220).collect());
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

#[derive(Default)]
struct StackMotion {
    open: Option<usize>,
    transition: Option<(std::time::Instant, usize, bool)>,
}
pub struct Center {
    stacks: StackMotion,
    swipe: Option<(u32, f32, f32)>,
    dismissed: Vec<(i64, String)>,
    skip_click: bool,
    rows: Vec<Notice>,
    rx: Option<std::sync::mpsc::Receiver<Option<Vec<Notice>>>>,
    refreshed: std::time::Instant,
    hwnd: isize,
    first: usize,
    expanded: Option<usize>,
    hidden: bool,
    failed: bool,
}
impl Center {
    pub fn new() -> Self {
        Self {
            swipe: None,
            dismissed: vec![],
            skip_click: false,
            stacks: StackMotion::default(),
            rows: vec![],
            rx: None,
            refreshed: std::time::Instant::now(),
            hwnd: 0,
            first: 0,
            expanded: None,
            hidden: false,
            failed: false,
        }
    }
    // Group by the original application ID, even if friendly names collide.
    fn visible_rows(&self) -> Vec<(usize, usize, bool)> {
        let mut result = Vec::with_capacity(self.rows.len());
        for (i, n) in self.rows.iter().enumerate() {
            if self.rows[..i].iter().any(|other| other.group == n.group) {
                continue;
            }
            let rest = self.rows[i + 1..].iter().enumerate().filter(|(_, r)| r.group == n.group);
            result.push((i, 1 + rest.clone().count(), false));
            if self.stacks.open == Some(n.group) || self.stacks.transition.is_some_and(|(_, g, _)| g == n.group) {
                result.extend(rest.map(|(k, _)| (i + 1 + k, 1, true)));
            }
        }
        result
    }
    fn toggle(&mut self, i: usize) {
        let Some(n) = self.rows.get(i) else { return };
        let group = n.group;
        let opening = self.stacks.open != Some(group);
        self.stacks.open = opening.then_some(group);
        self.stacks.transition = crate::flyout::motion().then(|| (std::time::Instant::now(), group, opening));
        self.expanded = None;
        let head = self.visible_rows().iter().position(|r| r.0 == i).unwrap_or(0);
        self.first = if opening { head.min(self.visible_rows().len().saturating_sub(5)) } else { self.first.min(head) };
    }
    fn dismiss(&mut self, id: u32) {
        let i = match id {
            2000..=2999 => id - 2000,
            1000..=1999 => id - 1000,
            10..=999 => id - 10,
            _ => return,
        } as usize;
        if i >= self.rows.len() {
            return;
        }
        let n = self.rows.remove(i);
        let key = if n.raw_app.is_empty() { n.app.clone() } else { n.raw_app.clone() };
        if self.dismissed.len() >= 128 {
            self.dismissed.remove(0);
        }
        self.dismissed.push((n.at, key.clone()));
        if !cfg!(test) {
            let mut st = cleared_store().lock().unwrap_or_else(|e| e.into_inner());
            if st.dismissed.len() >= 256 {
                st.dismissed.remove(0);
            }
            if !st.dismissed.iter().any(|(t, a)| *t == n.at && a == &key) {
                st.dismissed.push((n.at, key));
            }
            save_cleared(&st);
            drop(st);
            crate::menubar::set_notif_dot(!self.rows.is_empty() || has_unread().unwrap_or(false));
        }
        self.stacks = StackMotion::default();
        self.expanded = None;
        self.first = self.first.min(self.visible_rows().len().saturating_sub(5));
        self.hidden = self.rows.is_empty();
    }
    fn clear_all(&mut self) {
        let max_at = self.rows.iter().map(|n| n.at).max().unwrap_or(0).max(now_filetime());
        self.stacks = StackMotion::default();
        self.rows.clear();
        self.first = 0;
        self.expanded = None;
        self.rx = None;
        self.hidden = true;
        if !cfg!(test) {
            let mut st = cleared_store().lock().unwrap_or_else(|e| e.into_inner());
            st.cleared_at = st.cleared_at.max(max_at);
            st.dismissed.clear();
            save_cleared(&st);
            drop(st);
            crate::menubar::set_notif_dot(false);
        }
    }
    fn refresh(&mut self) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let h = self.hwnd;
        self.failed = false;
        self.hidden = false;
        self.refreshed = std::time::Instant::now();
        if std::thread::Builder::new()
            .name("notification-panel".into())
            .spawn(move || {
                let mut rows = read_rows(true);
                if let Some(rows) = rows.as_mut() {
                    decorate(rows);
                }
                if tx.send(rows).is_ok()
                    && crate::shell::window_pid(windows::Win32::Foundation::HWND(h as _)) == std::process::id()
                {
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            windows::Win32::Foundation::HWND(h as _),
                            crate::flyout::WM_FLY_DATA,
                            windows::Win32::Foundation::WPARAM(0),
                            windows::Win32::Foundation::LPARAM(0),
                        );
                    }
                }
            })
            .is_ok()
        {
            self.rx = Some(rx);
        } else {
            self.failed = true;
        }
    }
}
impl crate::flyout::Content for Center {
    fn width(&self) -> f32 {
        398.
    }
    fn opened(&mut self, h: isize) {
        self.hwnd = h;
        self.refresh();
    }
    fn period_ms(&self) -> u32 {
        15000
    }
    fn animating(&self) -> bool {
        self.stacks.transition.is_some()
    }
    fn tick(&mut self) {
        if let Some((start, _, _)) = self.stacks.transition {
            if start.elapsed().as_millis() >= 210 {
                self.stacks.transition = None;
                self.first = self.first.min(self.visible_rows().len().saturating_sub(5));
            }
            return;
        }
        // 就绪消息未送达时，沿用现有节拍回收结果，避免面板永远停在读取中。
        if self.rx.is_some() {
            self.data();
            return;
        }
        if self.swipe.is_none()
            && self.stacks.open.is_none()
            && self.refreshed.elapsed().as_secs() >= 14
            && !self.hidden
            && self.first == 0
            && self.expanded.is_none()
        {
            self.refresh();
        }
    }
    fn data(&mut self) {
        match self.rx.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(Some(mut rows))) => {
                self.failed = false;
                let st = cleared_store().lock().unwrap_or_else(|e| e.into_inner());
                rows.retain(|n| {
                    let key = if n.raw_app.is_empty() { n.app.as_str() } else { n.raw_app.as_str() };
                    !is_cleared(&st, n.at, key, &n.app)
                        && !self.dismissed.iter().any(|(t, a)| *t == n.at && (a == key || a == &n.app))
                });
                drop(st);
                self.dismissed.retain(|(t, _)| *t > now_filetime() - 864000000000);
                if !cfg!(test) {
                    crate::menubar::set_notif_dot(!rows.is_empty());
                }
                self.swipe = None;
                self.rows = rows;
                self.stacks = StackMotion::default();
                self.first = 0;
                self.expanded = None;
                self.rx = None;
            }
            // 数据库忙与真正的空列表不同，保留最后一次成功读取的通知和展开状态。
            Some(Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.rx = None;
                self.failed = true;
            }
            _ => {}
        }
    }
    fn wheel(&mut self, d: i32) {
        self.stacks.transition = None;
        self.first =
            self.first.saturating_add_signed(-(d.signum() as isize)).min(self.visible_rows().len().saturating_sub(5));
        self.expanded = None;
    }
    fn press(&mut self, id: u32, x: f32) {
        self.skip_click = false;
        self.swipe = (10..2000).contains(&id).then_some((id, x, 0.));
    }
    fn drag(&mut self, id: u32, x: f32) {
        if let Some((key, from, dx)) = &mut self.swipe {
            if id == *key {
                *dx = (*from - x).clamp(0., 0.38);
            }
        }
    }
    fn release(&mut self, id: u32, x: f32) {
        self.drag(id, x);
        if let Some((key, _, dx)) = self.swipe.take() {
            self.skip_click = dx > 0.025;
            if key == id && dx >= 0.22 {
                self.dismiss(id);
            }
        }
    }
    fn click(&mut self, id: u32, _: f32) -> crate::flyout::Cmd {
        if std::mem::take(&mut self.skip_click) {
            return crate::flyout::Cmd::None;
        }
        match id {
            1 => {
                self.refresh();
            }
            2 => return crate::flyout::Cmd::Close,
            3 => self.clear_all(),
            4 => self.wheel(120),
            5 => self.wheel(-120),
            2000..=2999 => self.dismiss(id),
            1000.. => self.toggle((id - 1000) as usize),
            10.. => {
                let i = (id - 10) as usize;
                self.expanded = if self.expanded == Some(i) { None } else { Some(i) };
            }
            _ => {}
        }
        crate::flyout::Cmd::None
    }
    fn closing(&mut self) {
        self.rows.clear();
        self.rx = None;
        crate::gfx::clear_panel_text();
    }
    fn draw(&mut self, ui: &mut crate::flyout::Ui) -> f32 {
        let w = ui.w;
        let dark = true;
        let ink = |a| if dark { (248, 250, 255, a) } else { (21, 27, 38, a) };
        ui.heading(4., 17., "通知中心", 22., Some(w - 151.));
        ui.symbol_button(1, w - 134., 17., '\u{E72C}');
        let hover = ui.hit(3, w - 113., 1., 72., 32.);
        ui.inset(w - 113., 1., 72., 32., false, hover);
        ui.smooth_label_mid(
            w - 77. - ui.smooth_label_width("清除全部", 13.) / 2.,
            17.,
            "清除全部",
            13.,
            ink(245),
            None,
        );
        ui.symbol_button(2, w - 18., 17., '\u{E711}');
        if self.rows.is_empty() {
            let label = if self.failed {
                "读取失败，请重试"
            } else if self.rx.is_some() {
                "正在读取…"
            } else if self.hidden {
                "已清除所有通知"
            } else {
                "暂无可显示的通知"
            };
            ui.text_mid(8., 81., label, 14., 400, ink(180), w - 16.);
            return 130.;
        }
        let now = now_filetime();
        let mut y = 50.;
        let visible = self.visible_rows();
        let first = self.first.min(visible.len().saturating_sub(5));
        for &(i, count, child) in visible.iter().skip(first).take(5) {
            let n = &self.rows[i];
            let unfolded = self.stacks.open == Some(n.group);
            if child {
                if let Some((start, g, on)) = self.stacks.transition {
                    if g == n.group {
                        let t = crate::gfx::reveal(start.elapsed().as_secs_f32() / 0.21);
                        let amount = if on { t } else { 1. - t };
                        let step = 92. * amount;
                        if step < 85. {
                            if step > 2. {
                                ui.fill(8., y, w - 16., step, step.min(28.) * 0.5, ink(19));
                            }
                            y += step;
                            continue;
                        }
                        y -= 92. - step;
                    }
                }
            }
            let open = self.expanded == Some(i);
            let h = if open { 148. } else { 84. };
            let grouped = count > 1;
            if grouped && !unfolded {
                ui.fill(12., y + 8., w - 24., h, 17., ink(13));
                ui.fill(6., y + 4., w - 12., h, 17., ink(17));
            }
            let over = if grouped && !unfolded {
                ui.hit(1000 + i as u32, 0., y, w, h)
            } else {
                if grouped {
                    ui.hit(1000 + i as u32, 0., y, w, 30.);
                }
                ui.hit(10 + i as u32, 0., y + if grouped { 30. } else { 0. }, w, h - if grouped { 30. } else { 0. })
            };
            let dx = self
                .swipe
                .filter(|(key, _, _)| *key == 10 + i as u32 || *key == 1000 + i as u32)
                .map_or(0., |s| s.2 * w);
            if dx > 4. {
                ui.fill(w - dx, y + 2., dx, h - 4., 18., (242, 66, 69, 218));
                if dx > 48. {
                    ui.text_mid(w - dx * 0.5 - 13., y + h / 2., "收起", 13., 600, ink(255), 38.);
                }
            }
            ui.swipe_card(y, h, dx, |ui| {
                ui.inset(0., y, w, h, false, over);
                let app = n.app.as_str();
                let age = now.saturating_sub(n.at).max(0) / 10_000_000;
                let when = match age {
                    0..=59 => "刚刚".into(),
                    60..=3599 => format!("{} 分钟前", age / 60),
                    3600..=86399 => format!("{} 小时前", age / 3600),
                    _ => format!("{} 天前", age / 86400),
                };
                if let Some(icon) = &n.icon {
                    ui.image(icon, 12., y + 22., 40., 40.);
                } else {
                    let palette = [
                        (40, 125, 230, 245),
                        (45, 162, 126, 245),
                        (139, 91, 216, 245),
                        (212, 95, 91, 245),
                        (62, 141, 175, 245),
                    ];
                    let initial = app.chars().next().unwrap_or('·');
                    let color = palette[initial as usize % palette.len()];
                    ui.fill(12., y + 22., 40., 40., 12., color);
                    ui.outline(12., y + 22., 40., 40., 11.5, 1., ink(74));
                    let symbol = match app {
                        "日历" => Some('\u{E787}'),
                        "天气" => Some('\u{E753}'),
                        "邮件" => Some('\u{E715}'),
                        "提醒事项" => Some('\u{EA8F}'),
                        "音乐" => Some('\u{E8D6}'),
                        "文档" => Some('\u{E8A5}'),
                        _ => None,
                    };
                    if let Some(g) = symbol {
                        ui.glyph(32., y + 42., g, 21., ink(255));
                    } else {
                        let letter = initial.to_string();
                        ui.heading(32. - ui.smooth_label_width(&letter, 18.) / 2., y + 42., &letter, 18., Some(34.));
                    }
                }
                ui.smooth_label_mid(63., y + 17., app, 12., ink(195), Some(w - if grouped { 244. } else { 178. }));
                if grouped {
                    let label = if unfolded { "收起 ↑".into() } else { format!("{} 条 ↓", count) };
                    ui.fill(w - 174., y + 6., 58., 20., 10., ink(24));
                    ui.text_mid(w - 166., y + 16., &label, 12., 500, ink(235), 50.);
                }
                ui.smooth_label_mid(
                    w - 36. - ui.smooth_label_width(&when, 12.),
                    y + 17.,
                    &when,
                    12.,
                    ink(180),
                    Some(82.),
                );
                let x_hover = ui.hit(2000 + i as u32, w - 30., y + 6., 22., 22.);
                if x_hover {
                    ui.fill(w - 29., y + 7., 20., 20., 10., ink(44));
                }
                ui.glyph(w - 19., y + 17., '\u{E711}', 9.5, ink(if x_hover { 255 } else { 165 }));
                ui.heading(63., y + 39., n.lines.first().map_or("新通知", String::as_str), 15., Some(w - 78.));
                let detail = if n.lines.len() > 1 { n.lines[1..].join(" ") } else { String::new() };
                if open {
                    let full = if detail.is_empty() { n.lines.join(" ") } else { detail.clone() };
                    let mut line = String::new();
                    let mut row = 0;
                    for c in full.chars().take(170) {
                        if ui.text_w(&line, 13., 400) > w - 96. {
                            ui.text_mid(63., y + 63. + row as f32 * 19., &line, 13., 400, ink(210), w - 78.);
                            row += 1;
                            line.clear();
                            if row >= 4 {
                                break;
                            }
                        }
                        line.push(c);
                    }
                    if !line.is_empty() {
                        ui.text_mid(63., y + 63. + row as f32 * 19., &line, 13., 400, ink(210), w - 78.);
                    }
                } else {
                    ui.smooth_label_mid(63., y + 62., &detail, 13., ink(210), Some(w - 78.));
                }
            });
            y += h + 8.;
        }
        for (id, x, label) in [(4, w - 78., "↑"), (5, w - 37., "↓")] {
            let over = ui.hit(id, x, y, 34., 28.);
            ui.inset(x, y, 34., 28., false, over);
            ui.smooth_label_mid(x + 17. - ui.smooth_label_width(label, 14.) / 2., y + 14., label, 14., ink(245), None);
        }
        ui.text_mid(
            8.,
            y + 14.,
            &format!("{} – {}  /  {}", first + 1, (first + 5).min(visible.len()), visible.len()),
            12.,
            400,
            ink(178),
            w - 94.,
        );
        y + 32.
    }
}
#[test]
fn notification_stacks_preserve_identity_and_order() {
    use crate::flyout::Content;
    let mut c = Center::new();
    for group in [0, 1, 0, 2, 1, 0] {
        c.rows.push(Notice { group, app: "same".into(), raw_app: String::new(), at: 0, lines: vec![], icon: None });
    }
    assert_eq!(c.visible_rows(), vec![(0, 3, false), (1, 2, false), (3, 1, false)]);
    c.click(1000, 0.);
    assert_eq!(c.visible_rows().iter().map(|r| r.0).collect::<Vec<_>>(), [0, 2, 5, 1, 3]);
    c.click(1000, 0.);
    c.wheel(120);
    assert_eq!(c.visible_rows().len(), 3);
    assert!(!c.animating());
}
#[test]
fn notification_read_failure_preserves_cards_but_a_confirmed_empty_result_clears_them() {
    use crate::flyout::Content;
    let mut c = Center::new();
    c.rows.push(Notice { group: 0, app: "QQ".into(), raw_app: String::new(), at: 1, lines: vec![], icon: None });
    c.expanded = Some(0);
    let (tx, rx) = std::sync::mpsc::channel();
    c.rx = Some(rx);
    tx.send(None).unwrap();
    c.data();
    assert!(c.failed && c.rx.is_none() && c.expanded == Some(0));
    assert_eq!(c.rows.len(), 1);
    let (tx, rx) = std::sync::mpsc::channel();
    c.rx = Some(rx);
    c.tick();
    assert!(c.rx.is_some() && c.rows.len() == 1);
    tx.send(Some(Vec::new())).unwrap();
    c.tick();
    assert!(!c.failed && c.rx.is_none() && c.rows.is_empty() && c.expanded.is_none());
}

#[test]
fn swipe_only_hides_one_local_card() {
    use crate::flyout::Content;
    let mut c = Center::new();
    for at in [1, 2] {
        c.rows.push(Notice { group: 0, app: "日历".into(), raw_app: String::new(), at, lines: vec![], icon: None });
    }
    c.press(1000, 0.8);
    c.release(1000, 0.71);
    c.click(1000, 0.71);
    assert_eq!(c.rows.len(), 2);
    c.press(1000, 0.8);
    c.release(1000, 0.3);
    c.click(1000, 0.3);
    assert_eq!(c.rows.len(), 1);
    assert_eq!(c.rows[0].at, 2);
    assert!(c.expanded.is_none());
}
#[test]
fn safe_text_only() {
    assert_eq!(
        text_nodes("<toast><text id='1'>A &amp; B</text><text>你好</text><action content='x'/></toast>"),
        vec!["A & B", "你好"]
    );
    assert!(text_nodes("<image src='https://example.invalid'/>").is_empty());
}
#[test]
#[ignore]
fn center_layout() {
    use crate::flyout::Content;
    let mut c = Center::new();
    for (i, (app, head, text)) in [
        ("日历", "项目例会", "下午 2:00 – 2:30"),
        ("天气", "杭州 · 小雨", "预计 15 分钟后降雨逐渐减弱。"),
        ("邮件", "设计评审", "本周产品设计更新及测试反馈。"),
        ("提醒事项", "准备明天的演示", "今天 18:00"),
        ("音乐", "已加入播放列表", "轻音乐"),
        ("文档", "保存成功", "草稿"),
    ]
    .into_iter()
    .enumerate()
    {
        c.rows.push(Notice {
            group: i,
            app: app.into(),
            raw_app: String::new(),
            icon: None,
            at: now_filetime() - i as i64 * 600000000,
            lines: vec![head.into(), text.into()],
        });
    }
    unsafe {
        let _ =
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let (w, h, p) = crate::flyout::snapshot(&mut c, 1.);
    assert!(crate::gfx::save_png(concat!(env!("CARGO_MANIFEST_DIR"), "/target/center.png"), w, h, &p));
    c.wheel(-120);
    assert_eq!(c.first, 1);
    c.click(11, 0.);
    assert_eq!(c.expanded, Some(1));
    assert!(crate::flyout::snapshot(&mut c, 1.).1 > h);
    c.click(3, 0.);
    assert!(c.rows.is_empty() && c.hidden);
}
#[test]
#[ignore]
fn shared_notification_cursor_survives_monitor_removal() {
    let first = Seen::load();
    let second = Seen::load();
    let stamp = now_filetime() + 100;
    first.borrow_mut().mark("Chat.probe", stamp);
    assert!(second.borrow().at("CHAT.probe") >= stamp);
    drop(first);
    drop(second);
    assert!(Seen::load().borrow().at("Chat.Probe") >= stamp);
}

#[test]
#[ignore]
fn notification_probe() {
    let rows = read_rows(true).expect("unavailable notification database");
    println!("{} entries, {} with text", rows.len(), rows.iter().filter(|n| !n.lines.is_empty()).count());
    assert!(rows.len() <= 60 && rows.windows(2).all(|v| v[0].at >= v[1].at));
}

pub struct Seen {
    map: HashMap<String, i64>,
    baseline: i64,
}

pub fn now_filetime() -> i64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    (unix / 100) as i64 + 116_444_736_000_000_000
}

impl Seen {
    // 所有屏幕只维护一份已读游标。最后一个 Dock 关闭后再释放。
    pub fn load() -> std::rc::Rc<std::cell::RefCell<Seen>> {
        use std::{
            cell::RefCell,
            rc::{Rc, Weak},
        };
        thread_local! {static LIVE: RefCell<Weak<RefCell<Seen>>> = const { RefCell::new(Weak::new()) };}
        LIVE.with_borrow_mut(|slot| {
            if let Some(live) = slot.upgrade() {
                return live;
            }
            let mut map: HashMap<_, _> = crate::config::read_notification_marks()
                .ok()
                .flatten()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(k, v)| Some((k.to_lowercase(), v.as_i64()?)))
                .collect();
            let baseline = *map.entry("*".into()).or_insert_with(|| {
                let now = now_filetime();
                let _ = crate::config::mark_notification("*", now);
                now
            });
            let live = Rc::new(RefCell::new(Seen { map, baseline }));
            *slot = Rc::downgrade(&live);
            live
        })
    }

    pub fn at(&self, app: &str) -> i64 {
        self.map.get(&app.to_lowercase()).copied().unwrap_or(self.baseline)
    }

    pub fn mark(&mut self, app: &str, at: i64) {
        let key = app.to_lowercase();
        let at = at.max(now_filetime());
        self.map.insert(key.clone(), at);
        let _ = crate::config::mark_notification(&key, at);
    }
}
