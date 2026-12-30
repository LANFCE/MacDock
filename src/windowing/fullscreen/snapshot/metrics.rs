//! 仅测试构建计数，生产构建不计时、不记日志。
use std::{cell::RefCell, time::Instant};
#[derive(Default)]
pub(crate) struct Counts {
    pub hooks: usize,
    pub windows: usize,
    pub paths: usize,
    pub dwm: usize,
    pub moves: usize,
    pub scans: Vec<u64>,
    pub frames: Vec<u64>,
}
thread_local! {static STATS:RefCell<Counts> = RefCell::default();}
pub(crate) fn take() -> Counts {
    STATS.take()
}
pub(crate) fn position() {
    STATS.with_borrow_mut(|c| c.moves += 1);
}
pub(crate) fn hook() {
    STATS.with_borrow_mut(|c| c.hooks += 1);
}
pub(crate) fn path() {
    STATS.with_borrow_mut(|c| c.paths += 1);
}
pub(crate) fn window() {
    STATS.with_borrow_mut(|c| c.windows += 1);
}
pub(crate) fn dwm() {
    STATS.with_borrow_mut(|c| c.dwm += 1);
}
pub(crate) fn frame(t: Instant) {
    STATS.with_borrow_mut(|c| c.frames.push(t.elapsed().as_nanos() as u64));
}
pub(crate) struct Guard(Instant);
pub(crate) fn scan() -> Guard {
    Guard(Instant::now())
}
impl Drop for Guard {
    fn drop(&mut self) {
        STATS.with_borrow_mut(|c| c.scans.push(self.0.elapsed().as_nanos() as u64));
    }
}
