//! 限制仍由 WGC 持有资源的关闭请求。只在绑定、解绑时记账，视频帧不走这把锁。
//! 不在 Drop 中同步等待 Close，也不丢弃尚未解绑的回调。积压解除时主动唤醒受阻的窗口。

use super::MAX_WINDOWS;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

// 一组窗口同时换源时，允许旧的一整组尚在关闭。跨面板的总量也要计算，
// 否则每次重开面板都会启动新 worker，绕过单个 worker 的上限。
const LOCAL_LIMIT: usize = MAX_WINDOWS + 1;
const PROCESS_LIMIT: usize = 4 * MAX_WINDOWS;

#[derive(Default)]
struct Backlog {
    total: usize,
    waiting: Vec<Weak<Gate>>,
}

pub(super) struct Gate {
    backlog: Arc<Mutex<Backlog>>,
    local: AtomicUsize,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Gate {
    pub(super) fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        static GLOBAL: OnceLock<Arc<Mutex<Backlog>>> = OnceLock::new();
        Self::with_backlog(GLOBAL.get_or_init(Default::default).clone(), wake)
    }

    fn with_backlog(backlog: Arc<Mutex<Backlog>>, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { backlog, local: AtomicUsize::new(0), wake: Box::new(wake) })
    }

    // 每个 worker 串行创建会话，且最多有 MAX_WINDOWS 个仍在使用的源。
    // 阻止新建，仍允许所有已打开的源立即进入异步回收。
    pub(super) fn may_start(self: &Arc<Self>) -> bool {
        let mut backlog = self.backlog.lock().unwrap_or_else(|e| e.into_inner());
        if backlog.total < PROCESS_LIMIT && self.local.load(Ordering::Relaxed) < LOCAL_LIMIT {
            return true;
        }
        let me = Arc::downgrade(self);
        backlog.waiting.retain(|w| w.strong_count() != 0);
        if !backlog.waiting.iter().any(|w| w.ptr_eq(&me)) {
            backlog.waiting.push(me);
        }
        false
    }

    pub(super) fn retire(self: &Arc<Self>) -> Retirement {
        let mut backlog = self.backlog.lock().unwrap_or_else(|e| e.into_inner());
        backlog.total += 1;
        self.local.fetch_add(1, Ordering::Relaxed);
        Retirement { backlog: self.backlog.clone(), owner: Arc::downgrade(self) }
    }
}

// 仅在会话、帧池和回调全部释放之后归还额度。旧 worker 的回收不应续命旧窗口。
pub(super) struct Retirement {
    backlog: Arc<Mutex<Backlog>>,
    owner: Weak<Gate>,
}

impl Drop for Retirement {
    fn drop(&mut self) {
        let mut backlog = self.backlog.lock().unwrap_or_else(|e| e.into_inner());
        backlog.total -= 1;
        if let Some(owner) = self.owner.upgrade() {
            owner.local.fetch_sub(1, Ordering::Relaxed);
        }
        if backlog.total >= PROCESS_LIMIT {
            return;
        }
        let mut ready = Vec::new();
        backlog.waiting.retain(|w| {
            let Some(gate) = w.upgrade() else { return false };
            if gate.local.load(Ordering::Relaxed) >= LOCAL_LIMIT {
                return true;
            }
            ready.push(gate);
            false
        });
        drop(backlog);
        for gate in ready {
            (gate.wake)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stuck_close_bounds_rebinding_then_retries_once() {
        let backlog = Arc::new(Mutex::new(Backlog::default()));
        let signals = Arc::new(AtomicUsize::new(0));
        let gate = Gate::with_backlog(backlog.clone(), {
            let signals = signals.clone();
            let backlog = backlog.clone();
            move || {
                // 唤醒代码可直接请求重试，不能在锁内调用。
                assert!(backlog.try_lock().is_ok());
                signals.fetch_add(1, Ordering::Relaxed);
            }
        });
        let mut pending: Vec<_> = (0..MAX_WINDOWS).map(|_| gate.retire()).collect();
        assert!(gate.may_start(), "a whole screen can switch at once");
        pending.push(gate.retire());
        for _ in 0..10_000 {
            assert!(!gate.may_start());
        }
        assert_eq!(backlog.lock().unwrap().waiting.len(), 1);
        let second = Gate::with_backlog(backlog.clone(), || {});
        assert!(second.may_start(), "healthy monitors are independent");
        drop(second.retire());
        assert_eq!(signals.load(Ordering::Relaxed), 0);
        pending.pop();
        assert_eq!(signals.load(Ordering::Relaxed), 1);
        assert!(gate.may_start());
        drop(pending);
        assert_eq!(signals.load(Ordering::Relaxed), 1);
        assert_eq!(backlog.lock().unwrap().total, 0);
    }

    #[test]
    fn retired_panels_count_toward_global_limit_without_retaining_window_callbacks() {
        let backlog = Arc::new(Mutex::new(Backlog::default()));
        let mut pending = Vec::new();
        for _ in 0..PROCESS_LIMIT {
            let panel = Gate::with_backlog(backlog.clone(), || panic!("expired panel"));
            assert!(panel.may_start());
            pending.push(panel.retire());
        }
        for _ in 0..100 {
            let panel = Gate::with_backlog(backlog.clone(), || panic!("expired panel"));
            assert!(!panel.may_start());
        }
        assert_eq!(backlog.lock().unwrap().waiting.len(), 1);
        let calls = Arc::new(AtomicUsize::new(0));
        let worker = Gate::with_backlog(backlog.clone(), {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::Relaxed);
            }
        });
        assert!(!worker.may_start());
        std::thread::spawn(move || drop(pending)).join().unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert!(worker.may_start());
        assert!(backlog.lock().unwrap().waiting.is_empty());
    }
}
