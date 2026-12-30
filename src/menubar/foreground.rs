//! 前台菜单身份属于窗口与进程对。缓存只用于显示，执行命令仍校验当前窗口。
use super::{shell, AppMenu, MenuBar};
use crate::platform::window_class::ShellClass;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::IsHungAppWindow;

const NAME_LIMIT: usize = 128;
const RECHECK: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct AppNames {
    entries: HashMap<(isize, u32), (Instant, AppMenu, String)>,
}

impl AppNames {
    fn resolve(
        &mut self,
        key: (isize, u32),
        now: Instant,
        read: impl FnOnce() -> (AppMenu, String, bool),
    ) -> (AppMenu, String) {
        if let Some((seen, profile, name)) = self.entries.get(&key) {
            if now.duration_since(*seen) < RECHECK {
                return (*profile, name.clone());
            }
        }
        let (profile, name, cacheable) = read();
        if cacheable {
            if self.entries.len() >= NAME_LIMIT && !self.entries.contains_key(&key) {
                if let Some(oldest) = self.entries.iter().min_by_key(|(_, (time, _, _))| *time).map(|(key, _)| *key) {
                    self.entries.remove(&oldest);
                }
            }
            self.entries.insert(key, (now, profile, name.clone()));
        } else {
            self.entries.remove(&key);
        }
        (profile, name)
    }
}

fn read_app(h: HWND, pid: u32) -> (AppMenu, String, bool) {
    let (exe, aumid) = shell::query_process(pid);
    let path = exe.as_deref().unwrap_or_default();
    let mut profile = AppMenu::detect(path);
    if profile == AppMenu::Files && ShellClass::of(h) != ShellClass::FileExplorer {
        profile = AppMenu::Generic;
    }
    let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
    if file.eq_ignore_ascii_case("explorer.exe") {
        return (profile, "File Explorer".into(), true);
    }
    // SAFETY: 仅查询状态，不在 UI 线程向无响应窗口索取属性。
    let hung = unsafe { IsHungAppWindow(h) }.as_bool();
    let app = if hung { aumid } else { shell::window_aumid(h).or(aumid) };
    let name = shell::friendly_name(exe.as_deref(), app.as_deref(), "File Explorer");
    let mut chars = name.chars();
    let name = match chars.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
        _ => name,
    };
    // UWP 宿主可在同一进程承载多个应用，临时访问失败也要允许立即重试。
    let cacheable = !hung && !path.is_empty() && !file.eq_ignore_ascii_case("ApplicationFrameHost.exe");
    (profile, name, cacheable)
}

impl MenuBar {
    pub(crate) fn on_foreground(&mut self, h: HWND) {
        if h.is_invalid() {
            return;
        }
        let pid = shell::window_pid(h);
        if pid == 0 || pid == std::process::id() {
            return;
        }
        let (profile, name) = self.names.resolve((h.0 as isize, pid), Instant::now(), || read_app(h, pid));
        if shell::window_pid(h) != pid {
            return;
        }
        self.target = h;
        self.target_pid = pid;
        if name != self.app_name || self.profile != profile {
            self.profile = profile;
            self.app_name = name;
            self.dirty = true;
            self.render();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_do_not_cross_process_or_window_boundaries_and_exceptions_are_retried() {
        let now = Instant::now();
        let mut cache = AppNames::default();
        let read = || (AppMenu::Code, "Code".to_owned(), true);
        cache.resolve((11, 7), now, read);
        assert_eq!(cache.resolve((11, 7), now, || panic!()).1, "Code");
        for key in [(11, 8), (12, 7)] {
            assert_eq!(cache.resolve(key, now, || (AppMenu::Generic, "Frame".to_owned(), false)).1, "Frame");
            assert_eq!(cache.resolve(key, now, read).1, "Code");
        }
        assert_eq!(cache.resolve((11, 7), now + RECHECK, || (AppMenu::Files, "Files".into(), true)).1, "Files");
    }

    #[test]
    fn foreground_history_evicts_old_entries_under_pressure() {
        let mut cache = AppNames::default();
        let now = Instant::now();
        for pid in 1..=2 * NAME_LIMIT as u32 {
            cache.resolve((1, pid), now + Duration::from_millis(pid.into()), || {
                (AppMenu::Generic, pid.to_string(), true)
            });
        }
        assert_eq!(cache.entries.len(), NAME_LIMIT);
        assert!(!cache.entries.contains_key(&(1, 1)));
    }
}
