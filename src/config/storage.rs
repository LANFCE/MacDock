//! 配置文件路径、严格读取和原子写入。恢复策略与字段语义由上层配置模型决定。
use serde_json::Value;

/// 配置文件允许的最大字节数（4 MiB），防止误放极大文件导致高内存占用。
const MAX_CONFIG_BYTES: u64 = 4 * 1024 * 1024;

fn resolve_appdata_dir(appdata: Option<&str>, userprofile: Option<&str>) -> String {
    let base = appdata
        .filter(|s| !s.trim().is_empty())
        .map(String::from)
        .or_else(|| {
            userprofile
                .filter(|s| !s.trim().is_empty())
                .map(|home| format!("{}\\AppData\\Roaming", home.trim_end_matches(['\\', '/'])))
        })
        .unwrap_or_default();
    format!("{base}\\MacDock-Preview-V2")
}

pub(crate) fn dir() -> String {
    // 测试不能写入日用版的配置、日志、访问记录或便签。
    if cfg!(test) {
        return std::env::temp_dir()
            .join(format!("macdock-test-{}", std::process::id()))
            .to_string_lossy()
            .into_owned();
    }
    let appdata = std::env::var("APPDATA").ok();
    let userprofile = std::env::var("USERPROFILE").ok();
    resolve_appdata_dir(appdata.as_deref(), userprofile.as_deref())
}

pub(crate) fn path() -> String {
    format!("{}\\config.json", dir())
}

fn read_text(file: &str) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn checked_read(file: &str) -> std::io::Result<Option<Value>> {
    use std::io::{Error, ErrorKind, Read};
    let mut handle = match std::fs::File::open(file) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if handle.metadata()?.len() > MAX_CONFIG_BYTES {
        return Err(Error::new(ErrorKind::InvalidData, "configuration file exceeds size limit"));
    }
    let mut text = String::new();
    handle.by_ref().take(MAX_CONFIG_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_CONFIG_BYTES {
        return Err(Error::new(ErrorKind::InvalidData, "configuration file exceeds size limit"));
    }
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    if !v.is_object() {
        return Err(Error::new(ErrorKind::InvalidData, "invalid configuration root"));
    }
    Ok(Some(v))
}

// Never fall back to truncating a live file, including on sharing violations.
fn replace(target: &str, bytes: &[u8]) -> std::io::Result<()> {
    replace_after(target, bytes, || Ok(()))
}

fn replace_after<T>(target: &str, bytes: &[u8], check: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<()> {
    use std::io::Write;
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = format!("{target}.{}.{seq}.tmp", std::process::id());
    let mut file = std::fs::OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let _guard = check()?;
        std::fs::rename(&tmp, target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

pub(crate) fn tasks_path() -> String {
    format!("{}\\tasks.txt", dir())
}

/// 任务由桌面显示，也允许任意文本编辑器修改。写锁仅协调 MacDock，因此替换前还要核对原文和时间。
pub(crate) fn commit_tasks(expected: &str, modified: std::time::SystemTime, next: &str) -> std::io::Result<()> {
    use std::io::{ErrorKind, Read};
    use std::os::windows::fs::OpenOptionsExt;

    if expected.contains('\0') || next.contains('\0') {
        return Err(ErrorKind::InvalidData.into());
    }
    let path = tasks_path();
    with_writer(&path, || {
        replace_after(&path, next.as_bytes(), || {
            // Windows FILE_SHARE_READ | FILE_SHARE_DELETE。拒绝与仍在写入的编辑器交错，允许同目录替换。
            const SHARE_READ_DELETE: u32 = 0x1 | 0x4;
            let mut source = std::fs::OpenOptions::new().read(true).share_mode(SHARE_READ_DELETE).open(&path)?;
            source.try_lock().map_err(std::io::Error::from)?;
            let meta = source.metadata()?;
            if meta.permissions().readonly() || std::fs::symlink_metadata(&path)?.is_symlink() {
                return Err(ErrorKind::PermissionDenied.into());
            }
            let mut current = String::new();
            source.read_to_string(&mut current)?;
            if meta.modified()? != modified || current != expected {
                return Err(ErrorKind::AlreadyExists.into());
            }
            Ok(source)
        })
    })
}

fn display_profiles_path() -> String {
    format!("{}\\display-profiles.json", dir())
}

/// 缺失表示尚未设置。损坏或无法访问的文件交给 Dock 处理，禁止用默认值悄悄覆盖。
pub(crate) fn read_display_profiles() -> std::io::Result<Option<Value>> {
    checked_read(&display_profiles_path())
}

/// 显示器标识和字段语义由 Dock 维护。闭包只合并数据，不可重入其他保存逻辑。
pub(crate) fn update_display_profiles(
    change: impl FnOnce(Option<&Value>) -> std::io::Result<Value>,
) -> std::io::Result<()> {
    transaction_at(&display_profiles_path(), change)
}

pub(super) fn transaction(change: impl FnOnce(Option<&Value>) -> std::io::Result<Value>) -> std::io::Result<()> {
    transaction_at(&path(), change)
}

/// 启动器独立资料的路径由配置层维护。调用方在写锁内校验各自的字段类型并合并。
#[derive(Clone, Copy)]
pub(crate) enum LauncherMap {
    Categories,
    Order,
}

impl LauncherMap {
    fn path(self) -> String {
        let name = match self {
            Self::Categories => "app-categories.json",
            Self::Order => "app-order.json",
        };
        format!("{}\\{name}", dir())
    }

    pub(crate) fn read(self) -> std::io::Result<Option<Value>> {
        checked_read(&self.path())
    }

    pub(crate) fn update(self, change: impl FnOnce(Option<&Value>) -> std::io::Result<Value>) -> std::io::Result<()> {
        transaction_at(&self.path(), change)
    }
}

fn notification_marks_path() -> String {
    format!("{}\\seen.json", dir())
}

pub(crate) fn read_notification_marks() -> std::io::Result<Option<Value>> {
    checked_read(&notification_marks_path())
}

pub(crate) fn mark_notification(id: &str, at: i64) -> std::io::Result<()> {
    transaction_at(&notification_marks_path(), |old| {
        let mut next = old.cloned().unwrap_or_else(|| serde_json::json!({}));
        if next.get(id).is_none_or(|v| v.as_i64().is_some_and(|t| t < at)) {
            next[id] = at.into();
        }
        Ok(next)
    })
}

fn history_path() -> String {
    format!("{}\\apps_recent.txt", dir())
}

pub(crate) fn read_app_history() -> std::io::Result<Option<String>> {
    read_text(&history_path())
}

/// 只有历史文件确实替换成功才通知缓存。移除历史时不能另存含有已删除条目的明文副本。
pub(crate) fn update_app_history(change: impl FnOnce(&str) -> std::io::Result<String>) -> std::io::Result<bool> {
    update_history_at(&history_path(), change)
}

fn update_history_at(file: &str, change: impl FnOnce(&str) -> std::io::Result<String>) -> std::io::Result<bool> {
    with_writer(file, || {
        let old = read_text(file)?.unwrap_or_default();
        let next = change(&old)?;
        if next == old {
            return Ok(false);
        }
        replace(file, next.as_bytes())?;
        Ok(true)
    })
}

// 只接受本模块构造的路径。各文件有独立的跨进程锁和临时文件。
fn with_writer<T>(file: &str, write: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(dir())?;
    let lock =
        std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(format!("{file}.lock"))?;
    lock.try_lock().map_err(std::io::Error::from)?;
    write()
}

fn encode_config(value: &Value) -> std::io::Result<Vec<u8>> {
    let pretty = serde_json::to_vec_pretty(value)?;
    if pretty.len() as u64 <= MAX_CONFIG_BYTES {
        return Ok(pretty);
    }
    // 保留合法的紧凑旧配置，不让重新排版生成无法读回的主文件或备份。
    let compact = serde_json::to_vec(value)?;
    if compact.len() as u64 > MAX_CONFIG_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "configuration exceeds read limit"));
    }
    Ok(compact)
}

fn transaction_at(file: &str, change: impl FnOnce(Option<&Value>) -> std::io::Result<Value>) -> std::io::Result<()> {
    with_writer(file, || {
        let old = checked_read(file)?;
        let next = change(old.as_ref())?;
        if !next.is_object() {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        if old.as_ref() == Some(&next) {
            return Ok(());
        }
        let bytes = encode_config(&next)?;
        if let Some(previous) = old {
            replace(&format!("{file}.bak"), &encode_config(&previous)?)?;
        }
        replace(file, &bytes)
    })
}

/// 诊断只检查主文件。不能用可读备份掩盖损坏或权限错误。
pub(crate) fn read_disk() -> Option<Value> {
    checked_read(&path()).ok().flatten()
}

#[test]
fn app_history_requires_a_valid_read_and_an_exclusive_writer() {
    use std::fs;
    let folder = std::path::PathBuf::from(dir());
    assert_eq!(folder.join("app-categories.json"), std::path::PathBuf::from(LauncherMap::Categories.path()));
    assert_eq!(folder.join("app-order.json"), std::path::PathBuf::from(LauncherMap::Order.path()));
    assert_eq!(folder.join("apps_recent.txt"), std::path::PathBuf::from(history_path()));

    let file = format!("{}\\history-fixture.txt", dir());
    let lock = format!("{file}.lock");
    assert!(update_history_at(&file, |_| Ok("一.exe".into())).unwrap());
    assert!(!update_history_at(&file, |old| Ok(old.into())).unwrap());
    let blocker = fs::File::create(&lock).unwrap();
    blocker.try_lock().unwrap();
    assert!(update_history_at(&file, |_| panic!("锁冲突不得进入写入闭包")).is_err());
    drop(blocker);
    assert_eq!(read_text(&file).unwrap().unwrap(), "一.exe");
    assert!(update_history_at(&file, |_| Ok(String::new())).unwrap());
    assert!(!std::path::Path::new(&format!("{file}.bak")).exists());
    fs::write(&file, [0xff]).unwrap();
    assert!(update_history_at(&file, |_| panic!("无效 UTF-8 不得覆盖")).is_err());
    assert_eq!(fs::read(&file).unwrap(), [0xff]);
    fs::remove_file(file).unwrap();
    fs::remove_file(lock).unwrap();
}

#[test]
fn configuration_size_limit_preserves_both_files() {
    let file = format!("{}\\compact-limit.json", dir());
    let backup = format!("{file}.bak");
    let value = serde_json::json!({"a": "x".repeat(MAX_CONFIG_BYTES as usize - 15), "b": 1});
    assert!(serde_json::to_vec_pretty(&value).unwrap().len() as u64 > MAX_CONFIG_BYTES);
    transaction_at(&file, |_| Ok(value.clone())).unwrap();
    let mut edited = value.clone();
    edited["b"] = 2.into();
    transaction_at(&file, |_| Ok(edited.clone())).unwrap();
    assert_eq!(checked_read(&file).unwrap(), Some(edited.clone()));
    assert_eq!(checked_read(&backup).unwrap(), Some(value.clone()));
    let mut excess = edited.clone();
    excess["b"] = 99999.into();
    assert_eq!(transaction_at(&file, |_| Ok(excess)).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(checked_read(&file).unwrap(), Some(edited));
    assert_eq!(checked_read(&backup).unwrap(), Some(value));
    for path in [&file, &backup, &format!("{file}.lock")] {
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn appdata_fallback_and_config_size_limit() {
    assert_eq!(
        resolve_appdata_dir(Some(r"C:\Users\A\AppData\Roaming"), Some(r"C:\Users\A")),
        r"C:\Users\A\AppData\Roaming\MacDock-Preview-V2"
    );
    assert_eq!(resolve_appdata_dir(Some(""), Some(r"C:\Users\A\")), r"C:\Users\A\AppData\Roaming\MacDock-Preview-V2");
    assert_eq!(resolve_appdata_dir(None, Some(r"C:\Users\A")), r"C:\Users\A\AppData\Roaming\MacDock-Preview-V2");

    std::fs::create_dir_all(dir()).unwrap();
    let big = format!("{}\\oversized-fixture.json", dir());
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(MAX_CONFIG_BYTES + 1).unwrap();
    drop(f);
    assert_eq!(checked_read(&big).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    std::fs::remove_file(&big).unwrap();
}
