//! Dock 无线设备电池卡片绘制与悬停文案。
//! 从 `platform::wireless` 迁入，以保持平台采集层不依赖渲染层。

use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point, SpreadMode,
    Stroke, Transform,
};

use crate::gfx::{self, Font};
use crate::wireless::Device;

type Rgb = (u8, u8, u8);

fn col(c: Rgb, a: u8) -> Color {
    // 像素表面使用 BGRA 字节序
    Color::from_rgba8(c.2, c.1, c.0, a)
}

fn paint(c: Rgb, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(col(c, a));
    p.anti_alias = true;
    p
}

/// 电量圆环颜色：正常绿色、20% 及以下橙色、10% 及以下红色、休眠灰色。
fn level_rgb(d: &Device) -> (Rgb, u8) {
    if d.asleep {
        ((0xFF, 0xFF, 0xFF), 0x8C)
    } else if d.charging || d.level > 20 {
        ((0x30, 0xD1, 0x58), 0xFF)
    } else if d.level > 10 {
        ((0xFF, 0x9F, 0x0A), 0xFF)
    } else {
        ((0xFF, 0x45, 0x3A), 0xFF)
    }
}

fn arc(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, from: f32, to: f32, width: f32, p: &Paint) {
    let steps = (((to - from).abs() / std::f32::consts::TAU) * 96.0).ceil().max(2.0) as i32;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = from + (to - from) * i as f32 / steps as f32;
        let (x, y) = (cx + a.sin() * r, cy - a.cos() * r);
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(path) = pb.finish() {
        pm.stroke_path(
            &path,
            p,
            &Stroke { width, line_cap: LineCap::Round, ..Default::default() },
            Transform::identity(),
            None,
        );
    }
}

fn glyph(pm: &mut Pixmap, g: char, px: f32, c: Rgb, a: u8, cx: f32, cy: f32) {
    let f = Font { face: gfx::ICONS, px: px.round().max(1.0) as i32, weight: 400 };
    let Some(t) = gfx::text_ex(&g.to_string(), f, c) else { return };
    let p = PixmapPaint { opacity: a as f32 / 255.0, ..Default::default() };
    let (x, y) = (cx - t.width() as f32 / 2.0, cy - t.height() as f32 / 2.0);
    pm.draw_pixmap(x.round() as i32, y.round() as i32, t.as_ref(), &p, Transform::identity(), None);
}

/// 电池卡片宽度（以图标宽度为单位）。
pub(super) fn card_wide(devs: &[Device]) -> f64 {
    let s = 100.0;
    (segments(s, devs).iter().sum::<f32>() + s * PAD_K * 2.0) as f64 / s as f64
}

const PAD_K: f32 = 0.16; // 两侧留白（相对高度）
const RING_K: f32 = 0.66; // 圆环直径
const GAP_K: f32 = 0.09; // 圆环到百分比间距
const SEP_K: f32 = 0.22; // 设备之间间距
const NUM_K: f32 = 0.31; // 百分比字号

/// 计算每个设备分段的宽度（圆环 + 可选百分比 + 分隔）。
fn segments(s: f32, devs: &[Device]) -> Vec<f32> {
    if devs.is_empty() {
        return vec![s * (1.0 - PAD_K * 2.0)];
    }
    let shown = &devs[..devs.len().min(4)];
    shown
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut w = s * RING_K;
            if d.known {
                let t = pct_text(d);
                w += s * GAP_K + gfx::measure(&t, text_px(&t, s * NUM_K, 700)).0 as f32;
            }
            if i + 1 < shown.len() {
                w += s * SEP_K;
            }
            w
        })
        .collect()
}

fn text_px(s: &str, px: f32, weight: i32) -> Font {
    let _ = s;
    Font { face: gfx::ui_face(), px: px.round().max(1.0) as i32, weight }
}

/// 带柔和暗影的白色文字，保证浅色玻璃上也清晰可读。
#[allow(clippy::too_many_arguments)]
fn label_at(pm: &mut Pixmap, s: &str, px: f32, weight: i32, a: u8, x: f32, cy: f32, anchor: u8) -> f32 {
    let f = text_px(s, px, weight);
    let Some(t) = gfx::text_ex(s, Font { ..f }, (255, 255, 255)) else { return 0.0 };
    let sh = gfx::text_ex(s, text_px(s, px, weight), (0, 0, 0));
    let w = t.width() as f32;
    let x = if anchor == 2 { x - w } else { x };
    let y = cy - t.height() as f32 / 2.0;
    if let Some(sh) = sh {
        let p = PixmapPaint { opacity: a as f32 / 255.0 * 0.35, ..Default::default() };
        pm.draw_pixmap(
            x.round() as i32,
            (y + (px / 14.0).max(1.0)).round() as i32,
            sh.as_ref(),
            &p,
            Transform::identity(),
            None,
        );
    }
    let p = PixmapPaint { opacity: a as f32 / 255.0, ..Default::default() };
    pm.draw_pixmap(x.round() as i32, y.round() as i32, t.as_ref(), &p, Transform::identity(), None);
    w
}

fn pct_text(d: &Device) -> String {
    if d.known {
        format!("{}%", d.level)
    } else {
        "–".into()
    }
}

/// 电池卡片的磨砂玻璃底片。
fn glass_chip(pm: &mut Pixmap, w: f32, h: f32) -> Option<()> {
    let inset = h * 0.02;
    let body = gfx::rrect(inset, inset, w - 2.0 * inset, h - 2.0 * inset, h * 0.26)?;
    pm.fill_path(&body, &paint((0x10, 0x14, 0x1C), 0x26), FillRule::Winding, Transform::identity(), None);
    let mut veil = Paint::default();
    veil.anti_alias = true;
    veil.shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, h),
        vec![
            GradientStop::new(0.0, col((255, 255, 255), 0x5A)),
            GradientStop::new(0.55, col((255, 255, 255), 0x26)),
            GradientStop::new(1.0, col((255, 255, 255), 0x34)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    pm.fill_path(&body, &veil, FillRule::Winding, Transform::identity(), None);
    let mut rim = Paint::default();
    rim.anti_alias = true;
    rim.shader = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, h),
        vec![
            GradientStop::new(0.0, col((255, 255, 255), 0xE0)),
            GradientStop::new(0.4, col((255, 255, 255), 0x30)),
            GradientStop::new(1.0, col((255, 255, 255), 0x70)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    pm.stroke_path(
        &body,
        &rim,
        &Stroke { width: (h / 48.0).max(1.0), ..Default::default() },
        Transform::identity(),
        None,
    );
    Some(())
}

/// 单个设备的电量圆环、图标与充电闪电标志。
fn draw_ring(pm: &mut Pixmap, d: &Device, cx: f32, cy: f32, rr: f32) -> Option<()> {
    let w = rr * 0.2;
    let r = rr - w / 2.0;
    let track = PathBuilder::from_circle(cx, cy, r)?;
    pm.stroke_path(
        &track,
        &paint((255, 255, 255), if d.known { 0x48 } else { 0x90 }),
        &Stroke { width: w, ..Default::default() },
        Transform::identity(),
        None,
    );
    let v = if d.known { (d.level as f32 / 100.0).clamp(0.0, 1.0) } else { 0.0 };
    if v > 0.0 {
        let (c, ca) = level_rgb(d);
        arc(pm, cx, cy, r, 0.0, v * std::f32::consts::TAU, w, &paint(c, ca));
    }
    glyph(pm, d.kind.glyph(), rr * 0.95, (255, 255, 255), if d.asleep { 0x90 } else { 0xF2 }, cx, cy);
    if d.charging {
        glyph(pm, '\u{E945}', rr * 0.62, (0x30, 0xD1, 0x58), 0xFF, cx + rr * 0.78, cy - rr * 0.72);
    }
    Some(())
}

/// 侧边 Dock 方形磁贴挑选的设备：电量最低的已知设备，否则第一个。
fn square_device(devs: &[Device]) -> Option<&Device> {
    devs.iter().filter(|d| d.known).min_by_key(|d| d.level).or(devs.first())
}

/// 侧边 Dock 方形电池磁贴（无独立底片，由 Dock 玻璃托板充当背景）。
pub(super) fn square(px: u32, devs: &[Device]) -> Option<Pixmap> {
    let s = px as f32;
    let mut pm = Pixmap::new(px, px)?;
    let Some(d) = square_device(devs) else {
        glyph(&mut pm, '\u{E83F}', s * 0.42, (255, 255, 255), 0xD0, s / 2.0, s / 2.0);
        return Some(pm);
    };
    let show = d.known;
    let cy = if show { s * 0.38 } else { s * 0.50 };
    let rr = s * if show { 0.22 } else { 0.28 };
    draw_ring(&mut pm, d, s / 2.0, cy, rr)?;
    if show {
        let t = pct_text(d);
        let tw = gfx::measure(&t, text_px(&t, s * 0.20, 700)).0 as f32;
        label_at(&mut pm, &t, s * 0.20, 700, if d.asleep { 0x98 } else { 0xFF }, (s - tw) / 2.0, cy + rr + s * 0.18, 0);
    }
    Some(pm)
}

/// 底部 Dock 宽幅电池卡片。
pub(super) fn card(px: u32, devs: &[Device]) -> Option<Pixmap> {
    let s = px as f32;
    let segs = segments(s, devs);
    let wf = (segs.iter().sum::<f32>() + s * PAD_K * 2.0).ceil();
    let mut pm = Pixmap::new(wf as u32, px)?;
    glass_chip(&mut pm, wf, s)?;

    if devs.is_empty() {
        glyph(&mut pm, '\u{E83F}', s * 0.42, (255, 255, 255), 0xD0, wf / 2.0, s / 2.0);
        return Some(pm);
    }
    let cy = s / 2.0;
    let mut x = s * PAD_K;
    let n = segs.len();
    for (i, d) in devs.iter().take(4).enumerate() {
        let rr = s * RING_K / 2.0;
        let cx = x + rr;
        let a = if d.asleep { 0x98 } else { 0xFF };
        draw_ring(&mut pm, d, cx, cy, rr)?;
        if d.known {
            label_at(&mut pm, &pct_text(d), s * NUM_K, 700, a, cx + rr + s * GAP_K, cy, 0);
        }
        x += segs[i];
        if i + 1 < n {
            // 设备之间的细竖线分隔
            let sx = x - s * SEP_K / 2.0;
            if let Some(p) = gfx::rrect(sx - 0.5, s * 0.3, 1.0, s * 0.4, 0.5) {
                pm.fill_path(&p, &paint((255, 255, 255), 0x50), FillRule::Winding, Transform::identity(), None);
            }
        }
    }
    Some(pm)
}

/// 悬停文案：单设备 "EWEADN M300 · 96%"，多设备 "Batteries · M300 96%, …"。
pub(super) fn label(devs: &[Device]) -> String {
    match devs {
        [] => crate::i18n::t("Batteries").to_string(),
        [d] => format!("{} · {}", d.name, d.status()),
        _ => format!(
            "{} · {}",
            crate::i18n::t("Batteries"),
            devs.iter().map(|d| format!("{} {}", d.name, d.status())).collect::<Vec<_>>().join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wireless::Kind;

    fn mouse(level: u8) -> Device {
        Device {
            id: "m".into(),
            name: "Mouse M300".into(),
            kind: Kind::Mouse,
            level,
            charging: false,
            asleep: false,
            known: true,
        }
    }

    #[test]
    fn side_dock_battery_tile_is_square_and_the_bottom_one_stays_wide() {
        let devs = [mouse(96)];
        let sq = square(80, &devs).unwrap();
        assert_eq!((sq.width(), sq.height()), (80, 80));
        // the dock plate is the glass; a chip of its own was left outside the side plate
        assert_eq!(sq.pixel(4, 4).unwrap().alpha(), 0);
        let wide = card(80, &devs).unwrap();
        assert!(wide.width() > wide.height());
        assert!(card_wide(&devs) > 1.0);
        // several devices still fit one icon; the lowest charge is the one drawn
        let mut keyboard = mouse(40);
        keyboard.kind = Kind::Keyboard;
        keyboard.name = "Keyboard".into();
        assert_eq!(square_device(&[mouse(96), keyboard]).unwrap().level, 40);
        assert_eq!((square(64, &devs).unwrap().width(), square(64, &devs).unwrap().height()), (64, 64));
    }

    /// 离线生成 1/2/4 设备电池卡片快照到 target/batteries*.png。
    #[test]
    #[ignore]
    fn batteries_snapshot() {
        let demo = vec![Device {
            id: "x".into(),
            name: "Demo".into(),
            kind: Kind::Mouse,
            level: 96,
            charging: false,
            asleep: false,
            known: true,
        }];
        for (n, name) in [(1usize, "batteries"), (2, "batteries2"), (4, "batteries4")] {
            let mut v: Vec<Device> = demo.iter().cycle().take(n).cloned().collect();
            v[0].name = "Mouse M300".into();
            if n > 1 {
                v[1].kind = Kind::Headset;
                v[1].level = 18;
            }
            if n > 2 {
                v[2].kind = Kind::Keyboard;
                v[2].charging = true;
                v[2].level = 55;
                v[3].kind = Kind::Gamepad;
                v[3].known = false;
            }
            let t = card(96, &v).unwrap();
            gfx::save_png(&format!("target/{name}.png"), t.width(), t.height(), t.data());
        }
    }
}
