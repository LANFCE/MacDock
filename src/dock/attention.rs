//! 从标题、系统通知和任务栏事件合并未读与提醒状态。
use super::*;

// 只有完整的程序名或已知的应用标识可作后备，不能把 QQ 音乐、分享菜单、
// 浏览器配置或企业微信的消息挂到另一个图标上。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Chat {
    QQ,
    WeChat,
}

fn chat_id(id: &str) -> Option<Chat> {
    let id = id.split_once('!').map_or(id, |(family, _)| family.split_once('_').map_or(family, |(app, _)| app));
    if ["qq", "qq.exe", "tencent.qq", "tencent.qqnt", "tencent.qqdesktop"].iter().any(|v| eq_ic(id, v)) {
        Some(Chat::QQ)
    } else if ["wechat", "weixin", "wechat.exe", "weixin.exe", "tencent.wechat", "tencent.weixin", "tencent.wechatapp"]
        .iter()
        .any(|v| eq_ic(id, v))
    {
        Some(Chat::WeChat)
    } else {
        None
    }
}

fn chat(it: &Item) -> Option<Chat> {
    it.exe
        .as_deref()
        .and_then(|s| s.rsplit(['\\', '/']).next())
        .and_then(chat_id)
        .or_else(|| it.aumid.as_deref().and_then(chat_id))
}

// 多个图标同分时拒绝猜测账号或浏览器配置。
fn unique(items: &[Item], score: impl Fn(&Item) -> u8) -> Option<usize> {
    let mut best = 0;
    let mut result = None;
    for (n, it) in
        items.iter().enumerate().filter(|(_, it)| !it.leaving && it.is_app() && (it.pinned() || it.running()))
    {
        let rank = score(it);
        if rank > best {
            best = rank;
            result = Some(n);
        } else if rank == best {
            result = None;
        }
    }
    result
}

fn toast_target(items: &[Item], id: &str) -> Option<usize> {
    if id.is_empty() {
        return None;
    }
    let kind = chat_id(id);
    unique(items, |it| {
        let exact = |v: &String| eq_ic(v, id);
        if it.aumid.as_ref().is_some_and(exact) || it.wins.iter().any(|w| w.window_aumid.as_ref().is_some_and(exact)) {
            return 4;
        }
        if it.profile_directory.is_some() {
            return 0;
        }
        if it.wins.iter().any(|w| w.aumid.as_ref().is_some_and(exact)) {
            return 3;
        }
        if it.exe.as_ref().is_some_and(exact) {
            return 2;
        }
        u8::from(kind.is_some() && kind == chat(it))
    })
}

fn flash_target(
    items: &[Item],
    h: HWND,
    root: HWND,
    pid: u32,
    lookup: impl FnOnce() -> (Option<String>, Option<String>),
) -> Option<usize> {
    if pid == 0 || h.is_invalid() {
        return None;
    }
    let direct = unique(items, |it| {
        it.wins
            .iter()
            .filter(|w| w.pid == pid)
            .map(|w| {
                if w.hwnd == h {
                    3
                } else if w.hwnd == root {
                    2
                } else {
                    1
                }
            })
            .max()
            .unwrap_or(0)
    });
    if direct.is_some() || items.iter().any(|it| it.wins.iter().any(|w| w.pid == pid)) {
        return direct;
    }
    let (path, app) = lookup();
    unique(items, |it| {
        if it.profile_directory.is_some() {
            return 0;
        }
        if it.aumid.as_ref().zip(app.as_ref()).is_some_and(|(a, b)| !a.is_empty() && eq_ic(a, b)) {
            return 2;
        }
        u8::from(it.exe.as_ref().zip(path.as_ref()).is_some_and(|(a, b)| !a.is_empty() && eq_ic(a, b)))
    })
}

impl Item {
    fn is_front(&self, fg: HWND, root: HWND) -> bool {
        self.wins.iter().any(|w| (w.hwnd == fg || w.hwnd == root) && w.pid != 0 && shell::window_pid(w.hwnd) == w.pid)
    }

    pub(super) fn attention_expired(&self, fg: HWND, root: HWND) -> bool {
        self.leaving || (!self.pinned() && self.wins.is_empty()) || self.is_front(fg, root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(path: &str) -> Item {
        let mut item = Item::new(format!("pin:{path}"), "fixture".into(), None, 1.);
        item.exe = Some(path.into());
        item
    }

    fn window(pid: u32, h: isize) -> AppWindow {
        AppWindow {
            hwnd: HWND(h as _),
            pid,
            exe: None,
            aumid: None,
            window_aumid: None,
            profile_directory: None,
            relaunch: None,
            title: String::new(),
        }
    }

    #[test]
    fn chat_badge_requires_exact_client_or_a_unique_known_id() {
        let mut apps = [pin(r"D:\WX\Weixin.exe"), pin(r"C:\Apps\qq.exe"), pin(r"C:\Apps\QQMusic.exe")];
        for id in [r"d:\wx\WEIXIN.exe", "Tencent.WeChat", "Weixin", "Tencent.Weixin_a1b2!App"] {
            assert_eq!(toast_target(&apps, id), Some(0));
        }
        assert_eq!(toast_target(&apps, "Tencent.QQNT"), Some(1));
        for unrelated in
            ["WeixinShare_x!WeixinShare", "QQExtension_f!QQExtension.Menu", "QQMusic", "Tencent.WXWork", "QQUpdate", ""]
        {
            assert_eq!(toast_target(&apps, unrelated), None);
        }
        apps[2] = pin(r"D:\QQ\qq.exe");
        assert_eq!(toast_target(&apps, "QQ"), None);
        assert_eq!(toast_target(&apps, r"c:\apps\QQ.EXE"), Some(1));
    }

    #[test]
    fn exact_window_beats_shared_process_and_does_not_cross_profiles() {
        let mut a = pin("Browser.exe");
        let mut w = window(42, 10);
        w.aumid = Some("browser".into());
        w.window_aumid = Some("browser.p1".into());
        a.profile_directory = Some("Default".into());
        a.wins.push(w);
        let mut b = pin("Browser.exe");
        b.wins.push(window(42, 11));
        let apps = [a, b];
        assert_eq!(toast_target(&apps, "browser.P1"), Some(0));
        assert_eq!(toast_target(&apps, "browser"), None);
        assert_eq!(flash_target(&apps, HWND(90 as _), HWND(10 as _), 42, || panic!()), Some(0));
        assert_eq!(flash_target(&apps, HWND(80 as _), HWND(80 as _), 42, || panic!()), None);
        assert_eq!(flash_target(&apps, HWND(10 as _), HWND(10 as _), 54, || (None, None)), None);
    }

    #[test]
    #[ignore = "isolated Dock and synthetic notification records"]
    fn chat_alert_stream_live() {
        let h = create_window();
        let mut cfg = Config::default();
        cfg.hide_taskbar = false;
        cfg.auto_hide = false;
        cfg.hide_maximized = true;
        cfg.badges = true;
        cfg.reduce_motion = true;
        let mut d = Dock::new(h, cfg, Display::primary());
        d.maximized = true;
        d.seen = Some(badges::Seen::load());
        d.items = vec![pin(r"D:\Apps\Weixin.exe"), pin(r"D:\Apps\QQ.exe")];
        d.update_badges();
        let t = badges::now_filetime() + 100;
        d.toasts = Arc::new(vec![("Tencent.QQ".into(), t), ("Tencent.Weixin".into(), t)]);
        let before = Instant::now();
        d.update_badges();
        assert!(d.peek_until > before);
        assert!(d.items.iter().all(|i| i.attention_pending && !i.attention && i.badge == 1));
        d.items[0].acknowledge();
        d.update_badges();
        assert!(!d.items[0].attention_pending);
        d.cfg.reduce_motion = false;
        d.toasts = Arc::new(vec![("Tencent.QQ".into(), t), ("Tencent.Weixin".into(), t + 1)]);
        d.update_badges();
        assert!(d.items[0].attention_pending && d.items[0].attention);
        d.seen.as_ref().unwrap().borrow_mut().mark("Tencent.Weixin", t + 1);
        d.update_badges();
        assert_eq!(d.items[0].badge, 0);
        assert_eq!(d.items[1].badge, 1);
        d.fullscreen = true;
        d.peek_until = Instant::now();
        let before = d.peek_until;
        d.peek(10.);
        assert_eq!(d.peek_until, before);
        unsafe {
            DestroyWindow(h).unwrap();
        }
    }

    #[test]
    fn tray_only_flash_survives_empty_window_list_until_acknowledged() {
        let mut apps = [pin(r"C:\Q\QQ.exe")];
        let none = HWND::default();
        let h = HWND(123 as _);
        assert_eq!(flash_target(&apps, h, h, 17, || (Some(r"c:\q\qq.exe".into()), None)), Some(0));
        assert_eq!(flash_target(&apps, h, h, 0, || panic!()), None);
        assert_eq!(flash_target(&apps, h, h, 41, || (Some(r"D:\Q\QQ.exe".into()), None)), None);
        let app = &mut apps[0];
        assert!(app.alert(Instant::now(), false, true));
        assert!(!app.attention_expired(none, none));
        assert!(app.attention_pending && !app.attention);
        app.acknowledge();
        assert!(!app.attention_pending);
        app.leaving = true;
        assert!(app.attention_expired(none, none));
    }
}

impl Dock {
    // -------------------------------------------------------------- badges

    /// One notification database query per polling interval, irrespective of
    /// monitor count. A completed read wakes the UI without another polling interval.
    pub(super) fn poll_toasts(&mut self) {
        if self.seen.is_none() {
            return;
        }
        #[derive(Default)]
        struct Feed {
            pending: Option<std::sync::mpsc::Receiver<Vec<(String, i64)>>>,
            last: Option<Instant>,
            rows: Arc<Vec<(String, i64)>>,
        }
        thread_local! { static FEED: std::cell::RefCell<Feed> = Default::default(); }
        let rows = FEED.with(|cell| {
            let mut f = cell.borrow_mut();
            if let Some(rx) = &f.pending {
                match rx.try_recv() {
                    Ok(rows) => {
                        if *f.rows != rows {
                            f.rows = Arc::new(rows);
                        }
                        f.pending = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => f.pending = None,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            if !self.hidden && f.pending.is_none() && f.last.is_none_or(|t| t.elapsed() >= Duration::from_millis(2700))
            {
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let dock = self.hwnd.0 as isize;
                let previous = f.rows.clone();
                if std::thread::Builder::new()
                    .name("toasts".into())
                    .spawn(move || {
                        let Some(mut rows) = badges::toasts() else { return };
                        rows.sort_unstable();
                        let changed = *previous != rows;
                        if tx.send(rows).is_ok() && changed {
                            let hwnd = HWND(dock as *mut _);
                            if shell::window_pid(hwnd) == std::process::id() {
                                // SAFETY: 不传递指针，窗口销毁后由下次正常轮询接手。
                                unsafe {
                                    let _ = PostMessageW(hwnd, WM_TOASTS_READY, WPARAM(0), LPARAM(0));
                                }
                            }
                        }
                    })
                    .is_ok()
                {
                    f.pending = Some(rx);
                    f.last = Some(Instant::now());
                }
            }
            f.rows.clone()
        });
        if !Arc::ptr_eq(&self.toasts, &rows) {
            self.toasts = rows;
            self.update_badges();
        }
    }

    pub(super) fn update_badges(&mut self) {
        let Some(cursor) = self.seen.as_ref() else { return };
        let mut changed = false;
        let mut notify = false;
        // SAFETY: 只读取当前前台窗口与根所有者，不跨进程发送消息。
        let fg = unsafe { GetForegroundWindow() };
        let root = unsafe { GetAncestor(fg, GA_ROOTOWNER) };
        let mut seen = cursor.borrow_mut();
        let mut counts = vec![(0u32, 0i64); self.items.len()];
        for chunk in self.toasts.chunk_by(|a, b| a.0 == b.0) {
            let id = &chunk[0].0;
            let at = seen.at(id);
            let latest = chunk.iter().map(|r| r.1).max().unwrap_or(0);
            if latest <= at {
                continue;
            }
            let Some(idx) = toast_target(&self.items, id) else { continue };
            if self.items[idx].is_front(fg, root) {
                seen.mark(id, latest);
            } else {
                counts[idx].0 += chunk.iter().filter(|r| r.1 > at).count() as u32;
                counts[idx].1 = counts[idx].1.max(latest);
            }
        }
        drop(seen);
        for (it, (fresh, latest)) in self.items.iter_mut().zip(counts) {
            if !it.is_app() {
                continue;
            }
            let chat = chat(it).is_some();
            let title_count = it.wins.iter().map(|w| badges::from_title(&w.title, chat)).max().unwrap_or(0);
            let n = title_count.max(fresh);
            let rising = it.new_unread(title_count, latest);
            if it.attention_expired(fg, root) {
                if it.attention_pending {
                    it.acknowledge();
                    changed = true;
                }
            } else if rising {
                notify |= it.alert(Instant::now(), true, self.cfg.reduce_motion);
            }
            if n != it.badge {
                it.badge = n;
                changed = true;
            }
        }
        if notify {
            self.peek(ATTENTION_CYCLE * 5.);
        }
        if changed || notify {
            self.wake();
        }
    }

    // -------------------------------------------------------------- attention

    pub(super) fn wants_attention(&mut self, h: HWND) {
        let pid = shell::window_pid(h);
        // SAFETY: 仅查询 HWND 身份；找不到来源时不发提醒，不尝试激活。
        let (root, fg) = unsafe { (GetAncestor(h, GA_ROOTOWNER), GetForegroundWindow()) };
        if pid == 0 || h == fg || pid == std::process::id() {
            return;
        }
        let Some(i) = flash_target(&self.items, h, root, pid, || shell::query_process(pid)) else { return };
        let it = &mut self.items[i];
        if shell::window_pid(h) != pid || it.is_front(fg, unsafe { GetAncestor(fg, GA_ROOTOWNER) }) {
            return;
        }
        // A sustained timer request counts once until a quiet gap or a genuine new message.
        if !it.alert(Instant::now(), false, self.cfg.reduce_motion) {
            return;
        }
        self.peek(ATTENTION_CYCLE * 5.0);
        self.wake();
    }
}
