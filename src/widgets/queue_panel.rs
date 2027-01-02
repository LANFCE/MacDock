//! 音乐小组件右侧展开的 1×1「接下来播放」队列卡片，支持平滑滑出/收回动画。
use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Instant;

use tiny_skia::{FillRule, Pixmap, PixmapPaint, Transform};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::paint::{col, dot, line, paint, Rgb, WHITE};
use super::widget_data::{self, Media};
use super::{FROST_RADIUS, GAP, MARGIN, RAISED, RADIUS, TILE};
use crate::gfx::{self, Font, Surface};

const TIMER_ANIM: usize = 1;
const OPEN_MS: f32 = 220.0;
const CLOSE_MS: f32 = 175.0;

struct QueuePanel {
    hwnd: HWND,
    target_pos: (i32, i32),
    slide_from: i32, // horizontal pixel offset at t=0 (slides from anchor edge)
    size: (u32, u32),
    u: f32,
    style: String,
    lyric_hi: Rgb,
    surface: Option<Surface>,
    frame: Option<Pixmap>,
    closing: bool,
    started: Instant,
    progress: f32, // 0..1 visible fraction
    last_key: String,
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
        WM_LBUTTONUP | WM_RBUTTONUP => {
            // 点击队列卡片本身也可柔和收回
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

pub(super) fn refresh_if_open(media: Option<&Media>, lyric_hi: Rgb) {
    PANEL.with(|cell| {
        if let Some(p) = cell.borrow_mut().as_mut().filter(|p| !p.closing) {
            let items = widget_data::upcoming_queue(media);
            let key = format!("{lyric_hi:?}|{items:?}");
            if key != p.last_key {
                p.lyric_hi = lyric_hi;
                p.last_key = key;
                p.frame = render_card(p.target_pos, p.size, p.u, &p.style, lyric_hi, &items);
                p.present_current();
            }
        }
    });
}

pub(super) fn toggle(anchor_card: RECT, u: f32, style: &str, lyric_hi: Rgb, media: Option<&Media>) {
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
            w!("Up Next"),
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

    let items = widget_data::upcoming_queue(media);
    let key = format!("{lyric_hi:?}|{items:?}");
    let frame = render_card(target_pos, (win_w, win_h), u, style, lyric_hi, &items);
    let mut panel = QueuePanel {
        hwnd,
        target_pos,
        slide_from,
        size: (win_w, win_h),
        u,
        style: style.to_string(),
        lyric_hi,
        surface: Surface::new(win_w, win_h),
        frame,
        closing: false,
        started: Instant::now(),
        progress: 0.0,
        last_key: key,
    };
    panel.present_current();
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
                // Ease-in cubic retract
                p.progress = 1.0 - t * t * t;
                p.present_current();
                if t >= 1.0 {
                    destroy = true;
                }
            } else {
                let t = (elapsed / OPEN_MS).clamp(0.0, 1.0);
                // Ease-out cubic slide-in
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
}

fn draw_text(pm: &mut Pixmap, u: f32, s: &str, dip: f32, weight: i32, c: Rgb, a: u8, x: f32, y: f32, max_w: f32) {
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
        let p = PixmapPaint { opacity: a as f32 / 255.0, ..Default::default() };
        pm.draw_pixmap(x.round() as i32, y.round() as i32, t.as_ref(), &p, Transform::identity(), None);
    }
}

fn render_card(
    pos: (i32, i32),
    size: (u32, u32),
    u: f32,
    style: &str,
    lyric_hi: Rgb,
    items: &[(String, String)],
) -> Option<Pixmap> {
    let (n, m) = size;
    let mut pm = Pixmap::new(n, m)?;
    let margin = MARGIN * u;
    let x = margin;
    let y = margin;
    let w = TILE * u;
    let h = TILE * u;
    let rad = RADIUS * u;

    // 1. Frosted glass backdrop matching MacDockWidgets
    if let Some(path) = gfx::rrect(x, y + 4.0 * u, w, h, rad) {
        if let Some((shadow, ox, oy)) = gfx::shadow(&path, 16.0 * u, (0, 0, 0, 75)) {
            pm.draw_pixmap(ox as i32, oy as i32, shadow.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
    let mut drew_glass = false;
    if let Some(mut under) = gfx::widget_wallpaper(pos, n, m) {
        let radius = match style {
            "clear" => 4.0,
            "frosted" => FROST_RADIUS,
            _ => 17.0,
        };
        gfx::blur(&mut under, gfx::frost(radius * u));
        if let Some((mut g, gx, gy)) = gfx::dock_glass(&under, x, y, w, h, rad, 8.0 * u, (0.0, 0.0), (0.0, 0.0)) {
            // Subtle dark veil for crystal legibility
            for p in g.data_mut().chunks_exact_mut(4) {
                let va = 92u32;
                let a = p[3] as u32;
                p[0] = ((p[0] as u32 * (255 - va) + 28 * va * a / 255) / 255) as u8;
                p[1] = ((p[1] as u32 * (255 - va) + 22 * va * a / 255) / 255) as u8;
                p[2] = ((p[2] as u32 * (255 - va) + 21 * va * a / 255) / 255) as u8;
            }
            gfx::finish_dock(&mut g, y - gy as f32, h);
            pm.draw_pixmap(gx, gy, g.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            drew_glass = true;
        }
    }
    if !drew_glass {
        if let Some(body) = gfx::rrect(x, y, w, h, rad) {
            pm.fill_path(&body, &paint((28, 30, 38), 230), FillRule::Winding, Transform::identity(), None);
        }
    }

    // 2. Header: "接下来播放" / "Up Next"
    let pad = 13.0 * u;
    let zh = crate::i18n::lang() == crate::i18n::Lang::ZhCn;
    let header = if zh { "接下来播放" } else { "Up Next" };
    dot(&mut pm, x + pad + 3.5 * u, y + pad + 7.5 * u, 3.0 * u, lyric_hi, 0xEC);
    draw_text(&mut pm, u, header, 11.5, 700, WHITE, 0xF0, x + pad + 11.0 * u, y + pad, w - 2.0 * pad - 12.0 * u);
    let div_y = y + pad + 21.0 * u;
    line(&mut pm, x + pad, div_y, x + w - pad, div_y, (0.9 * u).max(1.0), WHITE, 0x20);

    // 3. Up to 4 upcoming tracks
    let top = div_y + 6.0 * u;
    let avail = (y + h - pad - top).max(24.0 * u);
    let inner_w = w - 2.0 * pad;
    if items.is_empty() {
        let msg = if zh { "暂无后续歌曲" } else { "Queue empty" };
        draw_text(&mut pm, u, msg, 11.0, 400, WHITE, 0x7A, x + pad + 2.0 * u, top + avail * 0.36, inner_w);
    } else {
        let max_rows = items.len().min(4);
        let row_h = (avail / max_rows as f32).min(30.0 * u);
        for (idx, (title, artist)) in items.iter().take(max_rows).enumerate() {
            let ry = top + idx as f32 * row_h;
            if idx > 0 {
                line(&mut pm, x + pad, ry - 1.0 * u, x + w - pad, ry - 1.0 * u, (0.7 * u).max(1.0), WHITE, 0x14);
            }
            let num = format!("{}", idx + 1);
            draw_text(&mut pm, u, &num, 10.0, 700, lyric_hi, 0xCC, x + pad, ry + 2.5 * u, 14.0 * u);
            let tx = x + pad + 13.0 * u;
            let tw = (inner_w - 13.0 * u).max(30.0 * u);
            draw_text(&mut pm, u, title, 11.0, 600, WHITE, 0xF2, tx, ry + 1.0 * u, tw);
            if !artist.is_empty() && row_h >= 24.0 * u {
                draw_text(&mut pm, u, artist, 9.5, 400, WHITE, 0x86, tx, ry + 14.5 * u, tw);
            }
        }
    }
    let _ = col(WHITE, 0);
    Some(pm)
}
