//! 从标题、系统通知和任务栏事件合并未读与提醒状态。
use super::*;

impl Dock {
    // -------------------------------------------------------------- badges

    /// One notification database query per polling interval, irrespective of
    /// monitor count. Each dock still computes its own badges and seen state.
    pub(super) fn poll_toasts(&mut self) {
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
                if std::thread::Builder::new()
                    .name("toasts".into())
                    .spawn(move || {
                        let _ = tx.send(badges::toasts());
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

    /// Badge = the larger of a "(N)" window title and Action Center toasts since the app was last in front.
    pub(super) fn update_badges(&mut self) {
        let Some(seen) = self.seen.as_mut() else { return };
        let fg = unsafe { GetForegroundWindow() };
        let mut changed = false;
        let mut notify = false;
        let root = unsafe { GetAncestor(fg, GA_ROOTOWNER) };
        for it in &mut self.items {
            if it.trash || it.stack || it.batteries {
                continue;
            }
            let mut n = it.wins.iter().map(|w| badges::from_title(&w.title)).max().unwrap_or(0);
            let front = it.wins.iter().any(|w| w.hwnd == fg || w.hwnd == root);
            let mut latest = 0;
            let title_count = n;
            if let Some(a) = &it.aumid {
                // While in front, the app owns its own unread state.
                let at = seen.at(a);
                let mut fresh = 0u32;
                for toast in self.toasts.iter().filter(|t| t.1 > at && eq_ic(&t.0, a)) {
                    latest = latest.max(toast.1);
                    fresh += 1;
                }
                if front && fresh > 0 {
                    seen.mark(a);
                    fresh = 0;
                }
                n = n.max(fresh);
            }
            let rising = it.new_unread(title_count, latest);
            if front || it.wins.is_empty() {
                if it.attention_pending {
                    it.acknowledge();
                    changed = true;
                }
            } else if rising && !it.leaving {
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
        if h.0.is_null() || h == unsafe { GetForegroundWindow() } {
            return;
        }
        let Some(it) = self.items.iter_mut().find(|i| !i.leaving && i.wins.iter().any(|w| w.hwnd == h)) else { return };
        // A sustained timer request counts once until a quiet gap or a genuine new message.
        if !it.alert(Instant::now(), false, self.cfg.reduce_motion) {
            return;
        }
        self.peek(ATTENTION_CYCLE * 5.0);
        self.wake();
    }
}
