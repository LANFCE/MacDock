//! 线程内消息队列。Win32 回调只能入队，不能直接借用 App 或在持有队列时分发。
use super::{dock::DockEv, fly_settings, flyout, genie, menubar, HWND, POINT};
use std::cell::RefCell;

pub(crate) enum Ev {
    WinApps,
    Quick(HWND, u32, usize),
    Dock(HWND, DockEv),
    Genie(genie::GenieEv),
    Bar(menubar::BarEv),
    /// the flyout window it came from (a closing one still sends a deactivate)
    Fly(isize, flyout::FlyEv),
    Stage(HWND, u32, usize, Option<POINT>),
    Foreground(isize),
    MinimizeStart(isize, u32),
    MoveSizeEnd(isize),
    Settings(fly_settings::Change),
    OverviewPick(HWND, u32),
    StageTap(i32, i32, bool),
    DesktopMenu(i32, i32),
    /// Alt+Space
    Spotlight,
    Notices,
}

thread_local! {
    pub(crate) static EVENTS: RefCell<Vec<Ev>> = const { RefCell::new(Vec::new()) };
}

/// 与 hang.log 的历史数值一一对应，出于诊断兼容不要重排。
pub(super) fn ev_kind(e: &Ev) -> u32 {
    match e {
        Ev::Dock(..) => 1,
        Ev::Genie(_) => 2,
        Ev::Bar(_) => 3,
        Ev::Fly(..) => 4,
        Ev::StageTap(..) | Ev::Stage(..) => 13,
        Ev::Foreground(_) => 5,
        Ev::MinimizeStart(..) => 6,
        Ev::MoveSizeEnd(_) => 7,
        Ev::Settings(_) => 8,
        Ev::Quick(..) => 14,
        Ev::Spotlight | Ev::WinApps => 9,
        Ev::Notices => 11,
        Ev::DesktopMenu(..) => 12,
        Ev::OverviewPick(..) => 10,
    }
}

pub(crate) fn push(e: Ev) {
    EVENTS.with(|q| q.borrow_mut().push(e));
}

/// 两个向量轮换。处理当前批次时不持有 RefCell 借用，重入事件留在下一批。
/// 限制保留容量而非消息数量，长时间模态菜单产生的突发事件不会被丢弃。
const RETAINED_BYTES: usize = 64 * 1024;
pub(super) fn take_batch(batch: &mut Vec<Ev>) -> bool {
    debug_assert!(batch.is_empty());
    if batch.capacity().saturating_mul(std::mem::size_of::<Ev>()) > RETAINED_BYTES {
        *batch = Vec::new();
    }
    EVENTS.with_borrow_mut(|queue| {
        if queue.is_empty() {
            return false;
        }
        std::mem::swap(queue, batch);
        true
    })
}

pub(super) fn empty() -> bool {
    EVENTS.with_borrow(Vec::is_empty)
}

pub(super) fn caption_pending() -> bool {
    EVENTS
        .with_borrow(|queue| matches!(queue.last(), Some(Ev::Genie(genie::GenieEv::Down(..)) | Ev::MinimizeStart(..))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synchronous_callbacks_are_delivered_once_after_the_current_batch() {
        let mut batch = Vec::new();
        push(Ev::Foreground(1));
        push(Ev::Foreground(2));
        assert!(take_batch(&mut batch));
        let mut seen = Vec::new();
        for event in batch.drain(..) {
            let Ev::Foreground(id) = event else { panic!() };
            seen.push(id);
            push(Ev::MinimizeStart(id, 17));
        }
        assert!(caption_pending());
        assert!(take_batch(&mut batch));
        assert!(empty());
        for event in batch.drain(..) {
            let Ev::MinimizeStart(id, 17) = event else { panic!() };
            seen.push(-id);
        }
        assert_eq!(seen, [1, 2, -1, -2]);
        assert!(!take_batch(&mut batch));
    }

    #[test]
    fn two_buffers_are_reused_and_bursts_release_excess_capacity() {
        let mut batch = Vec::new();
        let mut buffers = std::collections::HashSet::new();
        for n in 0..4096 {
            for id in 0..8 {
                push(Ev::MinimizeStart(id, n));
            }
            assert!(take_batch(&mut batch));
            assert_eq!(batch.len(), 8);
            buffers.insert(batch.as_ptr());
            batch.clear();
        }
        assert_eq!(buffers.len(), 2);
        let count = RETAINED_BYTES / std::mem::size_of::<Ev>() + 1;
        for _ in 0..count {
            push(Ev::Spotlight);
        }
        assert!(take_batch(&mut batch));
        assert_eq!(batch.len(), count);
        batch.clear();
        assert!(!take_batch(&mut batch));
        assert_eq!(batch.capacity(), 0);
    }

    #[test]
    #[ignore = "Release microbenchmark, run alone with --nocapture"]
    fn queue_benchmark() {
        use std::hint::black_box;
        const N: usize = 50_000;
        fn measure(reuse: bool) -> u128 {
            let mut batch = Vec::new();
            let start = std::time::Instant::now();
            for _ in 0..N {
                for id in 0..8 {
                    push(Ev::Foreground(black_box(id)));
                }
                if reuse {
                    while take_batch(&mut batch) {
                        for event in batch.drain(..) {
                            black_box(event);
                        }
                    }
                } else {
                    loop {
                        let events: Vec<Ev> = EVENTS.with_borrow_mut(|q| q.drain(..).collect());
                        if events.is_empty() {
                            break;
                        }
                        for event in events {
                            black_box(event);
                        }
                    }
                }
            }
            assert!(empty());
            start.elapsed().as_nanos()
        }
        for pass in 0..13 {
            for reuse in [pass % 2 == 1, pass % 2 == 0] {
                let ns = measure(reuse);
                println!("queue pass={pass} reuse={reuse} batches={N} ns={ns}");
            }
        }
    }
}
