//! 电源、网络与时钟读数，供菜单栏与 Dock 共享。
use super::*;

pub(crate) fn power() -> Option<(u8, bool, bool)> {
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut ps).ok()? };
    if ps.BatteryFlag == 128 || ps.BatteryLifePercent > 100 {
        return None; // no battery
    }
    let on_ac = ps.ACLineStatus == 1;
    Some((ps.BatteryLifePercent, on_ac, on_ac && ps.BatteryFlag & 8 != 0))
}

/// What the network icon shows.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Net {
    Wifi(u8), // bars 0-3
    Wired,
    /// connected, but no internet (local network only, or a captive portal not signed in yet)
    WifiLimited,
    WiredLimited,
    /// nothing connected
    Off,
}

pub(crate) mod net {
    use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};

    /// Connected SSID and its signal bars (0-3). Cheap: no scan.
    pub fn current() -> Option<(String, u8)> {
        let p = NetworkInformation::GetInternetConnectionProfile().ok()?;
        if !p.IsWlanConnectionProfile().ok()? {
            return None;
        }
        let ssid = p.WlanConnectionProfileDetails().ok()?.GetConnectedSsid().ok()?.to_string();
        let bars = p.GetSignalBars().ok().and_then(|r| r.Value().ok()).map(bars).unwrap_or(3);
        (!ssid.is_empty()).then_some((ssid, bars))
    }

    /// The connected network wants a web sign-in before it passes traffic (hotel or campus Wi-Fi): Windows reports
    /// ConstrainedInternetAccess for it. Cheap, but the flyout calls it on its worker thread like the other reads.
    pub fn captive() -> bool {
        NetworkInformation::GetInternetConnectionProfile()
            .and_then(|p| p.GetNetworkConnectivityLevel())
            .is_ok_and(|l| l == NetworkConnectivityLevel::ConstrainedInternetAccess)
    }

    pub fn bars(signal: u8) -> u8 {
        match signal {
            4.. => 3,
            2 | 3 => 2,
            1 => 1,
            _ => 0,
        }
    }

    /// The best connected network right now as (is Wi-Fi, reaches the internet); None when nothing is connected.
    pub fn link() -> Option<(bool, bool)> {
        use windows::Networking::Connectivity::ConnectionProfile;
        let rate = |p: &ConnectionProfile| -> Option<(bool, bool, i32)> {
            let l = p.GetNetworkConnectivityLevel().ok()?;
            (l != NetworkConnectivityLevel::None).then(|| {
                (p.IsWlanConnectionProfile().unwrap_or(false), l == NetworkConnectivityLevel::InternetAccess, l.0)
            })
        };
        if let Some((w, i, _)) = NetworkInformation::GetInternetConnectionProfile().ok().and_then(|p| rate(&p)) {
            return Some((w, i));
        }
        // no internet profile: is anything connected at all (a LAN without internet, a Wi-Fi behind a portal)?
        let all = NetworkInformation::GetConnectionProfiles().ok()?;
        (0..all.Size().unwrap_or(0))
            .filter_map(|i| all.GetAt(i).ok())
            .filter_map(|p| rate(&p))
            .max_by_key(|r| (r.2, r.0))
            .map(|(w, i, _)| (w, i))
    }

    /// On a wired (or other non-Wi-Fi) connection.
    pub fn wired() -> bool {
        let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return false };
        !p.IsWlanConnectionProfile().unwrap_or(true)
            && !p.IsWwanConnectionProfile().unwrap_or(true)
            && p.GetNetworkConnectivityLevel().map(|l| l != NetworkConnectivityLevel::None).unwrap_or(false)
    }
}

pub(super) fn read_net() -> Net {
    match net::link() {
        None => Net::Off,
        Some((true, true)) => Net::Wifi(net::current().map_or(3, |c| c.1)),
        Some((false, true)) => Net::Wired,
        Some((true, false)) => Net::WifiLimited,
        Some((false, false)) => Net::WiredLimited,
    }
}

/// The network icon's state, read every 5 s on a thread of its own. The WinRT calls take ~7 ms on the UI
/// thread (measured 27 Nov 2026), which held up a dock frame every 5 s; here they hold up nothing.
static NET: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);
static NET_WATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static NET_EVENT_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Default)]
struct NetCoordinator {
    watching: bool,
    event_attempted: bool,
    event_active: bool,
}

impl NetCoordinator {
    fn request_event(&mut self) -> bool {
        if self.watching || self.event_attempted {
            return false;
        }
        self.event_attempted = true;
        self.event_active = true;
        true
    }

    fn finish_event(&mut self, ok: bool) -> bool {
        if !ok {
            self.event_active = false;
            return false;
        }
        if self.watching {
            self.event_active = false;
            return false; // 调用方需立即注销刚注册的 token
        }
        true
    }

    fn start_watch(&mut self) -> bool {
        let drop_event = self.event_active;
        self.watching = true;
        self.event_active = false;
        drop_event
    }
}

static NET_COORD: std::sync::Mutex<NetCoordinator> =
    std::sync::Mutex::new(NetCoordinator { watching: false, event_attempted: false, event_active: false });
static NET_TOKEN: std::sync::Mutex<Option<windows::Foundation::EventRegistrationToken>> = std::sync::Mutex::new(None);

fn store_net(net: Net) {
    let code = match net {
        Net::Wifi(b) => b.min(3),
        Net::Wired => 4,
        Net::Off => 5,
        Net::WifiLimited => 6,
        Net::WiredLimited => 7,
    };
    NET.store(code, std::sync::atomic::Ordering::Relaxed);
}

// 仅底部 Dock 模式订阅一次事件回调；一旦菜单栏启动 net-watch，则统一由单一轮询源更新，避免双路并发重复读 WinRT。
pub(crate) fn dock_net() -> Option<Net> {
    use std::sync::atomic::Ordering;
    use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
    if NET_WATCHING.load(Ordering::Acquire) || NET_EVENT_DONE.load(Ordering::Acquire) {
        return net_now();
    }
    let should_register = NET_COORD.lock().unwrap_or_else(|e| e.into_inner()).request_event();
    if should_register {
        let handler = NetworkStatusChangedEventHandler::new(|_| {
            store_net(read_net());
            Ok(())
        });
        let registered = NetworkInformation::NetworkStatusChanged(&handler).ok();
        let keep = {
            let mut coord = NET_COORD.lock().unwrap_or_else(|e| e.into_inner());
            let keep = coord.finish_event(registered.is_some());
            if keep {
                *NET_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = registered;
            }
            keep
        };
        if let (false, Some(token)) = (keep, registered) {
            let _ = NetworkInformation::RemoveNetworkStatusChanged(token);
        } else if !NET_WATCHING.load(Ordering::Acquire) {
            // 即使 WinRT 订阅失败，底部 Dock 也需要一次初始快照。
            store_net(read_net());
        }
        NET_EVENT_DONE.store(true, Ordering::Release);
    }
    net_now()
}

pub(super) fn watch_net() {
    use std::sync::atomic::Ordering;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new().name("net-watch".into()).spawn(|| {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_MULTITHREADED,
                );
            }
            // 工作线程确实运行并初始化 COM 后再接管，创建失败时原订阅仍有效。
            NET_WATCHING.store(true, Ordering::Release);
            let token = {
                let mut coord = NET_COORD.lock().unwrap_or_else(|e| e.into_inner());
                coord.start_watch();
                NET_TOKEN.lock().unwrap_or_else(|e| e.into_inner()).take()
            };
            if let Some(token) = token {
                let _ = windows::Networking::Connectivity::NetworkInformation::RemoveNetworkStatusChanged(token);
            }
            loop {
                store_net(read_net());
                std::thread::sleep(Duration::from_secs(5));
            }
        });
    });
}

/// The last state the watcher read, or None before its first read.
pub(crate) fn net_now() -> Option<Net> {
    match NET.load(std::sync::atomic::Ordering::Relaxed) {
        b @ 0..=3 => Some(Net::Wifi(b)),
        4 => Some(Net::Wired),
        5 => Some(Net::Off),
        6 => Some(Net::WifiLimited),
        7 => Some(Net::WiredLimited),
        _ => None,
    }
}

pub(super) fn clock_text(seconds: bool) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let t = unsafe { GetLocalTime() };
    if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
        let day = ["日", "一", "二", "三", "四", "五", "六"][t.wDayOfWeek as usize % 7];
        return format!(
            "{}月{}日 周{day}   {}",
            t.wMonth,
            t.wDay,
            crate::i18n::clock_time(t.wHour, t.wMinute, seconds.then_some(t.wSecond))
        );
    }
    format!(
        "{} {} {}   {}",
        DAYS[t.wDayOfWeek as usize % 7],
        t.wDay,
        MONTHS[(t.wMonth as usize + 11) % 12],
        crate::i18n::clock_time(t.wHour, t.wMinute, seconds.then_some(t.wSecond))
    )
}

#[cfg(test)]
mod tests {
    use super::NetCoordinator;

    #[test]
    fn dock_only_registers_event_once_and_does_not_retry_after_failure() {
        let mut c = NetCoordinator::default();
        assert!(c.request_event());
        assert!(!c.request_event());
        assert!(c.finish_event(true));
        assert!(c.event_active && !c.watching);
        assert!(c.start_watch());
        assert!(!c.event_active && c.watching);

        let mut failed = NetCoordinator::default();
        assert!(failed.request_event());
        assert!(!failed.finish_event(false));
        assert!(!failed.event_active);
        assert!(!failed.request_event());
    }

    #[test]
    fn watch_first_and_concurrent_watch_prevent_dual_network_sources() {
        let mut c = NetCoordinator::default();
        assert!(!c.start_watch());
        assert!(!c.request_event());

        let mut race = NetCoordinator::default();
        assert!(race.request_event());
        assert!(race.start_watch());
        // 即使事件在 start_watch 后才完成注册，也必须立即注销。
        assert!(!race.finish_event(true));
        assert!(!race.event_active && race.watching);
    }
}
