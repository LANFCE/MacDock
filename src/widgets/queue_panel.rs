//! 音乐小组件右侧展开的 1×1「播放列表」磨砂玻璃卡片：读取完整歌单、支持滚轮滚动与点击切歌、平滑滑出/收回动画。
use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Instant;

use tiny_skia::{FillRule, Pixmap, PixmapPaint, Transform};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::paint::{dot, fill_rr, line, paint, Rgb, WHITE};
use super::widget_data::{self, Media, PlaylistState};
use super::{FROST_RADIUS, GAP, MARGIN, RAISED, RADIUS, TILE};
use crate::gfx::{self, Font, Surface};

const TIMER_ANIM: usize = 1;
const OPEN_MS: f32 = 220.0;
const CLOSE_MS: f32 = 175.0;
const ROW_DIP: f32 = 29.0;

struct QueuePanel {
    hwnd: HWND,
    target_pos: (i32, i32),
    slide_from: i32,
    size: (u32, u32),
    u: f32,
    style: String,
    glass_opacity: u8,
    ice_refract_raw: u32,
    lyric_hi: Rgb,
    glass_bg: Option<Pixmap>,
    surface: Option<Surface>,
    frame: Option<Pixmap>,
    playlist: PlaylistState,
    scroll_px: f32,
    hover: Option<usize>,
    tracking_mouse: bool,
    closing: bool,
    started: Instant,
    progress: f32,
}

thread_local! {
    static PANEL: RefCell<Option<QueuePanel>> = const { RefCell::new(None) };
}

static CLASS: OnceLock<()> = OnceLock::new();

fn ensure_class() {
    CLASS.get_or_init(|| unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            lpszClassName: w!("MacDockQueue"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
}

fn client_pt(lp: LPARAM) -> (f32, f32) {
    let x = (lp.0 & 0xFFFF) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
    (x, y)
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == TIMER_ANIM => {
            tick();
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_WINDOWPOSCHANGING if lp.0 != 0 => {
            let p = &mut *(lp.0 as *mut WINDOWPOS);
            p.hwndInsertAfter = if RAISED.with(|r| r.get()) { HWND_TOPMOST } else { HWND_BOTTOM };
            p.flags &= !SWP_NOZORDER;
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            PANEL.with(|cell| {
                if let Some(p) = cell.borrow_mut().as_mut().filter(|p| !p.closing) {
                    let step = -(delta / 120.0) * (ROW_DIP * p.u * 1.4);
                    let max_s = p.max_scroll();
                    let next = (p.scroll_px + step).clamp(0.0, max_s);
                    if (next - p.scroll_px).abs() > 0.2 {
                        p.scroll_px = next;
                        // 滚动后同步刷新鼠标悬停行
                        let mut pt = POINT::default();
                        if GetCursorPos(&mut pt).is_ok() {
                            p.hover = p.hit_track((pt.x - p.target_pos.0) as f32, (pt.y - p.target_pos.1) as f32);
                        }
                        p.rebuild_and_present();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (mx, my) = client_pt(lp);
            PANEL.with(|cell| {
                if let Some(p) = cell.borrow_mut().as_mut().filter(|p| !p.closing) {
                    if !p.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: h,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        p.tracking_mouse = true;
                    }
                    let nh = p.hit_track(mx, my);
                    if nh != p.hover {
                        p.hover = nh;
                        p.rebuild_and_present();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            PANEL.with(|cell| {
                if let Some(p) = cell.borrow_mut().as_mut().filter(|p| !p.closing) {
                    p.tracking_mouse = false;
                    if p.hover.take().is_some() {
                        p.rebuild_and_present();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            let on_row = PANEL.with(|cell| cell.borrow().as_ref().is_some_and(|p| p.hover.is_some()));
            let cur = LoadCursorW(None, if on_row { IDC_HAND } else { IDC_ARROW }).unwrap_or_default();
            SetCursor(cur);
            return LRESULT(1);
        }
        WM_LBUTTONUP => {
            let (mx, my) = client_pt(lp);
            let clicked = PANEL.with(|cell| {
                let mut guard = cell.borrow_mut();
                let p = guard.as_mut().filter(|p| !p.closing)?;
                let idx = p.hit_track(mx, my)?;
                let track = p.playlist.tracks.get(idx)?.clone();
                p.playlist.current = Some(idx);
                p.rebuild_and_present();
                Some((track.id, idx))
            });
            if let Some((id, idx)) = clicked {
                widget_data::play_playlist_track(id, idx);
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            close_animated();
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

pub(super) fn is_open() -> bool {
    PANEL.with(|cell| cell.borrow().as_ref().is_some_and(|p| !p.closing))
}

pub(super) fn close_now() {
    let old = PANEL.with(|cell| cell.borrow_mut().take());
    if let Some(p) = old {
        unsafe {
            let _ = KillTimer(p.hwnd, TIMER_ANIM);
            let _ = DestroyWindow(p.hwnd);
        }
    }
}

pub(super) fn close_animated() {
    PANEL.with(|cell| {
        if let Some(p) = cell.borrow_mut().as_mut() {
            if !p.closing {
                p.closing = true;
                p.started = Instant::now();
                unsafe {
                    SetTimer(p.hwnd, TIMER_ANIM, 16, None);
                }
            }
        }
    });
}

pub(super) fn refresh_if_open(media: Option<&Media>, lyric_hi: Rgb, style: &str, glass_opacity: u8) {
    PANEL.with(|cell| {
        if let Some(p) = cell.borrow_mut().as_mut().filter(|p| !p.closing) {
            let next = widget_data::full_playlist(media);
            let cur_ir = super::ice_refract_raw();
            let glass_dirty = p.style != style
                || p.glass_opacity != glass_opacity
                || (style == "ice" && p.ice_refract_raw != cur_ir);
            if glass_dirty {
                p.style = style.to_string();
                p.glass_opacity = glass_opacity;
                p.ice_refract_raw = cur_ir;
                p.glass_bg = build_glass(p.target_pos, p.size, p.u, &p.style, p.glass_opacity);
            }
            if glass_dirty || next != p.playlist || lyric_hi != p.lyric_hi {
                let song_changed = next.current != p.playlist.current;
                p.playlist = next;
                p.lyric_hi = lyric_hi;
                p.scroll_px = p.scroll_px.clamp(0.0, p.max_scroll());
                if song_changed {
                    p.ensure_current_visible();
                }
                p.rebuild_and_present();
            }
        }
    });
}

pub(super) fn toggle(anchor_card: RECT, u: f32, style: &str, glass_opacity: u8, lyric_hi: Rgb, media: Option<&Media>) {
    if is_open() {
        close_animated();
        return;
    }
    close_now();
    ensure_class();

    let m = (MARGIN * u).round() as i32;
    let card_px = (TILE * u).round() as i32;
    let win_w = (card_px + 2 * m) as u32;
    let win_h = (card_px + 2 * m) as u32;
    let gap = (GAP * u).round() as i32;

    let work = crate::display::work_at(POINT { x: anchor_card.left + 10, y: anchor_card.top + 10 }).0;
    let right_x = anchor_card.right + gap;
    let (card_x, slide_from) = if right_x + card_px <= work.right {
        (right_x, -(26.0 * u).round() as i32)
    } else {
        ((anchor_card.left - gap - card_px).max(work.left), (26.0 * u).round() as i32)
    };
    let card_y = anchor_card.top.clamp(work.top, (work.bottom - card_px).max(work.top));
    let target_pos = (card_x - m, card_y - m);

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("MacDockQueue"),
            w!("Playlist"),
            WS_POPUP,
            target_pos.0 + slide_from,
            target_pos.1,
            win_w as i32,
            win_h as i32,
            HWND::default(),
            HMENU::default(),
            GetModuleHandleW(None).unwrap_or_default(),
            None,
        )
    }) else {
        return;
    };

    let playlist = widget_data::full_playlist(media);
    let glass_bg = build_glass(target_pos, (win_w, win_h), u, style, glass_opacity);
    let mut panel = QueuePanel {
        hwnd,
        target_pos,
        slide_from,
        size: (win_w, win_h),
        u,
        style: style.to_string(),
        glass_opacity,
        ice_refract_raw: super::ice_refract_raw(),
        lyric_hi,
        glass_bg,
        surface: Surface::new(win_w, win_h),
        frame: None,
        playlist,
        scroll_px: 0.0,
        hover: None,
        tracking_mouse: false,
        closing: false,
        started: Instant::now(),
        progress: 0.0,
    };
    if let Some(cur) = panel.playlist.current {
        panel.scroll_px = (cur as f32 * ROW_DIP * u).clamp(0.0, panel.max_scroll());
    }
    panel.rebuild_and_present();
    unsafe {
        let after = if RAISED.with(|r| r.get()) { HWND_TOPMOST } else { HWND_BOTTOM };
        let _ = SetWindowPos(hwnd, after, target_pos.0 + slide_from, target_pos.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_ANIM, 16, None);
    }
    PANEL.with(|cell| *cell.borrow_mut() = Some(panel));
}

fn tick() {
    let mut destroy = false;
    PANEL.with(|cell| {
        if let Some(p) = cell.borrow_mut().as_mut() {
            let elapsed = p.started.elapsed().as_secs_f32() * 1000.0;
            if p.closing {
                let t = (elapsed / CLOSE_MS).clamp(0.0, 1.0);
                p.progress = 1.0 - t * t * t;
                p.present_current();
                if t >= 1.0 {
                    destroy = true;
                }
            } else {
                let t = (elapsed / OPEN_MS).clamp(0.0, 1.0);
                let inv = 1.0 - t;
                p.progress = 1.0 - inv * inv * inv;
                p.present_current();
                if t >= 1.0 {
                    unsafe {
                        let _ = KillTimer(p.hwnd, TIMER_ANIM);
                    }
                }
            }
        }
    });
    if destroy {
        close_now();
    }
}

impl QueuePanel {
    fn viewport(&self) -> (f32, f32, f32, f32) {
        let u = self.u;
        let x = MARGIN * u;
        let y = MARGIN * u;
        let w = TILE * u;
        let h = TILE * u;
        let pad = 12.0 * u;
        let top = y + pad + 24.0 * u;
        let bot = y + h - pad;
        (x + pad, top, (w - 2.0 * pad).max(40.0 * u), (bot - top).max(24.0 * u))
    }

    fn max_scroll(&self) -> f32 {
        let (_, _, _, vh) = self.viewport();
        let total = self.playlist.tracks.len() as f32 * ROW_DIP * self.u;
        (total - vh).max(0.0)
    }

    fn ensure_current_visible(&mut self) {
        let Some(cur) = self.playlist.current else { return };
        let (_, _, _, vh) = self.viewport();
        let rh = ROW_DIP * self.u;
        let top = cur as f32 * rh;
        let bot = top + rh;
        if top < self.scroll_px {
            self.scroll_px = top.clamp(0.0, self.max_scroll());
        } else if bot > self.scroll_px + vh {
            self.scroll_px = (bot - vh).clamp(0.0, self.max_scroll());
        }
    }

    fn hit_track(&self, mx: f32, my: f32) -> Option<usize> {
        let (vx, vy, vw, vh) = self.viewport();
        if mx < vx || mx > vx + vw || my < vy || my > vy + vh {
            return None;
        }
        let rh = ROW_DIP * self.u;
        let idx = ((my - vy + self.scroll_px) / rh).floor() as isize;
        if idx >= 0 && (idx as usize) < self.playlist.tracks.len() {
            Some(idx as usize)
        } else {
            None
        }
    }

    fn rebuild_and_present(&mut self) {
        self.frame = self.render_frame();
        self.present_current();
    }

    fn present_current(&mut self) {
        let (Some(sf), Some(frame)) = (self.surface.as_mut(), self.frame.as_ref()) else { return };
        if sf.bytes().len() != frame.data().len() {
            return;
        }
        sf.bytes().copy_from_slice(frame.data());
        let alpha = (self.progress.clamp(0.0, 1.0) * 255.0).round() as u8;
        let dx = ((1.0 - self.progress.clamp(0.0, 1.0)) * self.slide_from as f32).round() as i32;
        let _ = sf.try_present(self.hwnd, self.target_pos.0 + dx, self.target_pos.1, alpha);
    }

    fn render_frame(&self) -> Option<Pixmap> {
        let mut pm = match self.glass_bg.as_ref() {
            Some(bg) => bg.clone(),
            None => Pixmap::new(self.size.0, self.size.1)?,
        };
        let u = self.u;
        let x = MARGIN * u;
        let y = MARGIN * u;
        let w = TILE * u;
        let pad = 12.0 * u;
        let zh = crate::i18n::lang() == crate::i18n::Lang::ZhCn;

        let ice = self.style == "ice";
        // 标题栏：「播放列表」 + 右侧进度计数（如 1/84）
        let header = if zh { "播放列表" } else { "Playlist" };
        dot(&mut pm, x + pad + 3.5 * u, y + pad + 7.5 * u, 3.0 * u, self.lyric_hi, 0xEC);
        let count_str = if self.playlist.tracks.is_empty() {
            String::new()
        } else if let Some(cur) = self.playlist.current {
            format!("{}/{}", cur + 1, self.playlist.tracks.len())
        } else {
            format!("{}", self.playlist.tracks.len())
        };
        let count_w = if count_str.is_empty() {
            0.0
        } else {
            let font = Font { face: gfx::ui_face(), px: (9.5 * u).round().max(1.0) as i32, weight: 500 };
            let cw = gfx::widget_width(&count_str, font);
            draw_text(&mut pm, u, &count_str, 9.5, 500, WHITE, if ice { 0xB8 } else { 0x7A }, x + w - pad - cw, y + pad + 1.5 * u, cw + 4.0 * u, ice);
            cw + 6.0 * u
        };
        draw_text(
            &mut pm,
            u,
            header,
            11.5,
            700,
            WHITE,
            0xF6,
            x + pad + 11.0 * u,
            y + pad,
            w - 2.0 * pad - 12.0 * u - count_w,
            ice,
        );
        let div_y = y + pad + 20.0 * u;
        line(&mut pm, x + pad, div_y, x + w - pad, div_y, (0.9 * u).max(1.0), WHITE, if ice { 0x38 } else { 0x20 });

        // 可滚动列表视口（离屏裁剪绘制，杜绝文字溢出圆角外框）
        let (vx, vy, vw, vh) = self.viewport();
        let vp_w = vw.round().max(1.0) as u32;
        let vp_h = vh.round().max(1.0) as u32;
        let mut vp = Pixmap::new(vp_w, vp_h)?;

        if self.playlist.tracks.is_empty() {
            let msg = if zh { "暂无播放列表" } else { "Playlist empty" };
            draw_text(&mut vp, u, msg, 11.0, 400, WHITE, 0x8A, 2.0 * u, vh * 0.36, vw - 4.0 * u, ice);
        } else {
            let rh = ROW_DIP * u;
            let max_s = self.max_scroll();
            let has_sb = max_s > 0.5;
            let sb_reserve = if has_sb { 6.0 * u } else { 0.0 };
            let content_w = (vw - sb_reserve).max(40.0 * u);
            let first = (self.scroll_px / rh).floor().max(0.0) as usize;
            let last = (((self.scroll_px + vh) / rh).ceil() as usize + 1).min(self.playlist.tracks.len());

            for idx in first..last {
                let track = &self.playlist.tracks[idx];
                let ry = idx as f32 * rh - self.scroll_px;
                let is_cur = self.playlist.current == Some(idx);
                let is_hov = self.hover == Some(idx);

                if is_cur {
                    fill_rr(&mut vp, 0.0, ry + 1.0 * u, content_w, rh - 2.0 * u, 6.0 * u, self.lyric_hi, if ice { 0x34 } else { 0x26 });
                    fill_rr(&mut vp, 2.0 * u, ry + 6.0 * u, 2.4 * u, rh - 12.0 * u, 1.2 * u, self.lyric_hi, 0xF4);
                } else if is_hov {
                    fill_rr(&mut vp, 0.0, ry + 1.0 * u, content_w, rh - 2.0 * u, 6.0 * u, WHITE, 0x22);
                } else if idx > 0 {
                    line(&mut vp, 2.0 * u, ry, content_w - 2.0 * u, ry, (0.7 * u).max(1.0), WHITE, if ice { 0x22 } else { 0x12 });
                }

                let num = format!("{}", idx + 1);
                let num_x = if is_cur { 7.5 * u } else { 4.0 * u };
                let num_w = if idx >= 9 { 16.0 * u } else { 12.0 * u };
                let (num_c, num_a) = if is_cur { (self.lyric_hi, 0xFF) } else { (WHITE, if ice { 0xA8 } else { 0x6A }) };
                draw_text(&mut vp, u, &num, 9.2, 600, num_c, num_a, num_x, ry + 3.0 * u, num_w, ice);

                let tx = num_x + num_w + 2.0 * u;
                let tw = (content_w - tx - 4.0 * u).max(24.0 * u);
                let (tc, twgt, ta) = if is_cur { (self.lyric_hi, 700, 0xFF) } else { (WHITE, 600, 0xF8) };
                draw_text(&mut vp, u, &track.title, 10.6, twgt, tc, ta, tx, ry + 1.2 * u, tw, ice);
                if !track.artist.is_empty() {
                    let aa = if is_cur { 0xD8 } else if ice { 0xB8 } else { 0x82 };
                    draw_text(&mut vp, u, &track.artist, 9.0, 400, WHITE, aa, tx, ry + 14.0 * u, tw, ice);
                }
            }

            // 右侧细圆角滚动条指示器
            if has_sb {
                let total = self.playlist.tracks.len() as f32 * rh;
                let thumb_h = ((vh / total) * vh).clamp(16.0 * u, vh * 0.65);
                let frac = (self.scroll_px / max_s).clamp(0.0, 1.0);
                let thumb_y = frac * (vh - thumb_h);
                let sb_w = 2.6 * u;
                fill_rr(&mut vp, vw - sb_w, thumb_y, sb_w, thumb_h, sb_w / 2.0, WHITE, 0x48);
            }
        }

        pm.draw_pixmap(
            vx.round() as i32,
            vy.round() as i32,
            vp.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        Some(pm)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text(pm: &mut Pixmap, u: f32, s: &str, dip: f32, weight: i32, c: Rgb, a: u8, x: f32, y: f32, max_w: f32, shadow: bool) {
    let font = Font { face: gfx::ui_face(), px: (dip * u).round().max(1.0) as i32, weight };
    let fitted = if gfx::widget_width(s, font) <= max_w {
        s.to_string()
    } else {
        let chars: Vec<char> = s.chars().collect();
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let t: String = chars[..mid].iter().collect::<String>() + "…";
            if gfx::widget_width(&t, font) <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        chars[..lo].iter().collect::<String>().trim_end().to_string() + "…"
    };
    if let Some(t) = gfx::widget_text(&fitted, font, c) {
        if shadow {
            if let Some(sh) = gfx::widget_text(&fitted, font, (0, 0, 0)) {
                let sp = PixmapPaint { opacity: (a as f32 / 255.0) * 0.45, ..Default::default() };
                pm.draw_pixmap(
                    x.round() as i32,
                    y.round() as i32 + u.round().max(1.0) as i32,
                    sh.as_ref(),
                    &sp,
                    Transform::identity(),
                    None,
                );
            }
        }
        let p = PixmapPaint { opacity: a as f32 / 255.0, ..Default::default() };
        pm.draw_pixmap(x.round() as i32, y.round() as i32, t.as_ref(), &p, Transform::identity(), None);
    }
}

fn build_glass(pos: (i32, i32), size: (u32, u32), u: f32, style: &str, glass_opacity: u8) -> Option<Pixmap> {
    let (n, m) = size;
    let mut pm = Pixmap::new(n, m)?;
    let margin = MARGIN * u;
    let x = margin;
    let y = margin;
    let w = TILE * u;
    let h = TILE * u;
    let rad = RADIUS * u;
    let op = glass_opacity.min(100) as f32 / 100.0;

    if let Some(path) = gfx::rrect(x, y + 4.0 * u, w, h, rad) {
        if let Some((shadow, ox, oy)) =
            gfx::shadow(&path, 16.0 * u, (0, 0, 0, if style == "ice" { 64 } else { 75 }))
        {
            pm.draw_pixmap(ox as i32, oy as i32, shadow.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
    let mut drew_glass = false;
    if let Some(mut under) = gfx::widget_wallpaper(pos, n, m) {
        if style == "ice" {
            if op > 0.01 {
                gfx::blur(&mut under, gfx::frost((op * 5.2).max(0.6) * u));
                let va = (op * 145.0).round().clamp(0.0, 150.0) as u32;
                for p in under.data_mut().chunks_exact_mut(4) {
                    p[0] = ((p[0] as u32 * (255 - va) + 26 * va) / 255) as u8;
                    p[1] = ((p[1] as u32 * (255 - va) + 21 * va) / 255) as u8;
                    p[2] = ((p[2] as u32 * (255 - va) + 20 * va) / 255) as u8;
                }
            }
            if let Some((g, gx, gy)) =
                gfx::ice_liquid_glass(&under, x, y, w, h, rad, (0.0, 0.0), (0.0, 0.0), u, super::ice_refract())
            {
                pm.draw_pixmap(gx, gy, g.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                drew_glass = true;
            }
        } else {
            let radius = match style {
                "clear" => 4.0 + op * 8.0,
                "frosted" => FROST_RADIUS,
                _ => 17.0,
            };
            gfx::blur(&mut under, gfx::frost(radius * u));
            if let Some((mut g, gx, gy)) = gfx::dock_glass(&under, x, y, w, h, rad, 8.0 * u, (0.0, 0.0), (0.0, 0.0)) {
                // 深色柔雾压暗，保证长列表与浅色壁纸叠加时依然清晰易读
                let va = (92.0 + op * 78.0).round().clamp(90.0, 185.0) as u32;
                for p in g.data_mut().chunks_exact_mut(4) {
                    let a = p[3] as u32;
                    p[0] = ((p[0] as u32 * (255 - va) + 24 * va * a / 255) / 255) as u8;
                    p[1] = ((p[1] as u32 * (255 - va) + 20 * va * a / 255) / 255) as u8;
                    p[2] = ((p[2] as u32 * (255 - va) + 19 * va * a / 255) / 255) as u8;
                }
                gfx::finish_dock(&mut g, y - gy as f32, h);
                pm.draw_pixmap(gx, gy, g.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                drew_glass = true;
            }
        }
    }
    if !drew_glass {
        if let Some(body) = gfx::rrect(x, y, w, h, rad) {
            pm.fill_path(&body, &paint((28, 30, 38), 230), FillRule::Winding, Transform::identity(), None);
        }
    }
    Some(pm)
}
