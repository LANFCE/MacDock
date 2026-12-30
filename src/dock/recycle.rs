//! 回收站点击只在用户实际点击时查询一次。前台切换后丢弃迟到结果。
use super::*;

#[derive(Default)]
pub(super) struct TrashClick {
    pending: Option<(Instant, HWND, std::sync::mpsc::Receiver<Option<shell::RecycleView>>)>,
    last_open: Option<Instant>,
    target: Option<(HWND, Instant)>,
}

fn may_open(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(1200))
}

impl TrashClick {
    pub(super) fn aimed_at(&mut self, h: HWND) -> bool {
        self.target.take().is_some_and(|(win, t)| win == h && t.elapsed() < Duration::from_millis(500))
    }

    fn open(&mut self) {
        let now = Instant::now();
        if may_open(self.last_open, now) {
            self.last_open = Some(now);
            shell::launch(TRASH);
        }
    }

    pub(super) fn request(&mut self, dock: HWND, front: HWND) {
        if let Some((since, _, rx)) = &self.pending {
            // 卡住的 Explorer 只占一个查询，不能反复点击就无限创建线程。
            if since.elapsed() < Duration::from_secs(2)
                || matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty))
            {
                return;
            }
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let receiver = dock.0 as isize;
        let active = front.0 as isize;
        if std::thread::Builder::new()
            .name("recycle-view".into())
            .spawn(move || {
                let view = shell::recycle_view(active);
                let window = HWND(receiver as _);
                if tx.send(view).is_ok() && shell::window_pid(window) == std::process::id() {
                    // SAFETY: 消息只唤醒自己的 UI 线程。窗口身份不来自消息参数。
                    unsafe {
                        let _ = PostMessageW(window, WM_TRASH_READY, WPARAM(0), LPARAM(0));
                    }
                }
            })
            .is_err()
        {
            self.open();
            return;
        }
        self.pending = Some((Instant::now(), front, rx));
    }

    pub(super) fn ready(&mut self, front: HWND) -> Option<Act> {
        let (sent, original, rx) = self.pending.as_ref()?;
        let view = rx.try_recv().ok()?;
        let stale = *original != front || sent.elapsed() >= Duration::from_secs(2);
        self.pending = None;
        if stale {
            return None;
        }
        let Some(view) = view else {
            self.open();
            return None;
        };
        let h = view.window()?;
        self.last_open = None;
        let active = h == front && !unsafe { IsIconic(h) }.as_bool();
        self.target = Some((h, Instant::now()));
        Some(Act::DockClick { front: h, wins: vec![h], active })
    }
}

#[test]
fn launch_debounce_only_covers_the_pending_explorer_open() {
    let t = Instant::now();
    assert!(may_open(None, t));
    assert!(!may_open(Some(t), t + Duration::from_millis(600)));
    assert!(may_open(Some(t), t + Duration::from_secs(2)));
}
