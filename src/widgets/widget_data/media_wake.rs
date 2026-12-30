//! 媒体线程的单次唤醒信号。读取中到达的回调只保留一次，暂停和无订阅时没有周期心跳。
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wake {
    Idle,
    Pending,
    Closed,
}

pub(super) struct Signal {
    state: Mutex<Wake>,
    ready: Condvar,
}

impl Signal {
    pub(super) const fn new() -> Self {
        Self { state: Mutex::new(Wake::Idle), ready: Condvar::new() }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, Wake> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn notify(&self) {
        let mut state = self.state();
        if *state != Wake::Closed {
            *state = Wake::Pending;
            self.ready.notify_one();
        }
    }

    pub(super) fn close(&self) {
        *self.state() = Wake::Closed;
        self.ready.notify_one();
    }

    pub(super) fn is_closed(&self) -> bool {
        *self.state() == Wake::Closed
    }

    // 通知、退出、等待条件和消费共用同一把锁。退出不会被后来的播放器回调改回 Pending。
    pub(super) fn wait(&self, interval: Option<Duration>) -> bool {
        let mut guard = self.state();
        let idle = |state: &mut Wake| *state == Wake::Idle;
        if let Some(timeout) = interval {
            if *guard == Wake::Pending {
                // 延续活动播放期间的突发通知合并，休眠时不能持锁阻塞 WinRT 回调。
                drop(guard);
                std::thread::sleep(Duration::from_millis(65));
                guard = self.state();
            }
            guard = self.ready.wait_timeout_while(guard, timeout, idle).unwrap_or_else(|e| e.into_inner()).0;
        } else {
            guard = self.ready.wait_while(guard, idle).unwrap_or_else(|e| e.into_inner());
        }
        let notified = *guard != Wake::Idle;
        if *guard == Wake::Pending {
            *guard = Wake::Idle;
        }
        notified
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_signal_survives_a_read_and_bursts_coalesce() {
        let signal = Signal::new();
        signal.notify();
        signal.notify();
        assert!(signal.wait(None));
        assert!(!signal.wait(Some(Duration::ZERO)));
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| signal.wait(None));
            signal.notify();
            assert!(waiter.join().unwrap());
        });
    }

    #[test]
    fn pause_and_resume_notifications_cannot_be_lost_before_wait_or_on_quit() {
        use std::sync::{mpsc, Arc};

        let signal = Arc::new(Signal::new());
        let (ack, received) = mpsc::channel();
        let receiver = signal.clone();
        let worker = std::thread::spawn(move || {
            let mut seen = 0;
            loop {
                receiver.wait(None);
                if receiver.is_closed() {
                    return seen;
                }
                seen += 1;
                if ack.send(seen).is_err() {
                    return seen;
                }
            }
        });
        // 应答后发送下一次暂停或恢复，覆盖通知早于下一次 wait、以及已经睡眠两条路径。
        for step in 1..=256 {
            signal.notify();
            assert_eq!(received.recv_timeout(Duration::from_secs(2)).unwrap(), step);
        }
        signal.close();
        signal.notify();
        assert!(matches!(received.recv_timeout(Duration::from_secs(2)), Err(mpsc::RecvTimeoutError::Disconnected)));
        assert_eq!(worker.join().unwrap(), 256);
        assert!(signal.is_closed());
        assert!(signal.wait(Some(Duration::ZERO)));
    }

    #[test]
    #[ignore = "31 s synthetic timing comparison without accessing a media session"]
    fn media_idle_timeouts_live() {
        // 与旧实现相同的 2 秒暂停、30 秒空闲间隔。四组只运行等待路径。
        let signals: [_; 4] = std::array::from_fn(|_| Signal::new());
        let intervals = [Some(Duration::from_secs(2)), Some(Duration::from_secs(30)), None, None];
        let start = std::sync::Barrier::new(5);
        std::thread::scope(|scope| {
            let start = &start;
            let workers: Vec<_> = signals
                .iter()
                .zip(intervals)
                .map(|(signal, interval)| {
                    scope.spawn(move || {
                        start.wait();
                        let mut timeouts = 0;
                        while !signal.wait(interval) {
                            timeouts += 1;
                        }
                        timeouts
                    })
                })
                .collect();
            start.wait();
            std::thread::sleep(Duration::from_secs(31));
            for signal in &signals {
                signal.notify();
            }
            let counts: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
            println!("31 s, timed waits [paused before, idle before, paused after, idle after] = {counts:?}");
            assert!(counts[0] > 0 && counts[1] > 0);
            assert_eq!(&counts[2..], &[0, 0]);
        });
    }
}
