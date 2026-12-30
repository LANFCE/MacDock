//! 卡片预览及共享缩略图句柄。投影、分条和单张 DWM 的失败处理都只影响当前卡片。
use super::{height, rect, width, Entry, Id, Rail, ICONS_ONLY};
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;

const PREVIEW_FLAGS: u32 = DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE;
pub(super) fn valid_rect(r: RECT) -> bool {
    r.right > r.left && r.bottom > r.top
}

pub(super) struct Thumb(pub(super) isize);
impl Drop for Thumb {
    fn drop(&mut self) {
        // SAFETY: 登记成功后只有这个对象持有非零缩略图句柄，每个句柄注销一次。
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}
impl Thumb {
    pub(super) fn owned(handle: isize) -> Option<Self> {
        if handle == 0 {
            None
        } else {
            Some(Self(handle))
        }
    }

    pub(super) fn new(host: HWND, e: &Entry) -> Option<Self> {
        if ICONS_ONLY.get() || host == e.id.0 || !valid_rect(e.bounds) || !e.id.valid() {
            return None;
        }
        // SAFETY: 目标是侧栏或切换动画宿主。登记后再次确认来源，失败时由 Drop 立即注销。
        let thumb = Self::owned(unsafe { DwmRegisterThumbnail(host, e.id.0) }.ok()?)?;
        e.id.valid().then_some(thumb)
    }

    pub(super) fn show(&self, r: RECT, opacity: u8) -> bool {
        if !valid_rect(r) {
            return false;
        }
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: PREVIEW_FLAGS,
            rcDestination: r,
            opacity,
            fVisible: true.into(),
            ..Default::default()
        };
        // SAFETY: 该句柄由 self 持有，属性结构在同步调用结束前有效。
        unsafe { DwmUpdateThumbnailProperties(self.0, &props).is_ok() }
    }
}

// Perspective is sampled from compositor-owned pixels. No CPU screenshot,
// extra capture session or full-screen graphics device for this effect.
pub(super) const BANDS: usize = 14;
use windows::core::{Interface, HRESULT, PCSTR};
use windows::Win32::Graphics::DirectComposition::*;
type CreatePreview = unsafe extern "system" fn(
    HWND,
    HWND,
    u32,
    *const DWM_THUMBNAIL_PROPERTIES,
    *mut std::ffi::c_void,
    *mut *mut std::ffi::c_void,
    *mut isize,
) -> HRESULT;

pub(super) struct Scene {
    dev: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    create: CreatePreview,
}
impl Scene {
    pub(super) fn commit(&self) -> windows::core::Result<()> {
        // SAFETY: 设备和所有图层均归此侧栏的 UI 线程所有，提交期间 COM 引用保持有效。
        unsafe { self.dev.Commit() }
    }

    // Optional Windows compositor extension. The ordinary live DWM path remains
    // available without a composition target or this export.
    pub(super) unsafe fn new(host: HWND) -> Option<Self> {
        let lib = GetModuleHandleW(w!("dwmapi.dll")).ok()?;
        let proc = windows::Win32::System::LibraryLoader::GetProcAddress(lib, PCSTR(147usize as *const u8))?;
        let create = std::mem::transmute::<unsafe extern "system" fn() -> isize, CreatePreview>(proc);
        let dev: IDCompositionDesktopDevice = DCompositionCreateDevice2(None).ok()?;
        let target = dev.CreateTargetForHwnd(host, true).ok()?;
        let root: IDCompositionVisual = dev.CreateVisual().ok()?.cast().ok()?;
        target.SetRoot(&root).ok()?;
        dev.Commit().ok()?;
        Some(Self { dev, _target: target, root, create })
    }
    pub(super) unsafe fn attach(&self, host: HWND, e: &Entry) -> Option<Fan> {
        if host == e.id.0 || !valid_rect(e.bounds) || !e.id.valid() {
            return None;
        }
        let mut raw = std::ptr::null_mut();
        let mut handle = 0;
        let (w, h) = (width(e.bounds), height(e.bounds));
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: PREVIEW_FLAGS,
            rcDestination: rect(0, 0, w, h),
            opacity: 255,
            fVisible: true.into(),
            ..Default::default()
        };
        (self.create)(host, e.id.0, 2, &props, self.dev.as_raw(), &mut raw, &mut handle).ok().ok()?;
        // 成功返回后两个输出分别接管。若缺少其中之一，也要释放另一个。
        let thumb = Thumb::owned(handle);
        if raw.is_null() {
            return None;
        }
        let content = IDCompositionVisual::from_raw(raw);
        let thumb = thumb?;
        if !e.id.valid() {
            return None;
        }
        let layer: IDCompositionVisual = self.dev.CreateVisual().ok()?.cast().ok()?;
        layer.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR).ok()?;
        layer.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT).ok()?;
        let clip = self.dev.CreateRectangleClip().ok()?;
        clip.SetLeft2(0.).ok()?;
        clip.SetTop2(0.).ok()?;
        clip.SetRight2(w as f32).ok()?;
        clip.SetBottom2(h as f32).ok()?;
        let r = w.min(h) as f32 * 0.052;
        clip.SetTopLeftRadiusX2(r).ok()?;
        clip.SetTopLeftRadiusY2(r).ok()?;
        clip.SetTopRightRadiusX2(r).ok()?;
        clip.SetTopRightRadiusY2(r).ok()?;
        clip.SetBottomLeftRadiusX2(r).ok()?;
        clip.SetBottomLeftRadiusY2(r).ok()?;
        clip.SetBottomRightRadiusX2(r).ok()?;
        clip.SetBottomRightRadiusY2(r).ok()?;
        let inside: IDCompositionVisual = self.dev.CreateVisual().ok()?.cast().ok()?;
        inside.SetClip(&clip).ok()?;
        inside.AddVisual(&content, true, None).ok()?;
        layer.AddVisual(&inside, true, None).ok()?;
        let matrix = self.dev.CreateMatrixTransform3D().ok()?;
        let group = self.dev.CreateEffectGroup().ok()?;
        group.SetTransform3D(&matrix).ok()?;
        layer.SetEffect(&group).ok()?;
        self.root.AddVisual(&layer, true, None).ok()?;
        Some(Fan {
            parts: vec![thumb],
            source: (w, h),
            last: None,
            retry_after: None,
            plane: Some(Plane { root: self.root.clone(), layer, matrix, group, placed: None }),
        })
    }
}
pub(super) struct Plane {
    root: IDCompositionVisual,
    layer: IDCompositionVisual,
    matrix: IDCompositionMatrixTransform3D,
    group: IDCompositionEffectGroup,
    placed: Option<(RECT, f32, f32, f32)>,
}
impl Drop for Plane {
    fn drop(&mut self) {
        unsafe {
            let _ = self.root.RemoveVisual(&self.layer);
        }
    }
}
impl Plane {
    pub(super) unsafe fn place(
        &mut self,
        r: RECT,
        size: (i32, i32),
        slope: f32,
        depth: f32,
        alpha: f32,
    ) -> windows::core::Result<()> {
        let desired = Some((r, slope, depth, alpha));
        if self.placed == desired {
            return Ok(());
        }
        let last = self.placed.take();
        if last.is_some_and(|p| (p.0, p.1, p.2) == (r, slope, depth)) {
            self.group.SetOpacity2(alpha)?;
            self.placed = desired;
            return Ok(());
        }
        let (w, h) = (size.0 as f32, size.1 as f32);
        let q = 1. / (1. - depth);
        let top = r.top as f32 - slope;
        let far = r.top as f32 + slope + height(r) as f32 * depth * 0.5;
        let m = &self.matrix;
        m.SetMatrixElement2(0, 0, (r.right as f32 * q - r.left as f32) / w)?;
        m.SetMatrixElement2(0, 1, (far * q - top) / w)?;
        m.SetMatrixElement2(0, 3, (q - 1.) / w)?;
        m.SetMatrixElement2(1, 1, height(r) as f32 / h)?;
        m.SetMatrixElement2(3, 0, r.left as f32)?;
        m.SetMatrixElement2(3, 1, top)?;
        self.group.SetOpacity2(alpha)?;
        self.placed = desired;
        Ok(())
    }
}

// 已清除不可复用的预览。把新卡直接插入目标行，避免多张新卡插到旧卡前时
// 被后续交换打乱。登记过程中销毁的来源不占用缓存位置。
pub(super) fn order_previews<'a>(
    sources: &mut Vec<Id>,
    thumbs: &mut Vec<Fan>,
    visible: impl Iterator<Item = &'a Entry>,
    mut register: impl FnMut(&Entry) -> Option<Fan>,
) {
    let mut row = 0;
    for e in visible {
        if let Some(at) = sources.iter().position(|&id| id == e.id) {
            if at < row {
                continue;
            } // 同一窗口只登记一次。
            sources.swap(row, at);
            thumbs.swap(row, at);
        } else {
            let Some(fan) = register(e) else {
                continue;
            };
            sources.insert(row, e.id);
            thumbs.insert(row, fan);
        }
        row += 1;
    }
    // 清理和排序之间来源可能刚被关闭，此时未匹配的旧预览只会留在末尾。
    thumbs.truncate(row);
    sources.truncate(row);
}

pub(super) struct Fan {
    pub(super) plane: Option<Plane>,
    pub(super) parts: Vec<Thumb>,
    pub(super) source: (i32, i32),
    pub(super) last: Option<(RECT, u8, u8)>,
    pub(super) retry_after: Option<Instant>,
}
impl Fan {
    // DWM 暂时不可用时保留该窗口的行号。只在后续事件或动画帧上重试，不另设定时器。
    pub(super) const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(500);
    pub(super) fn deferred(now: Instant) -> Self {
        Self { plane: None, parts: Vec::new(), source: (0, 0), last: None, retry_after: Some(now + Self::RETRY_DELAY) }
    }
    pub(super) fn retry_due(&self, now: Instant) -> bool {
        self.retry_after.is_some_and(|at| now >= at)
    }

    // 透视或分条预览失败时，仅对当前卡片尝试单张 DWM 预览。
    // 先释放旧图层，避免失败时仍有旧像素盖住标题。
    pub(super) fn submit(
        &mut self,
        now: Instant,
        paint: impl Fn(&mut Self) -> bool,
        fallback: impl FnOnce() -> Option<Self>,
    ) -> bool {
        if self.retry_after.is_some() {
            return false;
        }
        if paint(self) {
            return true;
        }
        *self = Self::deferred(now);
        let Some(mut single) = fallback() else {
            return false;
        };
        if !paint(&mut single) {
            return false;
        }
        *self = single;
        true
    }

    pub(super) fn new(host: HWND, e: &Entry, wide: bool) -> Option<Self> {
        let first = Thumb::new(host, e)?;
        let sz = unsafe { DwmQueryThumbnailSourceSize(first.0) }.ok();
        let mut parts = vec![first];
        let source = sz.map_or((0, 0), |s| (s.cx, s.cy));
        // Landscape keeps one continuous live surface. Slicing resamples each strip
        // independently and breaks the baselines of text and thin lines.
        if !wide && source.0 >= 120 && source.1 >= 60 {
            for _ in 1..BANDS {
                if let Some(t) = Thumb::new(host, e) {
                    parts.push(t)
                } else {
                    parts.truncate(1);
                    break;
                }
            }
        }
        Some(Self { parts, source, last: None, plane: None, retry_after: None })
    }
    pub(super) fn show(&mut self, r: RECT, lean: f32, opacity: u8) -> bool {
        if self.parts.is_empty() || !valid_rect(r) {
            return false;
        }
        let key = (r, (lean * 255.).round() as u8, opacity);
        if self.last == Some(key) {
            return true;
        }
        let applied = if self.parts.len() == 1 {
            self.parts[0].show(r, opacity)
        } else {
            self.parts.iter().enumerate().all(|(i, t)| {
                let (src, dst) = band(r, self.source, i, lean);
                if !valid_rect(src) || !valid_rect(dst) {
                    return false;
                }
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: PREVIEW_FLAGS | DWM_TNP_RECTSOURCE,
                    rcDestination: dst,
                    rcSource: src,
                    opacity,
                    fVisible: true.into(),
                    ..Default::default()
                };
                // SAFETY: t 持有当前分条的句柄，两个矩形均有正面积。
                unsafe { DwmUpdateThumbnailProperties(t.0, &props).is_ok() }
            })
        };
        self.last = applied.then_some(key);
        applied
    }
}
pub(super) fn band(r: RECT, size: (i32, i32), i: usize, lean: f32) -> (RECT, RECT) {
    let edge = |j: usize| {
        let f = j as f32 / BANDS as f32;
        let q = f / (1. + (1. - f) * lean * 0.32);
        ((size.0 as f32 * f).round() as i32, r.left + (width(r) as f32 * q).round() as i32)
    };
    let (a, x) = edge(i);
    let (b, y) = edge(i + 1);
    let trim = (height(r) as f32 * 0.105 * lean * (1. - (i as f32 + 0.5) / BANDS as f32)).round() as i32;
    (rect(a, 0, b - a, size.1), rect(x, r.top + trim, y - x, height(r) - 2 * trim))
}

impl Rail {
    pub(super) fn clear_previews(&mut self) {
        // 先移除每张卡片的合成图层、注销 DWM 缩略图，再释放合成目标和宿主。
        self.thumbs.clear();
        self.sources.clear();
        self.scene = None;
    }

    pub(super) fn prepare_previews(&mut self, count: usize, icons_only: bool) -> bool {
        if count != 0 && !icons_only {
            return true;
        }
        // 侧栏在最后一组消失后仍可能展开。不能等到折叠才释放上一帧的预览。
        self.clear_previews();
        if count == 0 {
            self.icons.clear();
        }
        false
    }
}
