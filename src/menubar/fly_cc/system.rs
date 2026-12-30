//! 控制中心后台采样线程、设备/音量/亮度/媒体状态读取与异步任务投递。

use std::sync::{Mutex, MutexGuard};

use super::{ControlCenter, Job, Page, State, ID_NEXT, ID_PREV, LAST_SAVER, LAST_WIFI};
use crate::fly_wifi::{self, spawn};
use crate::menubar::net;
use crate::sysctl;

/// 锁中毒时回收内部状态继续运行，避免单次后台异常拖垮整个控制中心或 UI 线程。
fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 线程退出（含 panic 展开）时必然复位忙标记，防止滑块/开关或采样入口永久卡死。
struct ResetGuard<'a, T, F: FnOnce(&mut T)> {
    lock: &'a Mutex<T>,
    reset: Option<F>,
}

impl<'a, T, F: FnOnce(&mut T)> ResetGuard<'a, T, F> {
    fn new(lock: &'a Mutex<T>, reset: F) -> Self {
        Self { lock, reset: Some(reset) }
    }
}

impl<T, F: FnOnce(&mut T)> Drop for ResetGuard<'_, T, F> {
    fn drop(&mut self) {
        if let Some(f) = self.reset.take() {
            f(&mut lock_or_recover(self.lock));
        }
    }
}

fn run_job<T: Send + 'static + Copy>(slot: &Job<T>, v: T, apply: fn(T)) {
    let start = {
        let mut s = lock_or_recover(slot);
        s.0 = Some(v);
        !std::mem::replace(&mut s.1, true)
    };
    if start {
        let worker_slot = slot.clone();
        if let Err(err) = std::thread::Builder::new().name("cc-job".into()).spawn(move || {
            let _busy = ResetGuard::new(&worker_slot, |s| s.1 = false);
            let _com = crate::platform::com::mta();
            loop {
                let next = {
                    let mut s = lock_or_recover(&worker_slot);
                    let n = s.0.take();
                    if n.is_none() {
                        s.1 = false;
                    }
                    n
                };
                match next {
                    Some(val) => apply(val),
                    None => break,
                }
            }
        }) {
            crate::platform::report_error("start cc job", err);
            lock_or_recover(slot).1 = false;
        }
    }
}

pub(super) fn wifi_sub(on: Option<bool>) -> String {
    if on.is_none() {
        return crate::i18n::t("Unavailable").into();
    }
    if on == Some(false) {
        return crate::i18n::t("Off").into();
    }
    match net::current() {
        Some((ssid, _)) => ssid,
        None if net::wired() => crate::i18n::t("Not connected · Ethernet").into(),
        None => crate::i18n::t("Not connected").into(),
    }
}

pub(super) fn read_media(st: &Mutex<State>) {
    let current = crate::widget_data::control_song();
    lock_or_recover(st).media = current;
}

impl ControlCenter {
    pub(super) fn work(&self, f: impl FnOnce(&Mutex<State>) + Send + 'static) {
        let st = self.st.clone();
        spawn(self.hwnd, move || f(&st));
    }

    /// Latest-value-wins setter: one worker drains the slot so a fast drag never queues a backlog.
    pub(super) fn push_job<T: Send + 'static + Copy>(&self, slot: &Job<T>, v: T, apply: fn(T)) {
        run_job(slot, v, apply);
    }

    // Do not let a slow read block the renderer or overwrite a newer user gesture.
    pub(super) fn sample_level(&self, volume: bool) {
        let i = usize::from(volume);
        if self.drag.is_some()
            || (if volume { lock_or_recover(&self.vol_job).1 } else { lock_or_recover(&self.bright_job).1 })
        {
            return;
        }
        let rev = {
            let mut s = lock_or_recover(&self.st);
            if (volume && s.output_change.running)
                || s.polling[i]
                || (!volume && s.brightness.is_none() && s.monitors.is_some())
            {
                return;
            }
            s.polling[i] = true;
            s.revisions[i]
        };
        self.work(move |st| {
            let _polling = ResetGuard::new(st, move |s| s.polling[i] = false);
            let value = if volume { sysctl::volume() } else { sysctl::brightness().map(|v| v as f32 / 100.) };
            let mut s = lock_or_recover(st);
            s.polling[i] = false;
            if rev == s.revisions[i] && value.is_some() {
                if volume {
                    s.volume = value;
                } else {
                    s.brightness = value;
                }
            }
        });
    }

    pub(super) fn sample_devices(&self) {
        if self.drag.is_some() {
            return;
        }
        let (rev, output) = {
            let mut s = lock_or_recover(&self.st);
            if std::mem::replace(&mut s.sampling, true) {
                return;
            }
            (s.input_revision, s.output_change.snapshot())
        };
        let input = matches!(self.page, Page::Main | Page::Sound) && !lock_or_recover(&self.mic_job).1;
        let check_paired = self.page == Page::Main && {
            let s = lock_or_recover(&self.st);
            s.bt == Some(true) && s.paired_at.is_none_or(|t| t.elapsed().as_secs() >= 12)
        };
        self.work(move |state| {
            let _sampling = ResetGuard::new(state, |s| s.sampling = false);
            use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
            let mut p = SYSTEM_POWER_STATUS::default();
            let pc = if unsafe { GetSystemPowerStatus(&mut p) }.is_ok()
                && p.BatteryLifePercent <= 100
                && p.BatteryFlag & 128 == 0
            {
                let time = if p.ACLineStatus == 0 && p.BatteryLifeTime < u32::MAX && p.BatteryLifeTime > 0 {
                    format!("  {}:{:02}", p.BatteryLifeTime / 3600, (p.BatteryLifeTime / 60) % 60)
                } else {
                    String::new()
                };
                Some(format!("PC  {}%{}{}", p.BatteryLifePercent, if p.ACLineStatus == 1 { " +" } else { "" }, time))
            } else {
                None
            };
            let outs = output.map(|_| sysctl::audio_outputs());
            let mic = if input { sysctl::microphone() } else { None };
            let mut devs = crate::wireless::devices().0;
            devs.retain(|d| !d.id.starts_with("bt:") && !d.asleep);
            for d in crate::wireless::bluetooth() {
                if !devs.iter().any(|x| x.id == d.id || x.name == d.name) {
                    devs.push(d);
                }
            }
            let paired = check_paired.then(sysctl::bt_paired);
            let mut s = lock_or_recover(state);
            if let Some(list) = paired {
                s.bt_devs = Some(list);
                s.paired_at = Some(std::time::Instant::now());
            }
            if input && s.input_revision == rev {
                s.mic = mic;
            }
            if s.output_change.accepts(output) {
                s.outputs = outs;
            }
            s.devices = devs;
            s.pc = pc;
            s.sampling = false;
        });
    }

    pub(super) fn refresh(&self) {
        self.sample_level(true);
        self.sample_level(false);
        read_media(&self.st);
    }

    pub(super) fn media_cmd(&self, id: u32) {
        let state = lock_or_recover(&self.st);
        crate::widget_data::music_cmd(
            match id {
                ID_PREV => 0,
                ID_NEXT => 2,
                _ => 1,
            },
            state.media.as_ref(),
        );
    }
}

#[derive(Default)]
pub(super) struct OutputChange {
    pub(super) revision: u64,
    pub(super) pending: Option<String>,
    pub(super) running: bool,
}

impl OutputChange {
    pub(super) fn enqueue(&mut self, id: String) -> bool {
        self.revision += 1;
        self.pending = Some(id);
        !std::mem::replace(&mut self.running, true)
    }

    pub(super) fn snapshot(&self) -> Option<u64> {
        (!self.running).then_some(self.revision)
    }

    pub(super) fn accepts(&self, token: Option<u64>) -> bool {
        token.is_some() && token == self.snapshot()
    }
}

impl ControlCenter {
    pub(super) fn load_radios(&self) {
        self.work(|st| {
            let on = fly_wifi::is_on();
            let sub = wifi_sub(on);
            *lock_or_recover(&LAST_WIFI) = sub.clone();
            {
                let mut s = lock_or_recover(st);
                s.wifi_on = on;
                s.wifi_sub = sub;
            }
            let saver = sysctl::power_saver();
            LAST_SAVER.store(saver, std::sync::atomic::Ordering::Relaxed);
            let tile = sysctl::energy_saver_on();
            {
                let mut s = lock_or_recover(st);
                s.saver = Some(saver);
                s.saver_tile = tile;
            }
            let bt =
                sysctl::bluetooth().map(|r| r.State().is_ok_and(|x| x == windows::Devices::Radios::RadioState::On));
            {
                let mut s = lock_or_recover(st);
                s.bt = bt;
                s.bt_looked = true;
            }
        });
        self.work(|st| {
            let mons = sysctl::monitors();
            lock_or_recover(st).monitors = Some(mons);
        });
    }

    pub(super) fn toggle_wifi(&self) {
        let on = {
            let mut s = lock_or_recover(&self.st);
            let Some(current) = s.wifi_on.take() else { return };
            s.wifi_sub = crate::i18n::t("Checking Wi-Fi…").into();
            !current
        };
        self.work(move |st| {
            if fly_wifi::set_on(on) {
                std::thread::sleep(std::time::Duration::from_millis(if on { 1500 } else { 200 }));
            }
            let actual = fly_wifi::is_on();
            let sub = if actual.is_some() && actual != Some(on) {
                crate::i18n::t("Windows could not change Wi-Fi state").into()
            } else {
                wifi_sub(actual)
            };
            let mut s = lock_or_recover(st);
            s.wifi_on = actual;
            s.wifi_sub = sub;
        });
    }

    pub(super) fn toggle_bt(&self) {
        let on = {
            let mut s = lock_or_recover(&self.st);
            let Some(b) = s.bt else { return };
            s.bt = Some(!b);
            !b
        };
        let page = self.page == Page::Bluetooth;
        self.work(move |st| {
            if let Some(r) = sysctl::bluetooth() {
                sysctl::set_radio(&r, on);
            }
            if page && on {
                // paired devices reconnect a moment after the radio comes up
                std::thread::sleep(std::time::Duration::from_millis(1500));
                let devs = sysctl::bt_paired();
                lock_or_recover(st).bt_devs = Some(devs);
            }
        });
    }

    pub(super) fn apply_power_mode(&mut self, mode: usize) {
        sysctl::set_power_mode(mode);
        self.power = sysctl::power_mode();
        self.work(|st| {
            let saver = sysctl::power_saver();
            LAST_SAVER.store(saver, std::sync::atomic::Ordering::Relaxed);
            lock_or_recover(st).saver = Some(saver);
        });
    }

    pub(super) fn switch_output(&self, i: usize) {
        {
            let mut s = lock_or_recover(&self.st);
            let Some(outs) = s.outputs.as_mut() else { return };
            let Some(t) = outs.get(i).map(|o| o.id.clone()) else { return };
            // tick it at once; the worker reads back what Windows actually did
            for (j, o) in outs.iter_mut().enumerate() {
                o.default = j == i;
            }
            s.revisions[1] += 1;
            if !s.output_change.enqueue(t) {
                return;
            }
        }
        self.work(move |st| {
            let _running = ResetGuard::new(st, |s| s.output_change.running = false);
            loop {
                let (target, volume_revision) = {
                    let mut s = lock_or_recover(st);
                    let Some(target) = s.output_change.pending.take() else {
                        s.output_change.running = false;
                        break;
                    };
                    (target, s.revisions[1])
                };
                sysctl::set_audio_output(&target);
                let outs = sysctl::audio_outputs();
                let vol = sysctl::volume();
                let mut s = lock_or_recover(st);
                if s.output_change.pending.is_some() {
                    continue;
                }
                s.output_change.running = false;
                s.outputs = Some(outs);
                if s.revisions[1] == volume_revision {
                    s.volume = vol;
                }
                break;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    static RECORDED: AtomicI32 = AtomicI32::new(0);

    fn panic_apply(_: i32) {
        panic!("simulated cc job failure");
    }

    fn record_apply(v: i32) {
        RECORDED.store(v, Ordering::Release);
    }

    #[test]
    fn push_job_recovers_busy_flag_after_worker_panic() {
        let slot: Job<i32> = Arc::new(Mutex::new((None, false)));
        RECORDED.store(0, Ordering::Release);
        run_job(&slot, 7, panic_apply);
        let deadline = Instant::now() + Duration::from_secs(2);
        while lock_or_recover(&slot).1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!lock_or_recover(&slot).1, "后台任务 panic 后忙标记必须复位");
        run_job(&slot, 42, record_apply);
        let deadline = Instant::now() + Duration::from_secs(2);
        while (lock_or_recover(&slot).1 || RECORDED.load(Ordering::Acquire) != 42) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(RECORDED.load(Ordering::Acquire), 42);
        assert!(!lock_or_recover(&slot).1);
    }
}
