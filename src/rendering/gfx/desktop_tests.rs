use super::{desktop_bitmap, desktop_size, half_wall, Surface};
use super::{wallpaper_probe, DesktopCache, DesktopProbe, DESKTOP_REUSE, PROBE_SHOT, RECT};
use std::sync::{mpsc, Arc, Mutex, Weak};
use std::time::{Duration, Instant};

#[test]
fn desktop_dimensions_validate_signed_origins_and_the_bgra_byte_budget() {
    let rect = |left, top, right, bottom| RECT { left, top, right, bottom };
    assert_eq!(desktop_size(rect(-1920, -80, 0, 1000)), Some((1920, 1080)));
    for invalid in [
        rect(1, 2, 1, 3),
        rect(8, 1, 7, 3),
        rect(i32::MIN, 0, i32::MAX, 1),
        rect(0, i32::MIN, 1, i32::MAX),
        rect(0, 0, 65536, 65536),
    ] {
        assert!(desktop_size(invalid).is_none());
        assert!(!half_wall(invalid));
    }
}

#[test]
fn desktop_wic_copies_only_the_checked_extent_and_preserves_downsampling() {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    std::thread::spawn(|| {
        // SAFETY: 新线程独占此 COM 单元，位图和 DC 全部在 CoUninitialize 前释放。
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().unwrap();
        let pixels = [0, 3, 10, 0, 2, 5, 20, 40, 4, 7, 30, 0, 6, 9, 40, 80];
        for half in [false, true] {
            let mut surface = Surface::new(2, 2).unwrap();
            surface.bytes().copy_from_slice(&pixels);
            let bitmap = desktop_bitmap(surface, half).unwrap();
            let expected = if half {
                vec![3, 6, 25, 255]
            } else {
                vec![0, 3, 10, 255, 2, 5, 20, 255, 4, 7, 30, 255, 6, 9, 40, 255]
            };
            let mut actual = vec![0; expected.len()];
            // SAFETY: 为已知大小的合成位图分配完整目标缓冲区。
            unsafe { bitmap.CopyPixels(std::ptr::null(), if half { 4 } else { 8 }, &mut actual) }.unwrap();
            assert_eq!(actual, expected);
        }
        assert!(desktop_bitmap(Surface::new(3, 2).unwrap(), true).is_none());
        unsafe { CoUninitialize() };
    })
    .join()
    .unwrap();
}

#[test]
fn stalled_explorer_neither_owns_cache_lock_nor_publishes_invalidated_pixels() {
    let slot = Arc::new(Mutex::new(DesktopCache::<u32>::new()));
    let (started, ready) = mpsc::channel();
    let (resume, blocked) = mpsc::channel();
    let worker = {
        let slot = slot.clone();
        std::thread::spawn(move || {
            DesktopCache::get_or_render(&slot, || {
                started.send(()).unwrap();
                blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                Some((1, RECT::default()))
            })
        })
    };
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(slot.try_lock().is_ok(), "render kept the cache lock");
    assert!(DesktopCache::get_or_render(&slot, || panic!("duplicate render")).is_none());
    DesktopCache::invalidate(&slot);
    resume.send(()).unwrap();
    assert!(worker.join().unwrap().is_none());
    assert!(slot.lock().unwrap().shot.is_none());
    let new = DesktopCache::get_or_render(&slot, || Some((2, RECT::default()))).unwrap();
    assert_eq!(new.0, 2);
    assert!(new.2.is_some());
}

#[test]
fn failed_or_reentrant_render_does_not_disable_later_requests() {
    let slot = Mutex::new(DesktopCache::<u8>::new());
    assert!(DesktopCache::get_or_render(&slot, || {
        assert!(slot.try_lock().is_ok());
        assert!(DesktopCache::get_or_render(&slot, || panic!("recursive render")).is_none());
        None
    })
    .is_none());
    let (_, _, id) = DesktopCache::get_or_render(&slot, || Some((20, RECT::default()))).unwrap();
    assert!(id.is_some());
    let (pixel, _, id) = DesktopCache::get_or_render(&slot, || panic!("cache miss")).unwrap();
    assert_eq!(pixel, 20);
    assert!(id.is_none(), "a hit must not start another retirement thread");
}

#[test]
fn late_retirement_cannot_evict_a_new_frame() {
    let slot = Mutex::new(DesktopCache::<u8>::new());
    let (_, _, first) = DesktopCache::get_or_render(&slot, || Some((1, RECT::default()))).unwrap();
    slot.lock().unwrap().shot.as_mut().unwrap().0 = Instant::now() - DESKTOP_REUSE;
    let (_, _, second) = DesktopCache::get_or_render(&slot, || Some((2, RECT::default()))).unwrap();
    assert_ne!(first, second);
    DesktopCache::expire(&slot, first.unwrap());
    assert_eq!(slot.lock().unwrap().shot.as_ref().unwrap().1, 2);
    DesktopCache::expire(&slot, second.unwrap());
    assert!(slot.lock().unwrap().shot.is_none());
}

#[test]
fn final_bitmap_release_is_outside_the_lock() {
    struct Check(Weak<Mutex<DesktopCache<Arc<Check>>>>);
    impl Drop for Check {
        fn drop(&mut self) {
            let slot = self.0.upgrade().unwrap();
            assert!(slot.try_lock().is_ok(), "last bitmap release under lock");
        }
    }
    let slot = Arc::new(Mutex::new(DesktopCache::new()));
    let render = || Some((Arc::new(Check(Arc::downgrade(&slot))), RECT::default()));
    drop(DesktopCache::get_or_render(&slot, render).unwrap());
    slot.lock().unwrap().shot.as_mut().unwrap().0 = Instant::now() - DESKTOP_REUSE;
    let (_, _, second) = DesktopCache::get_or_render(&slot, render).unwrap();
    DesktopCache::expire(&slot, second.unwrap());
    drop(DesktopCache::get_or_render(&slot, render).unwrap());
    DesktopCache::invalidate(&slot);
}

#[test]
fn nested_wallpaper_probe_keeps_the_outer_burst_active() {
    assert!(matches!(PROBE_SHOT.get(), DesktopProbe::Inactive));
    wallpaper_probe(|| {
        assert!(matches!(PROBE_SHOT.get(), DesktopProbe::Active));
        wallpaper_probe(|| assert!(matches!(PROBE_SHOT.get(), DesktopProbe::Active)));
        assert!(matches!(PROBE_SHOT.get(), DesktopProbe::Active));
    });
    assert!(matches!(PROBE_SHOT.get(), DesktopProbe::Inactive));
}
