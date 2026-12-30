//! 概览面板绘制、卡片与桌面标签渲染、缩略图动画以及跨屏拖影。

use super::*;

// The live thumbnail is owned by a click-through overlay. Never hide, resize
// or change the opacity of another process's window, even for a single frame.
thread_local! {
    static OPENING:std::cell::RefCell<Option<Opening>>=const{std::cell::RefCell::new(None)};
}
struct Opening {
    overlay: HWND,
    source: HWND,
    pid: u32,
    thumb: Option<Thumb>,
    from: RECT,
    to: RECT,
    started: Instant,
}
impl Drop for Opening {
    fn drop(&mut self) {
        self.thumb.take();
        unsafe {
            let _ = DestroyWindow(self.overlay);
        }
    }
}
impl Opening {
    fn step(&self) -> bool {
        let p = self.started.elapsed().as_secs_f32() / 0.285;
        let Some(t) = &self.thumb else { return false };
        unsafe {
            if p >= 1.
                || shell::window_pid(self.source) != self.pid
                || IsIconic(self.source).as_bool()
                || !IsWindowVisible(self.source).as_bool()
                || GetForegroundWindow() != self.source
            {
                return false;
            }
            let opacity = (245. * (0.5 + p * 4.).min(1.) * ((1. - p) * 5.).min(1.)) as u8;
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: THUMB_FLAGS,
                rcDestination: opening_rect(self.from, self.to, p),
                opacity,
                fVisible: true.into(),
                ..Default::default()
            };
            t.update(&props)
        }
    }
}
pub fn opening() -> bool {
    OPENING.with(|v| v.try_borrow().is_ok_and(|v| v.is_some()))
}
pub fn opening_frame(cancel: bool) {
    OPENING.with(|cell| {
        let old = cell.borrow_mut().take();
        if let Some(o) = old {
            if !cancel && o.step() {
                *cell.borrow_mut() = Some(o);
            }
        }
    });
}
pub fn expand(source: HWND, pid: u32, from: RECT) {
    if with(|_| ()).is_some() || !crate::flyout::motion() || pid == 0 || shell::window_pid(source) != pid {
        return;
    }
    unsafe {
        let mut target = RECT::default();
        if GetForegroundWindow() != source
            || IsIconic(source).as_bool()
            || GetWindowRect(source, &mut target).is_err()
            || width(target) < 120
            || height(target) < 80
            || width(from) < 1
            || height(from) < 1
        {
            return;
        }
        let (x, y) = (from.left.min(target.left), from.top.min(target.top));
        let (w, h) = (from.right.max(target.right) - x, from.bottom.max(target.bottom) - y);
        if w <= 0 || h <= 0 || w as i64 * h as i64 > 10_000_000 {
            return;
        }
        let local = |r: RECT| rect(r.left - x, r.top - y, width(r), height(r));
        let Ok(overlay) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_TOPMOST,
            w!("STATIC"),
            w!("Dock expansion"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            HWND::default(),
            HMENU::default(),
            GetModuleHandleW(None).unwrap_or_default(),
            None,
        ) else {
            return;
        };
        let mut o = Opening {
            overlay,
            source,
            pid,
            from: local(from),
            to: local(target),
            started: Instant::now(),
            thumb: None,
        };
        let Some(thumb) = Thumb::register(overlay, source) else { return };
        o.thumb = Some(thumb);
        let Some(mut sf) = gfx::Surface::new(w as u32, h as u32) else { return };
        sf.bytes().fill(0);
        if !sf.try_present(overlay, x, y, 255) {
            return;
        }
        drop(sf);
        o.started = Instant::now();
        if !o.step() {
            return;
        }
        let _ = ShowWindow(overlay, SW_SHOWNOACTIVATE);
        if !IsWindowVisible(overlay).as_bool() {
            return;
        }
        OPENING.with(|v| {
            v.replace(Some(o));
        });
    }
}

#[test]
#[ignore]
fn expansion_live() {
    unsafe {
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            w!("STATIC"),
            w!("Expansion test"),
            WS_POPUP,
            80,
            90,
            500,
            340,
            HWND::default(),
            HMENU::default(),
            GetModuleHandleW(None).unwrap(),
            None,
        )
        .unwrap();
        let mut source = gfx::Surface::new(500, 340).unwrap();
        source.pixmap().fill(Color::from_rgba8(45, 220, 10, 255));
        source.present(h, 80, 90);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        DwmFlush().unwrap();
        assert!(IsWindowVisible(h).as_bool());
        assert_eq!(GetForegroundWindow(), h);
        let mut original = RECT::default();
        GetWindowRect(h, &mut original).unwrap();
        let mut visible = 0;
        for _ in 0..3 {
            expand(h, std::process::id(), rect(550, 650, 40, 40));
            let overlay = OPENING.with(|v| v.borrow().as_ref().unwrap().overlay);
            let mut steps = 0;
            while opening() && steps < 500 {
                DwmFlush().unwrap();
                if let Some((x, y)) = OPENING.with(|v| {
                    v.borrow().as_ref().map(|o| {
                        let r = opening_rect(o.from, o.to, o.started.elapsed().as_secs_f32() / 0.285);
                        (80 + (r.left + r.right) / 2, 90 + (r.top + r.bottom) / 2)
                    })
                }) {
                    if y > 470 && y < 610 {
                        use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
                        let dc = GetDC(HWND::default());
                        let c = GetPixel(dc, x, y).0;
                        ReleaseDC(HWND::default(), dc);
                        if (c >> 8) & 255 > 160 && (c & 255) < 85 && ((c >> 16) & 255) < 100 {
                            visible += 1;
                        }
                    }
                }
                opening_frame(false);
                steps += 1;
            }
            assert!(steps > 3 && !IsWindow(overlay).as_bool());
            let mut after = RECT::default();
            GetWindowRect(h, &mut after).unwrap();
            assert_eq!(original, after);
        }
        let _ = DestroyWindow(h);
        println!("visible moving samples: {visible}");
        assert!(visible > 0);
    }
}

// A small independent thumbnail travels beyond the overview's monitor.
// Position changes reuse the same DWM registration and allocate no screen-sized bitmap.
pub(super) struct DragPreview {
    pub(super) hwnd: HWND,
    pub(super) thumb: Option<Thumb>,
    pub(super) size: (i32, i32),
}
impl Drop for DragPreview {
    fn drop(&mut self) {
        self.thumb.take();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
impl DragPreview {
    pub(super) fn new(source: HWND, pid: u32) -> Option<Self> {
        if pid == 0 || shell::window_pid(source) != pid {
            return None;
        }
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_TOPMOST,
                w!("STATIC"),
                w!("Overview drag"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                HWND::default(),
                HMENU::default(),
                GetModuleHandleW(None).ok()?,
                None,
            )
            .ok()?;
            let mut v = Self { hwnd, thumb: None, size: (0, 0) };
            v.thumb = Some(Thumb::register(hwnd, source)?);
            Some(v)
        }
    }
    pub(super) fn follow(&mut self, p: POINT, source: RECT) -> bool {
        let scale = crate::display::at_point(p).scale.clamp(0.75, 4.);
        let r = fit(rect(0, 0, (122. * scale) as i32, (80. * scale) as i32), width(source), height(source));
        let (w, h) = (width(r), height(r));
        let (x, y) = (p.x - w / 2, p.y + (10. * scale) as i32);
        self.place(x, y, w, h)
    }
    pub(super) fn place(&mut self, x: i32, y: i32, w: i32, h: i32) -> bool {
        if self.size != (w, h) {
            let Some(mut surface) = gfx::Surface::new(w as u32, h as u32) else { return false };
            surface.bytes().fill(0);
            if !surface.try_present(self.hwnd, x, y, 255) {
                return false;
            }
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: THUMB_FLAGS,
                rcDestination: rect(0, 0, w, h),
                opacity: 218,
                fVisible: true.into(),
                ..Default::default()
            };
            if !self.thumb.as_ref().is_some_and(|t| t.update(&props)) {
                return false;
            }
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            if !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
                return false;
            }
            self.size = (w, h);
            true
        } else {
            unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE).is_ok() }
        }
    }
}

pub(crate) fn panel(pm: &mut tiny_skia::PixmapMut, r: RECT, radius: f32, c: [u8; 4]) {
    if let Some(path) = gfx::rrect(r.left as f32, r.top as f32, width(r) as f32, height(r) as f32, radius) {
        let mut p = Paint::default();
        p.set_color_rgba8(c[2], c[1], c[0], c[3]);
        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

pub(crate) fn label(pm: &mut tiny_skia::PixmapMut, text: &str, x: i32, y: i32, px: i32, limit: i32) {
    let f = gfx::Font { face: gfx::ui_face(), px, weight: 500 };
    let mut t: String = text.chars().take(80).collect();
    while t.len() > 3 && gfx::smooth_text_width(&t, f) > limit.max(1) as f64 {
        let len = t.chars().count();
        if len < 4 {
            break;
        }
        t = t.chars().take(len * 3 / 4 - 1).collect::<String>() + "…";
    }
    if let Some(img) = gfx::smooth_text(&t, f) {
        gfx::blit_over(pm, &img, x - img.width() as i32 / 2, y - img.height() as i32 / 2);
    }
}

impl View {
    pub(super) fn zoom(&self) -> Option<RECT> {
        if !self.preview {
            return None;
        }
        let r = self.cards.get(self.selected % self.cap)?.end;
        let u = self.scale;
        Some(fit(
            rect(32 * u, 120 * u, (width(self.screen) - 64 * u).max(1), (height(self.screen) - 200 * u).max(1)),
            width(r),
            height(r),
        ))
    }

    pub(super) fn paint(&mut self) {
        let zoom = self.zoom();
        let (w, h, u) = (width(self.screen), height(self.screen), self.scale);
        let mut pm = self.surface.pixmap();
        pm.fill(Color::from_rgba8(51, 35, 25, 255));
        if let Some(img) = &self.wallpaper {
            let transform = Transform::from_scale(w as f32 / img.width() as f32, h as f32 / img.height() as f32);
            pm.draw_pixmap(
                0,
                0,
                img.as_ref(),
                &PixmapPaint { opacity: 0.56, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() },
                transform,
                None,
            );
        }
        panel(&mut pm, rect(0, 0, w, 108 * u), 0.1, [12, 17, 28, 144]);
        for (r, action) in &self.controls {
            let center = (r.left + r.right) / 2;
            let hot = self.drag.is_some_and(|d| d.3 && inside(*r, d.1, d.2));
            if let Action::Space(i) = *action {
                let id = self.ids[i];
                let edge = if hot || self.hover_space == Some(i) {
                    [135, 238, 182, 255]
                } else if id == self.current {
                    [111, 193, 255, 255]
                } else {
                    [255, 255, 255, 85]
                };
                panel(&mut pm, *r, 8. * u as f32, edge);
                panel(&mut pm, rect(r.left + 2 * u, r.top + 2 * u, 128 * u, 68 * u), 6. * u as f32, [28, 37, 55, 255]);
                if let Some(img) = &self.wallpaper {
                    let tr = Transform::from_scale(
                        (124 * u) as f32 / img.width() as f32,
                        (64 * u) as f32 / img.height() as f32,
                    )
                    .post_translate((r.left + 4 * u) as f32, (r.top + 4 * u) as f32);
                    pm.draw_pixmap(0, 0, img.as_ref(), &PixmapPaint::default(), tr, None);
                }
                for (_, dst, _) in self.minis.iter().filter(|m| m.0 == id) {
                    panel(&mut pm, *dst, 2. * u as f32, [196, 213, 241, 190]);
                    panel(&mut pm, rect(dst.left, dst.top, width(*dst), 3 * u), 1., [60, 76, 99, 214]);
                }
                let mut title = self.names.get(&id).cloned().unwrap_or_else(|| format!("桌面 {}", i + 1));
                if let Some((_, buf)) = self.edit.as_ref().filter(|v| v.0 == i) {
                    title = format!("{}│", String::from_utf16_lossy(buf));
                    panel(&mut pm, rect(center - 65 * u, 83 * u, 130 * u, 22 * u), 5., [58, 99, 145, 255]);
                }
                label(&mut pm, &title, center, 94 * u, 12 * u, 126 * u);
            } else {
                let text = match action {
                    Action::New => "+",
                    Action::Keys([0x5b, 0x09]) => crate::i18n::t("Task View"),
                    Action::Scroll(-1) | Action::Page(-1) | Action::Keys([_, _, 0x25]) => "‹",
                    _ => "›",
                };
                panel(&mut pm, *r, 15. * u as f32, if hot { [80, 175, 230, 190] } else { [255, 255, 255, 39] });
                label(
                    &mut pm,
                    text,
                    center,
                    (r.top + r.bottom) / 2,
                    if matches!(action, Action::Keys([0x5b, 0x09])) { 12 * u } else { 23 * u },
                    56 * u,
                );
            }
        }
        let base = self.page * self.cap;
        for (i, c) in self.cards.iter().enumerate() {
            if self.exiting.is_some() || self.moving && c.image.is_some() {
                continue;
            }
            let active = base + i == self.selected;
            if !active && zoom.is_some() {
                continue;
            }
            let r = zoom.unwrap_or(c.end);
            let b = if active { 3 * u } else { u };
            panel(
                &mut pm,
                rect(r.left - b, r.top - b, width(r) + 2 * b, height(r) + 2 * b),
                4. * u as f32,
                if active { [105, 189, 255, 255] } else { [255, 255, 255, 64] },
            );
            panel(&mut pm, r, 3. * u as f32, [28, 34, 49, 255]);
            if let Some(img) = &c.still {
                let tr =
                    Transform::from_scale(width(r) as f32 / img.width() as f32, height(r) as f32 / img.height() as f32)
                        .post_translate(r.left as f32, r.top as f32);
                pm.draw_pixmap(
                    0,
                    0,
                    img.as_ref(),
                    &PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() },
                    tr,
                    None,
                );
            } else if c.image.is_none() {
                label(&mut pm, "暂无预览", (r.left + r.right) / 2, (r.top + r.bottom) / 2, 13 * u, width(r));
            }
            if !active && c.image.is_some() {
                continue;
            }
            let name = &self.windows[base + i].title;
            let x = (r.left + r.right) / 2;
            let limit = width(r).min(360 * u).max(44 * u);
            let tw = (gfx::smooth_text_width(name, gfx::Font { face: gfx::ui_face(), px: 13 * u, weight: 500 }) as i32)
                .min(limit)
                + 24 * u;
            panel(&mut pm, rect(x - tw / 2, r.bottom + 6 * u, tw, 24 * u), 11. * u as f32, [10, 15, 25, 192]);
            label(&mut pm, name, x, r.bottom + 18 * u, 13 * u, limit);
        }
        if self.windows.is_empty() {
            label(&mut pm, "没有打开的窗口", w / 2, h / 2, 18 * u, w);
        }
        let hint = if self.preview {
            "← → 切换窗口     空格或 Esc 收起     Enter 打开".into()
        } else if self.edit.is_some() {
            "输入新名称     Enter 保存     Esc 取消".into()
        } else if self.hover_space.is_some() && self.drag.is_none() {
            "F2 重命名     Ctrl + ← → 排序     Delete 移除非当前桌面".into()
        } else if self.failed {
            "窗口无法移动，请检查权限或桌面状态".to_string()
        } else if self.windows.len() > self.cap {
            format!("{} / {}", self.page + 1, self.windows.len().div_ceil(self.cap))
        } else {
            "拖到上方桌面或 ＋ 移动窗口     右键或空格预览     Enter 打开     Esc 返回".to_string()
        };
        label(&mut pm, &hint, w / 2, h - 30 * u, 13 * u, w);
        self.layer_failed = !self.surface.try_present(self.hwnd, self.screen.left, self.screen.top, 255);
    }

    pub(super) fn draw(&mut self) {
        self.paint();
        if self.layer_failed {
            return;
        }
        if self.moving {
            self.began = Instant::now();
        }
        self.animate();
    }

    pub(super) fn animate(&mut self) {
        self.animate_with(Thumb::update);
    }

    pub(super) fn animate_with(&mut self, mut update: impl FnMut(&Thumb, &DWM_THUMBNAIL_PROPERTIES) -> bool) {
        let leaving = self.exiting.is_some();
        let switching = matches!(self.exiting, Some(Action::Space(_)));
        let duration = if switching {
            0.165
        } else if leaving {
            0.19
        } else {
            0.26
        };
        let progress = if self.moving { (self.began.elapsed().as_secs_f32() / duration).min(1.) } else { 1. };
        let t = crate::gfx::reveal(if leaving { 1. - progress } else { progress });
        let lerp = |a: i32, b: i32| (a as f32 + (b - a) as f32 * t).round() as i32;
        let zoom = self.zoom();
        let mut repaint = false;
        for (i, c) in self.cards.iter_mut().enumerate() {
            let Some(thumb) = &c.image else { continue };
            let visible = zoom.is_none() || i == self.selected % self.cap;
            let (mut a, b) = (c.start, zoom.unwrap_or(c.end));
            if switching {
                if let Some((r, _)) =
                    self.controls.iter().find(|(_, act)| matches!(act,Action::Space(i) if self.ids[*i]==self.current))
                {
                    a = rect(
                        r.left + b.left * width(*r) / width(self.screen),
                        r.top + b.top * height(*r) / height(self.screen),
                        (width(b) * width(*r) / width(self.screen)).max(1),
                        (height(b) * height(*r) / height(self.screen)).max(1),
                    );
                }
            }
            let dst = RECT {
                left: lerp(a.left, b.left),
                top: lerp(a.top, b.top),
                right: lerp(a.right, b.right),
                bottom: lerp(a.bottom, b.bottom),
            };
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: THUMB_FLAGS,
                rcDestination: dst,
                opacity: if switching { (255. * t) as u8 } else { 255 },
                fVisible: visible.into(),
                ..Default::default()
            };
            if !update(thumb, &props) {
                // 仅释放失败的卡片。保留其他实时图，当前帧即走已有标题和“暂无预览”路径。
                c.image = None;
                repaint = true;
            }
        }
        if progress >= 1. && self.moving {
            self.moving = false;
            repaint = true;
        }
        // 补画背景不重置动画时钟，也不递归重复提交已经成功的 DWM 图层。
        if repaint && !leaving {
            self.paint();
        }
    }
}
