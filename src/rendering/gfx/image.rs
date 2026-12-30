//! WIC 文件、内存流解码与 PNG 输出。保留调用线程原有的 COM 单元。
use std::path::Path;

use tiny_skia::{IntSize, Pixmap};
use windows::core::PCWSTR;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, IStream, CLSCTX_INPROC_SERVER, STGC_DEFAULT};

use super::surface::dib_bytes;
use crate::platform::wide;

/// A fresh worker thread may have no COM apartment. Balance S_OK and S_FALSE
/// after all WIC interfaces are dropped. An existing STA remains caller-owned.
fn with_wic<T>(f: impl FnOnce(&IWICImagingFactory) -> Option<T>) -> Option<T> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    struct Uninitialize;
    impl Drop for Uninitialize {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() && hr != windows::Win32::Foundation::RPC_E_CHANGED_MODE {
        return None;
    }
    let _guard = if hr.is_ok() { Some(Uninitialize) } else { None };
    let factory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()? };
    f(&factory)
}

/// Decode an image file (PNG etc.) with WIC into premultiplied BGRA, shrunk to fit `max_px` if larger.
pub(crate) fn image_file(path: &str, max_px: u32) -> Option<Pixmap> {
    if path.contains('\0') {
        return None;
    }
    with_wic(|f| unsafe {
        let wp = wide(path);
        let dec = f
            .CreateDecoderFromFilename(PCWSTR(wp.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .ok()?;
        decode(f, &dec, max_px)
    })
}

/// Decode an encoded image held in memory (album art).
pub(crate) fn image_bytes(bytes: &[u8], max_px: u32) -> Option<Pixmap> {
    u32::try_from(bytes.len()).ok()?;
    with_wic(|f| unsafe {
        let st = f.CreateStream().ok()?;
        // SAFETY: 先完成解码并释放引用该切片的流及解码器，再结束 bytes 的借用。
        st.InitializeFromMemory(bytes).ok()?;
        let dec = f.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        decode(f, &dec, max_px)
    })
}

unsafe fn decode(f: &IWICImagingFactory, dec: &IWICBitmapDecoder, max_px: u32) -> Option<Pixmap> {
    {
        let mut frame = dec.GetFrame(0).ok()?;
        if dec.GetContainerFormat().ok() == Some(GUID_ContainerFormatIco) {
            // ICO frames are alternative sizes; other multi-frame images keep their first frame.
            let rank = |edge: u32| (edge < max_px, edge.abs_diff(max_px));
            let mut best = None;
            for i in 0..dec.GetFrameCount().unwrap_or(0) {
                let Ok(candidate) = dec.GetFrame(i) else { continue };
                let (mut w, mut h) = (0, 0);
                if candidate.GetSize(&mut w, &mut h).is_err() || w == 0 || h == 0 {
                    continue;
                }
                let score = rank(w.max(h));
                if best.is_none_or(|old| score < old) {
                    best = Some(score);
                    frame = candidate;
                }
            }
        }
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let s = (max_px as f64 / w.max(h) as f64).min(1.0);
        let (dw, dh) = (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1));
        let len = dib_bytes(dw, dh)?;
        let sc = f.CreateBitmapScaler().ok()?;
        sc.Initialize(&frame, dw, dh, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        let cv = f.CreateFormatConverter().ok()?;
        cv.Initialize(
            &sc,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
        let mut v = Vec::new();
        v.try_reserve_exact(len).ok()?;
        v.resize(len, 0);
        cv.CopyPixels(std::ptr::null(), dw * 4, &mut v).ok()?;
        Pixmap::from_vec(v, IntSize::from_wh(dw, dh)?)
    }
}

#[cfg(test)]
#[test]
fn ico_selects_the_smallest_sufficient_frame_or_the_largest_available() {
    // Each frame has a distinct colour so simply resizing the first frame cannot pass.
    let ico = include_bytes!("../../../tests/fixtures/icon-sizes.ico");
    for (request, size, bgra) in [
        (16, 16, [0, 0, 255, 255]),
        (48, 48, [0, 128, 0, 255]),
        (91, 91, [255, 0, 0, 255]),
        (256, 128, [255, 0, 0, 255]),
    ] {
        let pm = image_bytes(ico, request).unwrap();
        assert_eq!((pm.width(), pm.height()), (size, size));
        assert_eq!(&pm.data()[..4], &bgra);
    }
}

// 在同一目录独占新建临时流。无论哪里失败，只清理这次成功创建的文件。
struct PendingPng {
    path: Option<std::path::PathBuf>,
    stream: Option<IStream>,
}

impl Drop for PendingPng {
    fn drop(&mut self) {
        drop(self.stream.take());
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn new_stream(path: &Path) -> Option<IStream> {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::System::Com::{STGM_FAILIFTHERE, STGM_READWRITE, STGM_SHARE_EXCLUSIVE};
    use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;
    let name = wide(path.to_str()?);
    let mode = STGM_FAILIFTHERE.0 | STGM_READWRITE.0 | STGM_SHARE_EXCLUSIVE.0;
    // SAFETY: 名称以零结尾，fCreate 为真且未设置 STGM_CREATE，已有同名文件不能被截断。
    unsafe { SHCreateStreamOnFileEx(PCWSTR(name.as_ptr()), mode, FILE_ATTRIBUTE_NORMAL.0, true, None).ok() }
}

fn writable_target(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata.is_file() && !metadata.permissions().readonly(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

fn replace_png(target: &Path, encode: impl FnOnce(&IStream) -> windows::core::Result<()>) -> Option<()> {
    if !writable_target(target) {
        return None;
    }
    let id = windows::core::GUID::new().ok()?;
    let path = target.with_file_name(format!(".macdock-{id:?}.tmp"));
    let stream = new_stream(&path)?;
    let mut pending = PendingPng { path: Some(path), stream: Some(stream) };
    let stream = pending.stream.as_ref()?;
    encode(stream).ok()?;
    // SAFETY: 编码器及帧均已提交并释放，当前线程仍独占文件流。
    unsafe { stream.Commit(STGC_DEFAULT) }.ok()?;
    drop(pending.stream.take());
    if !writable_target(target) {
        return None;
    }
    std::fs::rename(pending.path.as_deref()?, target).ok()?;
    pending.path = None;
    Some(())
}

/// 校验像素后将完整 PNG 发布到目标路径，编码或替换失败时保留旧文件。
pub(crate) fn save_png(path: &str, w: u32, h: u32, bgra: &[u8]) -> bool {
    let Some(pixels) = dib_bytes(w, h).and_then(|len| bgra.get(..len)) else { return false };
    let target = Path::new(path);
    if path.contains('\0')
        || path.ends_with(['\\', '/', '.', ' '])
        || target.file_name().and_then(|n| n.to_str()).is_none_or(|n| n.contains(':'))
    {
        return false;
    }
    with_wic(|f| {
        // SAFETY: 同一 COM 单元持有工厂、流和编码器。像素长度与步长在创建流前已校验。
        replace_png(target, |stream| unsafe {
            let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            enc.Initialize(stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or_else(windows::core::Error::empty)?;
            frame.Initialize(None)?;
            frame.SetSize(w, h)?;
            // PNG 编码器可能把 BGR 改成 24 位格式，必须确认仍按四字节 BGRA 写入。
            let mut fmt = GUID_WICPixelFormat32bppBGRA;
            frame.SetPixelFormat(&mut fmt)?;
            if fmt != GUID_WICPixelFormat32bppBGRA {
                return Err(windows::core::Error::empty());
            }
            frame.WritePixels(h, w * 4, pixels)?;
            frame.Commit()?;
            enc.Commit()
        })
    })
    .is_some()
}

#[cfg(test)]
mod png_tests;

#[cfg(test)]
mod tests {
    use super::image_bytes;

    #[test]
    fn image_decode_keeps_the_workers_apartment_balanced() {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
        };
        std::thread::spawn(|| unsafe {
            let icon = include_bytes!("../../../tests/fixtures/icon-sizes.ico");
            assert!(image_bytes(icon, 16).is_some());
            assert!(image_bytes(b"not an image", 16).is_none());

            // A leaked MTA initialization would prevent starting an STA here.
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            assert!(image_bytes(icon, 16).is_some());
            assert_eq!(CoInitializeEx(None, COINIT_MULTITHREADED), windows::Win32::Foundation::RPC_E_CHANGED_MODE);
            CoUninitialize();

            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            assert!(image_bytes(icon, 16).is_some());
            CoUninitialize();
            // The nested call that returned S_FALSE must also have been balanced.
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            CoUninitialize();
        })
        .join()
        .unwrap();
    }

    /// A snapshot written to disk must come back with the same pixels (it used to come back striped).
    #[test]
    fn png_roundtrip() {
        let (w, h) = (37u32, 11u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for (i, p) in px.chunks_mut(4).enumerate() {
            p.copy_from_slice(&[(i * 7) as u8, (i * 3) as u8, (i * 11) as u8, 255]);
        }
        let path = std::env::temp_dir().join(format!("macdock-roundtrip-{}.png", std::process::id()));
        let path = path.to_str().unwrap();
        assert!(super::save_png(path, w, h, &px));
        let back = super::image_file(path, 4096);
        let _ = std::fs::remove_file(path);
        let back = back.expect("decode");
        assert_eq!((back.width(), back.height()), (w, h));
        assert_eq!(back.data(), &px[..]);
    }
}
