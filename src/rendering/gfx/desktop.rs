//! 共享桌面快照、代次及过期管理。物理坐标到采样像素的转换与取图算法保持一致。
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::GdiFlush;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowRect, IsWindowVisible};

use crate::platform::window_class::ShellClass;

use super::surface::{dib_bytes, Surface};

// 多个显示器、菜单栏和组件共享一次桌面渲染。请求可重入，尤其是跨进程 PrintWindow。
// 锁内只更新缓存与代次，不能等待 Explorer、解码 WIC 或释放最后一个位图引用。
const DESKTOP_REUSE: Duration = Duration::from_millis(850);
const DESKTOP_RELEASE: Duration = Duration::from_millis(900);

struct DesktopCache<T> {
    generation: u64,
    rendering: bool,
    shot: Option<(Instant, T, RECT)>,
}

impl<T: Clone> DesktopCache<T> {
    const fn new() -> Self {
        Self { generation: 0, rendering: false, shot: None }
    }

    // 新图返回领取清理责任的代次，命中缓存则沿用原有清理任务。
    fn get_or_render(slot: &Mutex<Self>, render: impl FnOnce() -> Option<(T, RECT)>) -> Option<(T, RECT, Option<u64>)> {
        let generation = {
            let mut cache = slot.lock().ok()?;
            if let Some((at, bitmap, rect)) = &cache.shot {
                if at.elapsed() < DESKTOP_REUSE {
                    return Some((bitmap.clone(), *rect, None));
                }
            }
            if cache.rendering {
                // 正在等待 Explorer 的调用不可被本线程重入阻塞，沿用文件或纯色回退。
                return None;
            }
            cache.rendering = true;
            cache.generation
        };
        struct Rendering<'a, T>(&'a Mutex<DesktopCache<T>>);
        impl<T> Drop for Rendering<'_, T> {
            fn drop(&mut self) {
                if let Ok(mut cache) = self.0.lock() {
                    cache.rendering = false;
                }
            }
        }
        let _rendering = Rendering(slot);
        let (bitmap, rect) = render()?;
        let old;
        let id = {
            let mut cache = slot.lock().ok()?;
            if cache.generation != generation {
                // 生成过程中已经收到壁纸变更，旧图不能覆盖新状态。
                return None;
            }
            cache.generation = generation.wrapping_add(1);
            old = cache.shot.replace((Instant::now(), bitmap.clone(), rect));
            cache.generation
        };
        drop(old);
        Some((bitmap, rect, Some(id)))
    }

    fn invalidate(slot: &Mutex<Self>) {
        let old = slot.lock().ok().and_then(|mut cache| {
            cache.generation = cache.generation.wrapping_add(1);
            cache.shot.take()
        });
        drop(old);
    }

    fn expire(slot: &Mutex<Self>, id: u64) {
        let old = slot.lock().ok().and_then(|mut cache| if cache.generation == id { cache.shot.take() } else { None });
        drop(old);
    }
}

static DESKTOP_SHOT: Mutex<DesktopCache<SendBitmap>> = Mutex::new(DesktopCache::new());

#[derive(Clone)]
struct SendBitmap(IWICBitmap);
// SAFETY: 只封装 desktop_bitmap 通过 WIC CreateBitmapFromMemory 创建的自由线程内存位图。
// 发布后只读，不跨线程传递解码器、位图写锁或原始像素指针。
unsafe impl Send for SendBitmap {}

/// Drop the shared render: the desktop is changing (a new wallpaper fades in over about a second).
pub(crate) fn forget_desktop() {
    DesktopCache::invalidate(&DESKTOP_SHOT);
}

// Scheduled checks visit every display in one UI turn. Only retain their
// large WIC bitmap for this burst; leave unrelated wallpaper loads alone.
#[derive(Clone, Copy)]
enum DesktopProbe {
    Inactive,
    Active,
    Created(u64),
}
thread_local! {
    static PROBE_SHOT: std::cell::Cell<DesktopProbe> = const { std::cell::Cell::new(DesktopProbe::Inactive) };
}
pub(crate) fn wallpaper_probe(run: impl FnOnce()) {
    struct Probe;
    impl Drop for Probe {
        fn drop(&mut self) {
            if let DesktopProbe::Created(id) = PROBE_SHOT.replace(DesktopProbe::Inactive) {
                DesktopCache::expire(&DESKTOP_SHOT, id);
            }
        }
    }
    if !matches!(PROBE_SHOT.get(), DesktopProbe::Inactive) {
        return run();
    }
    PROBE_SHOT.set(DesktopProbe::Active);
    let _probe = Probe;
    run();
}

fn retire_desktop(id: u64) {
    if !matches!(PROBE_SHOT.get(), DesktopProbe::Inactive) {
        PROBE_SHOT.set(DesktopProbe::Created(id));
        return;
    }
    let cleanup = std::thread::Builder::new().name("desktop-expiry".into()).spawn(move || {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        std::thread::sleep(DESKTOP_RELEASE);
        // SAFETY: 此线程首次进入 MTA。释放缓存引用后再平衡本次成功的初始化。
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() {
            DesktopCache::expire(&DESKTOP_SHOT, id);
            unsafe { CoUninitialize() };
        }
    });
    if cleanup.is_err() {
        // 线程资源不足时仍可将本次位图交给请求方，无需长期保留共享引用。
        DesktopCache::expire(&DESKTOP_SHOT, id);
    }
}

/// The desktop window (the wallpaper and anything drawn on it) as WIC pixels, and where it sits on screen.
pub(super) fn desktop_shot() -> Option<(IWICBitmapSource, RECT)> {
    let (bmp, rect, created) = DesktopCache::get_or_render(&DESKTOP_SHOT, || {
        let (bitmap, rect) = render_desktop()?;
        Some((SendBitmap(bitmap), rect))
    })?;
    if let Some(id) = created {
        retire_desktop(id);
    }
    Some((bmp.0.cast().ok()?, rect))
}

/// The window the wallpaper is drawn in: Progman, or with an older live-wallpaper layout the bottom-most
/// visible WorkerW (Progman is hidden then).
fn desktop_host() -> Option<(HWND, RECT)> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<HWND>);
        if ShellClass::of(h) == ShellClass::Desktop && IsWindowVisible(h).as_bool() {
            v.push(h);
        }
        true.into()
    }
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        // SAFETY: 枚举回调只在本次调用内同步写入 v，不保留其地址。
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    // top to bottom: the wallpaper is under everything else
    v.into_iter().rev().find_map(|h| {
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r).ok()? };
        let (w, height) = desktop_size(r)?;
        (w > 100 && height > 100).then_some((h, r))
    })
}

// This cache feeds blurred glass only. Keep physical screen coordinates at
// the API boundary, including negative monitor origins.
fn desktop_size(r: RECT) -> Option<(u32, u32)> {
    let w = u32::try_from(r.right.checked_sub(r.left)?).ok()?;
    let h = u32::try_from(r.bottom.checked_sub(r.top)?).ok()?;
    dib_bytes(w, h)?;
    Some((w, h))
}

fn half_wall(at: RECT) -> bool {
    desktop_size(at).is_some_and(|(w, h)| w % 2 == 0 && h % 2 == 0 && w * h > 3_000_000)
}
pub(super) fn wall_crop(r: RECT, at: RECT) -> RECT {
    if !half_wall(at) {
        return r;
    }
    RECT {
        left: r.left.div_euclid(2),
        top: r.top.div_euclid(2),
        right: (r.right + 1).div_euclid(2),
        bottom: (r.bottom + 1).div_euclid(2),
    }
}
#[test]
fn wall_crop_preserves_bounds() {
    let at = RECT { left: -1600, top: 0, right: 1920, bottom: 2560 };
    let crop = wall_crop(RECT { left: 1601, top: 5, right: 3520, bottom: 1079 }, at);
    assert_eq!((crop.left, crop.top, crop.right, crop.bottom), (800, 2, 1760, 540));
    assert!(!half_wall(RECT { right: 1919, ..at }));
}
fn render_desktop() -> Option<(IWICBitmap, RECT)> {
    let (host, r) = desktop_host()?;
    if unsafe { windows::Win32::UI::WindowsAndMessaging::IsHungAppWindow(host) }.as_bool() {
        return None;
    }
    let (w, h) = desktop_size(r)?;
    let surface = Surface::new(w, h)?;
    // SAFETY: PrintWindow 和 GdiFlush 返回前一直持有 DC。失败时不读取像素。
    unsafe {
        let painted = PrintWindow(host, surface.dc(), PRINT_WINDOW_FLAGS(2)).as_bool();
        if !GdiFlush().as_bool() || !painted {
            return None;
        }
    }
    Some((desktop_bitmap(surface, half_wall(r))?, r))
}

fn desktop_bitmap(mut surface: Surface, half: bool) -> Option<IWICBitmap> {
    let (w, h) = (surface.w, surface.h);
    let px = surface.bytes();
    let (w, h) = if half {
        if w % 2 != 0 || h % 2 != 0 {
            return None;
        }
        // 与原路径相同，先读完整的 2×2 像素再原地压缩，避免再分配一份整屏位图。
        let stride = w as usize * 4;
        for y in 0..h as usize / 2 {
            for x in 0..w as usize / 2 {
                let src = 2 * y * stride + 8 * x;
                let dst = y * (stride / 2) + 4 * x;
                for c in 0..3 {
                    let i = src + c;
                    let sum = px[i] as u16 + px[i + 4] as u16 + px[i + stride] as u16 + px[i + stride + 4] as u16;
                    px[dst + c] = ((sum + 2) / 4) as u8;
                }
                px[dst + 3] = 255;
            }
        }
        (w / 2, h / 2)
    } else {
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        (w, h)
    };
    let pixels = px.get(..dib_bytes(w, h)?)?;
    // SAFETY: WIC 创建位图期间 Surface 持有全部有效字节，步长与 BGRA 格式一致。
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        f.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, pixels).ok()
    }
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod desktop_tests;
