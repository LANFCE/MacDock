//! 同一首歌的封面会晚于元数据更新。沿用已有媒体工作线程，稳定后不额外轮询。
use super::Media;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

pub(super) fn unchanged(old: Option<&Arc<Pixmap>>, new: Option<&Arc<Pixmap>>) -> bool {
    match (old, new) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            Arc::ptr_eq(a, b) || (a.width() == b.width() && a.height() == b.height() && a.data() == b.data())
        }
        _ => false,
    }
}

pub(super) fn resolve(
    previous: Option<&Media>,
    refresh: bool,
    decode: impl FnOnce() -> Option<Arc<Pixmap>>,
) -> Option<Arc<Pixmap>> {
    let Some(media) = previous else { return decode() };
    if refresh {
        if let Some(art) = decode() {
            if !unchanged(media.art.as_ref(), Some(&art)) {
                return Some(art);
            }
        }
    }
    // 同一曲目的读取暂时失败时保持当前画面，也不让重复事件重启动画。
    media.art.clone()
}

#[derive(Default)]
pub(super) struct Checks {
    next: Option<Instant>,
    final_check: bool,
}

impl Checks {
    pub(super) fn observe(&mut self, old: Option<&Media>, new: Option<&Media>, now: Instant) {
        let Some(new) = new else {
            *self = Self::default();
            return;
        };
        if old.is_none_or(|old| old.source != new.source || old.title != new.title || old.artist != new.artist) {
            self.next = Some(now + Duration::from_millis(600));
            self.final_check = false;
        }
    }
    pub(super) fn due(&mut self, now: Instant) -> bool {
        if self.next.is_none_or(|due| now < due) {
            return false;
        }
        self.next = (!self.final_check).then(|| now + Duration::from_millis(1800));
        self.final_check = true;
        true
    }
    pub(super) fn delay(&self, now: Instant, idle: Duration) -> Duration {
        self.next.map_or(idle, |due| idle.min(due.saturating_duration_since(now)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn song() -> Media {
        Media {
            buttons: 7,
            source: "player".into(),
            title: "B".into(),
            artist: "a".into(),
            playing: true,
            liked: None,
            art: Pixmap::new(2, 2).map(Arc::new),
        }
    }
    #[test]
    fn delayed_pixels_replace_a_nonempty_cover_once() {
        let previous = song();
        let new = resolve(Some(&previous), true, || {
            let mut image = Pixmap::new(2, 2).unwrap();
            image.fill(tiny_skia::Color::WHITE);
            Some(Arc::new(image))
        });
        let mut updated = previous.clone();
        updated.art = new;
        assert!(!super::super::same(&Some(previous.clone()), &Some(updated)));
        let old = previous.art.as_ref().unwrap();
        for result in [
            resolve(Some(&previous), false, || panic!()),
            resolve(Some(&previous), true, || song().art),
            resolve(Some(&previous), true, || None),
        ] {
            assert!(Arc::ptr_eq(old, &result.unwrap()));
        }
        assert!(resolve(None, true, || None).is_none());
    }

    #[test]
    fn checks_are_bounded_even_when_playback_changes() {
        let now = Instant::now();
        let mut checks = Checks::default();
        let a = song();
        checks.observe(None, Some(&a), now);
        let idle = Duration::from_secs(8);
        assert_eq!(checks.delay(now, idle), Duration::from_millis(600));
        assert!(!checks.due(now));
        let mut b = a.clone();
        b.playing = false;
        checks.observe(Some(&a), Some(&b), now);
        assert!(checks.due(now + Duration::from_millis(600)));
        assert!(!checks.due(now + Duration::from_secs(1)));
        assert!(checks.due(now + Duration::from_millis(2400)));
        assert_eq!(checks.delay(now, idle), idle);
        b.title.push('2');
        checks.observe(Some(&a), Some(&b), now);
        assert!(checks.due(now + idle));
        checks.observe(Some(&b), None, now);
        assert!(!checks.due(now + idle));
    }
}
