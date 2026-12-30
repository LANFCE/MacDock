//! Arc rendering and teardown only. Timer-free idle intervals also catch
//! stale render events between bursts. The launcher owns all test windows.
use super::*;
use std::io::Write;
use windows::Win32::Foundation::{FILETIME, WAIT_FAILED};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes};

#[repr(C)]
#[derive(Default)]
struct Memory {
    size: u32,
    faults: u32,
    peak_ws: usize,
    ws: usize,
    quota: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
    private: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn K32GetProcessMemoryInfo(process: HANDLE, counters: *mut Memory, bytes: u32) -> i32;
}

fn cpu_ticks() -> u64 {
    let [mut start, mut end, mut sys, mut user] = [FILETIME::default(); 4];
    unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut start, &mut end, &mut sys, &mut user).unwrap();
    }
    let ticks = |value: FILETIME| (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime);
    ticks(sys) + ticks(user)
}

fn report(index: usize, start: Instant, active: Duration, idle: Duration, busy: u64, wakes: u32, timers: u32) {
    let bytes = std::mem::size_of::<Memory>() as u32;
    let mut m = Memory { size: bytes, ..Default::default() };
    let mut handles = 0;
    unsafe {
        let process = GetCurrentProcess();
        assert_ne!(K32GetProcessMemoryInfo(process, &mut m, bytes), 0);
        GetProcessHandleCount(process, &mut handles).unwrap();
    }
    let (gdi, user) = gui_counts();
    println!(
        "HEALTH,{index},{:.3},{:.3},{:.3},{:.3},{:.3},{wakes},{timers},{handles},{gdi},{user},{},{},{}",
        start.elapsed().as_secs_f64(),
        active.as_secs_f64(),
        idle.as_secs_f64(),
        busy as f64 / 10000.,
        cpu_ticks() as f64 / 10000.,
        m.ws,
        m.private,
        m.peak_ws
    );
    std::io::stdout().flush().unwrap();
}

fn idle_until(host: HWND, end: Instant) -> (u32, u32) {
    let mut wakes = 0;
    let mut timers = 0;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        // Wait on the test thread's queue, not a polling timer.
        unsafe {
            let event =
                MsgWaitForMultipleObjectsEx(None, left.as_millis() as u32 + 1, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            assert_ne!(event, WAIT_FAILED);
            if event.0 == 0 {
                wakes += 1;
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.hwnd == host && msg.message == WM_TIMER && msg.wParam.0 == REVEAL {
                    timers += 1;
                }
                DispatchMessageW(&msg);
            }
        }
    }
    (wakes, timers)
}

#[test]
#[ignore = "bounded release-only test on a private desktop"]
fn native_endurance() {
    let blocks = std::env::var("OD_BLOCKS").unwrap().parse::<usize>().unwrap();
    let seconds = std::env::var("OD_PERIOD").unwrap().parse::<u64>().unwrap();
    assert!((5..=60).contains(&seconds) && (1..=28800 / seconds as usize).contains(&blocks));
    let stop = std::path::PathBuf::from(std::env::var_os("OD_STOP").unwrap());
    let (mut rail, clients) = fixture(12);
    assert!(rail.wide());
    let mut done = 0;
    // Warm both backends before measuring the settled resource baseline.
    for flat in [true, false] {
        rail.flat = flat;
        let _ = replay(&mut rail, 120, false, 0);
    }
    let baseline = gui_counts();
    let start = Instant::now();
    println!("HEALTH_HEADER,index,wall_s,active_s,idle_s,idle_cpu_ms,total_cpu_ms,queue_wakes,reveal_timers,handles,gdi,user,working_bytes,private_bytes,peak_working_bytes");
    report(0, start, Duration::ZERO, Duration::ZERO, 0, 0, 0);
    for i in 1..=blocks {
        if stop.exists() {
            break;
        }
        let t = Instant::now();
        rail.scale = [1., 1.25, 1.5, 2.][(i - 1) % 4];
        rail.flat = (i - 1) % 8 >= 4;
        let frames = replay(&mut rail, 120, false, i);
        assert_eq!(frames.len(), 240);
        drop(frames);
        assert!(rail.scene.is_none() && rail.icons.is_empty() && rail.badge_buf.is_none());
        assert!(rail.sources.is_empty() && !rail.open && rail.rows.start.is_none());
        let counts = gui_counts();
        assert!(counts.0 <= baseline.0 + 1 && counts.1 <= baseline.1 + 1);
        let active = t.elapsed();
        let initial = cpu_ticks();
        let idle = Instant::now();
        let (wakes, timers) = idle_until(rail.host, t + Duration::from_secs(seconds));
        report(i, start, active, idle.elapsed(), cpu_ticks() - initial, wakes, timers);
        assert_eq!(timers, 0);
        done += 1;
    }
    finish(rail, clients);
    println!("endurance_done={done} expected={blocks} total_sampled_frames={}", done * 240);
    assert_eq!(done, blocks, "interrupted before the requested sample count");
}
