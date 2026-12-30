//! 天气按城市和界面语言共享。一次查找同时决定是否启动请求，不持锁访问网络。
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::Weather;

// 一个完整布局的中英双语结果。淘汰按访问时间排序，显示中的城市优先保留。
const MAX_ENTRIES: usize = crate::widget_cfg::MAX_TILES * 2;
type Reading = Result<Weather, String>;

struct Entry {
    updated: Instant,
    accessed: Instant,
    reading: Reading,
}

#[derive(Default)]
struct State {
    entries: HashMap<String, Entry>,
    pending: HashSet<String>,
}

#[derive(Default)]
pub(super) struct Cache(Mutex<State>);

pub(super) struct Request<'a> {
    cache: &'a Cache,
    key: String,
}

impl Drop for Request<'_> {
    fn drop(&mut self) {
        // Builder::spawn 失败或工作线程提前退出时，下一次渲染仍能重新请求。
        self.cache.0.lock().unwrap_or_else(|e| e.into_inner()).pending.remove(&self.key);
    }
}

impl Request<'_> {
    pub(super) fn publish(self, reading: Reading) {
        self.cache.put(self.key.clone(), reading, Instant::now());
    }
}

impl Cache {
    pub(super) fn lookup(&self, key: String, enabled: bool, now: Instant) -> (Option<Reading>, Option<Request<'_>>) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let entry = state.entries.get_mut(&key);
        let stale = entry.as_ref().is_none_or(|entry| {
            let ttl = if entry.reading.is_ok() { 1800 } else { 300 };
            now.saturating_duration_since(entry.updated) > Duration::from_secs(ttl)
        });
        let reading = entry.map(|entry| {
            entry.accessed = now;
            entry.reading.clone()
        });
        let start = enabled && stale && state.pending.insert(key.clone());
        drop(state);
        (reading, if start { Some(Request { cache: self, key }) } else { None })
    }

    pub(super) fn put(&self, key: String, reading: Reading, now: Instant) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let entries = &mut state.entries;
        if entries.len() >= MAX_ENTRIES && !entries.contains_key(&key) {
            if let Some(key) = entries.iter().min_by_key(|(_, entry)| entry.accessed).map(|(key, _)| key.clone()) {
                entries.remove(&key);
            }
        }
        entries.insert(key, Entry { updated: now, accessed: now, reading });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_city_is_released_after_cancel_and_publish() {
        let cache = Cache::default();
        let lookup = |enabled| cache.lookup("en:test".into(), enabled, Instant::now()).1;
        assert!(lookup(false).is_none());
        let request = lookup(true).unwrap();
        assert!(lookup(true).is_none());
        let cancelled = move || request.publish(Err("offline".into()));
        drop(cancelled);
        lookup(true).unwrap().publish(Err("offline".into()));
        assert!(lookup(true).is_none());
        let now = Instant::now() + Duration::from_secs(301);
        let (old, retry) = cache.lookup("en:test".into(), true, now);
        assert_eq!(old.unwrap().err().as_deref(), Some("offline"));
        assert!(retry.is_some());
    }

    #[test]
    fn city_edits_retain_the_active_layout_and_bound_cache_growth() {
        let cache = Cache::default();
        let t = Instant::now();
        cache.put("active".into(), Err("offline".into()), t);
        for n in 1..=MAX_ENTRIES * 8 {
            let now = t + Duration::from_millis(n as u64);
            assert!(cache.lookup("active".into(), true, now).0.is_some());
            cache.put(n.to_string(), Err("offline".into()), now);
        }
        let state = cache.0.lock().unwrap();
        println!("{} city edits, cached {} including active key", MAX_ENTRIES * 8, state.entries.len());
        assert_eq!(state.entries.len(), MAX_ENTRIES);
        assert!(state.entries.contains_key("active"));
        assert!(!state.entries.contains_key("1"));
    }
}
