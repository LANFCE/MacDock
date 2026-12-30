//! AppsFolder 应用目录与可见项的图标队列。三个启动面板复用同一个工作线程和通知目标。
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use tiny_skia::Pixmap;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::flyout::WM_FLY_DATA;

#[derive(Clone)]
pub(super) struct App {
    pub(super) name: String,
    /// shell:AppsFolder\<id>, what launching and pinning use
    pub(super) spec: String,
    pub(super) icon: Option<Arc<Pixmap>>,
}

/// 三个面板只拿显示用的副本。比较及浅拷贝在锁内，排序、筛选、回调均在锁外。
pub(super) struct Catalog {
    apps: Mutex<Vec<App>>,
}

pub(super) static CATALOG: Catalog = Catalog::new(Vec::new());

impl Catalog {
    pub(super) const fn new(apps: Vec<App>) -> Self {
        Self { apps: Mutex::new(apps) }
    }

    /// 返回 true 表示列表内容或次序发生变化，调用者须重新计算索引。
    pub(super) fn sync_into(&self, current: &mut Vec<App>) -> bool {
        let Ok(catalog) = self.apps.lock() else { return false };
        if current.len() == catalog.len()
            && current.iter().zip(catalog.iter()).all(|(a, b)| a.spec == b.spec && a.name == b.name)
        {
            for (a, b) in current.iter_mut().zip(catalog.iter()) {
                a.icon.clone_from(&b.icon);
            }
            return false;
        }
        *current = catalog.clone();
        true
    }
}

// One worker shared by all three app surfaces. Requests are made only for
// visible cells. Closing a panel cancels the queue, including on a fast reopen.
const ICON_QUEUE_LIMIT: usize = 128;
const ICON_BATCH_SIZE: usize = 10;
const WARM_ICON_COUNT: usize = 12;

struct Requests {
    active: bool,
    running: bool,
    todo: std::collections::VecDeque<String>,
    seen: std::collections::HashSet<String>,
}
static REQUESTS: std::sync::LazyLock<Mutex<Requests>> = std::sync::LazyLock::new(|| {
    Mutex::new(Requests { active: false, running: false, todo: Default::default(), seen: Default::default() })
});
static WAKE: std::sync::Condvar = std::sync::Condvar::new();

pub(super) fn want_icon(spec: &str) {
    let mut q = REQUESTS.lock().unwrap();
    if !q.active || q.seen.contains(spec) {
        return;
    }
    if q.todo.len() >= ICON_QUEUE_LIMIT {
        if let Some(old) = q.todo.pop_front() {
            q.seen.remove(&old);
        }
    }
    q.seen.insert(spec.to_owned());
    q.todo.push_back(spec.to_owned());
    WAKE.notify_one();
}

pub(super) fn close_catalog() {
    NOTIFY.store(0, Ordering::Relaxed);
    let mut q = REQUESTS.lock().unwrap();
    q.active = false;
    q.todo.clear();
    q.seen.clear();
    WAKE.notify_one();
}

pub(crate) fn trim_icons() {
    if NOTIFY.load(Ordering::Relaxed) != 0 {
        return;
    }
    if let Ok(mut cat) = CATALOG.apps.try_lock() {
        // Retain one row for a fast reopen, never a full installed-app atlas.
        for a in cat.iter_mut().skip(WARM_ICON_COUNT) {
            a.icon = None;
        }
    }
}
/// the open panel's window, which the worker tells about new data (0 = none)
static NOTIFY: AtomicIsize = AtomicIsize::new(0);

pub(super) fn open_catalog(hwnd: isize) {
    // 先登记目标再发起枚举。面板构造后可能因切换被直接丢弃，不能提前启动等待线程。
    NOTIFY.store(hwnd, Ordering::Relaxed);
    if hwnd != 0 {
        refresh();
    }
}

pub(super) const ICON_PX: u32 = 96;

pub(super) fn notify() {
    let h = NOTIFY.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            // SAFETY: 只投递无指针的刷新通知，窗口关闭后丢失一次通知不影响目录所有权。
            let _ = PostMessageW(HWND(h as *mut _), WM_FLY_DATA, WPARAM(0), LPARAM(0));
        }
    }
}

/// Not apps: the uninstallers, read-mes and web links that installers drop into the Start menu.
pub(super) fn junk(name: &str, id: &str) -> bool {
    let n = name.to_lowercase();
    let id = id.to_lowercase();
    const WORDS: [&str; 9] = [
        "uninstall",
        "readme",
        "read me",
        "release notes",
        "documentation",
        "help file",
        "website",
        "license",
        "changelog",
    ];
    n.starts_with("卸载")
        || n.starts_with("反安装")
        || n.starts_with("install additional tools")
        || ["用户手册", "使用说明书", "发行说明", "user manual", "module docs", " manuals ", "support center", "faqs ("]
            .iter()
            .any(|k| n.contains(k))
        || WORDS.iter().any(|w| n.contains(w))
        || id.starts_with("http:")
        || id.starts_with("https:")
        || id.ends_with(".url")
        || id.ends_with(".txt")
        || id.ends_with(".pdf")
        || id.ends_with(".chm")
        || id.ends_with(".html")
}

unsafe fn shell_name(it: &IShellItem, kind: windows::Win32::UI::Shell::SIGDN) -> Option<String> {
    // SAFETY: it 由当前 COM 线程枚举，成功时 Shell 将名称缓冲区的所有权交给调用者。
    // 先复制为 Rust 字符串，再释放一次。UTF-16 转换失败也需要释放。
    let p = it.GetDisplayName(kind).ok()?;
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const _));
    s.filter(|s| !s.trim().is_empty())
}

pub(crate) fn registered_apps() -> Vec<(String, String)> {
    let mut out = Vec::new();
    out.push(("Dock Settings".to_string(), "macdock:settings".to_string()));
    // SAFETY: 调用方已在本线程初始化 COM，枚举器及各项只在这个作用域内使用。
    // Next 只接受一个输出槽，确认实际返回了元素后再取出。
    unsafe {
        let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None) else {
            return out;
        };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut one = [None];
            let mut n = 0u32;
            if en.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(it) = one[0].take() else { break };
            let (Some(name), Some(id)) =
                (shell_name(&it, SIGDN_NORMALDISPLAY), shell_name(&it, SIGDN_PARENTRELATIVEPARSING))
            else {
                continue;
            };
            if !junk(&name, &id) {
                out.push((name, format!("shell:AppsFolder\\{id}")));
            }
        }
    }
    out
}

pub(super) fn enumerate() -> Vec<(String, String)> {
    let mut out = registered_apps();
    out.sort_by_key(|a| a.0.to_lowercase());
    // Start may append "(1)" to a duplicate shortcut. Keep numbered
    // applications unless the unnumbered title is actually present.
    let titles: std::collections::HashSet<_> = out.iter().map(|a| a.0.to_lowercase()).collect();
    out.retain(|(name, _)| !name.strip_suffix("(1)").is_some_and(|s| titles.contains(&s.trim().to_lowercase())));
    out.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    out
}

/// Re-read the app list (keeping icons already loaded), then fill in missing icons a few at a time.
/// Test aid: fill the catalog with the real app list and icons, on this thread.
#[cfg(test)]
pub(crate) fn load_now() {
    let apps = enumerate()
        .into_iter()
        .map(|(name, spec)| {
            let pm = if spec == "macdock:settings" {
                std::env::current_exe().ok().and_then(|e| crate::shell::icon(&e.to_string_lossy(), ICON_PX))
            } else {
                crate::shell::icon(&spec, ICON_PX)
            };
            App { icon: pm.map(|p| Arc::new(crate::tile::native(p, ICON_PX))), name, spec }
        })
        .collect();
    *CATALOG.apps.lock().unwrap() = apps;
}

// 仅供测试。固定可管理的应用顺序，避免机器上的设置入口、最近使用和
// 第一次图标刷新改变相同坐标指向的项目。生产版本仍通过系统枚举。
#[cfg(test)]
thread_local! {
    static FIXED_CATALOG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) struct FixtureCatalog(Vec<App>);

#[cfg(test)]
impl FixtureCatalog {
    pub(crate) fn install() -> Self {
        let cards = (0..24)
            .map(|i| App {
                name: format!("Application {i:02}"),
                spec: format!(r"{}\app-{i:02}.exe", crate::config::dir()),
                icon: None,
            })
            .collect();
        assert!(!FIXED_CATALOG.replace(true));
        Self(std::mem::replace(&mut *CATALOG.apps.lock().unwrap(), cards))
    }
}

#[cfg(test)]
impl Drop for FixtureCatalog {
    fn drop(&mut self) {
        *CATALOG.apps.lock().unwrap() = std::mem::take(&mut self.0);
        FIXED_CATALOG.set(false);
    }
}

fn refresh() {
    #[cfg(test)]
    if FIXED_CATALOG.get() {
        return;
    }
    {
        let mut q = REQUESTS.lock().unwrap();
        q.active = true;
        if q.running {
            return;
        }
        q.running = true;
    }
    let ok = std::thread::Builder::new().name("launchpad".into()).spawn(|| {
        let Ok(_apartment) = crate::platform::com::sta() else {
            // 不要在 Shell 不可用时用空枚举覆盖仍可用的目录。
            REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).running = false;
            return;
        };
        let list = enumerate();
        {
            let mut cat = CATALOG.apps.lock().unwrap();
            let old: std::collections::HashMap<String, Option<Arc<Pixmap>>> =
                cat.drain(..).map(|a| (a.spec, a.icon)).collect();
            *cat = list
                .into_iter()
                .map(|(name, spec)| App { icon: old.get(&spec).cloned().flatten(), name, spec })
                .collect();
        }
        notify();
        let mut batch = 0;
        loop {
            let spec = {
                let mut q = REQUESTS.lock().unwrap();
                while q.active && q.todo.is_empty() {
                    q = WAKE.wait(q).unwrap();
                }
                if !q.active {
                    q.running = false;
                    break;
                }
                q.todo.pop_front().unwrap()
            };
            let pm = if spec == "macdock:settings" {
                std::env::current_exe().ok().and_then(|e| crate::shell::icon(&e.to_string_lossy(), ICON_PX))
            } else {
                crate::shell::icon(&spec, ICON_PX)
            };
            if let Some(pm) = pm {
                let pm = Arc::new(crate::tile::native(pm, ICON_PX));
                if let Some(a) = CATALOG.apps.lock().unwrap().iter_mut().find(|a| a.spec == spec) {
                    a.icon = Some(pm);
                }
            }
            batch += 1;
            if batch >= ICON_BATCH_SIZE || REQUESTS.lock().unwrap().todo.is_empty() {
                notify();
                batch = 0;
            }
        }
    });
    if ok.is_err() {
        REQUESTS.lock().unwrap().running = false;
    }
}
