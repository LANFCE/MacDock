//! 应用最近打开列表及过滤规则。仅在历史提交成功后通知 Dock 失效关联缓存。
use super::storage_result;
use std::sync::atomic::Ordering;

// Rust test harnesses can create ordinary top-level windows. Match the
// executable, never a user-facing document title or a parent folder alone.
pub(crate) fn dock_test_binary(spec: &str) -> bool {
    let leaf = spec.rsplit(['\\', '/']).next().unwrap_or("");
    leaf.len() == 28
        && leaf.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("macdock-"))
        && leaf.get(24..).is_some_and(|s| s.eq_ignore_ascii_case(".exe"))
        && leaf.as_bytes()[8..24].iter().all(u8::is_ascii_hexdigit)
}

// Input is already lowercase with Windows separators. Avoid filesystem probes
// and avoid treating a lone "pending", "downloads" or "updates" as evidence.
fn maintenance_executable(path: &str) -> bool {
    let mut inside_updater = false;
    for part in path.split('\\') {
        if inside_updater && matches!(part, "pending" | "staging" | "staged" | "packages") {
            return true;
        }
        inside_updater = part == "update" || part == "updates" || part.ends_with("updater");
    }
    let leaf = path.rsplit('\\').next().unwrap_or_default();
    let stem = leaf.strip_suffix(".exe").unwrap_or(leaf);
    stem.split(|ch: char| !ch.is_ascii_alphanumeric()).any(|word| {
        let base = word.trim_end_matches(|ch: char| ch.is_ascii_digit());
        matches!(base, "install" | "uninst" | "updatehelper" | "installhelper")
            || base.ends_with("uninstall")
            || base.ends_with("bootstrapper")
    }) || ["安装器", "更新器", "升级程序", "升级助手"].iter().any(|word| stem.contains(word))
}

// Recents come from AppsFolder or from a window's executable. Never follow
// arbitrary shortcuts or touch the filesystem on the Dock refresh path.
pub(crate) fn recent_candidate(name: &str, spec: &str) -> bool {
    if spec.contains(['\r', '\n', '\0']) {
        return false;
    }
    let path = spec.trim().replace('/', "\\").to_lowercase();
    let id = path.strip_prefix("shell:appsfolder\\");
    let target = id.unwrap_or(&path);
    if dock_test_binary(target) || target.is_empty() || target.contains(['"', '\n', '\r', '\0']) {
        return false;
    }
    if target.ends_with(".exe") {
        // Staged updates can have ordinary app names (e.g. Antigravity-x64).
        // Filter only history, never the live task or the installed application.
        if maintenance_executable(target) {
            return false;
        }
        if target.rsplit('\\').next() == Some(".exe")
            || target.starts_with("http:")
            || target.contains(":\\\\")
            || target.contains(".exe ")
        {
            return false;
        }
        if let Some((drive, rest)) = target.split_once(':') {
            if drive.len() != 1
                || !drive.as_bytes()[0].is_ascii_alphabetic()
                || !rest.starts_with('\\')
                || rest.contains(':')
            {
                return false;
            }
        }
    } else if id.is_none()
        || target.contains(['\\', ':'])
        || target.trim().is_empty()
        || matches!(
            target.rsplit('.').next().unwrap_or(""),
            "lnk"
                | "url"
                | "html"
                | "htm"
                | "chm"
                | "pdf"
                | "doc"
                | "docx"
                | "xls"
                | "xlsx"
                | "ppt"
                | "pptx"
                | "txt"
                | "md"
                | "csv"
                | "json"
                | "zip"
                | "rar"
                | "7z"
                | "png"
                | "jpeg"
                | "jpg"
                | "gif"
                | "mp3"
                | "mp4"
                | "bat"
                | "cmd"
                | "ps1"
                | "vbs"
                | "js"
                | "dll"
                | "scr"
        )
    {
        return false;
    }
    let leaf = target.rsplit('\\').next().unwrap_or("");
    if matches!(
        leaf,
        "applicationframehost.exe"
            | "shellexperiencehost.exe"
            | "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "textinputhost.exe"
            | "runtimebroker.exe"
            | "taskhostw.exe"
            | "backgroundtaskhost.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "mshta.exe"
            | "regsvr32.exe"
            | "install.exe"
            | "uninst.exe"
    ) {
        return false;
    }
    non_transient_path(name, target)
}

pub(crate) fn recent_window(row: &serde_json::Value) -> bool {
    let Some(launch) = row["Launch"].as_str() else { return false };
    let name = row["Name"].as_str().unwrap_or("");
    recent_candidate(name, launch)
        && row["Exe"].as_str().is_none_or(|exe| exe.eq_ignore_ascii_case(launch) || recent_candidate("", exe))
}

pub(super) fn non_transient(name: &str, spec: &str) -> bool {
    let path = spec.replace('/', "\\").to_lowercase();
    non_transient_path(name, &path)
}

fn non_transient_path(name: &str, path: &str) -> bool {
    if path.is_empty()
        || [
            r"\appdata\local\temp\",
            r"\windows\temp\",
            r"\$recycle.bin\",
            r"\package cache\",
            r"\dependencies\native\powershell\",
            r"\squirreltemp\",
        ]
        .iter()
        .any(|s| path.contains(s))
    {
        return false;
    }
    let leaf = path.rsplit('\\').next().unwrap_or("");
    let transient = |s: &str| {
        let s = s.trim().trim_end_matches(".lnk").trim_end_matches(".exe");
        if s.starts_with("~$")
            || s.starts_with(".~")
            || s.ends_with(".bak")
            || s.ends_with(".dmp")
            || [
                "vc_redist.",
                "vcredist_",
                "dotnet-runtime-",
                "windowsdesktop-runtime-",
                "ndp48-",
                "dxwebsetup",
                "unins00",
            ]
            .iter()
            .any(|p| s.starts_with(p))
        {
            return true;
        }
        let word = |k| s.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == k);
        if s.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| {
            ["setup", "installer", "updater"]
                .iter()
                .any(|k| w.trim_end_matches(|c: char| c.is_ascii_digit()).ends_with(k))
        }) {
            return true;
        }
        ["setup", "installer", "uninstaller", "uninstall", "updater", "bootstrapper", "crashpad", "crashreporter"]
            .iter()
            .any(|&k| word(k))
            || ["安装程序", "安装包", "安装向导", "卸载", "更新程序", "崩溃报告"].iter().any(|k| s.contains(k))
            || s.ends_with("webhelper")
            || s.starts_with("unins0")
            || s.starts_with("setup64")
            || s.starts_with("setup32")
            || matches!(
                s,
                "msiexec"
                    | "update"
                    | "squirrel"
                    | "conhost"
                    | "crashpad_handler"
                    | "squirrelsetup"
                    | "setuphost"
                    | "updatenotificationmgr"
                    | "werfault"
                    | "rundll32"
                    | "dllhost"
                    | "msedgewebview2"
            )
    };
    !transient(leaf) && !transient(&name.to_lowercase()) && !is_package_or_partial(leaf)
}

/// 调用前已转成小写。应用历史与最近文件共用安装包、临时文件及下载中间文件的规则。
pub(super) fn is_package_or_partial(lower_name: &str) -> bool {
    [
        ".msi",
        ".msix",
        ".msixbundle",
        ".appx",
        ".appxbundle",
        ".msp",
        ".tmp",
        ".crdownload",
        ".part",
        ".partial",
        ".download",
        ".opdownload",
    ]
    .iter()
    .any(|ext| lower_name.ends_with(ext))
}

pub(super) const MAX_RECENTS: usize = 14;

fn history_lines(text: &str) -> impl Iterator<Item = &str> {
    text.trim_start_matches('\u{feff}').lines().filter(|line| !line.is_empty())
}

pub(crate) fn load_recents() -> Vec<String> {
    let Some(Some(text)) = storage_result("read history", crate::config::read_app_history()) else {
        return Vec::new();
    };
    history_lines(&text).filter(|s| recent_candidate("", s)).map(String::from).collect()
}

pub(crate) static RECENT_EPOCH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(super) fn edit_history(spec: &str, add: bool) {
    let saved = crate::config::update_app_history(|text| {
        // 老版本可能留下现在不再展示的安装器或临时程序。保留这些原始记录，
        // 只在读取展示时过滤。异常格式和超出本版容量的文件必须保留原件。
        let mut rows: Vec<_> = history_lines(text).take(MAX_RECENTS + 1).collect();
        if rows.len() > MAX_RECENTS
            || rows.iter().any(|s| {
                let path = s.replace('/', "\\").to_ascii_lowercase();
                s.contains(['\r', '\0', '"'])
                    || !(path.ends_with(".exe")
                        || path.strip_prefix("shell:appsfolder\\").is_some_and(|id| !id.trim().is_empty()))
            })
        {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let initial = rows.len();
        rows.retain(|s| !s.eq_ignore_ascii_case(spec));
        if add {
            rows.insert(0, spec);
            rows.truncate(MAX_RECENTS);
        } else if rows.len() == initial {
            return Ok(text.into());
        }
        Ok(rows.join("\n"))
    });
    if storage_result("save history", saved) == Some(true) {
        RECENT_EPOCH.fetch_add(1, Ordering::Relaxed);
    }
}

pub(super) fn remember(name: &str, spec: &str) {
    if recent_candidate(name, spec) {
        edit_history(spec, true);
    }
}
