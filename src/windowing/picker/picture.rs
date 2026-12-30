//! 每格独占一份实时预览或静态回退。登记、检查源窗口和调整 DWM 属性都在 Picker 线程执行。
use super::layout::fit_box;
use super::{hwnd_of, valid_source, Cell, Picker, WM_DOCK_REFRESH};
use crate::gfx;
use tiny_skia::{FillRule, Mask, Pixmap, PixmapPaint, Transform};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DWM_THUMBNAIL_PROPERTIES,
    DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextW, IsIconic, IsWindowVisible, PostMessageW};

const THUMB_FLAGS: u32 = DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY;
const CLOSING_SECS: f32 = 3.0; // a window asked to close stays dimmed this long, then counts as staying

/// 一个登记只有一个所有者。源尺寸无效、单格回退、移除窗口、整个线程退出都会注销它。
pub(super) struct Thumbnail(pub(super) isize);

impl Drop for Thumbnail {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: 成功登记后句柄只存于此对象，不能复制。
            unsafe {
                let _ = DwmUnregisterThumbnail(self.0);
            }
        }
    }
}

pub(super) enum Picture {
    Live(Thumbnail, (i32, i32)),
    Still(Option<Pixmap>),
    Icon,
}

impl Picture {
    pub(super) fn register(host: HWND, source: HWND) -> Option<Self> {
        if host.is_invalid() || source.is_invalid() || host == source {
            return None;
        }
        // SAFETY: 宿主由当前线程持有。查询之前先接管非零句柄，任何后续失败均会注销。
        let thumb = Thumbnail(unsafe { DwmRegisterThumbnail(host, source) }.ok()?);
        if thumb.0 == 0 {
            return None;
        }
        let size = unsafe { DwmQueryThumbnailSourceSize(thumb.0) }.ok()?;
        (size.cx > 0 && size.cy > 0).then_some(Self::Live(thumb, (size.cx, size.cy)))
    }
}

impl Cell {
    /// 未变化的标题保留文本和光栅缓存。按 from_utf16_lossy 的规则比较，包括孤立代理项。
    pub(super) fn refresh_title(&mut self, units: &[u16]) -> bool {
        let decoded = char::decode_utf16(units.iter().copied()).map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER));
        if units.is_empty() || self.title.chars().eq(decoded) {
            return false;
        }
        self.title = String::from_utf16_lossy(units);
        self.text = None;
        true
    }

    pub(super) fn needs_picture(&mut self, iconic: bool) -> bool {
        match (&self.picture, iconic) {
            (Picture::Still(_), true) | (Picture::Live(..), false) => false,
            (Picture::Icon, false) => std::mem::take(&mut self.retry),
            _ => {
                self.retry = true;
                true
            }
        }
    }
}

/// A picture cut to a rounded box of `w` x `h`: covered from the top (a window's title bar shows), shrunk by
/// area averaging so small text stays readable.
pub(super) fn still_for(pic: Pixmap, w: u32, h: u32, r: f32) -> Option<Pixmap> {
    let (w, h) = (w.max(1), h.max(1));
    let (bx, by, bw, bh) = fit_box(0.0, 0.0, w as f32, h as f32, pic.width() as f32, pic.height() as f32);
    let pic = gfx::shrink(pic, bw as u32);
    let fitted = if (pic.width(), pic.height()) == (bw as u32, bh as u32) {
        pic
    } else {
        gfx::resize_area(&pic, bw as u32, bh as u32)?
    };
    let mut pm = Pixmap::new(w, h)?;
    pm.draw_pixmap(bx as i32, by as i32, fitted.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    let mut mask = Mask::new(w, h)?;
    mask.fill_path(&gfx::rrect(bx, by, bw, bh, r)?, FillRule::Winding, true, Transform::identity());
    pm.apply_mask(&mask);
    Some(pm)
}

fn closing_mask(cells: &[Cell]) -> u64 {
    cells.iter().enumerate().fold(
        0u64,
        |mask, (i, c)| {
            if i < 64 && c.closing.is_some() {
                mask | (1u64 << i)
            } else {
                mask
            }
        },
    )
}

impl Picker {
    /// Give cell i its picture: DWM's live one while the window is on screen, else the snapshot the genie saved
    /// when it was minimized (DWM has only the minimized window's title-bar stub to show for it).
    pub(super) fn picture(&mut self, i: usize, iconic: bool) -> bool {
        let c = &mut self.cells[i];
        let h = hwnd_of(c.hwnd);
        let next = if !valid_source(c.hwnd, c.pid) {
            Picture::Icon
        } else if iconic {
            let (_, _, bw, bh) = self.lay.thumb;
            Picture::Still(
                crate::genie::window_picture(h).and_then(|p| still_for(p, bw as u32, bh as u32, 5.0 * self.s)),
            )
        } else {
            Picture::register(self.hwnd, h).unwrap_or(Picture::Icon)
        };
        let next = if !matches!(next, Picture::Icon) && !valid_source(c.hwnd, c.pid) { Picture::Icon } else { next };
        if matches!((&c.picture, &next), (Picture::Icon, Picture::Icon)) {
            return false;
        }
        c.picture = next;
        self.thumbs_at = None;
        true
    }

    /// Tell DWM where the live pictures go and how opaque they are (they are drawn over our own pixels, so they
    /// fade and move with the panel only if told to).
    pub(super) fn sync_thumbs(&mut self, mut update: impl FnMut(isize, &DWM_THUMBNAIL_PROPERTIES) -> bool) {
        let a = self.alpha();
        let at = (a, self.lay, closing_mask(&self.cells));
        if self.thumbs_at == Some(at) {
            return;
        }
        for i in 0..self.cells.len() {
            let Picture::Live(t, size) = &self.cells[i].picture else { continue };
            let (x, y, w, h) = self.thumb_rect(i, *size);
            let dim = if self.cells[i].closing.is_some() { 0.35 } else { 1.0 };
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: THUMB_FLAGS,
                rcDestination: RECT { left: x as i32, top: y as i32, right: (x + w) as i32, bottom: (y + h) as i32 },
                opacity: (a as f32 * dim).round() as u8,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            };
            if update(t.0, &props) {
                self.cells[i].retry = true;
            } else {
                self.cells[i].picture = Picture::Icon;
                self.drawn = false;
            }
        }
        // 只有成功更新的缩略图仍在。恢复实时图时 picture 会使缓存失效。
        self.thumbs_at = Some(at);
    }

    /// Look at the windows again: one that is gone leaves the row (the dock is told, the panel closes up), one
    /// that was minimized or restored changes its picture, a title that changed is drawn again.
    pub(super) fn check_windows(&mut self) {
        let before = self.cells.len();
        let mut changed = false;
        let mut i = 0;
        while i < self.cells.len() {
            let h = hwnd_of(self.cells[i].hwnd);
            if !valid_source(self.cells[i].hwnd, self.cells[i].pid) || !unsafe { IsWindowVisible(h) }.as_bool() {
                self.cells.remove(i);
                continue;
            }
            if self.cells[i].closing.is_some_and(|t| t.elapsed().as_secs_f32() > CLOSING_SECS) {
                self.cells[i].closing = None; // it is staying (asked to save, most likely)
                changed = true;
            }
            let iconic = unsafe { IsIconic(h) }.as_bool();
            if self.cells[i].needs_picture(iconic) {
                changed |= self.picture(i, iconic);
            }
            let mut tb = [0u16; 512];
            let n = unsafe { GetWindowTextW(h, &mut tb) }.max(0) as usize;
            changed |= self.cells[i].refresh_title(&tb[..n]);
            i += 1;
        }
        if self.cells.len() != before {
            unsafe {
                let _ = PostMessageW(hwnd_of(self.dock), WM_DOCK_REFRESH, WPARAM(0), LPARAM(0));
            }
            if self.cells.is_empty() {
                self.finish();
                return;
            }
            self.relayout();
        } else if changed {
            self.thumbs_at = None;
            self.drawn = false;
        }
    }
}

#[cfg(test)]
mod mask_tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn closing_mask_distinguishes_same_count_on_different_cells() {
        let cell = |closing| Cell {
            hwnd: 0,
            pid: 0,
            title: String::new(),
            text: None,
            picture: Picture::Icon,
            retry: false,
            closing,
        };
        let now = Instant::now();
        let a = vec![cell(Some(now)), cell(None)];
        let b = vec![cell(None), cell(Some(now))];
        assert_ne!(closing_mask(&a), closing_mask(&b));
        assert_eq!(closing_mask(&a), 0b01);
        assert_eq!(closing_mask(&b), 0b10);
    }
}
