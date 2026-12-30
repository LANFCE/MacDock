//! 在工作线程采集快照并生成卡片。独立处理每张卡片的降级，宿主和选择状态由 Fan 持有。
use super::layout::{angles, ease_out, transform};
use super::{fit, valid_source, Card, Fan};
use crate::gfx::{self, Font};
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Pixmap, PixmapPaint, Point, Rect,
    SpreadMode, Stroke, Transform,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowRect, IsIconic, IsWindowVisible};

const CARD_W: f32 = 232.0;
pub(super) const CORNER: f32 = 12.0;
pub(super) const MAX_CARDS: usize = 9;

/// 标题可能包含文档名、网页或聊天内容。诊断只需字符数，窗口类中的控制字符也不能另起一行。
pub(super) fn log_label(class: &[u16], title: &str) -> String {
    let class = String::from_utf16_lossy(class).replace(char::is_control, "?");
    format!("{class} [title_chars={}]", title.chars().count())
}

/// What each card of a fan was made from, to fan.log (kept short): class, pid, rect, minimized, picture.
fn log_cards(wins: &[(isize, u32, String)], pics: &[Option<Pixmap>]) {
    if wins.is_empty() {
        return;
    }
    use std::io::Write;
    let path = format!("{}\\fan.log", crate::config::dir());
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    for ((h, pid, title), pic) in wins.iter().zip(pics) {
        let hw = HWND(*h as *mut _);
        let mut cls = [0u16; 128];
        let mut r = RECT::default();
        let (n, iconic, visible) = unsafe {
            let _ = GetWindowRect(hw, &mut r);
            (GetClassNameW(hw, &mut cls) as usize, IsIconic(hw).as_bool(), IsWindowVisible(hw).as_bool())
        };
        let _ = writeln!(
            f,
            "{t} {h:#x} pid {pid} {} {},{} {}x{} iconic {iconic} visible {visible} pic {}",
            log_label(&cls[..n], title),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            pic.as_ref().map(|p| format!("{}x{}", p.width(), p.height())).unwrap_or_else(|| "none".into()),
        );
    }
}

pub(super) fn paint_rgba(r: u8, g: u8, b: u8, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(b, g, r, a)); // BGRA surfaces
    p.anti_alias = true;
    p
}

/// One card: the window's picture (or the app icon on a dark card), its title on a dark fade along the
/// bottom, rounded, with a thin light rim.
pub(super) fn make_card(pic: Option<Pixmap>, icon: Option<&Pixmap>, title: &str, s: f32) -> Option<Pixmap> {
    let cw = (CARD_W * s).round();
    let aspect = pic.as_ref().map_or(0.62, |p| p.height() as f32 / p.width().max(1) as f32).clamp(0.5, 0.78);
    let ch = (cw * aspect).round();
    let mut pm = Pixmap::new(cw as u32, ch as u32)?;
    let q = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    match pic {
        Some(p) => {
            let p = gfx::shrink(p, cw as u32);
            // cover the card, top aligned so the window's title bar shows; shrunk by area averaging and put down
            // pixel for pixel, as Bicubic on a 0.5-1x shrink broke small text into jagged dots
            let k = (cw / p.width() as f32).max(ch / p.height() as f32);
            let (tw, th) =
                ((p.width() as f32 * k).round().max(cw) as u32, (p.height() as f32 * k).round().max(ch) as u32);
            let x = ((cw - tw as f32) / 2.0).round() as i32;
            match (k < 1.0).then(|| gfx::resize_area(&p, tw, th)).flatten() {
                Some(r) => pm.draw_pixmap(x, 0, r.as_ref(), &PixmapPaint::default(), Transform::identity(), None),
                None => pm.draw_pixmap(0, 0, p.as_ref(), &q, Transform::from_row(k, 0.0, 0.0, k, x as f32, 0.0), None),
            }
        }
        None => {
            pm.fill(Color::from_rgba8(0x2E, 0x2A, 0x2A, 0xFF));
            if let Some(ic) = icon {
                let side = ch * 0.46;
                let k = side / ic.width().max(ic.height()) as f32;
                let t = Transform::from_row(
                    k,
                    0.0,
                    0.0,
                    k,
                    (cw - ic.width() as f32 * k) / 2.0,
                    ch * 0.38 - ic.height() as f32 * k / 2.0,
                );
                pm.draw_pixmap(0, 0, ic.as_ref(), &q, t, None);
            }
        }
    }
    // title on a dark fade
    let fade = 44.0 * s;
    if let (Some(rect), Some(shader)) = (
        Rect::from_xywh(0.0, ch - fade, cw, fade),
        LinearGradient::new(
            Point::from_xy(0.0, ch - fade),
            Point::from_xy(0.0, ch),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(0, 0, 0, 0)),
                GradientStop::new(1.0, Color::from_rgba8(0, 0, 0, 0xC0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ),
    ) {
        let p = Paint { shader, anti_alias: false, ..Default::default() };
        pm.fill_rect(rect, &p, Transform::identity(), None);
    }
    let font = Font { face: gfx::ui_face(), px: (12.5 * s).round() as i32, weight: 600 };
    let title = fit(title.trim(), font, cw - 24.0 * s);
    if let Some(t) = gfx::text_ex(&title, font, (255, 255, 255)) {
        let x = ((cw - t.width() as f32) / 2.0).round() as i32;
        let y = (ch - 9.0 * s - t.height() as f32).round() as i32;
        pm.draw_pixmap(x, y, t.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    // round the corners, then the rim
    let r = CORNER * s;
    let path = gfx::rrect(0.0, 0.0, cw, ch, r)?;
    let mut mask = Mask::new(cw as u32, ch as u32)?;
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    pm.apply_mask(&mask);
    if let Some(rim) = gfx::rrect(0.5, 0.5, cw - 1.0, ch - 1.0, r - 0.5) {
        let st = Stroke { width: 1.0, ..Default::default() };
        pm.stroke_path(&rim, &paint_rgba(255, 255, 255, 0x40), &st, Transform::identity(), None);
    }
    Some(pm)
}

pub(super) fn build(wins: Vec<(isize, u32, String)>, icon: Option<&Pixmap>, s: f32) -> Vec<Card> {
    // back window on the left, the front one on the right and on top
    let mut wins: Vec<_> = wins.into_iter().filter(|(h, pid, _)| valid_source(*h, *pid)).take(MAX_CARDS).collect();
    wins.reverse();
    let pics: Vec<Option<Pixmap>> = if wins.len() <= 1 {
        wins.iter()
            .map(|&(h, pid, _)| {
                if !valid_source(h, pid) {
                    return None;
                }
                let _com = crate::platform::com::mta();
                crate::genie::window_picture(HWND(h as *mut _))
            })
            .collect()
    } else {
        std::thread::scope(|sc| {
            let jobs: Vec<_> = wins
                .iter()
                .map(|&(h, pid, _)| {
                    // 系统无法再创建线程时，保留对应槽位并沿用这张卡片的图标回退。
                    std::thread::Builder::new()
                        .spawn_scoped(sc, move || {
                            if !valid_source(h, pid) {
                                return None;
                            }
                            let _com = crate::platform::com::mta();
                            crate::genie::window_picture(HWND(h as *mut _))
                        })
                        .inspect_err(|e| crate::platform::report_error("start fan capture", e))
                        .ok()
                })
                .collect();
            jobs.into_iter().map(|job| job?.join().ok().flatten()).collect()
        })
    };
    log_cards(&wins, &pics);
    let ang = angles(wins.len());
    wins.iter()
        .zip(pics)
        .zip(ang)
        .filter_map(|(((h, pid, title), pic), angle)| {
            if !valid_source(*h, *pid) {
                return None;
            }
            let img = make_card(pic, icon, title, s)?;
            let (w, hh) = (img.width() as f32, img.height() as f32);
            let shadow = gfx::rrect_shadow(0.0, 6.0 * s, w, hh, CORNER * s, 16.0 * s, (0, 0, 0, 0x80));
            Some(Card { hwnd: *h, pid: *pid, img, shadow, angle, lift: 0.0 })
        })
        .collect()
}

impl Fan {
    pub(super) fn render(&mut self) -> bool {
        let Some(mut sf) = self.surface.take() else {
            self.finish();
            return false;
        };
        self.paint(&mut sf.pixmap());
        if !sf.try_present(self.hwnd, self.pos.0, self.pos.1, 255) {
            self.finish();
            return false;
        }
        self.surface = Some(sf);
        self.drawn = true;
        true
    }

    pub(super) fn paint(&self, pm: &mut tiny_skia::PixmapMut) {
        let fade = if self.closing { ease_out(self.open) } else { 1.0 };
        pm.fill(Color::TRANSPARENT);
        for i in self.order() {
            let c = &self.cards[i];
            let p = self.pose(i);
            let (w, h) = (c.img.width() as f32, c.img.height() as f32);
            let t = transform(&p, w, h);
            let a = p.alpha * fade;
            if let Some((sh, ox, oy)) = &c.shadow {
                let pp = PixmapPaint {
                    opacity: a * (0.75 + 0.25 * c.lift),
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                };
                pm.draw_pixmap(0, 0, sh.as_ref(), &pp, t.pre_translate(*ox, *oy), None);
            }
            // the cards sit turned on the arc: anti-aliased sides, where draw_pixmap leaves them stair-stepped
            gfx::draw_pixmap_aa(pm, &c.img, a, FilterQuality::Bilinear, t);
        }
    }
}
