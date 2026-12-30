//! Launchpad: every installed app (the shell's AppsFolder: Start menu shortcuts and packaged apps) in a
//! searchable, paged grid. Type to filter, arrows and Enter to launch, right-click to keep one in the dock.
//!
//! The list and the icons are read on a worker thread and kept for the next open, so only the very first
//! open waits; each open refreshes the list in the background for apps installed since.

mod paging;
mod paint;

use paging::Swipe;

#[cfg(test)]
use std::sync::Arc;

use super::catalog::{close_catalog, open_catalog, App, Catalog, CATALOG};
#[cfg(test)]
use super::catalog::{enumerate, junk, ICON_PX};
#[cfg(test)]
pub(crate) use super::catalog::{load_now, FixtureCatalog};
pub(crate) use super::catalog::{registered_apps, trim_icons};
use crate::flyout::{Cmd, Content, Ui};

#[cfg(test)]
use super::search::{alias_match, initials, rank, swapped_prefix};
use super::{BLINK_MS, RESULTS_IN_MS};

#[test]
fn localized_queries_and_typos() {
    assert!(alias_match("微信", "wx") && alias_match("google chrome", "谷歌"));
    assert!(!alias_match("企业微信", "wx"));
    assert!(swapped_prefix("chatgpt", "chagtpt"));
    assert!(!swapped_prefix("微信", "abcd"));
}

const COLS: usize = 7;
const ROWS: usize = 5;
const PER_PAGE: usize = COLS * ROWS;

const ID_APP: u32 = 1; // ids 1..=PER_PAGE: the cells of the page shown
const ID_DOT: u32 = 100; // 100.. the page dots
const ID_SEARCH: u32 = 90; // the search field: a click there must not count as the background
const ID_SETTINGS: u32 = 95; // the settings button

pub struct Launchpad {
    apps: Vec<App>,
    query: String,
    /// indices into `apps` that match the query, in display order
    shown: Vec<usize>,
    page: usize,
    /// keyboard selection, an index into `shown`
    sel: usize,
    /// a scroll in progress: wheel notches add up until a page turn
    wheel: i32,
    /// where the pages are, in pages (2.4 = 40% of the way from page 2 to page 3); eases to `page`
    pos: f32,
    page_velocity: f64,
    /// a touchpad swipe in progress: the pages follow the fingers until they stop
    swipe: Option<Swipe>,
    /// the screen in DIPs
    screen: (f32, f32),
    last_tick: Option<std::time::Instant>,
    motion: bool,
    /// the search field takes the typing (clicked or typed into); `focus_t` follows it, 0 -> 1
    focus: bool,
    focus_t: f32,
    /// the caret shows solid from here, then blinks
    blink: std::time::Instant,
    /// when the results last changed, for their fade-in
    changed: Option<std::time::Instant>,
}

impl Launchpad {
    pub fn new(motion: bool) -> Launchpad {
        Launchpad::empty(Vec::new(), motion)
    }

    fn empty(apps: Vec<App>, motion: bool) -> Launchpad {
        Launchpad {
            apps,
            query: String::new(),
            shown: Vec::new(),
            page: 0,
            sel: 0,
            wheel: 0,
            pos: 0.0,
            page_velocity: 0.,
            swipe: None,
            screen: (1536.0, 864.0),
            last_tick: None,
            motion,
            focus: false,
            focus_t: 0.0,
            blink: std::time::Instant::now(),
            changed: None,
        }
    }

    fn pick_up(&mut self, catalog: &Catalog) {
        // 图标分批送达时保留手势、滑动位置和速度。只有项目增删、改名或换序
        // 才重建搜索索引，避免 filter 把翻页动画强制吸回目标页。
        if catalog.sync_into(&mut self.apps) {
            self.filter();
        }
    }

    fn filter(&mut self) {
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            self.shown = (0..self.apps.len()).collect();
        } else {
            // names starting with the query first, then words starting with it, then anywhere in the name
            let mut hits: Vec<(u8, usize)> =
                self.apps.iter().enumerate().filter_map(|(i, a)| a.search_rank(&q).map(|r| (r, i))).collect();
            hits.sort();
            self.shown = hits.into_iter().map(|h| h.1).collect();
        }
        let pages = self.pages();
        self.page = self.page.min(pages - 1);
        self.sel = self.sel.min(self.shown.len().saturating_sub(1));
        self.pos = self.page as f32;
        self.page_velocity = 0.;
        self.swipe = None;
    }

    fn pages(&self) -> usize {
        self.shown.len().div_ceil(PER_PAGE).max(1)
    }

    fn app_at(&self, id: u32) -> Option<&App> {
        let cell = id.checked_sub(ID_APP)? as usize;
        if cell >= PER_PAGE {
            return None;
        }
        self.shown.get(self.page * PER_PAGE + cell).map(|&i| &self.apps[i])
    }

    fn set_query(&mut self, q: String) {
        self.query = q;
        self.focus = true;
        self.blink = std::time::Instant::now();
        if self.motion {
            self.changed = Some(std::time::Instant::now());
        }
        self.page = 0;
        self.sel = 0;
        self.filter();
    }
}

impl Content for Launchpad {
    fn animating(&self) -> bool {
        self.swipe.is_some()
            || (self.pos - self.page as f32).abs() > 0.0005
            || (self.focus_t - if self.focus { 1.0 } else { 0.0 }).abs() > 0.001
            || self.changed.is_some()
    }

    fn period_ms(&self) -> u32 {
        // Opening and page transitions already follow the compositor.
        // An idle, unfocused Launchpad needs no full-screen repaints.
        if self.focus {
            BLINK_MS as u32
        } else {
            0
        }
    }

    fn escape(&mut self) -> Cmd {
        if !self.query.is_empty() {
            self.set_query(String::new());
            Cmd::None
        } else if self.focus {
            self.focus = false;
            Cmd::None
        } else {
            Cmd::Close
        }
    }

    fn motion(&self) -> bool {
        self.motion
    }

    fn tick(&mut self) {
        let now = std::time::Instant::now();
        let dt = self.last_tick.map_or(0.016, |t| (now - t).as_secs_f32()).min(0.05);
        let goal = if self.focus { 1.0 } else { 0.0 };
        if !self.motion {
            self.focus_t = goal;
        } else if (self.focus_t - goal).abs() > 0.001 {
            self.focus_t = goal + (self.focus_t - goal) * (-dt * 16.0).exp();
        } else {
            self.focus_t = goal;
        }
        if self.changed.is_some_and(|c| c.elapsed().as_secs_f32() * 1000.0 > RESULTS_IN_MS) {
            self.changed = None;
        }
        self.tick_pages(now);
    }

    fn width(&self) -> f32 {
        self.screen.0
    }

    fn stage(&mut self, w: f32, h: f32) -> bool {
        self.screen = (w, h);
        true
    }

    fn opened(&mut self, hwnd: isize) {
        open_catalog(hwnd);
        self.data();
    }

    fn closing(&mut self) {
        close_catalog();
    }

    fn data(&mut self) {
        self.pick_up(&CATALOG);
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        self.draw_panel(ui)
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        if id == ID_SETTINGS {
            return Cmd::Settings;
        }
        if id >= ID_DOT {
            self.go((id - ID_DOT) as usize);
            return Cmd::None;
        }
        if id == ID_SEARCH {
            self.focus = true;
            self.blink = std::time::Instant::now();
            return Cmd::None;
        }
        match self.app_at(id) {
            Some(a) => {
                if a.spec == "macdock:settings" {
                    Cmd::Settings
                } else {
                    Cmd::Launch(a.spec.clone())
                }
            }
            None => Cmd::None,
        }
    }

    fn right_click(&mut self, id: u32) -> Cmd {
        if id == ID_SETTINGS {
            return Cmd::Settings;
        }
        match self.app_at(id) {
            Some(a) => {
                if a.spec == "macdock:settings" {
                    Cmd::Settings
                } else {
                    Cmd::Pin(a.spec.clone())
                }
            }
            None => Cmd::None,
        }
    }

    fn wheel(&mut self, delta: i32) {
        // a touchpad scrolls in small steps; a mouse wheel in whole notches of 120
        if self.motion && (delta % 120 != 0 || self.swipe.is_some()) {
            self.swipe_by(-delta as f32);
            return;
        }
        self.wheel += delta;
        if self.wheel.abs() >= 120 {
            self.turn(if self.wheel < 0 { 1 } else { -1 });
            self.wheel = 0;
        }
    }

    fn hwheel(&mut self, delta: i32) {
        // fingers moving left scroll right, which brings in the next page
        if self.motion {
            self.swipe_by(delta as f32);
        } else {
            self.wheel(-delta);
        }
    }

    fn commit(&mut self, s: &str) {
        self.set_query(crate::flyout::ime::append(&self.query, s, 40));
    }

    fn char(&mut self, c: char) -> Cmd {
        match c {
            '\u{8}' => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(q);
            }
            '\r' => {
                if let Some(&i) = self.shown.get(self.sel) {
                    if self.apps[i].spec == "macdock:settings" {
                        return Cmd::Settings;
                    }
                    return Cmd::Launch(self.apps[i].spec.clone());
                }
            }
            c if !c.is_control() && self.query.chars().count() < 40 => {
                let q = format!("{}{c}", self.query);
                self.set_query(q);
            }
            _ => {}
        }
        Cmd::None
    }

    fn key(&mut self, vk: u32) -> Cmd {
        match vk {
            0x25 => self.move_sel(-1),             // left
            0x27 => self.move_sel(1),              // right
            0x26 => self.move_sel(-(COLS as i32)), // up
            0x28 => self.move_sel(COLS as i32),    // down
            0x21 => self.turn(-1),                 // page up
            0x22 => self.turn(1),                  // page down
            _ => {}
        }
        Cmd::None
    }
}

#[cfg(test)]
mod tests;
