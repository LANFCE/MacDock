//! 便签只读快照和文本文件打开入口。便签内容的写入、冲突与恢复归编辑器。
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use super::notify;

pub(crate) fn notes_path() -> String {
    format!("{}\\notes.txt", crate::config::dir())
}

fn mtime(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

type FileCache = Mutex<Option<(Option<SystemTime>, Arc<String>)>>;
static NOTES: FileCache = Mutex::new(None);

fn cached(cache: &FileCache, path: &str) -> (Arc<String>, u64) {
    let t = mtime(path);
    let mut c = cache.lock().unwrap();
    if c.as_ref().is_none_or(|(at, _)| *at != t) {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        *c = Some((t, Arc::new(text.trim_start_matches('\u{feff}').to_string())));
    }
    let (at, text) = c.as_ref().unwrap();
    let stamp = at.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
    (text.clone(), stamp)
}

/// The note's text, and a number that changes when the file does.
pub(crate) fn notes_saved() {
    if let Ok(mut cache) = NOTES.lock() {
        *cache = None;
    }
    notify();
}

pub(in crate::widgets) fn notes() -> (Arc<String>, u64) {
    cached(&NOTES, &notes_path())
}

/// Open a file in its editor, made first (with a first line saying what it is for) if missing.
pub(in crate::widgets) fn edit_file(path: &str, first: &str) {
    use std::io::Write;

    let create = || -> std::io::Result<()> {
        std::fs::create_dir_all(crate::config::dir())?;
        // 若外部编辑器抢先创建了文件，保留原内容并照常打开。
        let mut file = std::fs::File::create_new(path)?;
        file.write_all(first.as_bytes())?;
        file.sync_all()
    };
    if let Err(e) = create() {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            crate::platform::report_error("prepare widget file", e.kind());
        }
    }
    crate::shell::launch(path);
}
