//! 桌面任务便签的文件快照。勾选只针对用户看到的那一版文件。
use std::cell::{Cell, RefCell};
use std::io::{self, ErrorKind, Read};
use std::rc::Rc;
use std::time::SystemTime;

use super::tasks_path;

struct Snapshot {
    raw: String,
    modified: SystemTime,
    version: u64,
}

thread_local! {
    // 只在组件 UI 线程使用。不能用毫秒时间戳充当版本，两次写回可能落在同一刻。
    static CACHE: RefCell<Option<Rc<Snapshot>>> = const { RefCell::new(None) };
    static VERSION: Cell<u64> = const { Cell::new(0) };
    static LAST_ERROR: Cell<Option<(&'static str, ErrorKind)>> = const { Cell::new(None) };
}

fn report(operation: &'static str, error: io::Error) {
    let key = Some((operation, error.kind()));
    if LAST_ERROR.replace(key) != key {
        crate::platform::report_error(operation, error.kind());
    }
}

fn read_snapshot() -> io::Result<Option<Rc<Snapshot>>> {
    let path = tasks_path();
    let meta = match std::fs::metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            CACHE.take();
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let modified = meta.modified()?;
    if let Some(saved) = CACHE.with_borrow(Clone::clone) {
        if saved.modified == modified && saved.raw.len() as u64 == meta.len() {
            return Ok(Some(saved));
        }
    }
    let mut file = std::fs::File::open(path)?;
    let mut raw = String::new();
    file.read_to_string(&mut raw)?;
    if raw.contains('\0') {
        return Err(ErrorKind::InvalidData.into());
    }
    let after = file.metadata()?;
    if after.modified()? != modified || raw.len() as u64 != after.len() || meta.len() != after.len() {
        return Err(ErrorKind::WouldBlock.into());
    }
    let version = VERSION.get().wrapping_add(1);
    VERSION.set(version);
    let snapshot = Rc::new(Snapshot { raw, modified, version });
    CACHE.set(Some(snapshot.clone()));
    Ok(Some(snapshot))
}

fn save(snapshot: &Snapshot, index: Option<usize>, done: bool) -> io::Result<()> {
    let next = set_task(&snapshot.raw, index, done);
    let result = crate::config::commit_tasks(&snapshot.raw, snapshot.modified, &next);
    // 外部编辑器可能保留时间和长度。冲突后也要强制重读，避免持续展示旧行。
    if result.is_ok() || result.as_ref().is_err_and(|e| e.kind() == ErrorKind::AlreadyExists) {
        CACHE.take();
    }
    if result.is_ok() {
        LAST_ERROR.set(None);
    }
    result
}

fn rows(snapshot: &Snapshot) -> (Vec<(bool, String)>, u64) {
    (parse_tasks(&snapshot.raw), snapshot.version)
}

pub(in crate::widgets) fn tasks() -> (Vec<(bool, String)>, u64) {
    let saved = match read_snapshot() {
        Ok(Some(saved)) => saved,
        Ok(None) => return Default::default(),
        Err(e) => {
            report("read tasks", e);
            return CACHE.with_borrow(|cache| cache.as_deref().map(rows).unwrap_or_default());
        }
    };
    let shown = rows(&saved);
    // 只复位早于今天的记录。写入失败或系统时间跳变不能递归重试。
    if shown.0.iter().any(|(done, _)| *done)
        && local_day(saved.modified).zip(local_day(SystemTime::now())).is_some_and(|(old, today)| old < today)
    {
        if let Err(e) = save(&saved, None, false) {
            report("reset tasks", e);
        } else {
            match read_snapshot() {
                Ok(latest) => return latest.as_deref().map(rows).unwrap_or_default(),
                Err(e) => report("refresh tasks", e),
            }
        }
    }
    shown
}

pub(in crate::widgets) fn toggle_task(index: usize, version: u64) {
    let Some(saved) = CACHE.with_borrow(Clone::clone) else { return };
    if saved.version != version {
        return;
    }
    let Some(done) = parse_tasks(&saved.raw).get(index).map(|task| task.0) else { return };
    if let Err(e) = save(&saved, Some(index), !done) {
        report("toggle task", e);
    }
}

pub(in crate::widgets) fn tasks_header() -> &'static str {
    if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
        return "# 每行填写一项任务。可在桌面小组件中勾选完成，每天早晨会自动取消勾选。\r\n";
    }
    "# One task per line. Tick them on the desktop widget; MacDock unticks them every morning.\r\n"
}

/// One task line: "[x] Walk" is done, "[ ] Walk", "- Walk" and "Walk" are not; empty and "#" lines are not tasks.
fn parse_task(line: &str) -> Option<(bool, &str)> {
    let l = line.trim();
    if l.is_empty() || l.starts_with('#') {
        return None;
    }
    let l = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).unwrap_or(l).trim_start();
    for (p, done) in [("[x]", true), ("[X]", true), ("[ ]", false), ("[]", false)] {
        if let Some(rest) = l.strip_prefix(p) {
            return Some((done, rest.trim()));
        }
    }
    Some((false, l))
}

pub(super) fn parse_tasks(text: &str) -> Vec<(bool, String)> {
    text.trim_start_matches('\u{feff}').lines().filter_map(parse_task).map(|(d, t)| (d, t.to_string())).collect()
}

/// 保留 BOM、换行方式、注释以及未编辑行。每日复位只变更已勾选的标记。
pub(super) fn set_task(text: &str, i: Option<usize>, done: bool) -> String {
    let mut n = 0;
    let mut out = String::with_capacity(text.len());
    let body = text.trim_start_matches('\u{feff}');
    out.push_str(&text[..text.len() - body.len()]);
    for raw in body.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let Some((was_done, title)) = parse_task(line) else {
            out.push_str(raw);
            continue;
        };
        let change = i.is_none_or(|i| i == n) && was_done != done;
        n += 1;
        if !change {
            out.push_str(raw);
            continue;
        }
        let marker = if done { "[x]" } else { "[ ]" };
        let trimmed = line.trim_start();
        let start = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).unwrap_or(trimmed).trim_start();
        if let Some(old) = ["[x]", "[X]", "[ ]", "[]"].into_iter().find(|p| start.starts_with(p)) {
            out.push_str(&line[..line.len() - start.len()]);
            out.push_str(marker);
            out.push_str(&start[old.len()..]);
        } else {
            out.push_str(marker);
            out.push(' ');
            out.push_str(title);
        }
        out.push_str(&raw[line.len()..]);
    }
    out
}

fn local_day(t: SystemTime) -> Option<(u16, u16, u16)> {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let d = t.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    let ft100 = d.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
    let ft = FILETIME { dwLowDateTime: ft100 as u32, dwHighDateTime: (ft100 >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some((local.wYear, local.wMonth, local.wDay))
}
