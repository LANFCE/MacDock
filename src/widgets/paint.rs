//! 桌面组件排版、仪表与各类卡片绘制逻辑及图库预览。

use std::f32::consts::PI;
use std::sync::Arc;

use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pattern,
    Pixmap, PixmapPaint, Point, RadialGradient, SpreadMode, Stroke, Transform,
};
use windows::Win32::Foundation::{HWND, SYSTEMTIME};
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::dates::{civil, countdown_target, days_in, weekday, DAYS, MONTHS};
use super::widget_data::{self, Media, QuoteSource, StockBoard, StockQuote, Weather};
use super::{Hit, Spot, Widgets, RADIUS, TILE};
use crate::gfx::{self, Font};
use crate::i18n::t as tr;
use crate::widget_cfg::Size;

pub(super) type Rgb = (u8, u8, u8);
pub(super) const WHITE: Rgb = (255, 255, 255);
pub(super) const RED: Rgb = (0xFF, 0x45, 0x3A);
pub(super) const GREEN: Rgb = (0x30, 0xD1, 0x58);
pub(super) const YELLOW: Rgb = (0xFF, 0xD6, 0x0A);
pub(super) const BLUE: Rgb = (0x0A, 0x84, 0xFF);
pub(super) const PURPLE: Rgb = (0xBF, 0x5A, 0xF2);
pub(super) const ORANGE: Rgb = (0xFF, 0x9F, 0x0A);

/// Everything the tiles show, read once per render.
pub(super) struct Data {
    pub(super) t: SYSTEMTIME,
    pub(super) power: Option<(u8, bool, bool)>,
    pub(super) cpu: f32,
    pub(super) mem: f32,
    pub(super) dsk: f32,
    pub(super) media: Option<Media>,
    pub(super) media_lyrics: Option<(f32, Vec<String>, Option<usize>)>,
    pub(super) lyric_size: u8,
    pub(super) lyric_color: Rgb,
    pub(super) stock_sat: u8,
    pub(super) ai: Option<Arc<crate::ai_usage::Summary>>,
    pub(super) notes: Arc<String>,
    pub(super) tasks: Vec<(bool, String)>,
    pub(super) task_version: u64,
    /// per tile, for weather tiles
    pub(super) weather: Vec<Option<Result<Weather, String>>>,
    /// per tile, for stocks tiles
    pub(super) stocks: Vec<Option<StockBoard>>,
}

// Gallery previews are generated once per editor, with local samples and no data workers.
pub fn preview(kind: &str) -> Option<Pixmap> {
    let mut tile = crate::widget_cfg::Tile::new(kind);
    tile.size = Size::Small;
    let zh = crate::i18n::lang() == crate::i18n::Lang::ZhCn;
    if kind == "weather" {
        tile.text = if zh { "杭州" } else { "Hangzhou" }.into();
    }
    let weather = Weather {
        dusk: 0.,
        place: tile.text.clone(),
        temp: 21.,
        code: 1,
        day: true,
        hi: 25.,
        lo: 15.,
        precip: 0.,
        wind_x: 0.,
        rain_at: None,
    };
    let mut w = Widgets::blank(0, HWND::default(), false);
    w.cfg.tiles = vec![tile];
    w.rate = Some([2_710_000, 340_000]);
    w.disks = vec![('C', 52 << 30, 256 << 30), ('D', 311 << 30, 512 << 30)];
    w.cfg.scale = 1.;
    w.s = 1.;
    w.rects = vec![(0., 0., TILE, TILE)];
    let mut base = Pixmap::new(164, 164)?;
    let hue = w.cfg.tiles[0].color();
    w.scene_card(&mut base, w.rects[0], (42 + hue.0 / 5, 49 + hue.1 / 5, 65 + hue.2 / 5), (21, 26, 40))?;
    w.glass = Some(base);
    let t = unsafe { GetLocalTime() };
    let tasks = if zh { ["晨跑", "整理照片", "去书店"] } else { ["Run", "Photos", "Bookshop"] };
    let data = Data {
        t,
        power: Some((76, false, false)),
        cpu: 0.22,
        mem: 0.58,
        dsk: 0.4,
        media: Some(Media {
            buttons: 7,
            liked: None,
            source: String::new(),
            title: "Blue Hour".into(),
            artist: "Piano".into(),
            playing: true,
            art: None,
        }),
        media_lyrics: Some((
            0.35,
            vec![
                "There ain't no gold in this river".into(),
                "I know there is hope in these waters".into(),
                "Go easy on me, baby".into(),
            ],
            Some(1),
        )),
        lyric_size: 85,
        lyric_color: (0xFF, 0xE6, 0x99),
        stock_sat: 52,
        ai: None,
        notes: Arc::new(if zh { "周末计划\n骑行 · 拍照\n沿湖散步" } else { "Weekend\nCycling and photos" }.into()),
        tasks: tasks.iter().enumerate().map(|(i, s)| (i == 0, s.to_string())).collect(),
        task_version: 0,
        weather: vec![Some(Ok(weather))],
        stocks: vec![Some(StockBoard {
            opend_active: false,
            updated_hhmm: "14:30".into(),
            items: vec![
                StockQuote {
                    symbol: "JP.7203".into(),
                    display_code: "7203".into(),
                    name: if zh { "丰田汽车" } else { "Toyota" }.into(),
                    market: "JP".into(),
                    currency: "JPY".into(),
                    price: Some(3627.0),
                    prev_close: Some(3554.0),
                    change_pct: Some(2.05),
                    spark: vec![3554., 3568., 3580., 3574., 3605., 3618., 3627.],
                    source: QuoteSource::Live,
                },
                StockQuote {
                    symbol: "US.NVDA".into(),
                    display_code: "NVDA".into(),
                    name: if zh { "英伟达" } else { "NVIDIA" }.into(),
                    market: "US".into(),
                    currency: "USD".into(),
                    price: Some(134.85),
                    prev_close: Some(136.67),
                    change_pct: Some(-1.33),
                    spark: vec![136.7, 136.2, 135.8, 135.9, 135.1, 134.85],
                    source: QuoteSource::Live,
                },
            ],
        })],
    };
    w.draw_all(&data)
}

pub(super) fn col(c: Rgb, a: u8) -> Color {
    // surfaces are BGRA
    Color::from_rgba8(c.2, c.1, c.0, a)
}

pub(super) fn paint(c: Rgb, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(col(c, a));
    p.anti_alias = true;
    p
}

pub(super) fn fill_rr(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb, a: u8) {
    if let Some(p) = gfx::rrect(x, y, w.max(0.5), h.max(0.5), r.min(w / 2.0).min(h / 2.0)) {
        pm.fill_path(&p, &paint(c, a), FillRule::Winding, Transform::identity(), None);
    }
}

pub(super) fn dot(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgb, a: u8) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r.max(0.1)) {
        pm.fill_path(&p, &paint(c, a), FillRule::Winding, Transform::identity(), None);
    }
}

fn ring(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, width: f32, c: Rgb, a: u8) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r.max(0.1)) {
        pm.stroke_path(&p, &paint(c, a), &Stroke { width, ..Default::default() }, Transform::identity(), None);
    }
}

pub(super) fn line(pm: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: Rgb, a: u8) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(p) = pb.finish() {
        pm.stroke_path(
            &p,
            &paint(c, a),
            &Stroke { width, line_cap: LineCap::Round, ..Default::default() },
            Transform::identity(),
            None,
        );
    }
}

impl Widgets {
    fn font(&self, dip: f32, weight: i32) -> Font {
        let size = if (10.5..=14.).contains(&dip) { dip + 1. } else { dip };
        Font { face: gfx::ui_face(), px: (size * self.u()).round().max(1.0) as i32, weight }
    }

    fn text_w(&self, s: &str, dip: f32, weight: i32) -> f32 {
        gfx::widget_width(s, self.font(dip, weight))
    }

    /// Text at its top-left (anchor 0), top-centre (1) or top-right (2); returns its width in px.
    #[allow(clippy::too_many_arguments)]
    fn text(&self, pm: &mut Pixmap, s: &str, dip: f32, weight: i32, c: Rgb, a: u8, x: f32, y: f32, anchor: u8) -> f32 {
        let Some(t) = gfx::widget_text(s, self.font(dip, weight), c) else { return 0.0 };
        let w = t.width() as f32;
        let x = match anchor {
            1 => x - w / 2.0,
            2 => x - w,
            _ => x,
        };
        // A short contact shadow uses the existing glyph mask. No extra
        // rasterization or shadow texture is needed when the glass moves.
        if a >= 150 && (c == WHITE || dip >= 11.) && self.cfg.glass != "vivid" {
            let dx = x.round() as i32;
            let dy = y.round() as i32 + self.u().round().max(1.) as i32;
            let stride = pm.width() as i32;
            let height = pm.height() as i32;
            let data = pm.data_mut();
            let weight = if self.cfg.glass == "ice" {
                if dip >= 22. { 78u32 } else { 108 }
            } else if dip >= 22. {
                46u32
            } else {
                68
            };
            for (j, row) in t.data().chunks_exact(t.width() as usize * 4).enumerate() {
                let py = dy + j as i32;
                if !(0..height).contains(&py) {
                    continue;
                }
                for (i, pixel) in row.chunks_exact(4).enumerate() {
                    let px = dx + i as i32;
                    if pixel[3] == 0 || !(0..stride).contains(&px) {
                        continue;
                    }
                    let off = ((py * stride + px) * 4) as usize;
                    let shade = weight * pixel[3] as u32 * a as u32 / 65025;
                    for v in &mut data[off..off + 3] {
                        *v = ((*v as u32 * (255 - shade) + 127) / 255) as u8;
                    }
                    data[off + 3] = (shade + (255 - shade) * data[off + 3] as u32 / 255) as u8;
                }
            }
        }
        let alpha = if c == WHITE && a >= 160 { a.saturating_add(24) } else { a };
        let p = PixmapPaint { opacity: alpha as f32 / 255.0, ..Default::default() };
        pm.draw_pixmap(x.round() as i32, y.round() as i32, t.as_ref(), &p, Transform::identity(), None);
        w
    }

    /// The same, cut with an ellipsis to fit max_w px.
    #[allow(clippy::too_many_arguments)]
    fn text_fit(
        &self,
        pm: &mut Pixmap,
        s: &str,
        dip: f32,
        weight: i32,
        c: Rgb,
        a: u8,
        x: f32,
        y: f32,
        anchor: u8,
        max_w: f32,
    ) -> f32 {
        let s = self.fit(s, dip, weight, max_w);
        self.text(pm, &s, dip, weight, c, a, x, y, anchor)
    }

    fn fit(&self, s: &str, dip: f32, weight: i32, max_w: f32) -> String {
        if self.text_w(s, dip, weight) <= max_w {
            return s.to_string();
        }
        let chars: Vec<char> = s.chars().collect();
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let t: String = chars[..mid].iter().collect::<String>() + "…";
            if self.text_w(&t, dip, weight) <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        chars[..lo].iter().collect::<String>().trim_end().to_string() + "…"
    }

    /// Word-wrapped lines of at most max_w px, at most max lines (the last cut with an ellipsis).
    fn wrap(&self, s: &str, dip: f32, weight: i32, max_w: f32, max: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        'all: for para in s.lines() {
            let mut cur = String::new();
            for word in para.split_whitespace() {
                let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if self.text_w(&next, dip, weight) <= max_w {
                    cur = next;
                    continue;
                }
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    if out.len() > max {
                        break 'all;
                    }
                }
                cur = word.to_string();
                while self.text_w(&cur, dip, weight) > max_w && cur.chars().count() > 1 {
                    // a word wider than the line: break it
                    let cut = self.fit(&cur, dip, weight, max_w);
                    let keep = cut.trim_end_matches('…').chars().count().max(1);
                    out.push(cur.chars().take(keep).collect());
                    cur = cur.chars().skip(keep).collect();
                    if out.len() > max {
                        break 'all;
                    }
                }
            }
            out.push(cur);
            if out.len() > max {
                break;
            }
        }
        while out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        if out.len() > max {
            out.truncate(max);
            if let Some(l) = out.last_mut() {
                *l = self.fit(&format!("{l} …"), dip, weight, max_w);
            }
        }
        out
    }

    fn glyph(&self, pm: &mut Pixmap, g: char, dip: f32, c: Rgb, a: u8, cx: f32, cy: f32) {
        let f = Font { face: gfx::ICONS, px: (dip * self.u()).round() as i32, weight: 400 };
        let Some(t) = gfx::text_ex(&g.to_string(), f, c) else { return };
        let p = PixmapPaint { opacity: a as f32 / 255.0, ..Default::default() };
        let (x, y) = (cx - t.width() as f32 / 2.0, cy - t.height() as f32 / 2.0);
        pm.draw_pixmap(x.round() as i32, y.round() as i32, t.as_ref(), &p, Transform::identity(), None);
    }

    /// The text's cell height in px, to centre it on a line.
    fn line_h(&self, dip: f32, weight: i32) -> f32 {
        gfx::widget_height(self.font(dip, weight))
    }

    // ------------------------------------------------------------------ clock

    /// The white dial with its 12 numbers at a diameter, cached (hands are drawn per tick).
    fn face(&mut self, d: u32) -> Option<usize> {
        if let Some(i) = self.faces.iter().position(|f| f.0 == d) {
            return Some(i);
        }
        let mut pm = Pixmap::new(d, d)?;
        let c = d as f32 / 2.0;
        let k = d as f32 / (140.0 * self.u());
        let dial = PathBuilder::from_circle(c, c, c)?;
        pm.fill_path(&dial, &paint((0xF5, 0xF5, 0xF7), 0xFF), FillRule::Winding, Transform::identity(), None);
        for n in 0..60 {
            let a = n as f32 * PI / 30.;
            let outer = c - 2.5 * self.u() * k;
            let inner = outer - self.u() * k * if n % 5 == 0 { 4. } else { 1.8 };
            line(
                &mut pm,
                c + a.sin() * outer,
                c - a.cos() * outer,
                c + a.sin() * inner,
                c - a.cos() * inner,
                self.u() * k * if n % 5 == 0 { 1.35 } else { 0.75 },
                (25, 27, 32),
                if n % 5 == 0 { 200 } else { 105 },
            );
        }
        let fh = self.line_h(13.0 * k, 600);
        for h in 1..=12 {
            let a = h as f32 / 12.0 * 2.0 * PI;
            let rr = c - 16.5 * self.u() * k;
            let (x, y) = (c + a.sin() * rr, c - a.cos() * rr);
            self.text(&mut pm, &h.to_string(), 13.0 * k, 600, (0x1C, 0x1C, 0x1E), 0xFF, x, y - fh / 2.0, 1);
        }
        if self.faces.len() >= 3 {
            self.faces.remove(0);
        }
        self.faces.push((d, pm));
        Some(self.faces.len() - 1)
    }

    fn hand(pm: &mut Pixmap, c: (f32, f32), angle: f32, len: f32, width: f32, color: Rgb) {
        let (dx, dy) = (angle.sin(), -angle.cos());
        line(pm, c.0, c.1, c.0 + dx * len, c.1 + dy * len, width, color, 0xFF);
    }

    fn arc(pm: &mut Pixmap, c: (f32, f32), r: f32, from: f32, to: f32, width: f32, p: &Paint) {
        let steps = (((to - from).abs() / (2.0 * PI)) * 96.0).ceil().max(2.0) as i32;
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let a = from + (to - from) * i as f32 / steps as f32;
            let (x, y) = (c.0 + a.sin() * r, c.1 - a.cos() * r);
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

    /// A ring gauge: a faint track and an arc for fraction v.
    fn gauge(pm: &mut Pixmap, c: (f32, f32), r: f32, width: f32, v: f32, colr: Rgb) {
        Self::arc(pm, c, r, 0.0, 2.0 * PI, width, &paint(WHITE, 0x2C));
        if v > 0.0 {
            Self::arc(pm, c, r, 0.0, v.clamp(0.0, 1.0) * 2.0 * PI, width, &paint(colr, 0xFF));
        }
    }

    /// The glass with every tile drawn on it, and the click spots noted.
    pub(super) fn draw_all(&mut self, d: &Data) -> Option<Pixmap> {
        let mut pm = if self.light.is_some() { Pixmap::new(self.size.0, self.size.1)? } else { self.glass.clone()? };
        self.spots.clear();
        let vivid = self.cfg.glass == "vivid";
        for i in 0..self.cfg.tiles.len() {
            let r = self.rects[i];
            if vivid && self.cfg.tiles[i].kind != "weather" {
                // Vivid: every tile is a card of its own colour (weather picks the sky's)
                let (c0, c1) = Self::vivid_ends(self.cfg.tiles[i].color());
                let _ = self.scene_card(&mut pm, r, c0, c1);
            }
            match self.cfg.tiles[i].kind.as_str() {
                "clock" => self.draw_clock(&mut pm, i, r, d),
                "digital_clock" => self.draw_digital(&mut pm, i, r, d),
                "date" => self.draw_date(&mut pm, i, r, d),
                "month" => {
                    let pad = 14.0 * self.u();
                    self.month_grid(&mut pm, i, (r.0 + pad, r.1 + pad, r.2 - 2.0 * pad, r.3 - 2.0 * pad), d, true);
                }
                "battery" => self.draw_battery(&mut pm, i, r, d),
                "system" => self.draw_system(&mut pm, i, r, d),
                "storage" | "traffic" => self.draw_readout(&mut pm, i, r),
                "countdown" => self.draw_countdown(&mut pm, i, r, d),
                "now_playing" => self.draw_media(&mut pm, i, r, d),
                "ai_usage" => self.draw_ai(&mut pm, i, r, d),
                "notes" => self.draw_notes(&mut pm, i, r, d),
                "tasks" => self.draw_tasks(&mut pm, i, r, d),
                "weather" => self.draw_weather(&mut pm, i, r, d),
                "stocks" => self.draw_stocks(&mut pm, i, r, d),
                _ => {}
            }
        }

        Some(pm)
    }

    /// How much bigger than a small tile this one is (2.1 for a large tile; wide tiles keep 1).
    fn k(&self, r: (f32, f32, f32, f32)) -> f32 {
        r.2.min(r.3) / (TILE * self.u())
    }

    fn wide(r: (f32, f32, f32, f32)) -> bool {
        r.2 > r.3 * 1.5
    }

    /// The tile's accent for text and marks; white on a Vivid card, which is that colour already.
    fn accent(&self, i: usize) -> Rgb {
        if self.cfg.glass == "vivid" {
            WHITE
        } else {
            self.cfg.tiles[i].color()
        }
    }

    /// A Vivid card's two gradient ends for a tile colour, darker for light colours so white type reads.
    fn vivid_ends(c: Rgb) -> (Rgb, Rgb) {
        let lum = (0.2126 * c.0 as f32 + 0.7152 * c.1 as f32 + 0.0722 * c.2 as f32) / 255.0;
        let k = if lum > 0.55 { -0.3 } else { 0.0 };
        (Self::shade(c, if k < 0.0 { k * 0.5 } else { 0.16 }), Self::shade(c, -0.45 + k * 0.5))
    }

    fn draw_clock(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let side = w.min(h);
        let dia = side * 146.0 / 164.0;
        let c = if Self::wide(r) { (x + h / 2.0, y + h / 2.0) } else { (x + w / 2.0, y + h / 2.0) };
        if let Some(fi) = self.face(dia.round() as u32) {
            let face = &self.faces[fi].1;
            pm.draw_pixmap(
                (c.0 - dia / 2.0).round() as i32,
                (c.1 - dia / 2.0).round() as i32,
                face.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        let rr = dia / 2.0;
        let k = dia / (140.0 * u);
        let t = d.t;
        let mins = t.wMinute as f32 + t.wSecond as f32 / 60.0;
        let hours = (t.wHour % 12) as f32 + mins / 60.0;
        let dark = (0x1C, 0x1C, 0x1E);
        Self::hand(pm, c, hours / 12.0 * 2.0 * PI, rr * 0.5, 4.5 * u * k, dark);
        Self::hand(pm, c, mins / 60.0 * 2.0 * PI, rr * 0.70, 3.1 * u * k, dark);
        ring(pm, c.0, c.1, rr - 1.5 * u, 1.2 * u, (255, 255, 255), 210);
        dot(pm, c.0, c.1, 3.6 * u * k, (255, 128, 23), 0xFF);
        dot(pm, c.0, c.1, 1.6 * u * k, WHITE, 255);
        if Self::wide(r) {
            // beside the dial: the day, the time and the date
            let tx = x + h + 4.0 * u;
            let tw = w - h - 20.0 * u;
            self.text(pm, tr(DAYS[t.wDayOfWeek as usize % 7]), 12.0, 700, self.accent(i), 0xFF, tx, y + 34.0 * u, 0);
            self.text_fit(
                pm,
                &crate::i18n::hm(t.wHour, t.wMinute),
                44.0,
                300,
                WHITE,
                0xFF,
                tx - 2.0 * u,
                y + 52.0 * u,
                0,
                tw,
            );
            let date = if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
                format!("{}月{}日", t.wMonth, t.wDay)
            } else {
                format!("{} {}", t.wDay, tr(MONTHS[(t.wMonth as usize + 11) % 12]))
            };
            self.text_fit(pm, &date, 13.0, 600, WHITE, 0xB0, tx, y + h - 48.0 * u, 0, tw);
        }
    }

    fn draw_digital(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let k = self.k(r);
        let pad = 16.0 * u * k.sqrt();
        let t = d.t;
        let big = if Self::wide(r) { 64.0 } else { 46.0 * k };
        self.text(
            pm,
            tr(DAYS[t.wDayOfWeek as usize % 7]),
            12.0 * k.sqrt(),
            700,
            self.accent(i),
            0xFF,
            x + pad,
            y + pad,
            0,
        );
        let time = crate::i18n::hm(t.wHour, t.wMinute);
        // Scale a wide time such as 22:58 to fit instead of ellipsizing digits.
        let room = w - 2. * pad;
        let mut big = big;
        while big > 20. && self.text_w(&time, big, 300) > room {
            big -= 0.5;
        }
        let ty = if Self::wide(r) { y + (h - self.line_h(big, 300)) / 2.0 } else { y + pad + 24.0 * u * k };
        self.text(pm, &time, big, 300, WHITE, 0xFF, x + pad - 2.0 * u, ty, 0);
        let date = if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
            format!("{}月{}日", t.wMonth, t.wDay)
        } else {
            format!("{} {}", t.wDay, tr(MONTHS[(t.wMonth as usize + 11) % 12]))
        };
        self.text(pm, &date, 13.0 * k.sqrt(), 600, WHITE, 0xB0, x + pad, y + h - pad - 18.0 * u * k.sqrt(), 0);
    }

    fn draw_date(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let pad = 16.0 * u;
        let t = d.t;
        let acc = self.accent(i);
        let month = if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
            format!("{}年{}月", t.wYear, t.wMonth)
        } else {
            format!("{} {}", tr(MONTHS[(t.wMonth as usize + 11) % 12]), t.wYear)
        };
        if Self::wide(r) || self.k(r) > 1.5 {
            // the day on the left (or on top), the month beside (or under) it
            let wide = Self::wide(r);
            let (lw, lh) = if wide { (h, h) } else { (w, h * 0.34) };
            self.text(pm, tr(DAYS[t.wDayOfWeek as usize % 7]), 12.0, 700, acc, 0xFF, x + pad, y + pad, 0);
            self.text(pm, &t.wDay.to_string(), 58.0, 300, WHITE, 0xFF, x + pad - 3.0 * u, y + pad + 12.0 * u, 0);
            if wide {
                self.text_fit(pm, &month, 13.0, 600, WHITE, 0xB0, x + pad, y + lh - pad - 18.0 * u, 0, lw - 2.0 * pad);
                self.month_grid(pm, i, (x + lw - 4.0 * u, y + 12.0 * u, w - lw - 8.0 * u, h - 24.0 * u), d, false);
            } else {
                self.text(pm, &month, 13.0, 600, WHITE, 0xB0, x + w - pad, y + pad + 2.0 * u, 2);
                self.month_grid(pm, i, (x + pad, y + lh, w - 2.0 * pad, h - lh - pad), d, false);
            }
            return;
        }
        let mid = x + w * 0.5;
        self.text_fit(
            pm,
            tr(DAYS[t.wDayOfWeek as usize % 7]),
            15.,
            700,
            (255, 102, 91),
            255,
            mid,
            y + pad - 2. * u,
            1,
            w - 2. * pad,
        );
        self.text(pm, &t.wDay.to_string(), 76., 400, WHITE, 255, mid, y + 30. * u, 1);
        self.text_fit(pm, &month, 13., 500, WHITE, 213, mid, y + h - pad - 18. * u, 1, w - 2. * pad);
    }

    /// This month as a grid in a rect (px), today ringed in the accent; with a title row when asked.
    fn month_grid(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data, title: bool) {
        let (x, mut y, w, mut h) = r;
        let u = self.u();
        let (yy, mm, dd) = (d.t.wYear as i32, d.t.wMonth as i32, d.t.wDay as i32);
        let acc = self.accent(i);
        let cw = w / 7.0;
        let rows = 7.0; // weekday heads + up to 6 weeks
        let rh = (h - if title { 20.0 * u } else { 0.0 }) / rows;
        let fs = ((rh.min(cw) * 0.52) / u).clamp(7.5, 20.0);
        if title {
            self.text(
                pm,
                &tr(MONTHS[(mm - 1) as usize]).to_uppercase(),
                (fs * 1.05).max(11.0),
                700,
                acc,
                0xFF,
                x + 2.0 * u,
                y,
                0,
            );
            y += 20.0 * u;
            h -= 20.0 * u;
        }
        let _ = h;
        let fh = self.line_h(fs, 600);
        let heads = if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
            ["日", "一", "二", "三", "四", "五", "六"]
        } else {
            ["S", "M", "T", "W", "T", "F", "S"]
        };
        for (c, l) in heads.iter().enumerate() {
            self.text(pm, l, fs * 0.9, 600, WHITE, 0x70, x + cw * (c as f32 + 0.5), y + (rh - fh) / 2.0, 1);
        }
        let first = weekday(yy, mm, 1);
        let n = days_in(yy, mm);
        for day in 1..=n {
            let cell = first + day as usize - 1;
            let (c, row) = (cell % 7, cell / 7 + 1);
            let (cx, cy) = (x + cw * (c as f32 + 0.5), y + rh * (row as f32 + 0.5));
            let today = day == dd;
            let xmas = self.festive && mm == 12 && day == 25;
            if today {
                dot(pm, cx, cy, rh.min(cw) * 0.46, acc, 0xFF);
            } else if xmas {
                ring(pm, cx, cy, rh.min(cw) * 0.44, 1.5 * u, RED, 0xFF);
            }
            let a = if today {
                0xFF
            } else if c == 0 || c == 6 {
                0x98
            } else {
                0xE6
            };
            self.text(pm, &day.to_string(), fs, if today { 700 } else { 500 }, WHITE, a, cx, cy - fh / 2.0, 1);
        }
    }

    fn draw_battery(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let k = self.k(r);
        let pad = 16.0 * u;
        let (label, pct, v, colr) = match d.power {
            Some((p, ac, charging)) => {
                let colr = if charging || ac {
                    self.accent(i)
                } else if p <= 20 {
                    RED
                } else if p <= 40 {
                    YELLOW
                } else {
                    self.accent(i)
                };
                (
                    if charging {
                        "Charging"
                    } else if ac {
                        "Plugged In"
                    } else {
                        "Battery"
                    },
                    format!("{p}%"),
                    p as f32 / 100.0,
                    colr,
                )
            }
            None => ("AC Power", "—".to_string(), 0.0, GREEN),
        };
        if Self::wide(r) {
            let c = (x + h / 2.0, y + h / 2.0);
            Self::gauge(pm, c, 48.0 * u, 10.0 * u, v, colr);
            dot(pm, c.0, c.1, 4.0 * u, colr, if d.power.is_some_and(|p| p.1) { 0xFF } else { 0 });
            let tx = x + h + 4.0 * u;
            self.text(pm, &pct, 40.0, 300, WHITE, 0xFF, tx, y + 40.0 * u, 0);
            self.text_fit(pm, tr(label), 14.0, 600, WHITE, 0xB8, tx, y + 96.0 * u, 0, w - h - pad);
            return;
        }
        let c = (x + w / 2.0, y + h / 2.0 - 10.0 * u * k);
        Self::gauge(pm, c, 44.0 * u * k, 9.0 * u * k, v, colr);
        let fh = self.line_h(24.0 * k, 600);
        self.text(pm, &pct, 24.0 * k, 600, WHITE, 0xFF, c.0, c.1 - fh / 2.0, 1);
        self.text(
            pm,
            tr(label),
            12.5 * k.sqrt(),
            600,
            WHITE,
            0xB0,
            c.0,
            y + h - pad * k.sqrt() - 16.0 * u * k.sqrt(),
            1,
        );
    }

    fn draw_readout(&self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32)) {
        let (x, y, w, h) = r;
        let u = self.u();
        let k = self.k(r).sqrt();
        let p = 15. * u * k;
        let bw = w - 2. * p;
        let net = self.cfg.tiles[i].kind == "traffic";
        self.text(pm, tr(if net { "Network Speed" } else { "Volumes" }), 13. * k, 700, WHITE, 245, x + p, y + p, 0);
        if net {
            let across = Self::wide(r);
            let cell = if across { bw / 2. } else { bw };
            for (n, (title, color)) in [("Incoming", BLUE), ("Outgoing", PURPLE)].into_iter().enumerate() {
                let left = x + p + if across { cell * n as f32 } else { 0. };
                let top =
                    y + p + if across { 45. * u } else { 26. * k * u + n as f32 * (h - 2. * p - 26. * u * k) * 0.5 };
                let value = self
                    .rate
                    .map(|v| {
                        let mut speed = v[n] as f64;
                        let mut unit = "B/s";
                        for suffix in ["KB/s", "MB/s", "GB/s"] {
                            if speed < 1000. {
                                break;
                            }
                            speed /= 1000.;
                            unit = suffix;
                        }
                        if speed >= 100. {
                            format!("{speed:.0} {unit}")
                        } else {
                            format!("{speed:.1} {unit}")
                        }
                    })
                    .unwrap_or_else(|| "—".into());
                dot(pm, left + 4. * u * k, top + 8. * u * k, 3.5 * u * k, color, 255);
                self.text(pm, tr(title), 11.5 * k, 600, WHITE, 195, left + 13. * u * k, top, 0);
                self.text_fit(pm, &value, 20. * k, 600, WHITE, 255, left, top + 17. * u * k, 0, cell - 4. * u);
            }
        } else {
            let limit = if h > 250. * u { 5 } else { 3 };
            let count = self.disks.len().min(limit);
            if count == 0 {
                self.text(pm, "—", 20., 600, WHITE, 180, x + w / 2., y + h / 2., 1);
                return;
            }
            let step = (h - 2. * p - 24. * u * k) / count as f32;
            if self.disks.len() > limit {
                self.text(pm, &format!("+{}", self.disks.len() - limit), 12. * k, 600, WHITE, 200, x + w - p, y + p, 2);
            }
            for (j, &(drive, free, total)) in self.disks.iter().take(count).enumerate() {
                let top = y + p + 24. * u * k + step * j as f32 + (step - 32. * u * k).max(0.) * 0.5;
                let used = total.saturating_sub(free);
                let ratio = used as f32 / total as f32;
                let label = if bw > 200. * u {
                    format!("{:.1} / {:.0} GB", used as f64 / 1e9, total as f64 / 1e9)
                } else {
                    format!("{:.0}%", 100. * ratio)
                };
                self.text(pm, &format!("{drive}:"), 12. * k, 700, WHITE, 245, x + p, top, 0);
                self.text(pm, &label, 11.5 * k, 500, WHITE, 220, x + w - p, top, 2);
                let by = top + 19. * u * k;
                let bh = 6. * u * k;
                fill_rr(pm, x + p, by, bw, bh, bh / 2., WHITE, 46);
                if used > 0 {
                    fill_rr(
                        pm,
                        x + p,
                        by,
                        (bw * ratio).max(bh),
                        bh,
                        bh / 2.,
                        if ratio > 0.9 { ORANGE } else { self.accent(i) },
                        255,
                    );
                }
            }
        }
    }

    fn draw_system(&mut self, pm: &mut Pixmap, _i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let pad = 16.0 * u;
        let rows = [("CPU", d.cpu, BLUE), ("Memory", d.mem, PURPLE), ("Disk C:", d.dsk, ORANGE)];
        if Self::wide(r) {
            // three rings side by side
            let cw = (w - 2.0 * pad) / 3.0;
            let rr = ((h - 64.0 * u) / 2.0).min(cw / 2.0 - 8.0 * u);
            for (n, (name, v, colr)) in rows.iter().enumerate() {
                let c = (x + pad + cw * (n as f32 + 0.5), y + pad + 8.0 * u + rr);
                Self::gauge(pm, c, rr, 8.0 * u, *v, *colr);
                let fh = self.line_h(17.0, 600);
                self.text(
                    pm,
                    &format!("{:.0}%", v.clamp(0.0, 1.0) * 100.0),
                    17.0,
                    600,
                    WHITE,
                    0xFF,
                    c.0,
                    c.1 - fh / 2.0,
                    1,
                );
                self.text(pm, tr(name), 12.0, 600, WHITE, 0xB8, c.0, y + h - pad - 16.0 * u, 1);
            }
            return;
        }
        let k = self.k(r).sqrt();
        self.text(pm, tr("System"), 13.0 * k, 700, WHITE, 0xF0, x + pad, y + pad - 2.0 * u, 0);
        let bw = w - 2.0 * pad;
        let step = (h - 2.0 * pad - 26.0 * u * k) / 3.0;
        let mut ry = y + pad + 26.0 * u * k;
        for (name, v, colr) in rows {
            let v = v.clamp(0.0, 1.0);
            self.text(pm, tr(name), 11.5 * k, 600, WHITE, 0xC0, x + pad, ry, 0);
            self.text(pm, &format!("{:.0}%", v * 100.0), 11.5 * k, 600, WHITE, 0xF0, x + w - pad, ry, 2);
            let by = ry + 18.0 * u * k;
            let bh = 5.0 * u * k;
            fill_rr(pm, x + pad, by, bw, bh, bh / 2.0, WHITE, 0x34);
            if v > 0. {
                fill_rr(pm, x + pad, by, bw * v, bh, (bw * v).min(bh) * 0.5, colr, 0xFF);
            }
            ry += step;
        }
    }

    fn draw_countdown(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let k = self.k(r);
        let pad = 16.0 * u * k.sqrt();
        let tile = &self.cfg.tiles[i];
        let today = (d.t.wYear as i32, d.t.wMonth as i32, d.t.wDay as i32);
        let label = if tile.text.trim().is_empty() {
            if tile.date.trim().is_empty() {
                tr("Christmas").to_string()
            } else {
                tr("Countdown").to_string()
            }
        } else {
            tile.text.trim().to_string()
        };
        let acc = self.accent(i);
        let Some((ty, tm, td)) = countdown_target(&tile.date, today) else {
            self.text_fit(pm, &label.to_uppercase(), 12.0, 700, acc, 0xFF, x + pad, y + pad, 0, w - 2.0 * pad);
            for (n, l) in self.wrap(tr("Set a date in Edit Widgets"), 13.0, 500, w - 2.0 * pad, 3).iter().enumerate() {
                self.text(pm, l, 13.0, 500, WHITE, 0xC0, x + pad, y + pad + (26.0 + 18.0 * n as f32) * u, 0);
            }
            return;
        };
        let days = civil(ty, tm, td) - civil(today.0, today.1, today.2);
        let (num, unit) = match days {
            0 => (tr("Today").to_string(), String::new()),
            1 => ("1".into(), tr("day to go").to_string()),
            -1 => ("1".into(), tr("day ago").to_string()),
            n if n > 0 => (n.to_string(), tr("days to go").to_string()),
            n => ((-n).to_string(), tr("days ago").to_string()),
        };
        let when = if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
            format!("{ty}年{tm}月{td}日")
        } else {
            format!("{td} {} {ty}", tr(MONTHS[(tm - 1) as usize]))
        };
        if Self::wide(r) {
            let nw = self.text(
                pm,
                &num,
                64.0,
                300,
                WHITE,
                0xFF,
                x + pad - 2.0 * u,
                y + (h - self.line_h(64.0, 300)) / 2.0 - 6.0 * u,
                0,
            );
            let tx = x + pad + nw + 16.0 * u;
            let tw = w - (tx - x) - pad;
            self.text_fit(pm, &label.to_uppercase(), 12.0, 700, acc, 0xFF, tx, y + 44.0 * u, 0, tw);
            self.text_fit(pm, &unit, 15.0, 600, WHITE, 0xF0, tx, y + 64.0 * u, 0, tw);
            self.text_fit(pm, &when, 12.5, 500, WHITE, 0xA0, tx, y + 88.0 * u, 0, tw);
            return;
        }
        self.text_fit(pm, &label.to_uppercase(), 12.0 * k.sqrt(), 700, acc, 0xFF, x + pad, y + pad, 0, w - 2.0 * pad);
        let big = if days == 0 { 34.0 } else { 58.0 } * k;
        self.text_fit(pm, &num, big, 300, WHITE, 0xFF, x + pad - 3.0 * u, y + pad + 12.0 * u * k, 0, w - 2.0 * pad);
        let fk = k.sqrt();
        self.text_fit(pm, &unit, 13.0 * fk, 600, WHITE, 0xD8, x + pad, y + h - pad - 36.0 * u * fk, 0, w - 2.0 * pad);
        self.text_fit(pm, &when, 12.0 * fk, 500, WHITE, 0x90, x + pad, y + h - pad - 17.0 * u * fk, 0, w - 2.0 * pad);
    }

    /// An image filling a square, cropped to cover it, with round corners.
    fn art(pm: &mut Pixmap, img: &Pixmap, x: f32, y: f32, side: f32, r: f32) {
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        let sc = side / iw.min(ih);
        let (ox, oy) = (x - (iw * sc - side) / 2.0, y - (ih * sc - side) / 2.0);
        let tf = Transform::from_row(sc, 0.0, 0.0, sc, ox, oy);
        let shader = Pattern::new(img.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, 1.0, tf);
        let p = Paint { shader, anti_alias: true, ..Default::default() };
        if let Some(path) = gfx::rrect(x, y, side, side, r) {
            pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
        }
    }

    fn media_button(&mut self, pm: &mut Pixmap, i: usize, which: u8, cx: f32, cy: f32, dip: f32, playing: bool) {
        let g = match which {
            0 => '\u{E892}',
            2 => '\u{E893}',
            _ if playing => '\u{E769}',
            _ => '\u{E768}',
        };
        // 与进度条未播轨道同色系的柔和半透明白，不刺眼突兀
        self.glyph(pm, g, dip, WHITE, 0x5C, cx, cy);
        let hs = 18.0 * self.u();
        self.spots.push(Spot { tile: i, hit: Hit::Media(which), r: (cx - hs, cy - hs, 2.0 * hs, 2.0 * hs) });
    }

    fn queue_button(&mut self, pm: &mut Pixmap, i: usize, cx: f32, cy: f32, active: bool, hi: Rgb) {
        let u = self.u();
        let (c, a) = if active { (hi, 0xEE) } else { (WHITE, 0x5C) };
        let bw = 13.5 * u;
        let bh = 1.8 * u;
        let gap = 4.4 * u;
        let bx = cx - bw / 2.0;
        for row in [-1.0f32, 0.0, 1.0] {
            fill_rr(pm, bx, cy + row * gap - bh / 2.0, bw, bh, bh / 2.0, c, a);
        }
        let hs = 16.0 * u;
        self.spots.push(Spot { tile: i, hit: Hit::Queue, r: (cx - hs, cy - hs, 2.0 * hs, 2.0 * hs) });
    }

    fn draw_media(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let pad = 16.0 * u;
        let acc = self.accent(i);
        let Some(m) = &d.media else {
            self.text(pm, &tr("Now Playing").to_uppercase(), 12.0, 700, acc, 0xFF, x + pad, y + pad, 0);
            self.glyph(pm, '\u{E8D6}', 34.0 * self.k(r).sqrt(), WHITE, 0x60, x + w / 2.0, y + h / 2.0 + 4.0 * u);
            self.text(pm, tr("Not Playing"), 13.0, 600, WHITE, 0x90, x + w / 2.0, y + h - pad - 18.0 * u, 1);
            return;
        };
        let art_or_note = |me: &Self, pm: &mut Pixmap, ax: f32, ay: f32, side: f32| match &m.art {
            Some(img) => Self::art(pm, img, ax, ay, side, side * 0.14),
            None => {
                fill_rr(pm, ax, ay, side, side, side * 0.14, acc, 0xD0);
                me.glyph(pm, '\u{E8D6}', side / u * 0.42, WHITE, 0xF0, ax + side / 2.0, ay + side / 2.0);
            }
        };
        // 若用户在编辑小组件里选中了自定义颜色圆点（如蓝色），直接用该色柔亮版高亮歌词；默认(0)则跟随设置里的歌词高亮颜色
        let lyric_hi: Rgb = if self.cfg.tiles[i].accent != 0 {
            Self::shade(self.accent(i), 0.36)
        } else {
            d.lyric_color
        };
        let queue_open = super::queue_panel::is_open();
        let lscale = (d.lyric_size as f32 / 100.0).clamp(0.60, 1.40);
        let ly = d.media_lyrics.as_ref();
        if Self::wide(r) {
            let side = h - 2.0 * pad;
            art_or_note(self, pm, x + pad, y + pad, side);
            let tx = x + pad + side + 12.0 * u;
            let tw = x + w - pad - tx + 2.0 * u;
            let has_lyrics = ly.is_some_and(|(_, lines, _)| !lines.is_empty());
            if has_lyrics {
                let (prog, lines, active) = ly.unwrap();
                self.text_fit(pm, &m.title, 13.5, 700, WHITE, 0xFF, tx, y + pad - 3.0 * u, 0, tw);
                self.text_fit(pm, &m.artist, 10.5, 500, WHITE, 0x9C, tx, y + pad + 15.0 * u, 0, tw);

                // 细进度条 + 左对齐的柔和播放控制按钮 + 右侧 ≡ 播放列表按钮
                let bar_y = y + h - pad - 29.0 * u;
                fill_rr(pm, tx, bar_y, tw, 2.4 * u, 1.2 * u, WHITE, 0x26);
                fill_rr(pm, tx, bar_y, (tw * prog.clamp(0.0, 1.0)).max(2.4 * u), 2.4 * u, 1.2 * u, lyric_hi, 0xCC);
                let cy = y + h - pad - 10.0 * u;
                if m.can(0) {
                    self.media_button(pm, i, 0, tx + 7.5 * u, cy, 15.5, m.playing);
                }
                if m.can(1) {
                    self.media_button(pm, i, 1, tx + 44.0 * u, cy, 19.5, m.playing);
                }
                if m.can(2) {
                    self.media_button(pm, i, 2, tx + 80.5 * u, cy, 15.5, m.playing);
                }
                // 右对齐进度条右端（≡ 宽 13.5u，半宽 6.75u）
                self.queue_button(pm, i, tx + tw - 6.75 * u, cy, queue_open, lyric_hi);

                // 中间同步歌词区：长句自动回行（单句最多 2 行，总视觉行数最多 4 行）
                let ly_top = y + pad + 31.0 * u;
                let ly_bot = bar_y - 4.0 * u;
                let avail_h = (ly_bot - ly_top).max(24.0 * u);
                let sz1 = (11.2 * lscale).clamp(8.5, 15.5);
                let sz2 = (10.2 * lscale).clamp(8.0, 14.0);
                let lh1 = (sz1 + 3.4) * u;
                let lh2 = (sz2 + 3.2) * u;
                let para_gap = 3.5 * u;
                let cur_i = active.unwrap_or(0).min(lines.len().saturating_sub(1));
                let l1 = &lines[cur_i];
                let l2 = lines.get(cur_i + 1).map(String::as_str);

                let text_w = (tw - 6.5 * u).max(40.0 * u);
                let max_vis = ((avail_h / lh2).floor() as usize).clamp(2, 4);
                let max_l1 = if max_vis >= 3 { 2 } else { 1 };
                let w1 = self.wrap(l1, sz1, 700, text_w, max_l1);
                let used_h = w1.len() as f32 * lh1;
                let rem_lines = max_vis
                    .saturating_sub(w1.len())
                    .min(((avail_h - used_h - para_gap).max(0.0) / lh2).floor() as usize)
                    .min(2);
                let w2 = match l2 {
                    Some(next_line) if rem_lines > 0 => self.wrap(next_line, sz2, 400, text_w, rem_lines),
                    _ => Vec::new(),
                };
                let block_h =
                    w1.len() as f32 * lh1 + if w2.is_empty() { 0.0 } else { para_gap + w2.len() as f32 * lh2 };
                let mut cur_y = ly_top + ((avail_h - block_h) * 0.5).max(0.0);

                if active.is_some() {
                    let bar_h = (w1.len() as f32 * lh1 - 3.5 * u).max(10.0 * u);
                    fill_rr(pm, tx, cur_y + 2.0 * u, 2.4 * u, bar_h, 1.2 * u, lyric_hi, 0xEC);
                }
                for seg in &w1 {
                    let (col_l, wgt, alp) = if active.is_some() { (lyric_hi, 700, 0xFF) } else { (WHITE, 500, 0x96) };
                    self.text(pm, seg, sz1, wgt, col_l, alp, tx + 6.5 * u, cur_y, 0);
                    cur_y += lh1;
                }
                if !w2.is_empty() {
                    cur_y += para_gap;
                    for seg in &w2 {
                        self.text(pm, seg, sz2, 400, WHITE, 0x76, tx + 6.5 * u, cur_y, 0);
                        cur_y += lh2;
                    }
                }
            } else {
                self.text_fit(pm, &m.title, 15.0, 700, WHITE, 0xFF, tx, y + pad + 6.0 * u, 0, tw);
                self.text_fit(pm, &m.artist, 13.0, 500, WHITE, 0xB0, tx, y + pad + 28.0 * u, 0, tw);
                let cy = y + h - pad - 20.0 * u;
                if m.can(0) {
                    self.media_button(pm, i, 0, tx + 7.5 * u, cy, 16.5, m.playing);
                }
                if m.can(1) {
                    self.media_button(pm, i, 1, tx + 44.0 * u, cy, 21.0, m.playing);
                }
                if m.can(2) {
                    self.media_button(pm, i, 2, tx + 80.5 * u, cy, 16.5, m.playing);
                }
                self.queue_button(pm, i, tx + tw - 6.75 * u, cy, queue_open, lyric_hi);
            }
            return;
        }
        if self.k(r) > 1.5 {
            // 2x2 / 3x2 / 4x2 大卡：上半 2x1 放封面、曲名、进度条与左对齐播放控制 + ≡，下半放自动回行的多行滚动高亮歌词
            let top_h = (138.0 * u).min(h * 0.44);
            let side = (top_h - 14.0 * u).clamp(84.0 * u, 118.0 * u);
            let ay = y + pad;
            art_or_note(self, pm, x + pad, ay, side);
            let tx = x + pad + side + 14.0 * u;
            let tw = x + w - pad - tx;
            self.text_fit(pm, &m.title, 15.5, 700, WHITE, 0xFF, tx, ay + 2.0 * u, 0, tw);
            self.text_fit(pm, &m.artist, 12.5, 500, WHITE, 0xA8, tx, ay + 24.0 * u, 0, tw);

            let prog = ly.map_or(0.0, |(p, _, _)| *p);
            let bar_y = ay + side - 44.0 * u;
            fill_rr(pm, tx, bar_y, tw, 3.0 * u, 1.5 * u, WHITE, 0x26);
            if prog > 0.0 {
                fill_rr(pm, tx, bar_y, (tw * prog.clamp(0.0, 1.0)).max(3.0 * u), 3.0 * u, 1.5 * u, lyric_hi, 0xD0);
            }
            let cy = ay + side - 16.0 * u;
            if m.can(0) {
                self.media_button(pm, i, 0, tx + 7.5 * u, cy, 16.5, m.playing);
            }
            if m.can(1) {
                self.media_button(pm, i, 1, tx + 44.0 * u, cy, 21.0, m.playing);
            }
            if m.can(2) {
                self.media_button(pm, i, 2, tx + 80.5 * u, cy, 16.5, m.playing);
            }
            self.queue_button(pm, i, tx + tw - 6.75 * u, cy, queue_open, lyric_hi);

            // 分隔线 + 下半区歌词面板（自动回行，每句最多 2 行，按可用高度动态排布）
            let div_y = ay + side + 14.0 * u;
            line(pm, x + pad, div_y, x + w - pad, div_y, (1.0 * u).max(1.0), WHITE, 0x1E);
            let ly_top = div_y + 8.0 * u;
            let ly_h = (y + h - pad - ly_top).max(40.0 * u);
            let ly_w = w - 2.0 * pad;
            let text_w = (ly_w - 10.0 * u).max(60.0 * u);
            let zh = crate::i18n::lang() == crate::i18n::Lang::ZhCn;

            if let Some((_, lines, active)) = ly.filter(|(_, lines, _)| !lines.is_empty()) {
                let sz_act = (12.8 * lscale).clamp(9.0, 17.5);
                let sz_dim = (11.5 * lscale).clamp(8.5, 15.5);
                let lh_act = (sz_act + 4.2) * u;
                let lh_dim = (sz_dim + 4.0) * u;
                let item_gap = 6.0 * u;
                let cur = active.unwrap_or(0).min(lines.len() - 1);

                // 先包裹当前句，再按高度预算尝试放入前 1 句与后续若干句
                let wrap_entry = |idx: usize| -> (usize, bool, Vec<String>, f32) {
                    let is_act = *active == Some(idx);
                    let (sz, wgt, lh) = if is_act { (sz_act, 700, lh_act) } else { (sz_dim, 500, lh_dim) };
                    let wrapped = self.wrap(&lines[idx], sz, wgt, text_w, 2);
                    let box_h = wrapped.len() as f32 * lh + if is_act { 8.0 * u } else { 2.0 * u };
                    (idx, is_act, wrapped, box_h)
                };

                let mut entries = vec![wrap_entry(cur)];
                let mut total_h = entries[0].3;

                if cur > 0 {
                    let prev = wrap_entry(cur - 1);
                    if total_h + item_gap + prev.3 <= ly_h {
                        total_h += item_gap + prev.3;
                        entries.insert(0, prev);
                    }
                }
                let mut next_i = cur + 1;
                while next_i < lines.len() {
                    let nxt = wrap_entry(next_i);
                    if total_h + item_gap + nxt.3 > ly_h {
                        break;
                    }
                    total_h += item_gap + nxt.3;
                    entries.push(nxt);
                    next_i += 1;
                }
                // 如果下方句少，还可把前面更早的一句补进来
                let mut prev_i = entries[0].0;
                while prev_i > 0 {
                    let earlier = wrap_entry(prev_i - 1);
                    if total_h + item_gap + earlier.3 > ly_h {
                        break;
                    }
                    total_h += item_gap + earlier.3;
                    entries.insert(0, earlier);
                    prev_i -= 1;
                }

                let mut ry = ly_top + ((ly_h - total_h) * 0.5).max(0.0);
                for (real_idx, is_active, segs, box_h) in entries {
                    if is_active {
                        fill_rr(pm, x + pad - 4.0 * u, ry, ly_w + 8.0 * u, box_h, 8.0 * u, lyric_hi, 0x1F);
                        fill_rr(pm, x + pad, ry + 4.0 * u, 2.8 * u, (box_h - 8.0 * u).max(8.0 * u), 1.4 * u, lyric_hi, 0xEE);
                        let mut ty = ry + 4.0 * u;
                        for seg in &segs {
                            self.text(pm, seg, sz_act, 700, lyric_hi, 0xFF, x + pad + 9.0 * u, ty, 0);
                            ty += lh_act;
                        }
                    } else {
                        let dist = real_idx.abs_diff(cur);
                        let alpha = match dist {
                            1 => 0x86,
                            2 => 0x5E,
                            _ => 0x42,
                        };
                        let mut ty = ry + 1.0 * u;
                        for seg in &segs {
                            self.text(pm, seg, sz_dim, 500, WHITE, alpha, x + pad + 9.0 * u, ty, 0);
                            ty += lh_dim;
                        }
                    }
                    ry += box_h + item_gap;
                }
            } else {
                let msg = if zh { "暂无同步歌词" } else { "No synced lyrics" };
                self.text_fit(pm, msg, 12.0, 500, WHITE, 0x6C, x + w / 2.0, ly_top + ly_h * 0.42, 1, ly_w);
            }
            return;
        }
        let side = 58.0 * u;
        art_or_note(self, pm, x + pad, y + pad, side);
        let (bx, by) = (x + w - pad - 18.0 * u, y + pad + 18.0 * u);
        dot(pm, bx, by, 18.0 * u, WHITE, 0x24);
        if m.can(1) {
            self.media_button(pm, i, 1, bx, by, 15.0, m.playing);
        }
        self.text_fit(pm, &m.title, 13.0, 700, WHITE, 0xFF, x + pad, y + h - pad - 38.0 * u, 0, w - 2.0 * pad);
        self.text_fit(pm, &m.artist, 12.0, 500, WHITE, 0xB0, x + pad, y + h - pad - 19.0 * u, 0, w - 2.0 * pad);
    }

    fn draw_ai(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let pad = 16.0 * u;
        let acc = self.accent(i);
        self.text(pm, &tr("AI Usage").to_uppercase(), 12.0, 700, acc, 0xFF, x + pad, y + pad, 0);
        let Some(s) = &d.ai else {
            let msg = tr("Turn on AI usage in the menu bar settings");
            for (n, l) in self.wrap(msg, 13.0, 500, w - 2.0 * pad, 4).iter().enumerate() {
                self.text(pm, l, 13.0, 500, WHITE, 0xC0, x + pad, y + pad + (26.0 + 18.0 * n as f32) * u, 0);
            }
            return;
        };
        // every known limit, the fullest first
        let mut limits: Vec<(String, f64)> = s
            .providers()
            .flat_map(|p| p.limits.iter().map(move |l| (format!("{} {}", p.name, tr(&l.label)), l.used)))
            .collect();
        limits.sort_by(|a, b| b.1.total_cmp(&a.1));
        let level = |v: f64| {
            if v >= 90.0 {
                RED
            } else if v >= 70.0 {
                YELLOW
            } else {
                acc
            }
        };
        let today: u64 = s.providers().map(|p| p.today).sum();
        let ring_at = |me: &mut Self, pm: &mut Pixmap, c: (f32, f32), rr: f32| match limits.first() {
            Some((_, v)) => {
                Self::gauge(pm, c, rr, 9.0 * u, (*v / 100.0) as f32, level(*v));
                let fh = me.line_h(22.0, 600);
                me.text(pm, &format!("{v:.0}%"), 22.0, 600, WHITE, 0xFF, c.0, c.1 - fh / 2.0, 1);
            }
            None => {
                Self::gauge(pm, c, rr, 9.0 * u, 0.0, acc);
                let fh = me.line_h(18.0, 600);
                me.text(pm, &crate::ai_usage::compact(today as f64), 18.0, 600, WHITE, 0xFF, c.0, c.1 - fh / 2.0, 1);
            }
        };
        if Self::wide(r) || self.k(r) > 1.5 {
            let wide = Self::wide(r);
            let rr = 40.0 * u;
            let c = if wide {
                (x + pad + rr + 4.0 * u, y + h / 2.0 + 8.0 * u)
            } else {
                (x + w / 2.0, y + pad + 30.0 * u + rr)
            };
            ring_at(self, pm, c, rr);
            let (lx, mut ly, lw) = if wide {
                (c.0 + rr + 22.0 * u, y + pad + 26.0 * u, x + w - pad - (c.0 + rr + 22.0 * u))
            } else {
                (x + pad, c.1 + rr + 24.0 * u, w - 2.0 * pad)
            };
            let max = ((y + h - pad - ly) / (30.0 * u)).floor().max(0.0) as usize;
            if limits.is_empty() {
                self.text_fit(
                    pm,
                    &crate::i18n::fmt!(
                        "{0} {1}",
                        "{1}：{0}",
                        crate::ai_usage::compact(today as f64),
                        tr("tokens today")
                    ),
                    13.0,
                    600,
                    WHITE,
                    0xD0,
                    lx,
                    ly,
                    0,
                    lw,
                );
            }
            for (name, v) in limits.iter().take(max) {
                self.text_fit(pm, name, 11.5, 600, WHITE, 0xC0, lx, ly, 0, lw - 40.0 * u);
                self.text(pm, &format!("{v:.0}%"), 11.5, 600, WHITE, 0xF0, lx + lw, ly, 2);
                let bh = 5.0 * u;
                fill_rr(pm, lx, ly + 18.0 * u, lw, bh, bh / 2.0, WHITE, 0x2C);
                fill_rr(
                    pm,
                    lx,
                    ly + 18.0 * u,
                    (lw * (*v / 100.0).clamp(0.0, 1.0) as f32).max(bh),
                    bh,
                    bh / 2.0,
                    level(*v),
                    0xFF,
                );
                ly += 30.0 * u;
            }
            return;
        }
        let c = (x + w / 2.0, y + h / 2.0 + 2.0 * u);
        ring_at(self, pm, c, 38.0 * u);
        let label = match limits.first() {
            Some((n, _)) => n.clone(),
            None => tr("tokens today").to_string(),
        };
        self.text_fit(pm, &label, 12.0, 600, WHITE, 0xB0, x + w / 2.0, y + h - pad - 15.0 * u, 1, w - 2.0 * pad);
    }

    fn draw_notes(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let pad = 16.0 * u;
        self.text(pm, tr("Notes"), 13.0, 700, self.accent(i), 0xFF, x + pad, y + pad - 2.0 * u, 0);
        let body = d.notes.trim();
        let lh = 18.5 * u;
        let top = y + pad + 24.0 * u;
        if body.is_empty() {
            self.text(pm, tr("Click to write a note"), 13.0, 500, WHITE, 0x80, x + pad, top, 0);
            return;
        }
        let max = ((y + h - pad - top) / lh).floor().max(1.0) as usize;
        for (n, l) in self.wrap(body, 13.0, 500, w - 2.0 * pad, max).iter().enumerate() {
            self.text(pm, l, 13.0, 500, WHITE, 0xE6, x + pad, top + n as f32 * lh, 0);
        }
    }

    fn draw_tasks(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let pad = 16.0 * u;
        let acc = self.accent(i);
        self.text(pm, tr("Tasks"), 13.0, 700, acc, 0xFF, x + pad, y + pad - 2.0 * u, 0);
        let done = d.tasks.iter().filter(|t| t.0).count();
        if !d.tasks.is_empty() {
            self.text(
                pm,
                &format!("{done}/{}", d.tasks.len()),
                12.0,
                600,
                WHITE,
                0x90,
                x + w - pad,
                y + pad - 1.0 * u,
                2,
            );
        }
        let rh = 25.0 * u;
        let top = y + pad + 24.0 * u;
        if d.tasks.is_empty() {
            for (n, l) in self.wrap(tr("Click to add tasks"), 13.0, 500, w - 2.0 * pad, 3).iter().enumerate() {
                self.text(pm, l, 13.0, 500, WHITE, 0x80, x + pad, top + n as f32 * 18.0 * u, 0);
            }
            return;
        }
        let fit = ((y + h - pad * 0.6 - top) / rh).floor().max(1.0) as usize;
        let show = if d.tasks.len() > fit { fit - 1 } else { d.tasks.len() };
        let fh = self.line_h(13.0, 500);
        for (n, (ok, text)) in d.tasks.iter().take(show).enumerate() {
            let ry = top + n as f32 * rh;
            let (cx, cy) = (x + pad + 8.0 * u, ry + rh / 2.0 - 2.0 * u);
            if *ok {
                dot(pm, cx, cy, 8.0 * u, acc, 0xFF);
                line(pm, cx - 3.6 * u, cy + 0.2 * u, cx - 1.0 * u, cy + 2.8 * u, 1.8 * u, WHITE, 0xFF);
                line(pm, cx - 1.0 * u, cy + 2.8 * u, cx + 3.8 * u, cy - 2.6 * u, 1.8 * u, WHITE, 0xFF);
            } else {
                ring(pm, cx, cy, 7.4 * u, 1.5 * u, WHITE, 0x90);
            }
            let tx = x + pad + 24.0 * u;
            let tw = self.text_fit(
                pm,
                text,
                13.0,
                500,
                WHITE,
                if *ok { 0x78 } else { 0xEE },
                tx,
                cy - fh / 2.0,
                0,
                x + w - pad - tx,
            );
            if *ok {
                line(pm, tx, cy + 0.5 * u, tx + tw, cy + 0.5 * u, 1.0 * u, WHITE, 0x78);
            }
            self.spots.push(Spot { tile: i, hit: Hit::Task(n, d.task_version), r: (x + pad * 0.5, ry, w - pad, rh) });
        }
        if show < d.tasks.len() {
            let ry = top + show as f32 * rh;
            self.text(
                pm,
                &if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
                    format!("还有 {} 项", d.tasks.len() - show)
                } else {
                    format!("+{} {}", d.tasks.len() - show, tr("more"))
                },
                12.0,
                600,
                WHITE,
                0x90,
                x + pad + 24.0 * u,
                ry + rh / 2.0 - 2.0 * u - fh / 2.0,
                0,
            );
        }
    }

    /// A small weather picture centred at (cx, cy), about sz px across.
    // ------------------------------------------------------------------ the design kit
    // Shared by the remade widgets: a scene card (its own colour instead of glass, for widgets that are a
    // picture of something, like the sky), gloss, soft light, and art with volume rather than flat shapes.

    /// A vertical-ish gradient paint from c0 (top-left) to c1 (bottom-right) over a rect.
    fn grad(r: (f32, f32, f32, f32), c0: Rgb, c1: Rgb) -> Option<Paint<'static>> {
        let mut p = Paint { anti_alias: true, ..Default::default() };
        p.shader = LinearGradient::new(
            Point::from_xy(r.0, r.1),
            Point::from_xy(r.0 + r.2 * 0.35, r.1 + r.3),
            vec![GradientStop::new(0.0, col(c0, 0xFF)), GradientStop::new(1.0, col(c1, 0xFF))],
            SpreadMode::Pad,
            Transform::identity(),
        )?;
        Some(p)
    }

    /// Soft round light: \`c\` at \`a\` in the centre, gone at radius \`rad\`.
    fn glow(pm: &mut Pixmap, clip: &tiny_skia::Path, cx: f32, cy: f32, rad: f32, c: Rgb, a: u8) {
        let mut p = Paint { anti_alias: true, ..Default::default() };
        if let Some(sh) = RadialGradient::new(
            Point::from_xy(cx, cy),
            Point::from_xy(cx, cy),
            rad,
            vec![
                GradientStop::new(0.0, col(c, a)),
                GradientStop::new(0.45, col(c, a / 3)),
                GradientStop::new(1.0, col(c, 0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            p.shader = sh;
            pm.fill_path(clip, &p, FillRule::Winding, Transform::identity(), None);
        }
    }

    /// A scene card over the tile's glass: gradient body, light from the top, a fine top-lit rim.
    fn scene_card(&self, pm: &mut Pixmap, r: (f32, f32, f32, f32), c0: Rgb, c1: Rgb) -> Option<tiny_skia::Path> {
        let u = self.u();
        let body = gfx::rrect(r.0, r.1, r.2, r.3, RADIUS * u)?;
        pm.fill_path(&body, &Self::grad(r, c0, c1)?, FillRule::Winding, Transform::identity(), None);
        let mut gloss = Paint { anti_alias: true, ..Default::default() };
        gloss.shader = LinearGradient::new(
            Point::from_xy(0.0, r.1),
            Point::from_xy(0.0, r.1 + r.3),
            vec![
                GradientStop::new(0.0, col(WHITE, 0x2A)),
                GradientStop::new(0.38, col(WHITE, 0x00)),
                GradientStop::new(0.8, col((0, 0, 0), 0x00)),
                GradientStop::new(1.0, col((0, 0, 0), 0x22)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )?;
        pm.fill_path(&body, &gloss, FillRule::Winding, Transform::identity(), None);
        let mut rim = Paint { anti_alias: true, ..Default::default() };
        rim.shader = LinearGradient::new(
            Point::from_xy(0.0, r.1),
            Point::from_xy(0.0, r.1 + r.3),
            vec![
                GradientStop::new(0.0, col(WHITE, 0x70)),
                GradientStop::new(0.35, col(WHITE, 0x14)),
                GradientStop::new(1.0, col(WHITE, 0x26)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        )?;
        pm.stroke_path(
            &body,
            &rim,
            &Stroke { width: (u * 0.9).max(1.0), ..Default::default() },
            Transform::identity(),
            None,
        );
        Some(body)
    }

    /// `c` lighter (k > 0, towards white) or darker (k < 0, towards black).
    pub(super) fn shade(c: Rgb, k: f32) -> Rgb {
        let f = |v: u8| if k >= 0.0 { v as f32 + (255.0 - v as f32) * k } else { v as f32 * (1.0 + k) };
        (f(c.0).round() as u8, f(c.1).round() as u8, f(c.2).round() as u8)
    }

    /// The sky for a weather code: (top-left, bottom-right, light colour).
    fn sky(pic: u8, day: bool) -> (Rgb, Rgb, Rgb) {
        match (pic, day) {
            (0, true) => ((0x5C, 0xB4, 0xFF), (0x1F, 0x67, 0xE0), (0xFF, 0xE2, 0x8A)),
            (1, true) => ((0x6A, 0xAE, 0xF2), (0x2C, 0x6A, 0xCB), (0xFF, 0xE2, 0x8A)),
            (2, true) | (3, true) => ((0x92, 0xA6, 0xBE), (0x4E, 0x62, 0x7E), (0xE8, 0xEE, 0xF6)),
            (4, true) => ((0x6A, 0x82, 0xA2), (0x2C, 0x3D, 0x5A), (0xA8, 0xC8, 0xF0)),
            (5, true) => ((0xA9, 0xC6, 0xE6), (0x5E, 0x80, 0xB0), (0xFF, 0xFF, 0xFF)),
            (6, _) => ((0x52, 0x4A, 0x74), (0x1E, 0x1A, 0x36), (0xB8, 0x9C, 0xFF)),
            (0, false) | (1, false) => ((0x2A, 0x3A, 0x78), (0x0A, 0x10, 0x30), (0x9C, 0xB4, 0xFF)),
            _ => ((0x3A, 0x45, 0x5E), (0x12, 0x18, 0x28), (0x8C, 0xA0, 0xC8)),
        }
    }

    /// Weather art with volume: a glowing sun or moon, clouds lit from above with a soft shadow, rounded drops.
    fn weather_art(pm: &mut Pixmap, pic: u8, day: bool, cx: f32, cy: f32, sz: f32) {
        let sun = |pm: &mut Pixmap, cx: f32, cy: f32, r: f32| {
            if let Some(halo) = PathBuilder::from_circle(cx, cy, r * 2.4) {
                Self::glow(pm, &halo, cx, cy, r * 2.4, (0xFF, 0xC8, 0x3A), 0x70);
            }
            if let Some(disc) = PathBuilder::from_circle(cx, cy, r) {
                let mut p = Paint { anti_alias: true, ..Default::default() };
                if let Some(sh) = RadialGradient::new(
                    Point::from_xy(cx - r * 0.35, cy - r * 0.4),
                    Point::from_xy(cx, cy),
                    r * 1.1,
                    vec![
                        GradientStop::new(0.0, col((0xFF, 0xF4, 0xB0), 0xFF)),
                        GradientStop::new(0.6, col((0xFF, 0xC6, 0x2E), 0xFF)),
                        GradientStop::new(1.0, col((0xFF, 0x9A, 0x12), 0xFF)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    p.shader = sh;
                }
                pm.fill_path(&disc, &p, FillRule::Winding, Transform::identity(), None);
            }
        };
        let moon = |pm: &mut Pixmap, cx: f32, cy: f32, r: f32| {
            if let Some(halo) = PathBuilder::from_circle(cx, cy, r * 2.2) {
                Self::glow(pm, &halo, cx, cy, r * 2.2, (0xC8, 0xD4, 0xFF), 0x50);
            }
            let n = (r * 2.0 + 4.0).ceil() as u32;
            let Some(mut m) = Pixmap::new(n, n) else { return };
            let c = n as f32 / 2.0;
            if let Some(disc) = PathBuilder::from_circle(c, c, r) {
                let mut p = Paint { anti_alias: true, ..Default::default() };
                if let Some(sh) = LinearGradient::new(
                    Point::from_xy(c - r, c - r),
                    Point::from_xy(c + r, c + r),
                    vec![
                        GradientStop::new(0.0, col((0xFF, 0xFC, 0xF0), 0xFF)),
                        GradientStop::new(1.0, col((0xD8, 0xDC, 0xF0), 0xFF)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    p.shader = sh;
                }
                m.fill_path(&disc, &p, FillRule::Winding, Transform::identity(), None);
            }
            if let Some(p) = PathBuilder::from_circle(c + r * 0.55, c - r * 0.4, r * 0.85) {
                let mut cut = Paint { blend_mode: BlendMode::Clear, anti_alias: true, ..Default::default() };
                cut.set_color(Color::BLACK);
                m.fill_path(&p, &cut, FillRule::Winding, Transform::identity(), None);
            }
            pm.draw_pixmap(
                (cx - c).round() as i32,
                (cy - c).round() as i32,
                m.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        };
        // a cloud is three puffs and a base, drawn as one shape so the light runs over it as a whole
        let cloud = |pm: &mut Pixmap, cx: f32, cy: f32, w: f32, dark: bool| {
            let mut pb = PathBuilder::new();
            pb.push_circle(cx - w * 0.2, cy + w * 0.02, w * 0.2);
            pb.push_circle(cx + w * 0.04, cy - w * 0.1, w * 0.27);
            pb.push_circle(cx + w * 0.27, cy + w * 0.05, w * 0.17);
            if let Some(rr) = tiny_skia::Rect::from_xywh(cx - w * 0.20, cy - w * 0.01, w * 0.47, w * 0.23) {
                pb.push_rect(rr);
            }
            let Some(shape) = pb.finish() else { return };
            if let Some((sh, ox, oy)) = gfx::shadow(&shape, w * 0.06, (0, 0, 0, 0x40)) {
                pm.draw_pixmap(
                    ox as i32,
                    (oy + w * 0.05) as i32,
                    sh.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
            let (top, bottom) =
                if dark { ((0xC6, 0xCC, 0xD8), (0x84, 0x8C, 0xA0)) } else { ((0xFF, 0xFF, 0xFF), (0xC8, 0xD4, 0xE6)) };
            let mut p = Paint { anti_alias: true, ..Default::default() };
            if let Some(sh) = LinearGradient::new(
                Point::from_xy(0.0, cy - w * 0.37),
                Point::from_xy(0.0, cy + w * 0.22),
                vec![GradientStop::new(0.0, col(top, 0xFF)), GradientStop::new(1.0, col(bottom, 0xFF))],
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                p.shader = sh;
            }
            pm.fill_path(&shape, &p, FillRule::Winding, Transform::identity(), None);
            Self::glow(pm, &shape, cx - w * 0.04, cy - w * 0.26, w * 0.38, WHITE, 140);
            Self::glow(pm, &shape, cx + w * 0.19, cy + w * 0.21, w * 0.45, (62, 86, 129), 62);
        };
        let drop = |pm: &mut Pixmap, x: f32, y: f32, len: f32, wdt: f32| {
            line(pm, x + len * 0.16, y, x - len * 0.16, y + len, wdt, (61, 157, 234), 215);
            line(pm, x + len * 0.16, y, x - len * 0.06, y + len * 0.70, wdt * 0.66, (162, 233, 255), 245);
        };
        let r = sz * 0.24;
        match pic {
            0 if day => sun(pm, cx, cy, r),
            0 => moon(pm, cx, cy, r * 1.2),
            1 => {
                if day {
                    sun(pm, cx - sz * 0.13, cy - sz * 0.13, r * 0.85);
                } else {
                    moon(pm, cx - sz * 0.13, cy - sz * 0.13, r);
                }
                cloud(pm, cx + sz * 0.06, cy + sz * 0.1, sz * 0.8, false);
            }
            3 => {
                cloud(pm, cx, cy - sz * 0.1, sz * 0.8, false);
                for k in 0..2 {
                    let ly = cy + sz * (0.2 + 0.13 * k as f32);
                    line(pm, cx - sz * 0.32, ly, cx + sz * 0.32, ly, sz * 0.055, WHITE, 0xB0);
                }
            }
            4 | 5 | 6 => {
                if pic == 4 || pic == 5 {
                    for k in 0..3 {
                        let dx = cx + sz * (-0.2 + 0.2 * k as f32);
                        let dy = cy + sz * 0.2;
                        if pic == 4 {
                            drop(pm, dx, dy, sz * if k == 1 { 0.18 } else { 0.12 }, sz * 0.047);
                        } else {
                            dot(pm, dx, dy + sz * 0.07, sz * 0.045, WHITE, 0xFF);
                        }
                    }
                }
                cloud(pm, cx, cy - sz * 0.12, sz * 0.84, pic == 6);
                if pic == 6 {
                    let mut pb = PathBuilder::new();
                    let (bx, by) = (cx + sz * 0.02, cy + sz * 0.06);
                    pb.move_to(bx + sz * 0.06, by);
                    pb.line_to(bx - sz * 0.1, by + sz * 0.2);
                    pb.line_to(bx, by + sz * 0.2);
                    pb.line_to(bx - sz * 0.06, by + sz * 0.38);
                    pb.line_to(bx + sz * 0.12, by + sz * 0.14);
                    pb.line_to(bx + sz * 0.02, by + sz * 0.14);
                    pb.close();
                    if let Some(p) = pb.finish() {
                        pm.fill_path(&p, &paint(YELLOW, 0xFF), FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
            _ => cloud(pm, cx, cy, sz * 0.92, false),
        }
    }

    fn draw_weather(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let k = self.k(r);
        let pad = 16.0 * u * k.sqrt();
        let city = self.cfg.tiles[i].text.trim().to_string();
        let say = |me: &Self, pm: &mut Pixmap, head: &str, msg: &str| {
            me.text_fit(pm, head, 13.0, 700, WHITE, 0xF0, x + pad, y + pad - 2.0 * u, 0, w - 2.0 * pad);
            for (n, l) in me.wrap(msg, 13.0, 500, w - 2.0 * pad, 4).iter().enumerate() {
                me.text(pm, l, 13.0, 500, WHITE, 0xB0, x + pad, y + pad + (24.0 + 18.0 * n as f32) * u, 0);
            }
        };
        if city.is_empty() {
            return say(self, pm, tr("Weather"), tr("Set a city in Edit Widgets"));
        }
        let wx = match &d.weather[i] {
            None => return say(self, pm, &city, tr("Loading…")),
            Some(Err(e)) => return say(self, pm, &city, &format!("{} ({})", tr("Can't get the weather"), tr(e))),
            Some(Ok(wx)) => wx.clone(),
        };
        let (cond, pic) = widget_data::describe(wx.code);
        let condition =
            if cond == "Clear" && crate::i18n::lang() == crate::i18n::Lang::ZhCn { "晴" } else { tr(cond) };
        let (c0, c1, light) = Self::sky(pic, wx.day);
        let dusk = wx.dusk
            * match pic {
                0 | 1 => 1.,
                2 | 3 => 0.52,
                _ => 0.16,
            };
        let tint = |a: Rgb, b: Rgb| {
            let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * dusk).round() as u8;
            (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
        };
        let c0 = tint(c0, (74, 83, 151));
        let c1 = tint(c1, (205, 110, 93));
        let light = tint(light, (255, 185, 122));
        let body = match self.cfg.glass.as_str() {
            "vivid" => self.scene_card(pm, r, Self::shade(c0, -0.10), Self::shade(c1, -0.08)),
            "frosted" => {
                let card = gfx::rrect(x, y, w, h, RADIUS * u);
                if let Some(path) = &card {
                    let mut sky = paint(c1, 48);
                    if let Some(shader) = LinearGradient::new(
                        Point::from_xy(x, y),
                        Point::from_xy(x, y + h),
                        vec![GradientStop::new(0., col(c0, 155)), GradientStop::new(1., col(c1, 87))],
                        SpreadMode::Pad,
                        Transform::identity(),
                    ) {
                        sky.shader = shader;
                    }
                    pm.fill_path(path, &sky, FillRule::Winding, Transform::identity(), None);
                }
                card
            }
            _ => gfx::rrect(x, y, w, h, RADIUS * u),
        };
        let Some(body) = body else { return };
        let deg = |v: f64| if v.is_nan() { "–".to_string() } else { format!("{:.0}°", v) };
        let range = |pm: &mut Pixmap, start: f32, span: f32, cy: f32| {
            if !(wx.temp.is_finite() && wx.lo.is_finite() && wx.hi.is_finite() && wx.hi > wx.lo) {
                return;
            }
            let ratio = ((wx.temp - wx.lo) / (wx.hi - wx.lo)).clamp(0., 1.) as f32;
            if let Some(track) = gfx::rrect(start, cy - 2. * u, span, 4. * u, 2. * u) {
                let mut bar = paint(WHITE, 110);
                if let Some(shader) = LinearGradient::new(
                    Point::from_xy(start, y),
                    Point::from_xy(start + span, y),
                    vec![
                        GradientStop::new(0., col((87, 192, 255), 228)),
                        GradientStop::new(1., col((255, 211, 109), 238)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    bar.shader = shader;
                }
                pm.fill_path(&track, &bar, FillRule::Winding, Transform::identity(), None);
                dot(pm, start + ratio * span, cy, 4.6 * u, (21, 36, 58), 210);
                dot(pm, start + ratio * span, cy, 3.3 * u, WHITE, 255);
            }
        };
        let hl = crate::i18n::fmt!("H:{}  L:{}", "高 {}  低 {}", deg(wx.hi), deg(wx.lo));
        // what comes next, so a drizzle icon at 32° explains itself: "Rain likely at 17:00"
        let next = match wx.rain_at {
            Some((hr, _)) if crate::i18n::lang() == crate::i18n::Lang::ZhCn => format!("预计 {hr:02}:00 有雨"),
            Some((hr, _)) => format!("{} {hr:02}:00", tr("Rain likely at")),

            None => hl.clone(),
        };
        if Self::wide(r) {
            // like a weather status card: the words on the left, the temperature and the sky on the right
            let ax = x + w - pad - 34. * u;
            Self::glow(pm, &body, ax, y + h * 0.28, h * 1.1, light, 0x78);
            Self::weather_art(pm, pic, wx.day, ax, y + 45. * u, 72. * u);
            let left = x + pad;
            self.text_fit(pm, &wx.place, 17., 600, WHITE, 255, left, y + pad - 3. * u, 0, w - 2. * pad - 98. * u);
            self.text_fit(pm, &deg(wx.temp), 62., 300, WHITE, 255, left - 3. * u, y + 32. * u, 0, w * 0.54);
            self.text_fit(pm, condition, 16., 600, WHITE, 255, left, y + h - pad - 38. * u, 0, w * 0.46);
            self.text_fit(pm, &hl, 13., 500, WHITE, 228, left, y + h - pad - 15. * u, 0, w * 0.49);
            if next != hl {
                self.text_fit(pm, &next, 12., 500, WHITE, 224, x + w - pad, y + h - pad - 15. * u, 2, w * 0.40);
            }
            // Daily range with the current temperature marked on it.
            let start = x + w * 0.60;
            let span = w - pad - (start - x);
            range(pm, start, span, y + h - pad - 29. * u);
            return;
        }
        let fk = k.sqrt();
        let art = 49.0 * u * k;
        let (ax, ay) = (x + w - pad - art * 0.42, y + pad + art * 0.42);
        Self::glow(pm, &body, ax, ay, art * 1.5, light, 0x48);
        Self::weather_art(pm, pic, wx.day, ax, ay, art);
        self.text_fit(
            pm,
            &wx.place,
            13.0 * fk,
            700,
            WHITE,
            0xF4,
            x + pad,
            y + pad - 2.0 * u,
            0,
            w - 2.0 * pad - art * 0.9,
        );
        let temp = deg(wx.temp);
        let big = if temp.chars().count() > 3 { 37. } else { 48. };
        self.text_fit(pm, &temp, big * k, 300, WHITE, 255, x + pad - 2. * u, y + pad + 20. * u * k, 0, w - 2. * pad);
        self.text_fit(pm, condition, 13. * fk, 600, WHITE, 250, x + pad, y + h - pad - 38. * u * fk, 0, w - 2. * pad);
        self.text_fit(pm, &next, 11.5 * fk, 500, WHITE, 228, x + pad, y + h - pad - 20. * u * fk, 0, w - 2. * pad);
        range(pm, x + pad, w - 2. * pad, y + h - pad + 2. * u);
    }

    fn draw_stocks(&mut self, pm: &mut Pixmap, i: usize, r: (f32, f32, f32, f32), d: &Data) {
        let (x, y, w, h) = r;
        let u = self.u();
        let pad = 14.0 * u;
        let zh = crate::i18n::lang() == crate::i18n::Lang::ZhCn;
        let Some(board) = d.stocks.get(i).and_then(Option::as_ref) else { return };

        // 按设置的饱和度 (20%..100%) 动态混合中性灰与苹果绿/红，柔和不刺眼
        let sat = (d.stock_sat as f32 / 100.0).clamp(0.20, 1.0);
        let mix_sat = |vivid: Rgb, base_luma: f32| -> Rgb {
            let mix = |v: u8| (base_luma + (v as f32 - base_luma) * sat).round().clamp(0.0, 255.0) as u8;
            (mix(vivid.0), mix(vivid.1), mix(vivid.2))
        };
        let soft_green_pill = mix_sat((0x2C, 0xC2, 0x54), 112.0);
        let soft_green_line = mix_sat((0x38, 0xD6, 0x62), 146.0);
        let soft_red_pill = mix_sat((0xE8, 0x42, 0x3A), 118.0);
        let soft_red_line = mix_sat((0xFF, 0x52, 0x4A), 150.0);

        let compact = w < 220.0 * u && h < 220.0 * u;
        let tall = h > 420.0 * u;
        let has_header = h > 220.0 * u;

        let mut top = y + pad;
        if has_header {
            let title = if zh { "自选行情" } else { "Stocks" };
            let dot_col = if board.opend_active { soft_green_line } else { soft_green_pill };
            dot(pm, x + pad + 4.0 * u, top + 9.0 * u, 3.8 * u, dot_col, 0xE8);
            self.text(pm, title, 14.0, 700, WHITE, 0xF5, x + pad + 13.0 * u, top, 0);

            let badge = if board.opend_active {
                if board.updated_hhmm.is_empty() {
                    if zh { "moomoo 实时".to_string() } else { "moomoo LIVE".to_string() }
                } else if zh {
                    format!("moomoo 实时 · {}", board.updated_hhmm)
                } else {
                    format!("moomoo · {}", board.updated_hhmm)
                }
            } else if !board.updated_hhmm.is_empty() {
                if zh { format!("行情 · {}", board.updated_hhmm) } else { format!("Live · {}", board.updated_hhmm) }
            } else if zh {
                "加载中…".to_string()
            } else {
                "Loading…".to_string()
            };
            let bw = self.text_w(&badge, 10.5, 600) + 12.0 * u;
            let bh = 18.0 * u;
            let bx = x + w - pad - bw;
            let bg_col = if board.opend_active { soft_green_pill } else { WHITE };
            let bg_a = if board.opend_active { 0x44 } else { 0x1E };
            fill_rr(pm, bx, top + 0.5 * u, bw, bh, 9.0 * u, bg_col, bg_a);
            self.text(
                pm,
                &badge,
                10.5,
                600,
                if board.opend_active { (0xB6, 0xE6, 0xC6) } else { WHITE },
                0xDC,
                bx + bw / 2.0,
                top + 2.5 * u,
                1,
            );
            top += 28.0 * u;
            line(pm, x + pad, top - 2.0 * u, x + w - pad, top - 2.0 * u, (1.0 * u).max(1.0), WHITE, 0x1C);
            top += 4.0 * u;
        }

        let avail_h = (y + h - pad - top).max(20.0 * u);
        let target_row_h = if compact {
            62.0 * u
        } else if tall {
            54.0 * u
        } else {
            49.0 * u
        };
        let max_rows = ((avail_h / target_row_h).floor() as usize).clamp(1, board.items.len().max(1));
        let shown_n = board.items.len().min(max_rows);
        if shown_n == 0 {
            let empty = if zh { "点击添加自选股" } else { "Click to edit watchlist" };
            self.text_fit(pm, empty, 13.0, 500, WHITE, 0x99, x + w / 2.0, top + avail_h / 2.0 - 8.0 * u, 1, w - 2.0 * pad);
            return;
        }
        let row_h = (avail_h / shown_n as f32).min(if tall { 66.0 * u } else { 62.0 * u });

        let fmt_price = |p: f64, cur: &str| -> String {
            let abs = p.abs();
            let raw = if cur == "JPY" && abs >= 1000.0 {
                format!("{:.0}", p)
            } else if abs >= 10000.0 {
                format!("{:.0}", p)
            } else {
                format!("{:.2}", p)
            };
            let (int_part, frac) = raw.split_once('.').map_or((raw.as_str(), ""), |(a, b)| (a, b));
            let neg = int_part.starts_with('-');
            let digits = int_part.trim_start_matches('-');
            let mut with_commas = String::with_capacity(digits.len() + 4);
            for (idx, ch) in digits.chars().rev().enumerate() {
                if idx > 0 && idx % 3 == 0 {
                    with_commas.push(',');
                }
                with_commas.push(ch);
            }
            let int_fmt: String = with_commas.chars().rev().collect();
            let prefix = if neg { "-" } else { "" };
            if frac.is_empty() {
                format!("{prefix}{int_fmt}")
            } else {
                format!("{prefix}{int_fmt}.{frac}")
            }
        };

        let inner_w = w - 2.0 * pad;
        let show_spark = w >= 240.0 * u;

        for (idx, item) in board.items.iter().take(shown_n).enumerate() {
            let ry = top + idx as f32 * row_h;
            let mid_y = ry + row_h * 0.5;
            if idx > 0 {
                line(pm, x + pad, ry, x + w - pad, ry, (0.8 * u).max(1.0), WHITE, 0x16);
            }

            let pct = item.change_pct;
            let up = pct.unwrap_or(0.0) >= 0.0;
            let (pill_col, line_col) = match item.source {
                QuoteSource::Loading => ((0x88, 0x88, 0x90), (0x98, 0x98, 0xA0)),
                _ if up => (soft_green_pill, soft_green_line),
                _ => (soft_red_pill, soft_red_line),
            };

            let right_w = if compact { 66.0 * u } else { 88.0 * u };
            let spark_w = if show_spark { (inner_w * 0.25).clamp(58.0 * u, 84.0 * u) } else { 0.0 };
            let left_w = (inner_w - right_w - spark_w - if show_spark { 14.0 * u } else { 6.0 * u }).max(52.0 * u);

            // Left column: symbol + subtitle (name / market)
            let code_y = mid_y - 16.5 * u;
            self.text_fit(pm, &item.display_code, 14.0, 700, WHITE, 0xF8, x + pad, code_y, 0, left_w);
            let sub = if !item.name.is_empty() {
                item.name.clone()
            } else {
                item.market.clone()
            };
            self.text_fit(pm, &sub, 11.0, 400, WHITE, 0x8C, x + pad, mid_y + 2.5 * u, 0, left_w);

            // Middle column: intraday sparkline
            if show_spark && item.spark.len() >= 2 {
                let sx = x + pad + left_w + 6.0 * u;
                let sy = ry + row_h * 0.22;
                let sh = (row_h * 0.56).max(16.0 * u);
                let mut lo = item.spark.iter().copied().fold(f32::INFINITY, f32::min);
                let mut hi = item.spark.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                if let Some(prev) = item.prev_close {
                    lo = lo.min(prev as f32);
                    hi = hi.max(prev as f32);
                }
                let span = (hi - lo).max(1e-4);
                // Baseline at previous close
                if let Some(prev) = item.prev_close {
                    let py = sy + sh * (1.0 - (prev as f32 - lo) / span);
                    line(pm, sx, py, sx + spark_w, py, (0.9 * u).max(1.0), WHITE, 0x34);
                }
                let mut pb = PathBuilder::new();
                let mut fill_pb = PathBuilder::new();
                let last = (item.spark.len() - 1) as f32;
                for (j, &val) in item.spark.iter().enumerate() {
                    let px = sx + spark_w * (j as f32 / last);
                    let py = sy + sh * (1.0 - (val - lo) / span);
                    if j == 0 {
                        pb.move_to(px, py);
                        fill_pb.move_to(px, sy + sh);
                        fill_pb.line_to(px, py);
                    } else {
                        pb.line_to(px, py);
                        fill_pb.line_to(px, py);
                    }
                }
                fill_pb.line_to(sx + spark_w, sy + sh);
                fill_pb.close();
                if let Some(area) = fill_pb.finish() {
                    let mut fp = Paint { anti_alias: true, ..Default::default() };
                    if let Some(grad) = LinearGradient::new(
                        Point::from_xy(0.0, sy),
                        Point::from_xy(0.0, sy + sh),
                        vec![GradientStop::new(0.0, col(line_col, 0x2E)), GradientStop::new(1.0, col(line_col, 0x00))],
                        SpreadMode::Pad,
                        Transform::identity(),
                    ) {
                        fp.shader = grad;
                        pm.fill_path(&area, &fp, FillRule::Winding, Transform::identity(), None);
                    }
                }
                if let Some(path) = pb.finish() {
                    pm.stroke_path(
                        &path,
                        &paint(line_col, 0xDC),
                        &Stroke { width: (1.55 * u).max(1.2), line_cap: LineCap::Round, ..Default::default() },
                        Transform::identity(),
                        None,
                    );
                }
            }

            // Right column: price + colored percentage pill
            let rx = x + w - pad;
            let price_str = match item.price {
                Some(p) => fmt_price(p, &item.currency),
                None => "—".into(),
            };
            self.text_fit(pm, &price_str, 13.5, 600, WHITE, 0xF8, rx, code_y, 2, right_w);

            let pct_str = match pct {
                Some(v) if v >= 0.0 => format!("+{v:.2}%"),
                Some(v) => format!("{v:.2}%"),
                None => "…".into(),
            };
            let pill_w = if compact { 56.0 * u } else { 64.0 * u };
            let pill_h = 18.0 * u;
            let pill_y = mid_y + 2.0 * u;
            fill_rr(pm, rx - pill_w, pill_y, pill_w, pill_h, 5.5 * u, pill_col, 0xB8);
            self.text_fit(pm, &pct_str, 10.5, 700, WHITE, 0xF4, rx - pill_w / 2.0, pill_y + 2.2 * u, 1, pill_w - 6.0 * u);
        }
    }
}
