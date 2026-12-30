//! 无线设备电量读取实现：XInput、标准 HID、Logitech HID++ 2.0、EWEADN 2.4G 接收器与系统蓝牙。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Devices::Properties::{DEVPROPKEY, DEVPROPTYPE, DEVPROP_TYPE_BYTE, DEVPROP_TYPE_STRING};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use super::{Device, Kind};
use crate::platform::wide;

// ------------------------------------------------------------------ XInput gamepads

/// Connected XInput pads. A pad on its own battery reports a coarse level (empty / low / medium / full); many
/// 2.4 GHz dongles (Jay's 0283:0001 among them) report "wired" instead, so they show as connected, no level.
pub(super) fn xinput() -> Vec<Device> {
    use windows::Win32::UI::Input::XboxController::*;
    let mut out = Vec::new();
    for slot in 0..4u32 {
        let mut st = XINPUT_STATE::default();
        if unsafe { XInputGetState(slot, &mut st) } != 0 {
            continue;
        }
        let mut b = XINPUT_BATTERY_INFORMATION::default();
        let ok = unsafe { XInputGetBatteryInformation(slot, BATTERY_DEVTYPE_GAMEPAD, &mut b) } == 0;
        let on_cells = ok && (b.BatteryType == BATTERY_TYPE_ALKALINE || b.BatteryType == BATTERY_TYPE_NIMH);
        let level = match b.BatteryLevel {
            BATTERY_LEVEL_EMPTY => 5,
            BATTERY_LEVEL_LOW => 30,
            BATTERY_LEVEL_MEDIUM => 65,
            _ => 100,
        };
        let name = if slot == 0 {
            crate::i18n::t("Gamepad").to_string()
        } else {
            format!("{} {}", crate::i18n::t("Gamepad"), slot + 1)
        };
        out.push(Device {
            id: format!("xinput:{slot}"),
            name,
            kind: Kind::Gamepad,
            level: if on_cells { level } else { 0 },
            charging: false,
            asleep: false,
            known: on_cells,
        });
    }
    out
}

// ------------------------------------------------------------------ the HID battery standard

/// The HID collections that describe a battery level the standard way: Generic Device Controls › Battery
/// Strength (06:20), or Battery System › Absolute State Of Charge / Remaining Capacity (85:65, 85:66) with a
/// percentage range. Any brand that follows the spec shows up here; the level is fetched with a GET_REPORT
/// (input, then feature), so nothing is written to the device.
pub(super) fn standard_hid() -> Vec<Device> {
    struct Coll {
        key: String,
        top: (u16, u16),
        path: String,
    }
    let mut colls = Vec::new();
    for path in hid_paths("") {
        let low = path.to_lowercase();
        // Bluetooth HID (classic and LE) is read through Bluetooth; the vendor receivers have their own readers
        if low.contains("{00001124-")
            || low.contains("{00001812-")
            || low.contains(EWEADN_NEEDLE)
            || low.contains("vid_046d")
        {
            continue;
        }
        let Some(h) = Hid::query(&path) else { continue };
        let Some(c) = h.full_caps() else { continue };
        colls.push(Coll { key: vid_pid(&low), top: (c.UsagePage, c.Usage), path });
    }
    let kind_of = |key: &str| -> Kind {
        let tops: Vec<(u16, u16)> = colls.iter().filter(|c| c.key == key).map(|c| c.top).collect();
        if tops.contains(&(1, 4)) || tops.contains(&(1, 5)) {
            Kind::Gamepad
        } else if tops.contains(&(1, 2)) {
            Kind::Mouse
        } else if tops.contains(&(1, 6)) {
            Kind::Keyboard
        } else if tops.iter().any(|t| t.0 == 0x0B || t == &(0x0C, 1)) {
            Kind::Headset
        } else {
            Kind::Other
        }
    };
    let mut out: Vec<Device> = Vec::new();
    for c in &colls {
        // a UPS or the PC's own battery is a power device, not a wireless one
        if c.top.0 == 0x84 || c.top.0 == 0x85 || out.iter().any(|d| d.id == format!("hid:{}", c.key)) {
            continue;
        }
        let Some(h) = Hid::query(&c.path) else { continue };
        if let Some(level) = h.battery_level() {
            out.push(Device {
                id: format!("hid:{}", c.key),
                name: h.product().unwrap_or_else(|| crate::i18n::t("Wireless device").into()),
                kind: kind_of(&c.key),
                level,
                charging: false,
                asleep: false,
                known: true,
            });
        }
    }
    out
}

/// "vid_1234&pid_abcd" out of a lower-case device path, or the path when it has none.
fn vid_pid(low: &str) -> String {
    match low.find("vid_") {
        Some(i) if low.len() >= i + 17 => low[i..i + 17].to_string(),
        _ => low.to_string(),
    }
}

impl Hid {
    /// Opened for queries only (no read/write access): works on mice and keyboards Windows holds open itself.
    fn query(path: &str) -> Option<Hid> {
        let w = wide(path);
        let h = unsafe {
            CreateFileW(
                PCWSTR(w.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                HANDLE::default(),
            )
        }
        .ok()?;
        Some(Hid(h))
    }

    fn full_caps(&self) -> Option<HIDP_CAPS> {
        unsafe {
            let mut pp = PHIDP_PREPARSED_DATA::default();
            if !HidD_GetPreparsedData(self.0, &mut pp).as_bool() {
                return None;
            }
            let mut c = HIDP_CAPS::default();
            let st = HidP_GetCaps(pp, &mut c);
            let _ = HidD_FreePreparsedData(pp);
            (st == HIDP_STATUS_SUCCESS).then_some(c)
        }
    }

    fn product(&self) -> Option<String> {
        let mut b = [0u16; 128];
        if !unsafe { HidD_GetProductString(self.0, b.as_mut_ptr() as *mut _, 256) }.as_bool() {
            return None;
        }
        let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        let s = String::from_utf16_lossy(&b[..n]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    /// The battery percentage, when this collection reports one the standard way.
    fn battery_level(&self) -> Option<u8> {
        unsafe {
            let mut pp = PHIDP_PREPARSED_DATA::default();
            if !HidD_GetPreparsedData(self.0, &mut pp).as_bool() {
                return None;
            }
            let mut c = HIDP_CAPS::default();
            let mut found = None;
            if HidP_GetCaps(pp, &mut c) == HIDP_STATUS_SUCCESS {
                for (kind, n, len) in [
                    (HidP_Input, c.NumberInputValueCaps, c.InputReportByteLength),
                    (HidP_Feature, c.NumberFeatureValueCaps, c.FeatureReportByteLength),
                ] {
                    if n == 0 || len == 0 || found.is_some() {
                        continue;
                    }
                    let mut caps = vec![HIDP_VALUE_CAPS::default(); n as usize];
                    let mut cn = n;
                    if HidP_GetValueCaps(kind, caps.as_mut_ptr(), &mut cn, pp) != HIDP_STATUS_SUCCESS {
                        continue;
                    }
                    for v in &caps[..cn as usize] {
                        let usage =
                            if v.IsRange.as_bool() { v.Anonymous.Range.UsageMin } else { v.Anonymous.NotRange.Usage };
                        let wanted = (v.UsagePage == 0x06 && usage == 0x20)
                            || (v.UsagePage == 0x85 && (usage == 0x65 || usage == 0x66) && v.LogicalMax <= 100);
                        if !wanted {
                            continue;
                        }
                        let mut buf = vec![0u8; len as usize];
                        buf[0] = v.ReportID;
                        let got = if kind == HidP_Input {
                            HidD_GetInputReport(self.0, buf.as_mut_ptr() as *mut _, len as u32).as_bool()
                        } else {
                            HidD_GetFeature(self.0, buf.as_mut_ptr() as *mut _, len as u32).as_bool()
                        };
                        if !got {
                            continue;
                        }
                        let mut val = 0u32;
                        if HidP_GetUsageValue(kind, v.UsagePage, v.LinkCollection, usage, &mut val, pp, &buf)
                            != HIDP_STATUS_SUCCESS
                        {
                            continue;
                        }
                        let (lo, hi) = (v.LogicalMin.max(0) as u32, v.LogicalMax.max(1) as u32);
                        if hi <= lo || val < lo || val > hi {
                            continue;
                        }
                        found = Some((((val - lo) * 100 + (hi - lo) / 2) / (hi - lo)).min(100) as u8);
                        break;
                    }
                }
            }
            let _ = HidD_FreePreparsedData(pp);
            found
        }
    }
}

// ------------------------------------------------------------------ Logitech HID++ 2.0

/// Logitech mice, keyboards and headsets, through a Unifying / Bolt / Lightspeed receiver or plugged straight in,
/// in the HID++ 2.0 protocol as documented by Solaar and libratbag: IRoot (0x0000) finds a feature's index, then
/// Unified Battery (0x1004) or Battery Status (0x1000) gives the level, and Device Type and Name (0x0005) the kind.
pub(super) fn logitech() -> Vec<Device> {
    let paths = hid_paths("vid_046d");
    let mut out = Vec::new();
    // receivers and direct devices each expose a short (7-byte) and a long (20-byte) vendor collection
    let mut by_dev: Vec<(String, Option<String>, Option<String>)> = Vec::new();
    for p in paths {
        let Some(h) = Hid::open(&p) else { continue };
        let Some((page, inp, _)) = h.caps() else { continue };
        if page != 0xFF00 {
            continue;
        }
        let key = p.to_lowercase();
        let key = key.split("&col").next().unwrap_or(&key).split('#').take(3).collect::<Vec<_>>().join("#");
        let i = match by_dev.iter().position(|d| d.0 == key) {
            Some(i) => i,
            None => {
                by_dev.push((key, None, None));
                by_dev.len() - 1
            }
        };
        if inp == 7 {
            by_dev[i].1 = Some(p);
        } else if inp == 20 {
            by_dev[i].2 = Some(p);
        }
    }
    for (key, short, long) in by_dev {
        let (Some(short), Some(long)) = (short, long) else { continue };
        let (Some(s), Some(l)) = (Hid::open(&short), Hid::open(&long)) else { continue };
        let receiver = ["pid_c52b", "pid_c548", "pid_c539", "pid_c53a", "pid_c53f", "pid_c547", "pid_c541", "pid_c545"]
            .iter()
            .any(|r| key.contains(r));
        let slots: Vec<u8> = if receiver { (1..=6).collect() } else { vec![0xFF] };
        for idx in slots {
            if let Some(d) = hidpp_device(&s, &l, idx) {
                out.push(Device { id: format!("logi:{}:{idx}", vid_pid(&key)), ..d });
            }
        }
    }
    out
}

/// One HID++ 2.0 call: feature index, function, params. The answer's params (16 bytes), or None on an error
/// or when the device is off (a receiver answers for a sleeping or missing device with an error at once).
fn hidpp(s: &Hid, l: &Hid, idx: u8, feat: u8, func: u8, params: [u8; 3]) -> Option<[u8; 16]> {
    const SW: u8 = 0x0A;
    let mut req = [0x10, idx, feat, (func << 4) | SW, params[0], params[1], params[2]];
    s.io(&mut req, true, 300)?;
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(600) {
        for (h, len) in [(l, 20usize), (s, 7usize)] {
            let mut buf = [0u8; 20];
            let Some(n) = h.io(&mut buf[..len], false, 60) else { continue };
            if n < 7 || buf[1] != idx {
                continue;
            }
            // HID++ 1.0 error (8F) or 2.0 error (FF) for our request
            if (buf[2] == 0x8F && buf[3] == feat) || (buf[2] == 0xFF && buf[3] == feat && buf[4] == (func << 4) | SW) {
                return None;
            }
            if buf[2] == feat && buf[3] == (func << 4) | SW {
                let mut p = [0u8; 16];
                let m = (n.min(20) - 4).min(16);
                p[..m].copy_from_slice(&buf[4..4 + m]);
                return Some(p);
            }
        }
    }
    None
}

fn hidpp_device(s: &Hid, l: &Hid, idx: u8) -> Option<Device> {
    // IRoot.getFeature(id) -> index (0 = not there)
    let feature = |id: u16| hidpp(s, l, idx, 0, 0, [(id >> 8) as u8, id as u8, 0]).map(|p| p[0]).filter(|&i| i != 0);
    let (level, charging) = if let Some(fi) = feature(0x1004) {
        let p = hidpp(s, l, idx, fi, 1, [0; 3])?; // get_status: soc %, level flags, charging state, external power
        (p[0].min(100), matches!(p[2], 1 | 2 | 3))
    } else if let Some(fi) = feature(0x1000) {
        let p = hidpp(s, l, idx, fi, 0, [0; 3])?; // get_level_status: level %, next level, status
        (p[0].min(100), matches!(p[2], 1..=4))
    } else {
        return None;
    };
    let kind = feature(0x0005).and_then(|fi| hidpp(s, l, idx, fi, 2, [0; 3])).map_or(Kind::Mouse, |p| match p[0] {
        0 | 2 => Kind::Keyboard,
        3..=5 => Kind::Mouse,
        8 => Kind::Headset,
        _ => Kind::Other,
    });
    let name = match kind {
        Kind::Keyboard => "Keyboard",
        Kind::Headset => "Headset",
        Kind::Mouse => "Mouse",
        _ => "Wireless device",
    };
    Some(Device {
        id: String::new(),
        name: crate::i18n::t(name).into(),
        kind,
        level,
        charging,
        asleep: false,
        known: true,
    })
}

// ------------------------------------------------------------------ HID plumbing

/// Paths of the present HID collections whose path contains `needle` (lower case, e.g. "vid_089d&pid_062f").
fn hid_paths(needle: &str) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let guid = HidD_GetHidGuid();
        let Ok(set) =
            SetupDiGetClassDevsW(Some(&guid), PCWSTR::null(), HWND::default(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE)
        else {
            return out;
        };
        for i in 0.. {
            let mut ifd = SP_DEVICE_INTERFACE_DATA {
                cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInterfaces(set, None, &guid, i, &mut ifd).is_err() {
                break;
            }
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &ifd, None, 0, Some(&mut need), None);
            if need < 8 {
                continue;
            }
            let mut buf = vec![0u64; (need as usize).div_ceil(8)];
            let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &ifd, Some(detail), need, None, None).is_err() {
                continue;
            }
            let p = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
            let len = (0..).take_while(|&k| *p.add(k) != 0).count();
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            if path.to_lowercase().contains(needle) {
                out.push(path);
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

struct Hid(HANDLE);

impl Drop for Hid {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Hid {
    fn open(path: &str) -> Option<Hid> {
        let w = wide(path);
        let h = unsafe {
            CreateFileW(
                PCWSTR(w.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                HANDLE::default(),
            )
        }
        .ok()?;
        Some(Hid(h))
    }

    /// (usage page, input report bytes, output report bytes), report id included
    fn caps(&self) -> Option<(u16, u16, u16)> {
        unsafe {
            let mut pp = PHIDP_PREPARSED_DATA::default();
            if !HidD_GetPreparsedData(self.0, &mut pp).as_bool() {
                return None;
            }
            let mut c = HIDP_CAPS::default();
            let st = HidP_GetCaps(pp, &mut c);
            let _ = HidD_FreePreparsedData(pp);
            (st == HIDP_STATUS_SUCCESS).then_some((c.UsagePage, c.InputReportByteLength, c.OutputReportByteLength))
        }
    }

    /// One overlapped read or write, abandoned after `ms`.
    fn io(&self, buf: &mut [u8], write: bool, ms: u32) -> Option<usize> {
        unsafe {
            let ev = CreateEventW(None, true, false, PCWSTR::null()).ok()?;
            let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
            let started = if write {
                WriteFile(self.0, Some(buf), None, Some(&mut ov))
            } else {
                ReadFile(self.0, Some(buf), None, Some(&mut ov))
            };
            let pending = match started {
                Ok(()) => true,
                Err(e) => e.code() == ERROR_IO_PENDING.to_hresult(),
            };
            let mut n = 0u32;
            let done = pending
                && (WaitForSingleObject(ev, ms) == WAIT_OBJECT_0)
                && GetOverlappedResult(self.0, &ov, &mut n, false).is_ok();
            if !done {
                let _ = CancelIoEx(self.0, Some(&ov));
                let _ = GetOverlappedResult(self.0, &ov, &mut n, true);
            }
            let _ = CloseHandle(ev);
            done.then_some(n as usize)
        }
    }
}

// ------------------------------------------------------------------ EWEADN receivers

const EWEADN_NEEDLE: &str = "vid_089d&pid_062f";
const CMD_INFO: u8 = 0x30;
const CMD_ASLEEP: u8 = 0x02;

pub(super) struct Eweadn {
    /// the vendor collection that answered last time
    path: Option<String>,
    last: Option<Device>,
}

impl Default for Eweadn {
    fn default() -> Eweadn {
        Eweadn { path: None, last: load_last() }
    }
}

/// The last level read, kept across restarts: a sleeping mouse still shows where it was.
fn last_path() -> String {
    format!("{}\\MacDock\\batteries.json", std::env::var("LOCALAPPDATA").unwrap_or_default())
}

fn load_last() -> Option<Device> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(last_path()).ok()?).ok()?;
    let id = v["Id"].as_str()?.to_string();
    let level = v["Level"].as_u64().filter(|l| *l <= 100)? as u8;
    let name = eweadn_name(id.strip_prefix("eweadn:")?);
    Some(Device { id, name, kind: Kind::Mouse, level, charging: false, asleep: true, known: true })
}

fn write_atomic_with_stamp(target: &std::path::Path, bytes: &[u8], stamp: u128) -> std::io::Result<()> {
    use std::io::{ErrorKind, Write};
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let pid = std::process::id();
    let mut last_err = None;
    for _ in 0..16 {
        let seq = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = target.with_file_name(format!(".batteries-{pid}-{stamp}-{seq}.tmp"));
        let mut file = match std::fs::OpenOptions::new().create_new(true).write(true).open(&tmp) {
            Ok(f) => f,
            // 强杀残留临时文件叠加 PID 复用时跳过该文件名重试，绝不静默丢弃更新。
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                last_err = Some(e);
                continue;
            }
            Err(e) => return Err(e),
        };
        let res = (|| {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, target)
        })();
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        return res;
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::new(ErrorKind::AlreadyExists, "battery temp file exhausted")))
}

fn write_atomic(target: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    write_atomic_with_stamp(target, bytes, stamp)
}

fn save_last(d: &Device) {
    let v = serde_json::json!({ "Id": d.id, "Name": d.name, "Level": d.level });
    let _ = write_atomic(std::path::Path::new(&last_path()), v.to_string().as_bytes());
}

/// The 33-byte request: report id 0, the command, zeros, and sum(bytes 5..=31) as the last byte.
fn eweadn_request(cmd: u8) -> [u8; 33] {
    let mut f = [0u8; 33];
    f[1] = cmd;
    f[32] = f[5..32].iter().fold(0u8, |a, b| a.wrapping_add(*b));
    f
}

enum Answer {
    Info { id: String, charging: bool, level: u8 },
    Asleep,
}

/// `r` is a report as ReadFile hands it over: report id 0 first.
fn eweadn_parse(r: &[u8]) -> Option<Answer> {
    let r = r.get(1..)?;
    if r.len() < 15 {
        return None;
    }
    if r[0] == CMD_INFO && r[1] == CMD_ASLEEP || r[0] == CMD_ASLEEP {
        return Some(Answer::Asleep);
    }
    if r[0] != CMD_INFO || r[1] != 0 || r[13] > 100 {
        return None;
    }
    let id: String = r[4..8].iter().filter(|b| (32..127).contains(*b)).map(|&b| b as char).collect();
    Some(Answer::Info { id: id.trim().to_string(), charging: r[12] != 0, level: r[13] })
}

fn eweadn_name(id: &str) -> String {
    match id {
        "" => crate::i18n::t("Wireless mouse").into(),
        _ => format!("{} {id}", crate::i18n::t("Mouse")),
    }
}

impl Eweadn {
    fn ask(path: &str) -> Option<Answer> {
        let h = Hid::open(path)?;
        let (page, inp, out) = h.caps()?;
        if page < 0xFF00 || inp != 33 || out != 33 {
            return None;
        }
        for _ in 0..3 {
            let mut req = eweadn_request(CMD_INFO);
            h.io(&mut req, true, 300)?;
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(400) {
                let mut buf = [0u8; 33];
                let Some(n) = h.io(&mut buf, false, 150) else { break };
                match eweadn_parse(&buf[..n]) {
                    Some(Answer::Asleep) => return Some(Answer::Asleep),
                    Some(a) => return Some(a),
                    None => {} // a pushed status report or another answer: keep reading
                }
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        None
    }

    pub(super) fn read(&mut self) -> Vec<Device> {
        let paths = hid_paths(EWEADN_NEEDLE);
        if paths.is_empty() {
            self.path = None;
            self.last = None;
            return Vec::new();
        }
        // the collection that answered before first, then the others
        let mut order: Vec<&String> = paths.iter().filter(|p| Some(*p) == self.path.as_ref()).collect();
        order.extend(paths.iter().filter(|p| Some(*p) != self.path.as_ref()));
        for p in order {
            match Self::ask(p) {
                Some(Answer::Info { id, charging, level }) => {
                    self.path = Some(p.clone());
                    let d = Device {
                        id: format!("eweadn:{id}"),
                        name: eweadn_name(&id),
                        kind: Kind::Mouse,
                        level,
                        charging,
                        asleep: false,
                        known: true,
                    };
                    if self.last.as_ref().map(|l| (&l.id, l.level)) != Some((&d.id, d.level)) {
                        save_last(&d);
                    }
                    self.last = Some(d.clone());
                    return vec![d];
                }
                Some(Answer::Asleep) => {
                    self.path = Some(p.clone());
                    break;
                }
                None => {}
            }
        }
        // asleep or silent: the last level, greyed (or just the mouse, when no level was ever read)
        let d = self.last.clone().unwrap_or_else(|| Device {
            id: "eweadn:".into(),
            name: eweadn_name(""),
            kind: Kind::Mouse,
            level: 0,
            charging: false,
            asleep: true,
            known: false,
        });
        vec![Device { asleep: true, charging: false, ..d }]
    }
}

// ------------------------------------------------------------------ Bluetooth (what Windows already knows)

const DEVPKEY_BLUETOOTH_BATTERY: DEVPROPKEY =
    DEVPROPKEY { fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5), pid: 2 };
const DEVPKEY_BLUETOOTH_ADDRESS: DEVPROPKEY =
    DEVPROPKEY { fmtid: GUID::from_u128(0x2BD67D8B_8BEB_48D5_87E0_6CDA3428040A), pid: 1 };
/// DEVPKEY_Device_FriendlyName
const DEVPKEY_FRIENDLY_NAME: DEVPROPKEY =
    DEVPROPKEY { fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0), pid: 14 };

fn prop(set: HDEVINFO, info: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    unsafe {
        let mut t = DEVPROPTYPE(0);
        let mut need = 0u32;
        let _ = SetupDiGetDevicePropertyW(set, info, key, &mut t, None, Some(&mut need), 0);
        if need == 0 || need > 4096 {
            return None;
        }
        let mut buf = vec![0u8; need as usize];
        SetupDiGetDevicePropertyW(set, info, key, &mut t, Some(&mut buf), None, 0).ok()?;
        Some((t, buf))
    }
}

fn prop_str(set: HDEVINFO, info: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<String> {
    let (t, b) = prop(set, info, key)?;
    if t != DEVPROP_TYPE_STRING {
        return None;
    }
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    Some(String::from_utf16_lossy(&u))
}

fn instance_id(set: HDEVINFO, info: &SP_DEVINFO_DATA) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut need = 0u32;
    unsafe { SetupDiGetDeviceInstanceIdW(set, info, Some(&mut buf), Some(&mut need)) }.ok()?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// "Jabra Elite Hands-Free AG" → "Jabra Elite"
fn clean_bt_name(s: &str) -> String {
    let mut s = s.trim().to_string();
    for suffix in [" Hands-Free AG Audio", " Hands-Free AG", " Hands-Free", " Stereo", " Avrcp Transport", " Headset"] {
        if s.len() > suffix.len() && s.ends_with(suffix) {
            s.truncate(s.len() - suffix.len());
        }
    }
    s
}

fn bt_kind(name: &str) -> Kind {
    let n = name.to_lowercase();
    if ["mouse", "mx master", "mx anywhere", "trackpad"].iter().any(|k| n.contains(k)) {
        Kind::Mouse
    } else if n.contains("keyboard") || n.contains("keys") {
        Kind::Keyboard
    } else if ["controller", "gamepad", "xbox", "dualsense", "dualshock", "joy-con", "8bitdo"]
        .iter()
        .any(|k| n.contains(k))
    {
        Kind::Gamepad
    } else {
        Kind::Headset
    }
}

fn bt_connected(addr: u64) -> Option<(bool, String)> {
    use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
    if let Ok(d) = BluetoothDevice::FromBluetoothAddressAsync(addr).and_then(|op| op.get()) {
        let on = d.ConnectionStatus().is_ok_and(|s| s == BluetoothConnectionStatus::Connected);
        return Some((on, d.Name().map(|n| n.to_string()).unwrap_or_default()));
    }
    if let Ok(d) = BluetoothLEDevice::FromBluetoothAddressAsync(addr).and_then(|op| op.get()) {
        let on = d.ConnectionStatus().is_ok_and(|s| s == BluetoothConnectionStatus::Connected);
        return Some((on, d.Name().map(|n| n.to_string()).unwrap_or_default()));
    }
    None
}

// Both callers run on workers. Share even an empty scan across panel reopens.
#[derive(Default)]
struct BatteryScan(Option<(Instant, Vec<Device>)>);

impl BatteryScan {
    fn read(&mut self, now: Instant, scan: impl FnOnce() -> Vec<Device>) -> Vec<Device> {
        if let Some((at, devices)) = &self.0 {
            if now.saturating_duration_since(*at) < Duration::from_secs(10) {
                return devices.clone();
            }
        }
        let devices = scan();
        self.0 = Some((now, devices.clone()));
        devices
    }
}

#[test]
fn battery_scan_caches_empty_results_until_expiry() {
    let now = Instant::now();
    let mut cache = BatteryScan::default();
    let mut scans = 0;
    for seconds in [0, 0, 2, 4, 6, 8, 10, 12] {
        cache.read(now + Duration::from_secs(seconds), || {
            scans += 1;
            Vec::new()
        });
    }
    assert_eq!(scans, 2);
}

pub(crate) fn bluetooth() -> Vec<Device> {
    static CACHE: Mutex<BatteryScan> = Mutex::new(BatteryScan(None));
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.read(Instant::now(), scan_bluetooth)
}

fn scan_bluetooth() -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(None, PCWSTR::null(), HWND::default(), DIGCF_PRESENT | DIGCF_ALLCLASSES)
        else {
            return out;
        };
        for i in 0.. {
            let mut info =
                SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(set, i, &mut info).is_err() {
                break;
            }
            let Some(iid) = instance_id(set, &info) else { continue };
            let up = iid.to_uppercase();
            if !up.starts_with("BTHENUM\\") && !up.starts_with("BTHLE\\") && !up.starts_with("BTHLEDEVICE\\") {
                continue;
            }
            let Some((t, b)) = prop(set, &info, &DEVPKEY_BLUETOOTH_BATTERY) else { continue };
            if t != DEVPROP_TYPE_BYTE || b.is_empty() || b[0] > 100 {
                continue;
            }
            let Some(addr) =
                prop_str(set, &info, &DEVPKEY_BLUETOOTH_ADDRESS).and_then(|a| u64::from_str_radix(a.trim(), 16).ok())
            else {
                continue;
            };
            let id = format!("bt:{addr:012x}");
            if out.iter().any(|d| d.id == id) {
                continue;
            }
            let Some((connected, bt_name)) = bt_connected(addr) else { continue };
            if !connected {
                continue;
            }
            let name = if bt_name.trim().is_empty() {
                prop_str(set, &info, &DEVPKEY_FRIENDLY_NAME)
                    .map(|n| clean_bt_name(&n))
                    .unwrap_or_else(|| crate::i18n::t("Bluetooth device").into())
            } else {
                bt_name.trim().to_string()
            };
            out.push(Device {
                id,
                kind: bt_kind(&name),
                name,
                level: b[0],
                charging: false,
                asleep: false,
                known: true,
            });
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_answer() {
        let r = eweadn_request(0x30);
        assert_eq!((r[0], r[1], r[32], r.len()), (0, 0x30, 0, 33));
        // Jay's receiver, 2 Dec 2026: M300 at 96%, not charging (report id 0 first, as ReadFile gives it)
        let mut a = vec![0u8];
        a.extend([0x30, 0x00, 0x01, 0x0b, 0x4d, 0x33, 0x30, 0x30, 0x01, 0x12, 0x11, 0xaa, 0x00, 0x60, 0x01]);
        a.resize(33, 0);
        match eweadn_parse(&a) {
            Some(Answer::Info { id, charging, level }) => {
                assert_eq!((id.as_str(), charging, level), ("M300", false, 96))
            }
            _ => panic!("not parsed"),
        }
        let mut asleep = vec![0u8, 0x30, 0x02];
        asleep.resize(33, 0);
        assert!(matches!(eweadn_parse(&asleep), Some(Answer::Asleep)));
        assert_eq!(eweadn_name("M300"), "Mouse M300");
        assert_eq!(clean_bt_name("Jabra Elite Hands-Free AG"), "Jabra Elite");
    }

    #[test]
    fn atomic_battery_cache_write_replaces_cleanly() {
        let dir = std::env::temp_dir().join(format!("macdock-batt-atomic-{}", std::process::id()));
        let target = dir.join("batteries.json");
        write_atomic(&target, br#"{"Level":80}"#).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r#"{"Level":80}"#);
        write_atomic(&target, br#"{"Level":95}"#).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r#"{"Level":95}"#);
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_battery_cache_retries_on_stale_temp_collision() {
        let dir = std::env::temp_dir().join(format!("macdock-batt-collide-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("batteries.json");
        let stamp = 123_456u128;
        let pid = std::process::id();
        // 预先占满前几个可能的临时文件名，模拟强杀残留 + PID 复用。
        for seq in 0..4 {
            std::fs::write(dir.join(format!(".batteries-{pid}-{stamp}-{seq}.tmp")), b"stale").unwrap();
        }
        write_atomic_with_stamp(&target, br#"{"Level":77}"#, stamp).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r#"{"Level":77}"#);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn batteries_live() {
        let mut e = Eweadn::default();
        let mut d = e.read();
        d.extend(logitech());
        d.extend(standard_hid());
        d.extend(bluetooth());
        d.extend(xinput());
        println!("{d:#?}");
    }
}
