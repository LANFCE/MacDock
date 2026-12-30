//! Spotlight, as on macOS 26: a Liquid Glass capsule in the upper part of the screen that grows downward
//! with the results as you type: a sum worked out, apps (the same list the Apps window shows, the ones opened
//! lately first), Windows settings pages (English, Indonesian and Chinese keywords), recently opened files and
//! folders, then a web search. Opens from the menu bar's magnifier or Alt+Space.

mod calculator;
mod documents;
mod pages;
mod paint;

use std::sync::Arc;
use std::time::Instant;

use calculator::{calc, convert_units, format_number};
use documents::{load_recent, recent_snapshot, want_icons, Recent};
#[cfg(test)]
use documents::{local_document, looks_like_file};
use pages::{page_rank, PAGES};

use super::catalog::{close_catalog, open_catalog, App, Catalog, CATALOG};
use super::search::rank;
use super::{BLINK_MS, RESULTS_IN_MS};
use crate::flyout::{Cmd, Content, Ui, MARGIN};
use crate::i18n::t;

const W: f32 = 660.0;
const PAD: (f32, f32) = (16.0, 0.0);
/// the capsule: its height is twice the glass corner radius, so the ends are round
const BAR: f32 = 52.0;
const ROW: f32 = 40.0;
/// result rows above the web row
const MAX_ROWS: usize = 8;
const LIST_TOP: f32 = BAR + 7.0;
const LIST_PAD: f32 = 9.0;
/// the tallest it gets: every result row plus the web row
const MAX_H: f32 = LIST_TOP + (MAX_ROWS + 1) as f32 * ROW + LIST_PAD;
/// where the capsule's top sits, as a fraction of the screen height (macOS keeps it above the middle)
const TOP: f32 = 0.22;

const ID_FIELD: u32 = 1;
const ID_ROW: u32 = 10;

/// A row under the field.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    /// the query is a sum: its result
    Calc,
    App(usize),
    Setting(usize),
    File(usize),
    Web,
}

#[test]
fn local_search_excludes_transient_files() {
    for s in ["~$report.docx", "file.pdf.exe", "setup.msi", "test.lnk", "a.tmp", ".hidden.txt"] {
        assert!(!local_document(s));
    }
    for s in ["安装说明.pdf", "报告.DOCX", "图像.png"] {
        assert!(local_document(s));
    }
}

#[test]
fn unit_queries() {
    for (q, want) in [
        ("1英寸转厘米", "2.54 厘米"),
        ("32 f to c", "0 c"),
        ("1gib to mib", "1024 mib"),
        ("-40摄氏度转华氏度", "-40 华氏度"),
    ] {
        assert_eq!(convert_units(q).as_deref(), Some(want));
    }
    for q in ["1m to kg", "2+3", "file to folder", "1米转", "1e999m to km"] {
        assert!(convert_units(q).is_none());
    }
}

pub struct Spotlight {
    apps: Vec<App>,
    recent: Arc<[Recent]>,
    /// apps opened from here or the Apps window, newest first (their specs)
    used: Vec<String>,
    query: String,
    /// the rows under the field, top first (the web row last)
    hits: Vec<Hit>,
    /// the query worked out, when it is a sum
    sum: Option<String>,
    sel: usize,
    /// the content height on screen, easing to `want_h()`
    h: f32,
    blink: Instant,
    changed: Option<Instant>,
    last_tick: Option<Instant>,
    motion: bool,
}

/// %-encode a search for a URL.
fn encode(q: &str) -> String {
    let mut out = String::new();
    for b in q.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl Spotlight {
    pub fn new(motion: bool) -> Spotlight {
        let mut s = Spotlight::empty(Vec::new(), motion);
        s.used = crate::launcher::history::load_recents();
        s
    }

    fn empty(apps: Vec<App>, motion: bool) -> Spotlight {
        Spotlight {
            apps,
            recent: Arc::default(),
            used: Vec::new(),
            query: String::new(),
            hits: Vec::new(),
            sum: None,
            sel: 0,
            h: BAR,
            blink: Instant::now(),
            changed: None,
            last_tick: None,
            motion,
        }
    }

    fn pick_up(&mut self) {
        self.apply_snapshot(&CATALOG, recent_snapshot());
    }

    fn apply_snapshot(&mut self, catalog: &Catalog, recent: Arc<[Recent]>) {
        // 最近文件每次扫描完成都发布新快照。仅有图标到达时沿用原有索引、选中行和文本。
        let apps_changed = catalog.sync_into(&mut self.apps);
        if apps_changed || !Arc::ptr_eq(&self.recent, &recent) {
            self.recent = recent;
            self.filter();
        } else {
            // 查询变化时图标线程可能仍在处理上一批。完成通知到达后重试当前可见项。
            self.request_file_icons();
        }
    }

    fn request_file_icons(&self) {
        want_icons(self.hits.iter().filter_map(|hit| match *hit {
            Hit::File(index) => Some(self.recent[index].link.as_str()),
            _ => None,
        }));
    }

    fn filter(&mut self) {
        let raw = self.query.trim().to_lowercase();
        let (scope, q) = match raw.split_once([':', '：']) {
            Some(("app" | "应用", q)) => (1, q.trim()),
            Some(("file" | "文件" | "最近", q)) => (2, q.trim()),
            Some(("settings" | "设置", q)) => (3, q.trim()),
            _ => (0, raw.as_str()),
        };
        let keep = self.hits.get(self.sel).copied();
        self.hits.clear();
        self.sum = None;
        if q.is_empty() {
            self.sel = 0;
            return;
        }
        let (q, ext) = if scope == 2 {
            match q.split_once(' ') {
                Some((suffix, rest)) if suffix.starts_with('.') => (rest.trim(), Some(suffix)),
                None if q.starts_with('.') => ("", Some(q)),
                _ => (q, None),
            }
        } else {
            (q, None)
        };
        if scope == 0 {
            self.sum = convert_units(q).or_else(|| calc(q).map(format_number));
        }
        let used = |spec: &str| self.used.iter().position(|u| u == spec).unwrap_or(usize::MAX);
        let mut apps: Vec<(u8, usize, usize, usize)> = self
            .apps
            .iter()
            .enumerate()
            .take(if scope == 0 || scope == 1 { usize::MAX } else { 0 })
            .filter_map(|(i, a)| a.search_rank(q).map(|r| (r, used(&a.spec), a.name.len(), i)))
            .collect();

        apps.sort();
        let mut pages: Vec<(u8, usize, usize)> = PAGES
            .iter()
            .take(if scope == 0 || scope == 3 { PAGES.len() } else { 0 })
            .enumerate()
            .filter_map(|(i, p)| page_rank(p, q).map(|r| (r, t(p.name).len(), i)))
            .collect();

        pages.sort();
        // files: newest first among equals; a loose in-order match would be noise here
        let mut files: Vec<(u8, usize)> = self
            .recent
            .iter()
            .take(if scope == 0 || scope == 2 { self.recent.len() } else { 0 })
            .enumerate()
            .filter_map(|(i, f)| {
                if (raw.starts_with("最近:") || raw.starts_with("最近："))
                    && !f.link.to_ascii_lowercase().ends_with(".lnk")
                {
                    return None;
                }
                if ext.is_some_and(|e| f.folder || !f.name.to_lowercase().ends_with(e)) {
                    return None;
                }
                if q.is_empty() {
                    return Some((0, i));
                }
                rank(&f.name, q).filter(|&r| r <= 3).map(|r| (r, i))
            })
            .collect();
        files.sort();

        // groups in the order of their best match (apps first on a tie), each sure of a few rows, the rest
        // shared out in that order
        let mut groups: Vec<(u8, usize, Vec<Hit>)> = vec![
            (apps.first().map_or(u8::MAX, |a| a.0), 5, apps.iter().map(|a| Hit::App(a.3)).collect()),
            (pages.first().map_or(u8::MAX, |p| p.0), 2, pages.iter().map(|p| Hit::Setting(p.2)).collect()),
            (files.first().map_or(u8::MAX, |f| f.0), 2, files.iter().map(|f| Hit::File(f.1)).collect()),
        ];
        groups.sort_by_key(|g| g.0);
        let mut left = MAX_ROWS - usize::from(self.sum.is_some());
        let mut take = [0usize; 3];
        for (gi, g) in groups.iter().enumerate() {
            take[gi] = g.2.len().min(g.1).min(left);
            left -= take[gi];
        }
        for (gi, g) in groups.iter().enumerate() {
            let more = (g.2.len() - take[gi]).min(left);
            take[gi] += more;
            left -= more;
        }
        if self.sum.is_some() {
            self.hits.push(Hit::Calc);
        }
        for (gi, g) in groups.iter().enumerate() {
            self.hits.extend(g.2.iter().take(take[gi]));
        }
        if scope == 0 {
            self.hits.push(Hit::Web);
        }
        self.request_file_icons();
        // new data under the same query keeps the row the user is on
        self.sel =
            keep.and_then(|k| self.hits.iter().position(|&h| h == k)).unwrap_or(0).min(self.rows().saturating_sub(1));
    }

    /// Rows under the field (none while the field is empty).
    fn rows(&self) -> usize {
        self.hits.len()
    }

    fn want_h(&self) -> f32 {
        match self.rows() {
            0 => BAR,
            n => LIST_TOP + n as f32 * ROW + LIST_PAD,
        }
    }

    fn set_query(&mut self, q: String) {
        self.query = q;
        self.hits.clear();
        self.sel = 0;
        self.blink = Instant::now();
        self.filter();
        if self.motion {
            self.changed = Some(Instant::now());
        } else {
            self.h = self.want_h();
        }
    }

    fn open(&self, row: usize) -> Cmd {
        match self.hits.get(row) {
            Some(Hit::Calc) => self.sum.clone().map_or(Cmd::None, Cmd::Copy),
            Some(&Hit::App(ai)) => {
                let spec = self.apps[ai].spec.clone();
                if spec == "macdock:settings" {
                    return Cmd::Settings;
                }
                crate::launcher::history::remember(&self.apps[ai].name, &spec);
                Cmd::Launch(spec)
            }
            Some(&Hit::Setting(pi)) => Cmd::Launch(PAGES[pi].uri.to_string()),
            Some(&Hit::File(fi)) => Cmd::Launch(self.recent[fi].link.clone()),
            Some(Hit::Web) => Cmd::Launch(format!("https://www.google.com/search?q={}", encode(self.query.trim()))),
            None => Cmd::None,
        }
    }
}

impl Content for Spotlight {
    fn width(&self) -> f32 {
        W + 2.0 * MARGIN
    }

    fn padding(&self) -> (f32, f32) {
        PAD
    }

    fn glass(&self) -> Option<f32> {
        Some(self.h)
    }

    fn glass_top(&self) -> Option<(f32, f32)> {
        Some((TOP, MAX_H))
    }

    fn motion(&self) -> bool {
        self.motion
    }

    fn animating(&self) -> bool {
        (self.h - self.want_h()).abs() > 0.25 || self.changed.is_some()
    }

    fn period_ms(&self) -> u32 {
        BLINK_MS as u32 / 2
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = self.last_tick.map_or(0.016, |t| (now - t).as_secs_f32()).min(0.05);
        self.last_tick = Some(now);
        let goal = self.want_h();
        // a quick spring-like ease, the way the capsule opens into the list on macOS
        self.h = if !self.motion || (self.h - goal).abs() <= 0.25 {
            goal
        } else {
            goal + (self.h - goal) * (-dt * 18.0).exp()
        };
        if self.changed.is_some_and(|c| c.elapsed().as_secs_f32() * 1000.0 > RESULTS_IN_MS) {
            self.changed = None;
        }
    }

    fn opened(&mut self, hwnd: isize) {
        open_catalog(hwnd);
        self.data();
        if hwnd != 0 {
            load_recent();
        }
    }

    fn closing(&mut self) {
        close_catalog();
    }

    fn data(&mut self) {
        self.pick_up();
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        self.draw_field(ui);
        self.draw_rows(ui);
        self.h
    }

    fn hover(&mut self, id: Option<u32>) {
        if let Some(r) = id.and_then(|i| i.checked_sub(ID_ROW)) {
            self.sel = r as usize;
        }
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        match id.checked_sub(ID_ROW) {
            Some(r) => self.open(r as usize),
            None => {
                self.blink = Instant::now();
                Cmd::None
            }
        }
    }

    fn right_click(&mut self, id: u32) -> Cmd {
        match id.checked_sub(ID_ROW).and_then(|r| self.hits.get(r as usize)) {
            Some(&Hit::App(ai)) => {
                if self.apps[ai].spec == "macdock:settings" {
                    Cmd::Settings
                } else {
                    Cmd::Pin(self.apps[ai].spec.clone())
                }
            }
            _ => Cmd::None,
        }
    }

    fn commit(&mut self, s: &str) {
        self.set_query(crate::flyout::ime::append(&self.query, s, 60));
    }

    fn char(&mut self, c: char) -> Cmd {
        match c {
            '\u{8}' => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(q);
            }
            '\r' => return self.open(self.sel),
            '\t' => {}
            c if !c.is_control() && self.query.chars().count() < 60 => {
                let q = format!("{}{c}", self.query);
                self.set_query(q);
            }
            _ => {}
        }
        Cmd::None
    }

    fn key(&mut self, vk: u32) -> Cmd {
        let n = self.rows();
        match vk {
            0x26 if n > 0 => self.sel = (self.sel + n - 1) % n,
            0x28 if n > 0 => self.sel = (self.sel + 1) % n,
            _ => {}
        }
        Cmd::None
    }

    fn escape(&mut self) -> Cmd {
        if self.query.is_empty() {
            Cmd::Close
        } else {
            self.set_query(String::new());
            Cmd::None
        }
    }
}

#[cfg(test)]
mod tests;
