//! 物理网卡速率和本地磁盘读数。同类请求在所有卡片和显示器间共享。
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{notify, PAUSED};

// Local counters only. A single in-flight read per metric serves all monitors.
type Counters = HashMap<windows::core::GUID, (u64, u64)>;
fn adapters() -> Option<Counters> {
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2};
    unsafe {
        let mut p = std::ptr::null_mut();
        if GetIfTable2(&mut p).0 != 0 || p.is_null() {
            return None;
        }
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*p).Table).cast::<windows::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2>(),
            (*p).NumEntries as usize,
        );
        let result = rows
            .iter()
            .filter(|r| r.OperStatus.0 == 1 && r.InterfaceAndOperStatusFlags._bitfield & 1 != 0)
            .map(|r| (r.InterfaceGuid, (r.InOctets, r.OutOctets)))
            .collect();
        FreeMibTable(p.cast());
        Some(result)
    }
}

fn speed(prev: &Counters, next: &Counters, dt: f64) -> Option<[u64; 2]> {
    if !(0.25..=20.).contains(&dt) {
        return None;
    }
    let mut delta = [0u64; 2];
    for (id, (rx, tx)) in next {
        if let Some((a, b)) = prev.get(id) {
            delta[0] = delta[0].saturating_add(rx.saturating_sub(*a));
            delta[1] = delta[1].saturating_add(tx.saturating_sub(*b));
        }
    }
    Some(delta.map(|v| (v as f64 / dt).round() as u64))
}

fn drives() -> Vec<(char, u64, u64)> {
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
    let mut list = vec![];
    unsafe {
        let mask = GetLogicalDrives();
        for i in 0..26 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = b'A' + i;
            let path = [letter as u16, 58, 92, 0];
            let root = windows::core::PCWSTR(path.as_ptr());
            if GetDriveTypeW(root) != 3 {
                continue;
            } // local fixed volumes only
            let (mut free, mut total) = (0, 0);
            if GetDiskFreeSpaceExW(root, None, Some(&mut total), Some(&mut free)).is_ok() && total > 0 {
                list.push((letter as char, free, total));
            }
        }
    }
    list
}

#[derive(Default)]
struct Readout {
    last: Option<(Instant, Counters)>,
    rate: Option<[u64; 2]>,
    disks: Vec<(char, u64, u64)>,
    next: [Option<Instant>; 2],
    busy: [bool; 2],
}
pub(in crate::widgets) fn readout(network: bool) -> (Option<[u64; 2]>, Vec<(char, u64, u64)>) {
    static CACHE: OnceLock<Mutex<Readout>> = OnceLock::new();
    let state = CACHE.get_or_init(Default::default);
    let mut m = state.lock().unwrap_or_else(|e| e.into_inner());
    let i = network as usize;
    if !m.busy[i] && m.next[i].is_none_or(|at| Instant::now() >= at) && !PAUSED.load(Ordering::Relaxed) {
        m.busy[i] = true;
        if std::thread::Builder::new()
            .name("widget-counters".into())
            .spawn(move || {
                let counters = network.then(adapters).flatten();
                let disks = (!network).then(drives);
                let now = Instant::now();
                let mut m = state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(list) = disks {
                    m.disks = list;
                }
                if network {
                    m.rate = m
                        .last
                        .as_ref()
                        .zip(counters.as_ref())
                        .and_then(|((at, prev), next)| speed(prev, next, now.duration_since(*at).as_secs_f64()));
                    m.last = counters.map(|v| (now, v));
                }
                m.busy[i] = false;
                m.next[i] = Some(now + Duration::from_secs(if network { 4 } else { 29 }));
                drop(m);
                notify();
            })
            .is_err()
        {
            m.busy[i] = false;
        }
    }
    if network {
        (m.rate, vec![])
    } else {
        (None, m.disks.clone())
    }
}

#[test]
fn adapter_reset_or_new_vpn_cannot_spike_speed() {
    let key = windows::core::GUID::from_u128(1);
    let a = HashMap::from([(key, (900, 100))]);
    let b = HashMap::from([(key, (100, 600)), (windows::core::GUID::from_u128(2), (8000, 8000))]);
    assert_eq!(speed(&a, &b, 5.), Some([0, 100]));
    assert_eq!(speed(&a, &b, 60.), None);
}

#[test]
#[ignore]
fn local_metrics_live() {
    assert!(adapters().is_some());
    assert!(drives().iter().any(|(id, free, total)| *id == 'C' && free <= total));
}
