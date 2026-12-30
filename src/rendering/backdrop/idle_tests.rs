use super::regions::{outside_damage, source_strip, DAMAGE_LIMIT};
use super::*;
use std::sync::mpsc::channel;
use windows::Graphics::RectInt32;
use windows::Win32::Graphics::Direct3D11::D3D11_BOX;

fn rect(x: i32, y: i32, w: i32, h: i32) -> RectInt32 {
    RectInt32 { X: x, Y: y, Width: w, Height: h }
}

fn outside(r: RECT, updates: &[RectInt32]) -> bool {
    outside_damage(
        r,
        1920,
        1080,
        updates.len() as u32,
        |i| Some(updates[i as usize]),
        &mut [D3D11_BOX::default(); DAMAGE_LIMIT],
    )
}

#[test]
fn watch_is_source_relative_after_drag_and_dpi_changes() {
    let area = RECT { left: -1920, top: 980, right: 0, bottom: 1060 };
    let mut w = RECT { left: -2100, top: 30, right: -180, bottom: 1110 };
    let before = source_strip(w, area);
    assert_eq!(before, RECT { left: 180, top: 950, right: 1920, bottom: 1030 });
    let change = rect(800, 900, 15, 50);
    assert!(outside(before, &[change]));
    w.top += 31;
    w.bottom += 31;
    assert!(!outside(source_strip(w, area), &[change]));
    let rail = RECT { left: -1920, top: 100, right: -1845, bottom: 850 };
    let side = source_strip(w, rail);
    assert!(!outside(side, &[rect(254, 39, 2, 1)]));
    assert!(outside(side, &[rect(255, 39, 2, 1)]));
    assert!(!outside(RECT::default(), &[change]));
}

#[test]
fn incomplete_damage_is_always_a_full_frame() {
    let strip = RECT { left: 0, top: 980, right: 1920, bottom: 1060 };
    let above = rect(30, 24, 20, 13);
    assert!(outside(strip, &[above; DAMAGE_LIMIT]));
    assert!(!outside(strip, &[above; DAMAGE_LIMIT + 1]));
    assert!(!outside(strip, &[]));
    for bad in [
        rect(-1, 2, 1, 1),
        rect(1, -1, 1, 1),
        rect(0, 0, 0, 1),
        rect(0, 0, 1, -1),
        rect(1920, 120, 1, 1),
        rect(0, 1079, 9, 3),
        rect(i32::MAX, 0, 1, 2),
        rect(0, 1, 2, i32::MAX),
        rect(0, 0, 1920, 1080),
        rect(130, 979, 5, 2),
        rect(1919, 1059, 1, 1),
    ] {
        assert!(!outside(strip, &[above, bad]));
    }
    assert!(!outside_damage(
        strip,
        1920,
        1080,
        2,
        |i| (i == 0).then_some(above),
        &mut [D3D11_BOX::default(); DAMAGE_LIMIT]
    ));
}

#[test]
fn off_strip_updates_reconstruct_the_same_pixels_when_exposed() {
    let view = RECT { left: 8, top: 18, right: 58, bottom: 28 };
    let mut expected = [0u16; 64 * 32];
    let mut gpu = expected;
    let mut skipped = 0;
    for k in 0..800u32 {
        let damage = [
            rect(((k * 29) % 60) as i32, ((k * 7) % 29) as i32, 4, 3),
            rect(((k * 17) % 63) as i32, ((k * 11) % 31) as i32, 1, 1),
        ];
        for r in damage {
            for y in r.Y..r.Y + r.Height {
                for x in r.X..r.X + r.Width {
                    expected[(y * 64 + x) as usize] = (k + 1) as u16;
                }
            }
        }
        let mut boxes = [D3D11_BOX::default(); DAMAGE_LIMIT];
        if outside_damage(view, 64, 32, 2, |i| Some(damage[i as usize]), &mut boxes) {
            skipped += 1;
            for y in view.top..view.bottom {
                let start = (y * 64 + view.left) as usize;
                assert_eq!(&gpu[start..start + 50], &expected[start..start + 50]);
            }
            for b in &boxes[..2] {
                for y in b.top..b.bottom {
                    for x in b.left..b.right {
                        gpu[(y * 64 + x) as usize] = expected[(y * 64 + x) as usize];
                    }
                }
            }
        } else {
            gpu = expected;
        }
        assert_eq!(gpu, expected);
    }
    assert!(skipped > 200 && skipped < 800);
}

impl Backdrop {
    pub(crate) fn detached_test_feed() -> Self {
        Self {
            _layout: None,
            panel: false,
            notify: 0,
            pending: Arc::default(),
            shared: Arc::default(),
            jobs: None,
            restarts: 0,
            epoch: 0,
            strips: vec![],
            region: RECT::default(),
        }
    }
}

#[test]
fn final_worker_disconnect_repaints_the_wallpaper_once() {
    let (tx, rx) = channel();
    drop(rx);
    let area = RECT { left: 0, top: 0, right: 2, bottom: 2 };
    let mut b = Backdrop::detached_test_feed();
    b.jobs = Some(tx);
    b.restarts = MAX_RESTARTS;
    b.strips.push((area, Arc::new(Pixmap::new(2, 2).unwrap())));
    assert!(b.update(area));
    assert!(b.jobs.is_none());
    assert!(!b.has_pixels());
    assert!(!b.update(area));
}

#[test]
fn exhausted_restart_budget_discards_late_worker_results() {
    let mut b = Backdrop::detached_test_feed();
    let old = b.shared.clone();
    let pending = b.pending.clone();
    b.restarts = MAX_RESTARTS;
    b.replace_worker("device lost");
    assert!(b.jobs.is_none());
    pending.store(true, Ordering::Release);
    let stale = Arc::new(Pixmap::new(2, 2).unwrap());
    *old.out.lock().unwrap() = Some((b.epoch, vec![(RECT::default(), stale)]));
    assert!(!b.take());
    assert!(!b.has_pixels());
    assert!(!b.pending.load(Ordering::Acquire));
}

#[test]
fn hidden_dock_ignores_late_frames_and_empty_region_wakes() {
    let (tx, rx) = channel();
    let mut b = Backdrop::detached_test_feed();
    b.jobs = Some(tx);
    let area = RECT { left: 50, top: 20, right: 56, bottom: 24 };
    for epoch in 0..250 {
        assert!(!b.update(area));
        assert!(matches!(rx.try_recv(),Ok(Job::Update(r,e)) if r==area && epoch==e));
        b.pending.store(true, Ordering::Release);
        b.clear();
        b.clear();
        assert!(matches!(rx.try_recv(), Ok(Job::Clear)));
        assert!(!b.pending.load(Ordering::Acquire));
        assert!(!b.update(b.region()));
        assert!(rx.try_recv().is_err());
        let old = Arc::new(Pixmap::new(6, 4).unwrap());
        *b.shared.out.lock().unwrap() = Some((epoch, vec![(area, old.clone())]));
        assert!(!b.take());
        assert!(!b.has_pixels());
        assert_eq!(Arc::strong_count(&old), 1);
    }
    b.update(area);
    let fresh = Arc::new(Pixmap::new(6, 4).unwrap());
    *b.shared.out.lock().unwrap() = Some((250, vec![(area, fresh.clone())]));
    assert!(b.take() && b.has_pixels());
    assert!(Arc::ptr_eq(&fresh, &b.strips[0].1));
}

#[test]
#[ignore = "exercise Win10 backdrop gate without opening real windows"]
fn win10_backdrop_disabled() {
    assert!(std::env::var_os("MACDOCK_TEST_WIN10").is_some());
    assert!(Backdrop::new(Default::default(), false).is_none());
}
