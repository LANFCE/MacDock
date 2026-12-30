//! UI 线程独占图标缓存，不把 RefCell 和淘汰策略暴露给窗口事件处理器。
use std::{collections::HashMap, rc::Rc};
use tiny_skia::Pixmap;

type IconKey = (String, Option<String>, Option<String>, u32, bool);

#[derive(Default)]
struct IconCache {
    entries: HashMap<IconKey, (Rc<Pixmap>, u64)>,
    bytes: usize,
    tick: u64,
}

thread_local! { static DONE: std::cell::RefCell<IconCache> = Default::default(); }
pub(crate) fn release_unused_icons() {
    DONE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.entries.retain(|_, (icon, _)| Rc::strong_count(icon) > 1);
        cache.bytes = cache.entries.values().map(|(image, _)| image.data().len()).sum();
    });
}
impl IconCache {
    const LIMIT: usize = 12 * 1024 * 1024;
    fn fetch(&mut self, key: &IconKey) -> Option<Rc<Pixmap>> {
        let (image, at) = self.entries.get_mut(key)?;
        self.tick += 1;
        *at = self.tick;
        Some(image.clone())
    }

    fn put(&mut self, key: IconKey, image: Rc<Pixmap>) {
        let size = image.data().len();
        if size > Self::LIMIT {
            return;
        }
        if let Some((old, _)) = self.entries.remove(&key) {
            self.bytes -= old.data().len();
        }
        while self.bytes + size > Self::LIMIT || self.entries.len() >= 256 {
            let Some(k) = self.entries.iter().min_by_key(|(_, v)| v.1).map(|(k, _)| k.clone()) else { break };
            if let Some((old, _)) = self.entries.remove(&k) {
                self.bytes -= old.data().len();
            }
        }
        self.tick += 1;
        self.entries.insert(key, (image, self.tick));
        self.bytes += size;
    }
}

#[test]
fn icon_churn_keeps_hot_entries_and_bounds_memory() {
    let mut cache = IconCache::default();
    let key = |i: usize| (i.to_string(), None, None, 128, true);
    let image = Rc::new(Pixmap::new(128, 128).unwrap());
    cache.put(key(0), image.clone());
    for i in 1..5000 {
        assert!(cache.fetch(&key(0)).is_some());
        cache.put(key(i), image.clone());
        assert!(cache.bytes <= IconCache::LIMIT);
    }
    assert!(cache.fetch(&key(1)).is_none());
    assert_eq!(cache.bytes, cache.entries.len() * image.data().len());
}
pub(super) fn fetch(key: &IconKey) -> Option<Rc<Pixmap>> {
    DONE.with(|cache| cache.borrow_mut().fetch(key))
}

pub(super) fn put(key: IconKey, image: Rc<Pixmap>) {
    DONE.with(|cache| cache.borrow_mut().put(key, image));
}
