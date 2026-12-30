//! GDI 位图、字体选入与分层窗口提交。像素内存和 HDC 由同一个 Surface 持有。
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use tiny_skia::{IntSize, Pixmap, PixmapMut};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

use super::Font;
use crate::platform::wide;

/// 内存 DC 持有可选的文字字体。先恢复原字体，再释放 DC 和自建字体。
struct MemoryDc {
    handle: HDC,
    font: Option<(windows::core::Owned<HFONT>, HGDIOBJ)>,
}

impl MemoryDc {
    fn new() -> Option<Self> {
        // SAFETY: 创建仅由当前线程使用、兼容屏幕的内存 DC。
        let handle = unsafe { CreateCompatibleDC(HDC::default()) };
        if handle.is_invalid() {
            return None;
        }
        Some(Self { handle, font: None })
    }

    fn measure(s: &str, style: Font) -> Option<(Self, Vec<u16>, SIZE)> {
        if style.px == i32::MIN {
            return None;
        }
        let mut dc = Self::new()?;
        let text: Vec<u16> = s.encode_utf16().collect();
        i32::try_from(text.len()).ok()?;
        let mut size = SIZE::default();
        // SAFETY: Owned 只接管本次创建的字体，原字体由 DC 管理。失败退出也会恢复选中状态。
        unsafe {
            let font = windows::core::Owned::new(make_font(style));
            if font.is_invalid() {
                return None;
            }
            let old = SelectObject(dc.handle, *font);
            if old.is_invalid() {
                return None;
            }
            dc.font = Some((font, old));
            if !GetTextExtentPoint32W(dc.handle, &text, &mut size).as_bool() {
                return None;
            }
        }
        Some((dc, text, size))
    }
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: 本线程独占 handle；位图在 Surface::drop 中已恢复。
        unsafe {
            if let Some((_, old)) = &self.font {
                SelectObject(self.handle, *old);
            }
            let _ = DeleteDC(self.handle);
        }
    }
}

pub(super) fn dib_bytes(w: u32, h: u32) -> Option<usize> {
    let len = w.checked_mul(h)?.checked_mul(4)?;
    (len != 0 && len <= i32::MAX as u32).then_some(len as usize)
}

/// A top-down 32 bpp DIB selected into a memory DC.
pub(crate) struct Surface {
    dc: MemoryDc,
    _bmp: windows::core::Owned<HBITMAP>,
    old: HGDIOBJ,
    bits: std::ptr::NonNull<u8>,
    len: usize,
    pub(crate) w: u32,
    pub(crate) h: u32,
}

impl Surface {
    pub(crate) fn new(w: u32, h: u32) -> Option<Surface> {
        Self::with_dc(MemoryDc::new()?, w, h)
    }

    fn with_dc(dc: MemoryDc, w: u32, h: u32) -> Option<Surface> {
        let len = dib_bytes(w, h)?;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: 已检查 32 位 BGRA 全部像素的字节数和有符号宽高。DIB 由本函数独占，
        // 未选入 DC 前先清零，透明文字及局部绘制不会读取未初始化背景。
        unsafe {
            let mut bits: *mut c_void = null_mut();
            let bmp =
                windows::core::Owned::new(CreateDIBSection(dc.handle, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?);
            let bits = std::ptr::NonNull::new(bits.cast::<u8>())?;
            bits.as_ptr().write_bytes(0, len);
            let old = SelectObject(dc.handle, *bmp);
            if old.is_invalid() {
                return None;
            }
            Some(Surface { dc, _bmp: bmp, old, bits, len, w, h })
        }
    }

    pub(crate) fn pixmap(&mut self) -> PixmapMut<'_> {
        let (w, h) = (self.w, self.h);
        PixmapMut::from_bytes(self.bytes(), w, h).unwrap()
    }

    /// Push the pixels to the layered window and move/resize it in the same call.
    pub(crate) fn present(&self, hwnd: HWND, x: i32, y: i32) {
        self.present_alpha(hwnd, x, y, 255);
    }

    /// [`present`](Self::present) with the whole window at `alpha` (fading it costs nothing this way).
    pub(crate) fn present_alpha(&self, hwnd: HWND, x: i32, y: i32, alpha: u8) {
        let _ = self.try_present(hwnd, x, y, alpha);
    }

    pub(crate) fn try_present(&self, hwnd: HWND, x: i32, y: i32, alpha: u8) -> bool {
        unsafe {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            let pos = POINT { x, y };
            let size = SIZE { cx: self.w as i32, cy: self.h as i32 };
            let src = POINT::default();
            UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&pos),
                Some(&size),
                self.dc(),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .is_ok()
        }
    }

    /// Push only part of the surface (`src` origin, `w` x `h`) and put the window at `dst` with that size,
    /// the whole layer faded by `alpha` (0..=255).
    pub(crate) fn present_part_alpha(&self, hwnd: HWND, dst: (i32, i32), src: (i32, i32), w: i32, h: i32, alpha: u8) {
        unsafe {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            let pos = POINT { x: dst.0, y: dst.1 };
            let size = SIZE { cx: w.max(1), cy: h.max(1) };
            let sp = POINT { x: src.0, y: src.1 };
            let _ = UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&pos),
                Some(&size),
                self.dc(),
                Some(&sp),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    // Only dirty coordinates are copied. Unchanged pixels stay in the compositor.
    pub(crate) fn present_dirty(&self, hwnd: HWND, dirty: RECT) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindowIndirect, UPDATELAYEREDWINDOWINFO};
        let size = SIZE { cx: self.w as i32, cy: self.h as i32 };
        let src = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcSrc: self.dc(),
            psize: &size,
            pptSrc: &src,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: &dirty,
            ..Default::default()
        };
        // SAFETY: info 中的指针均借用当前栈帧，调用结束前不移动结构体或释放位图。
        unsafe { UpdateLayeredWindowIndirect(hwnd, &info).as_bool() }
    }

    pub(crate) fn dc(&self) -> HDC {
        self.dc.handle
    }

    pub(crate) fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: 使用分配时验证的固定长度。独占借用期间位图不会释放。
        unsafe { std::slice::from_raw_parts_mut(self.bits.as_ptr(), self.len) }
    }
}

/// Change only a layered window's overall opacity, keeping its pixels (safe from any thread).
pub(crate) fn set_alpha(hwnd: HWND, alpha: u8) {
    unsafe {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            HDC::default(),
            None,
            None,
            HDC::default(),
            None,
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

/// What is on screen at (x, y, w, h) right now (screen px), opaque.
pub(crate) fn capture_screen(x: i32, y: i32, w: u32, h: u32) -> Option<Pixmap> {
    let mut sf = Surface::new(w, h)?;
    unsafe {
        // SAFETY: 本线程在检查拷贝结果前即归还屏幕 DC，目标 DIB 一直存活到 GDI 刷新后。
        let sdc = GetDC(HWND::default());
        if sdc.is_invalid() {
            return None;
        }
        let ok = BitBlt(sf.dc(), 0, 0, w as i32, h as i32, sdc, x, y, SRCCOPY | CAPTUREBLT);
        ReleaseDC(HWND::default(), sdc);
        if !GdiFlush().as_bool() {
            return None;
        }
        ok.ok()?;
    }
    let mut v = sf.bytes().to_vec();
    for p in v.chunks_exact_mut(4) {
        p[3] = 255;
    }
    Pixmap::from_vec(v, IntSize::from_wh(w, h)?)
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: 恢复原位图后，字段析构依次释放内存 DC 和自建位图。
        unsafe {
            SelectObject(self.dc(), self.old);
        }
    }
}

pub(super) fn measure_gdi(s: &str, f: Font) -> (i32, i32) {
    MemoryDc::measure(s, f).map(|(_, _, size)| (size.cx, size.cy)).unwrap_or_default()
}

/// 调用方须排除无法取负的字号，并在选回原字体后释放返回的 HFONT。
pub(super) unsafe fn make_font(f: Font) -> HFONT {
    let face = wide(f.face);
    CreateFontW(
        -f.px,
        0,
        0,
        0,
        f.weight,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        ANTIALIASED_QUALITY.0 as u32,
        (DEFAULT_PITCH.0 as u32) | (FF_DONTCARE.0 as u32),
        PCWSTR(face.as_ptr()),
    )
}

pub(super) fn text_gdi(s: &str, f: Font, rgb: (u8, u8, u8)) -> Option<Pixmap> {
    let (dc, ws, sz) = MemoryDc::measure(s, f)?;
    let (w, h) = (sz.cx.max(1).checked_add(2)? as u32, sz.cy.max(1) as u32);
    let mut image = Surface::with_dc(dc, w, h)?;
    // SAFETY: 与测量共用同一个 DC。写入完成并同步 GDI 后才借用 DIB 字节。
    unsafe {
        let dc = image.dc();
        if SetTextColor(dc, COLORREF(0x00FF_FFFF)).0 == u32::MAX || SetBkMode(dc, TRANSPARENT) == 0 {
            return None;
        }
        let painted = TextOutW(dc, 0, 0, &ws).as_bool();
        if !GdiFlush().as_bool() || !painted {
            return None;
        }
    }
    let src = image.bytes();
    let mut v = vec![0u8; src.len()];
    let (r, g, b) = (rgb.0 as u32, rgb.1 as u32, rgb.2 as u32);
    for (d, s) in v.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let a = s[0].max(s[1]).max(s[2]) as u32;
        d.copy_from_slice(&[(b * a / 255) as u8, (g * a / 255) as u8, (r * a / 255) as u8, a as u8]);
    }
    Pixmap::from_vec(v, IntSize::from_wh(w, h)?)
}
