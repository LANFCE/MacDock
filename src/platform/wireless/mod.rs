//! 无线设备（鼠标、键盘、耳机、手柄）电量后台轮询与状态发布。
//!
//! 后台线程每分钟读取一次各设备源（电池供电时每两分钟一次）并发布带版本号的列表；
//! Dock 与控制中心仅读取快照，不直接触发 HID/蓝牙 I/O，也不在本模块依赖渲染层。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

mod providers;
pub(crate) use providers::bluetooth;
use providers::{logitech, standard_hid, xinput, Eweadn};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Mouse,
    Keyboard,
    Headset,
    Gamepad,
    /// 手写笔、翻页器、音箱等其他带电池设备
    Other,
}

impl Kind {
    /// Segoe Fluent Icons 字形
    pub(crate) fn glyph(self) -> char {
        match self {
            Kind::Mouse => '\u{E962}',
            Kind::Keyboard => '\u{E765}',
            Kind::Headset => '\u{E7F6}',
            Kind::Gamepad => '\u{E7FC}',
            Kind::Other => '\u{E83F}',
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// 0..=100
    pub level: u8,
    pub charging: bool,
    /// 设备休眠或超出范围：level 为上次读取值
    pub asleep: bool,
    /// false：启动以来尚未读到电量（无历史缓存）
    pub known: bool,
}

impl Device {
    /// "96%", "96% · charging", "96% · asleep"
    pub fn status(&self) -> String {
        if !self.known {
            return crate::i18n::t(if self.asleep { "asleep" } else { "Connected" }).to_string();
        }
        let mut s = format!("{}%", self.level);
        if self.charging {
            s.push_str(" · ");
            s.push_str(crate::i18n::t("charging"));
        } else if self.asleep {
            s.push_str(" · ");
            s.push_str(crate::i18n::t("asleep"));
        }
        s
    }
}

static DEVICES: Mutex<Vec<Device>> = Mutex::new(Vec::new());
static GEN: AtomicU64 = AtomicU64::new(0);
static WANTED: AtomicBool = AtomicBool::new(false);
static START: Once = Once::new();

/// Dock 展示电池卡片期间启用后台轮询；首次启用时启动线程。
pub fn want(on: bool) {
    WANTED.store(on, Ordering::Relaxed);
    if on {
        START.call_once(|| {
            let _ = std::thread::Builder::new().name("wireless".into()).spawn(worker);
        });
    }
}

/// 返回上次读取到的设备列表及其变更版本号。
pub fn devices() -> (Vec<Device>, u64) {
    let d = DEVICES.lock().map(|d| d.clone()).unwrap_or_default();
    (d, GEN.load(Ordering::Relaxed))
}

fn on_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.ACLineStatus == 0
}

fn worker() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let mut eweadn = Eweadn::default();
    let mut last_read: Option<Instant> = None;
    let mut slow: Vec<Device> = Vec::new(); // 接收器与蓝牙，每分钟读取一次
    let mut pads: Vec<Device> = Vec::new(); // XInput 开销极低，每个周期都检查以便手柄即插即用
    loop {
        if !WANTED.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        let period = if on_battery() { 120 } else { 60 };
        // 上次处于休眠的鼠标更频繁探测，唤醒后能及时刷新
        let asleep = DEVICES.lock().map(|d| d.iter().any(|x| x.asleep)).unwrap_or(false);
        let due = last_read.map_or(true, |t| t.elapsed() >= Duration::from_secs(if asleep { 20 } else { period }));
        let now_pads = xinput();
        if due || now_pads != pads {
            pads = now_pads;
            if due {
                last_read = Some(Instant::now());
                slow = eweadn.read();
                slow.extend(logitech());
                slow.extend(standard_hid());
                slow.extend(bluetooth());
                // 每个设备仅保留一条记录（防止 XInput/HID 或多源重复）
                let mut seen = std::collections::HashSet::new();
                slow.retain(|d| seen.insert(d.id.clone()));
            }
            let mut found = slow.clone();
            found.extend(pads.iter().cloned());
            found.sort_by(|a, b| (a.kind as u8, &a.name).cmp(&(b.kind as u8, &b.name)));
            if let Ok(mut d) = DEVICES.lock() {
                if *d != found {
                    *d = found;
                    GEN.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
