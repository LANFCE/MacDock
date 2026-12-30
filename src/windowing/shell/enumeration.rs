//! 枚举应用窗口并收集进程、窗口及多配置文件身份。只保留本实例的缓存。
use super::*;

#[derive(Clone)]
pub(crate) struct AppWindow {
    pub hwnd: HWND,
    pub pid: u32,
    pub exe: Option<String>,
    pub aumid: Option<String>,
    pub window_aumid: Option<String>,
    pub profile_directory: Option<String>,
    /// the command the window says starts another one like it (System.AppUserModel.RelaunchCommand)
    pub relaunch: Option<String>,
    pub title: String,
}

use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_secs(6);
const FRESH: Duration = Duration::from_secs(5);
type Identity = (Option<String>, Option<String>);

struct WindowIdentity {
    first: Instant,
    asked: Instant,
    seen: bool,
    value: Identity,
}

// 同一个 Shell 也可只用于托盘或菜单查询，此时不会有窗口扫描负责清理。
const PROCESS_LIMIT: usize = 400;
struct ProcessInfo {
    value: (Option<String>, Option<String>),
    asked: Instant,
    seen: bool,
}

#[derive(Clone, Copy)]
enum Lookup {
    NewWindow,
    KnownWindow,
    Hosted,
    Standalone,
}

#[derive(Default)]
pub(crate) struct Shell {
    procs: HashMap<u32, ProcessInfo>,
    pressure_checked: Option<Instant>,
    idents: HashMap<(isize, u32), WindowIdentity>,
}

impl Shell {
    pub(crate) fn process_info(&mut self, pid: u32) -> (Option<String>, Option<String>) {
        self.process_with(pid, Instant::now(), Lookup::Standalone, query_process)
    }

    fn process_with(
        &mut self,
        pid: u32,
        now: Instant,
        lookup: Lookup,
        query: impl FnOnce(u32) -> (Option<String>, Option<String>),
    ) -> (Option<String>, Option<String>) {
        if pid == 0 {
            return (None, None);
        }
        let enumerated = !matches!(lookup, Lookup::Standalone);
        if let Some(info) = self.procs.get_mut(&pid) {
            // 新窗口可能占用了已退出进程的 PID。同一轮内同属一个进程的窗口只查询一次。
            let reuse = info.seen
                || match lookup {
                    Lookup::NewWindow => false,
                    Lookup::KnownWindow if info.value.0.is_some() => true,
                    _ => now.duration_since(info.asked) < FRESH,
                };
            if reuse {
                info.seen |= enumerated;
                return info.value.clone();
            }
        }
        let value = query(pid);
        if self.procs.len() >= PROCESS_LIMIT && !self.procs.contains_key(&pid) {
            // 大量窗口同时存在时，保留本轮活跃条目。超额部分仍查询并返回结果。
            if self.pressure_checked.is_some_and(|last| now.duration_since(last) < FRESH) {
                return value;
            }
            self.pressure_checked = Some(now);
            self.procs.retain(|_, info| info.seen || now.duration_since(info.asked) < FRESH);
            if self.procs.len() >= PROCESS_LIMIT {
                return value;
            }
        }
        self.procs.insert(pid, ProcessInfo { value: value.clone(), asked: now, seen: enumerated });
        value
    }

    /// Top-level windows that would get a taskbar button, in z-order (front first).
    pub(crate) fn app_windows(&mut self) -> Vec<AppWindow> {
        self.collect_windows(true, false)
    }

    pub(crate) fn overview_windows(all_spaces: bool) -> Vec<AppWindow> {
        Self::default().collect_windows(false, all_spaces)
    }

    fn collect_windows(&mut self, identity: bool, all_spaces: bool) -> Vec<AppWindow> {
        let now = Instant::now();
        let mut all: Vec<HWND> = Vec::new();
        unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
            (*(l.0 as *mut Vec<HWND>)).push(h);
            true.into()
        }
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        }
        let me = unsafe { GetCurrentProcessId() };
        let mut out = Vec::new();
        use crate::platform::window_class::ShellClass;
        for h in all {
            unsafe {
                if !IsWindowVisible(h).as_bool() {
                    continue;
                }
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
                let app_win = ex & WS_EX_APPWINDOW.0 != 0;
                let owned = GetWindow(h, GW_OWNER).map(|o| !o.is_invalid()).unwrap_or(false);
                if !app_win && (ex & WS_EX_TOOLWINDOW.0 != 0 || owned) {
                    continue;
                }
                let mut cloaked = 0u32;
                if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, 4).is_ok()
                    && cloaked != 0
                    && !(all_spaces && cloaked == 2)
                {
                    continue;
                }
                // GetWindowTextW 对本进程的窗口可同步回调。先排除本进程及已消失的句柄，
                // 避免一个停顿的预览或工具线程反过来阻塞主 UI。
                let pid = window_pid(h);
                if pid == 0 || pid == me {
                    continue;
                }
                let class = ShellClass::of(h);
                if matches!(class, ShellClass::Desktop | ShellClass::Taskbar | ShellClass::CoreWindow) {
                    continue;
                }
                let mut tb = [0u16; 512];
                let tn = GetWindowTextW(h, &mut tb);
                if tn <= 0 {
                    continue;
                }
                let title = String::from_utf16_lossy(&tb[..tn as usize]);
                if !identity {
                    out.push(AppWindow {
                        hwnd: h,
                        pid,
                        title,
                        exe: None,
                        aumid: None,
                        window_aumid: None,
                        profile_directory: None,
                        relaunch: None,
                    });
                    continue;
                }
                let owner = if self.idents.contains_key(&(h.0 as isize, pid)) {
                    Lookup::KnownWindow
                } else {
                    Lookup::NewWindow
                };
                let (mut exe, paumid) = self.process_with(pid, now, owner, query_process);
                if exe.as_deref().is_some_and(crate::apps::dock_test_binary) {
                    continue;
                }
                let frame = class == ShellClass::ApplicationFrame;
                let (waumid, window_relaunch) = self.identity(h, pid, now);
                let mut aumid = waumid.clone().or(paumid);
                if frame {
                    // the real app lives in a child CoreWindow owned by another process
                    let mut inner = (pid, 0u32);
                    unsafe extern "system" fn child(c: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
                        let st = &mut *(l.0 as *mut (u32, u32));
                        let mut cp = 0u32;
                        GetWindowThreadProcessId(c, Some(&mut cp));
                        if cp != st.0 {
                            st.1 = cp;
                            return false.into();
                        }
                        true.into()
                    }
                    let _ = EnumChildWindows(h, Some(child), LPARAM(&mut inner as *mut _ as isize));
                    if inner.1 != 0 {
                        let ip = self.process_with(inner.1, now, Lookup::Hosted, query_process);
                        exe = ip.0;
                        aumid = aumid.or(ip.1);
                    }
                    if aumid.is_none() {
                        continue;
                    }
                }
                let profile_directory = window_relaunch.as_deref().and_then(profile_directory);
                out.push(AppWindow {
                    hwnd: h,
                    pid,
                    exe,
                    aumid,
                    window_aumid: waumid,
                    profile_directory,
                    relaunch: window_relaunch,
                    title,
                });
            }
        }
        self.finish_sweep();
        out
    }

    fn identity(&mut self, h: HWND, pid: u32, now: Instant) -> Identity {
        self.identity_with(
            (h.0 as isize, pid),
            now,
            // SAFETY: 只查询窗口状态。句柄可能在枚举过程中失效，不保留系统指针。
            || unsafe { IsHungAppWindow(h) }.as_bool(),
            || window_identity(h),
        )
    }

    fn identity_with(
        &mut self,
        key: (isize, u32),
        now: Instant,
        hung: impl FnOnce() -> bool,
        query: impl FnOnce() -> Identity,
    ) -> Identity {
        use std::collections::hash_map::Entry;
        match self.idents.entry(key) {
            Entry::Occupied(mut entry) => {
                let cached = entry.get_mut();
                cached.seen = true;
                // Chrome 等应用可能在窗口出现后补写配置文件身份。前六秒保持原来的追踪频率。
                let settled = now.duration_since(cached.first) >= SETTLE;
                if (settled && now.duration_since(cached.asked) < FRESH) || hung() {
                    return cached.value.clone();
                }
                cached.value = query();
                cached.asked = now;
                cached.value.clone()
            }
            Entry::Vacant(entry) => {
                if hung() {
                    return (None, None);
                }
                let value = query();
                entry.insert(WindowIdentity { first: now, asked: now, seen: true, value: value.clone() });
                value
            }
        }
    }

    fn finish_sweep(&mut self) {
        // 只在遍历结束时清一次标记。相同 HWND 被新进程复用也不能继承上个窗口的启动命令。
        self.procs.retain(|_, cached| std::mem::take(&mut cached.seen));
        self.idents.retain(|_, cached| std::mem::take(&mut cached.seen));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(s: &str) -> Identity {
        (Some(format!("App.{s}")), Some(format!("browser --profile-directory={s}")))
    }

    #[test]
    fn process_cache_revalidates_new_windows_and_keeps_live_owners_once_per_sweep() {
        let mut s = Shell::default();
        let now = Instant::now();
        s.process_with(7, now, Lookup::NewWindow, |_| sample("old"));
        assert_eq!(s.process_with(7, now, Lookup::NewWindow, |_| panic!()), sample("old"));
        s.finish_sweep();
        assert_eq!(s.process_with(7, now + FRESH, Lookup::KnownWindow, |_| panic!()), sample("old"));
        s.finish_sweep();
        assert_eq!(s.process_with(7, now + FRESH, Lookup::NewWindow, |_| sample("new")), sample("new"));
        s.finish_sweep();
        s.finish_sweep();
        assert!(s.procs.is_empty());
    }

    #[test]
    fn standalone_cache_is_bounded_and_transient_access_failures_expire() {
        let mut s = Shell::default();
        let now = Instant::now();
        assert_eq!(s.process_with(0, now, Lookup::Standalone, |_| panic!()), (None, None));
        for pid in 1..=2 * PROCESS_LIMIT as u32 {
            assert_eq!(s.process_with(pid, now, Lookup::Standalone, |_| (None, None)), (None, None));
        }
        assert_eq!(s.procs.len(), PROCESS_LIMIT);
        assert_eq!(s.process_with(1, now, Lookup::Standalone, |_| panic!()), (None, None));
        assert_eq!(s.process_with(1, now + FRESH, Lookup::Standalone, |_| sample("ok")), sample("ok"));
        s.process_with(1001, now + FRESH, Lookup::Hosted, |_| sample("inner"));
        assert_eq!(s.procs.len(), 2);
        s.finish_sweep();
        assert_eq!(s.procs.len(), 1);
        assert!(s.procs.contains_key(&1001));
    }

    #[test]
    fn reused_hwnd_never_inherits_a_previous_process_profile() {
        let mut shell = Shell::default();
        let now = Instant::now();
        shell.identity_with((42, 7), now, || false, || sample("old"));
        shell.finish_sweep();
        assert_eq!(shell.identity_with((42, 8), now, || true, || panic!()), (None, None));
        assert_eq!(shell.identity_with((42, 8), now, || false, || sample("new")), sample("new"));
        shell.finish_sweep();
        assert_eq!(shell.idents.len(), 1);
        assert!(shell.idents.contains_key(&(42, 8)));
        shell.finish_sweep();
        assert!(shell.idents.is_empty());
    }

    #[test]
    fn late_profile_and_hung_windows_keep_the_existing_refresh_contract() {
        let mut shell = Shell::default();
        let start = Instant::now();
        let key = (12, 7);
        shell.identity_with(key, start, || false, || (None, None));
        shell.finish_sweep();
        let late = start + Duration::from_secs(3);
        assert_eq!(shell.identity_with(key, late, || false, || sample("late")), sample("late"));
        shell.finish_sweep();
        assert_eq!(shell.identity_with(key, start + SETTLE, || panic!(), || panic!()), sample("late"));
        shell.finish_sweep();
        assert_eq!(shell.identity_with(key, late + FRESH, || true, || panic!()), sample("late"));
        shell.finish_sweep();
        assert_eq!(shell.identity_with(key, late + FRESH, || false, || sample("refresh")), sample("refresh"));
    }

    #[test]
    fn sweep_retires_only_absent_windows_without_scanning_a_second_list() {
        let mut shell = Shell::default();
        let now = Instant::now();
        for key in 1..=400 {
            shell.identity_with((key, 7), now, || false, || (None, None));
        }
        shell.finish_sweep();
        for key in (1..=400).step_by(2) {
            shell.identity_with((key, 7), now, || true, || panic!());
        }
        shell.finish_sweep();
        assert_eq!(shell.idents.len(), 200);
        assert!(shell.idents.keys().all(|(key, _)| key % 2 == 1));
    }
}
