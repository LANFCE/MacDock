//! 最近访问、常用目录与图标缓存，只通过快照把结果交给面板。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use tiny_skia::Pixmap;

use crate::launcher::catalog::notify;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
};

const SKIP_ATTRIBUTES: u32 =
    FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0 | FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_OFFLINE.0;
const RECENT_LIMIT: usize = 300;
const FOLDER_SCAN_LIMIT: usize = 512;
const FOLDER_RESULT_LIMIT: usize = 100;
const FILE_ICON_CACHE_THRESHOLD: usize = 200;
const FILE_ICON_PX: u32 = 64;

/// 最近访问的快捷方式或常用目录中的文档。快照发布后只读。
pub(super) struct Recent {
    /// as Windows names it: "report.docx", "Downloads"
    pub(super) name: String,
    /// 系统最近记录使用 .lnk，其余文档保留原有文件路径。
    pub(super) link: String,
    pub(super) folder: bool,
}

static RECENT: LazyLock<Mutex<Arc<[Recent]>>> = LazyLock::new(Default::default);
static RECENT_LOADING: AtomicBool = AtomicBool::new(false);
/// file icons by link (None: not found, or still being looked up)
static FILE_ICONS: LazyLock<Mutex<HashMap<String, Option<Arc<Pixmap>>>>> = LazyLock::new(Default::default);
static ICONS_BUSY: AtomicBool = AtomicBool::new(false);

/// A name with a short extension reads as a file ("report.docx"), one without as a folder ("Downloads").
pub(super) fn looks_like_file(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

pub(super) fn local_document(name: &str) -> bool {
    if name.starts_with(['.', '~']) {
        return false;
    }
    let Some((_, ext)) = name.rsplit_once('.') else { return false };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "pdf"
            | "doc"
            | "docx"
            | "xlsx"
            | "xls"
            | "ppt"
            | "pptx"
            | "txt"
            | "md"
            | "csv"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "mp4"
            | "mov"
            | "mp3"
            | "wav"
            | "rs"
            | "cpp"
            | "py"
            | "json"
    )
}

/// 返回文件夹标志，跳过临时项。普通文档即使标题中包含 setup 等字样也应保留。
fn recent_item_folder(name: &str) -> Option<bool> {
    let lower = name.to_lowercase();
    if lower.starts_with("~$")
        || lower.starts_with(".~")
        || lower.ends_with(".dmp")
        || lower.ends_with(".bak")
        || crate::launcher::history::is_package_or_partial(&lower)
    {
        return None;
    }
    let folder = !looks_like_file(name);
    if (folder || lower.ends_with(".exe")) && !crate::launcher::history::non_transient("", name) {
        return None;
    }
    Some(folder)
}

#[test]
fn recent_items_hide_downloads_but_keep_installer_documentation() {
    for name in [
        "setup.exe",
        "UPDATE.MSIXBUNDLE",
        "image.PART",
        "video.opdownload",
        "~$Book.xlsx",
        ".~draft",
        "report.dmp",
        "data.BAK",
    ] {
        assert_eq!(recent_item_folder(name), None, "{name}");
    }
    assert_eq!(recent_item_folder("setup instructions.pdf"), Some(false));
    assert_eq!(recent_item_folder("安装程序说明.md"), Some(false));
    assert_eq!(recent_item_folder("Reports"), Some(true));
}

/// Reads the Recent folder on a worker, newest first, and tells the open panel.
pub(super) fn load_recent() {
    if RECENT_LOADING.swap(true, Ordering::AcqRel) {
        return;
    }
    let ok = std::thread::Builder::new().name("recent".into()).spawn(|| {
        let dir = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"Microsoft\Windows\Recent"));
        let mut list: Vec<(std::time::SystemTime, Recent)> = dir
            .and_then(|d| std::fs::read_dir(d).ok())
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                            return None;
                        }
                        let when = e.metadata().ok()?.modified().ok()?;
                        let name = p.file_stem()?.to_string_lossy().into_owned();
                        let folder = recent_item_folder(&name)?;
                        Some((when, Recent { folder, name, link: p.to_string_lossy().into_owned() }))
                    })
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        list.truncate(RECENT_LIMIT);
        // Bounded, non-recursive scan on the existing worker. Never open contents.
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let root = std::path::PathBuf::from(home);
            for folder in ["Desktop", "Documents", "Downloads"] {
                let dir = root.join(folder);
                let Ok(entries) = std::fs::read_dir(dir) else { continue };
                let mut local = Vec::new();
                for e in entries.flatten().take(FOLDER_SCAN_LIMIT) {
                    use std::os::windows::fs::MetadataExt;
                    let name = e.file_name().to_string_lossy().into_owned();
                    if !local_document(&name) {
                        continue;
                    }
                    let Ok(m) = e.metadata() else { continue };
                    if !m.is_file() || m.file_attributes() & SKIP_ATTRIBUTES != 0 {
                        continue;
                    }
                    let Ok(when) = m.modified() else { continue };
                    local.push((when, Recent { name, folder: false, link: e.path().to_string_lossy().into_owned() }));
                }
                local.sort_by_key(|entry| std::cmp::Reverse(entry.0));
                list.extend(local.into_iter().take(FOLDER_RESULT_LIMIT));
            }
        }
        *RECENT.lock().unwrap_or_else(|e| e.into_inner()) = list.into_iter().map(|r| r.1).collect();
        RECENT_LOADING.store(false, Ordering::Release);
        notify();
    });
    if ok.is_err() {
        RECENT_LOADING.store(false, Ordering::Release);
    }
}

/// Looks up the icons of these links' targets on a worker (the target's own icon, without the shortcut arrow),
/// then tells the open panel. Links already looked up are skipped.
pub(super) fn want_icons<'a>(links: impl Iterator<Item = &'a str>) {
    let mut links = links.peekable();
    if links.peek().is_none() {
        return;
    }
    let todo: Vec<String> = {
        let mut m = FILE_ICONS.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() > FILE_ICON_CACHE_THRESHOLD {
            m.clear();
        }
        links.filter(|link| !m.contains_key(*link)).map(str::to_owned).collect()
    };
    if todo.is_empty() || ICONS_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let ok = std::thread::Builder::new().name("recent icons".into()).spawn(move || {
        let Ok(_apartment) = crate::platform::com::sta() else {
            ICONS_BUSY.store(false, Ordering::Release);
            return;
        };
        for link in todo {
            let target = if link.ends_with(".lnk") {
                crate::shell::link_target(&link).unwrap_or_else(|| link.clone())
            } else {
                link.clone()
            };
            let pm = crate::shell::icon(&target, FILE_ICON_PX).map(Arc::new);
            FILE_ICONS.lock().unwrap_or_else(|e| e.into_inner()).insert(link, pm);
        }
        ICONS_BUSY.store(false, Ordering::Release);
        notify();
    });
    if ok.is_err() {
        ICONS_BUSY.store(false, Ordering::Release);
    }
}

pub(super) fn file_icon(link: &str) -> Option<Arc<Pixmap>> {
    FILE_ICONS.lock().ok()?.get(link).cloned().flatten()
}

pub(super) fn recent_snapshot() -> Arc<[Recent]> {
    RECENT.lock().map(|r| r.clone()).unwrap_or_default()
}
