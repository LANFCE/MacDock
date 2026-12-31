//! The Apps window, as macOS 26 replaced Launchpad with it: a floating Liquid Glass window with every installed
//! app, the ones opened lately in the first row, category chips to narrow it down and a search in the title.
//! Scrolls vertically (wheel or two fingers); type to search, arrows and Enter to launch, right-click to keep
//! one in the dock. Apps, Spotlight and Launchpad share the catalog worker and icon cache.

pub(crate) use super::history::{dock_test_binary, load_recents, recent_candidate, recent_window, RECENT_EPOCH};
use super::history::{edit_history, remember};
#[cfg(test)]
use super::history::{non_transient, MAX_RECENTS};
use super::storage_result;

#[cfg(test)]
use std::sync::atomic::Ordering;
use std::time::Instant;

use super::catalog::{close_catalog, open_catalog, App, CATALOG};
use super::{BLINK_MS, RESULTS_IN_MS};
use crate::flyout::{white, Cmd, Content, Ui, MARGIN};
use crate::i18n::t;

mod categories;
mod ordering;
mod paint;

#[cfg(test)]
use categories::{category, MAX_FOLDERS};
use categories::{load_categories, set_category, Categories, CATS};
use ordering::{app_order, AppOrder};

// 管理菜单在 runtime 中弹出。UI 线程只保留失效标记，复用应用列表已有的数据通知。
// 不在每一批图标到达时读取分类文件，也不把菜单打开时的旧快照写回。
thread_local! {
    static MENU_DIRTY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn menu_changed() {
    MENU_DIRTY.set(true);
    super::catalog::notify();
}

// True only for the pin/unpin action. The caller owns Dock persistence.
pub fn manage(
    owner: windows::Win32::Foundation::HWND,
    spec: &str,
    current: usize,
    pinned: bool,
    screen: (i32, i32),
) -> bool {
    use crate::menu::{Anchor, Entry};
    let categories = load_categories();
    let writable = categories.is_some();
    let overrides = categories.unwrap_or_default();
    let point = windows::Win32::Foundation::POINT { x: screen.0, y: screen.1 };
    let (_, scale) = crate::display::work_at(point);
    let recent = load_recents();
    let mut rows = vec![
        Entry::item(if pinned { "Remove from Dock" } else { "Keep in Dock" }),
        Entry::item("Remove from Recently Opened").enabled(recent.iter().any(|s| s.eq_ignore_ascii_case(spec))),
        Entry::Sep,
        Entry::item("Automatic Category").checked(!overrides.contains_key(spec)).enabled(writable),
    ];
    rows.extend(CATS.iter().enumerate().map(|(i, c)| Entry::item(c.0).checked(i == current).enabled(writable)));
    let choice = match crate::menu::apps_popup(owner, &rows, Anchor::Point(point.x, point.y), scale) {
        Some(0) => return true,
        Some(1) => {
            let before = RECENT_EPOCH.load(std::sync::atomic::Ordering::Relaxed);
            edit_history(spec, false);
            if RECENT_EPOCH.load(std::sync::atomic::Ordering::Relaxed) != before {
                menu_changed();
            }
            return false;
        }
        Some(3) if writable => None,
        Some(i) if writable && (4..rows.len()).contains(&i) => Some(CATS[i - 4].0.into()),
        _ => return false,
    };
    if set_category(spec, choice).is_some_and(|saved| saved != overrides) {
        menu_changed();
    }
    false
}

const DEFAULT_W: f32 = 560.0;
const PAD: (f32, f32) = (16.0, 12.0);
const DEFAULT_H: f32 = 372.0;
const COLS: usize = 5;
const GRID_Y: f32 = 82.0;
const CELL_H: f32 = 88.0;
/// the line between the recent row and the rest
const DIVIDER_H: f32 = 13.0;
/// a mouse wheel notch scrolls this far; touchpad units move the list this many DIPs each
const NOTCH: f32 = CELL_H;
const TOUCH: f32 = 0.55;
const TOUCH_END_MS: u128 = 90;

const ID_SEARCH: u32 = 1;
const ID_MORE: u32 = 2;
const ID_CHIP: u32 = 10; // 10.. the category chips
const ID_APP: u32 = 100; // 100.. the cells drawn, an index into `cells`

pub struct Apps {
    work_area: Option<(windows::Win32::Foundation::RECT, f64)>,
    width: f32,
    height: f32, // content height, excluding padding
    cols: usize,
    dark: bool,
    theme_checked: Instant,
    apps: Vec<App>,
    cat_of: Vec<usize>,
    overrides: Categories,
    folders: Vec<String>,
    naming: Option<String>,
    order: AppOrder,
    /// the categories that have apps, in order
    cats: Vec<usize>,
    recent_specs: Vec<String>,
    query: String,
    /// the category chip picked (an index into CATS)
    cat: Option<usize>,
    /// what the grid shows: the recent row (empty while searching or in a category), then the rest
    recent: Vec<usize>,
    shown: Vec<usize>,
    /// keyboard selection, an index into recent ++ shown; shown once the arrows are used or a search typed
    sel: usize,
    kb: bool,
    /// the list's scroll in DIPs, where it eases to, and the furthest it goes
    scroll: f32,
    target: f32,
    max_scroll: f32,
    /// the chip row scrolls sideways when it is wider than the window
    chip_scroll: f32,
    chip_max: f32,
    over_chips: bool,
    /// the last touchpad scroll: the list follows the fingers until they stop
    touch: Option<Instant>,
    focus: bool,
    focus_t: f32,
    blink: Instant,
    changed: Option<Instant>,
    last_tick: Option<Instant>,
    motion: bool,
}

impl Apps {
    pub fn new(motion: bool) -> Apps {
        let mut a = Apps::empty(Vec::new(), load_recents(), motion);
        a.overrides = load_categories().unwrap_or_default();
        a.order = storage_result("read order", crate::config::LauncherMap::Order.read().and_then(app_order))
            .unwrap_or_default();
        let (area, dpi) = crate::display::cursor_work_area();
        a.fit_work_area(area, dpi);
        a
    }

    fn empty(apps: Vec<App>, recent_specs: Vec<String>, motion: bool) -> Apps {
        Apps {
            work_area: None,
            width: DEFAULT_W,
            height: DEFAULT_H,
            cols: COLS,
            dark: crate::sysctl::dark(),
            theme_checked: Instant::now(),
            apps,
            cat_of: Vec::new(),
            overrides: Categories::default(),
            folders: vec![],
            naming: None,
            order: Default::default(),
            cats: Vec::new(),
            recent_specs,
            query: String::new(),
            cat: None,
            recent: Vec::new(),
            shown: Vec::new(),
            sel: 0,
            kb: false,
            scroll: 0.0,
            target: 0.0,
            max_scroll: 0.0,
            chip_scroll: 0.0,
            chip_max: 0.0,
            over_chips: false,
            touch: None,
            focus: true,
            focus_t: 1.0,
            blink: Instant::now(),
            changed: None,
            last_tick: None,
            motion,
        }
    }

    fn fit_work_area(&mut self, area: windows::Win32::Foundation::RECT, dpi: f64) {
        self.work_area = Some((area, dpi));
        self.width = ((area.right - area.left) as f64 / (2.0 * dpi)) as f32;
        self.height = (((area.bottom - area.top) as f64 / (2.0 * dpi)) as f32 - 2.0 * PAD.1).max(1.0);
        let cell_width = (DEFAULT_W - 2.0 * PAD.0) / COLS as f32;
        self.cols = ((self.width - 2.0 * PAD.0) / cell_width).round().max(1.0) as usize;
        self.filter();
    }

    fn ink(&self, alpha: u8) -> (u8, u8, u8, u8) {
        if self.dark {
            white(alpha)
        } else {
            (24, 28, 36, alpha)
        }
    }

    fn pick_up(&mut self) {
        let catalog_changed = CATALOG.sync_into(&mut self.apps);
        if MENU_DIRTY.take() {
            self.refresh_menu(load_categories(), load_recents());
        } else if catalog_changed {
            self.sort_out();
        }
    }

    fn refresh_menu(&mut self, overrides: Option<Categories>, recents: Vec<String>) {
        if let Some(saved) = overrides {
            self.overrides = saved;
        }
        self.recent_specs = recents;
        self.sort_out();
    }

    fn filter(&mut self) {
        let q = self.query.trim().to_lowercase();
        self.recent.clear();
        if !q.is_empty() {
            let group = self
                .folders
                .iter()
                .position(|s| s.to_lowercase() == q)
                .map(|i| i + CATS.len())
                .or_else(|| {
                    CATS.iter().position(|&(key, _)| key.eq_ignore_ascii_case(&q) || t(key).eq_ignore_ascii_case(&q))
                })
                .or(match q.as_str() {
                    "ai" | "人工智能" => Some(8),
                    "编程" | "开发工具" => Some(6),
                    "聊天" | "通讯" => Some(4),
                    "浏览" | "上网" => Some(9),
                    "存储" | "网盘" => Some(12),
                    "网络" => Some(13),
                    "设计" | "剪辑" => Some(5),
                    "办公" => Some(1),
                    "硬件" => Some(10),
                    "系统" => Some(11),
                    "影音" => Some(2),
                    "实用工具" => Some(0),
                    _ => None,
                });
            let mut hits: Vec<(u8, usize, usize)> = self
                .apps
                .iter()
                .enumerate()
                .filter_map(|(i, a)| {
                    a.search_rank(&q)
                        .or_else(|| {
                            (group == Some(self.cat_of[i])
                                || (self.cat_of[i] >= CATS.len()
                                    && self.group_label(self.cat_of[i]).to_lowercase().contains(&q)))
                            .then_some(5)
                        })
                        .map(|r| {
                            let recent = self
                                .recent_specs
                                .iter()
                                .position(|s| s.eq_ignore_ascii_case(&a.spec))
                                .unwrap_or(usize::MAX);
                            (r, recent, i)
                        })
                })
                .collect();
            hits.sort();
            self.shown = hits.into_iter().map(|h| h.2).collect();
        } else if let Some(c) = self.cat {
            self.shown = (0..self.apps.len()).filter(|&i| self.cat_of[i] == c).collect();
        } else {
            self.recent = self
                .recent_specs
                .iter()
                .filter_map(|s| {
                    self.apps.iter().position(|a| a.spec.eq_ignore_ascii_case(s) && recent_candidate(&a.name, s))
                })
                .take(self.cols)
                .collect();
            self.shown = (0..self.apps.len()).collect();
        }
        if q.is_empty() && !self.order.is_empty() {
            self.shown.sort_by_cached_key(|&i| self.order.get(&self.apps[i].spec).copied().unwrap_or(usize::MAX));
        }
        let n = self.recent.len() + self.shown.len();
        self.sel = self.sel.min(n.saturating_sub(1));
        self.max_scroll = (self.list_h() - (self.height - GRID_Y)).max(0.0);
        self.target = self.target.clamp(0.0, self.max_scroll);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll);
    }

    fn top_of_rest(&self) -> f32 {
        if self.recent.is_empty() {
            4.0
        } else {
            4.0 + CELL_H + DIVIDER_H
        }
    }

    fn list_h(&self) -> f32 {
        self.top_of_rest() + self.shown.len().div_ceil(self.cols) as f32 * CELL_H + 8.0
    }

    /// Where cell `i` of recent ++ shown sits in the list (DIPs from the list's top).
    fn cell_xy(&self, i: usize, cw: f32) -> (f32, f32) {
        let cell_w = cw / self.cols as f32;
        if i < self.recent.len() {
            (i as f32 * cell_w, 4.0)
        } else {
            let j = i - self.recent.len();
            ((j % self.cols) as f32 * cell_w, self.top_of_rest() + (j / self.cols) as f32 * CELL_H)
        }
    }

    fn app_of(&self, i: usize) -> Option<usize> {
        if i < self.recent.len() {
            self.recent.get(i).copied()
        } else {
            self.shown.get(i - self.recent.len()).copied()
        }
    }

    fn changed_now(&mut self) {
        self.target = 0.0;
        self.scroll = 0.0;
        self.sel = 0;
        if self.motion {
            self.changed = Some(Instant::now());
        }
    }

    fn set_query(&mut self, q: String) {
        self.query = q;
        self.focus = true;
        self.kb = !self.query.is_empty();
        self.blink = Instant::now();
        self.filter();
        self.changed_now();
    }

    fn set_cat(&mut self, c: Option<usize>) {
        self.cat = c;
        self.query.clear();
        self.kb = false;
        self.filter();
        self.changed_now();
    }

    fn launch(&self, ai: usize) -> Cmd {
        let spec = self.apps[ai].spec.clone();
        if spec == "macdock:settings" {
            return Cmd::Settings;
        }
        remember(&self.apps[ai].name, &spec);
        Cmd::Launch(spec)
    }

    fn move_sel(&mut self, d: i32) {
        let n = self.recent.len() + self.shown.len();
        if n == 0 {
            return;
        }
        if !self.kb {
            self.kb = true;
            return;
        }
        // up and down from the recent row go to the same column in the next row, and back
        let s = self.sel as i32;
        let r = self.recent.len() as i32;
        let next = if d.abs() == self.cols as i32 && r > 0 && (s < r) != (s + d < r) {
            if d > 0 {
                r + s % self.cols as i32
            } else {
                (s - r) % self.cols as i32
            }
        } else {
            s + d
        };
        self.sel = next.clamp(0, n as i32 - 1) as usize;
        // keep it in view
        let (_, y) = self.cell_xy(self.sel, self.width - 2.0 * PAD.0);
        let view = self.height - GRID_Y;
        if y < self.target {
            self.target = (y - 4.0).max(0.0);
        } else if y + CELL_H > self.target + view {
            self.target = (y + CELL_H - view + 8.0).min(self.max_scroll);
        }
        if !self.motion {
            self.scroll = self.target;
        }
    }

    fn scroll_by(&mut self, d: f32, touch: bool) {
        if touch {
            self.touch = Some(Instant::now());
            // past the ends it gives, like a rubber band, and springs back when the fingers lift
            let over = self.scroll - self.scroll.clamp(0.0, self.max_scroll);
            let k = if over * d > 0.0 { 0.42 / (1.0 + over.abs() / 36.0) } else { 1.0 };
            self.scroll = (self.scroll + d * k).clamp(-80.0, self.max_scroll + 80.0);
            self.target = self.scroll;
        } else {
            self.target = (self.target + d).clamp(0.0, self.max_scroll);
            if !self.motion {
                self.scroll = self.target;
            }
        }
        self.last_tick = None;
    }
}

impl Content for Apps {
    fn width(&self) -> f32 {
        self.width + 2.0 * MARGIN
    }

    fn centered_work_area(&self) -> Option<(windows::Win32::Foundation::RECT, f64)> {
        self.work_area
    }

    fn padding(&self) -> (f32, f32) {
        PAD
    }

    fn glass(&self) -> Option<f32> {
        Some(self.height)
    }

    fn motion(&self) -> bool {
        self.motion
    }

    fn animating(&self) -> bool {
        self.touch.is_some()
            || (self.scroll - self.target).abs() > 0.3
            || (self.focus_t - if self.focus { 1.0 } else { 0.0 }).abs() > 0.001
            || self.changed.is_some()
    }

    fn period_ms(&self) -> u32 {
        BLINK_MS as u32 / 2
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.theme_checked).as_millis() >= 250 {
            self.dark = crate::sysctl::dark();
            self.theme_checked = now;
        }
        let dt = self.last_tick.map_or(0.016, |t| (now - t).as_secs_f32()).min(0.05);
        self.last_tick = Some(now);
        let goal = if self.focus { 1.0 } else { 0.0 };
        self.focus_t = if !self.motion || (self.focus_t - goal).abs() < 0.001 {
            goal
        } else {
            goal + (self.focus_t - goal) * (-dt * 16.0).exp()
        };
        if self.changed.is_some_and(|c| c.elapsed().as_secs_f32() * 1000.0 > RESULTS_IN_MS) {
            self.changed = None;
        }
        if self.touch.is_some_and(|t| t.elapsed().as_millis() > TOUCH_END_MS) {
            self.touch = None;
            self.target = self.scroll.clamp(0.0, self.max_scroll);
        }
        if self.touch.is_none() {
            if (self.scroll - self.target).abs() <= 0.3 {
                self.scroll = self.target;
            } else {
                self.scroll = self.target + (self.scroll - self.target) * (-dt * 15.0).exp();
            }
        }
    }

    fn opened(&mut self, hwnd: isize) {
        open_catalog(hwnd);
        self.data();
    }

    fn closing(&mut self) {
        MENU_DIRTY.set(false);
        close_catalog();
    }

    fn data(&mut self) {
        self.pick_up();
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        let tint = if self.dark { (16, 22, 32, 136) } else { (248, 250, 255, 209) };
        ui.fill(-PAD.0, -PAD.1, self.width, self.height + 2.0 * PAD.1, crate::flyout::GLASS_R, tint);
        self.draw_header(ui);
        self.draw_chips(ui);
        ui.line(6., 72., ui.w - 6., 72., 0.75, self.ink(36));
        self.draw_grid(ui);
        self.height
    }

    fn hover(&mut self, id: Option<u32>) {
        self.over_chips = id.is_some_and(|i| (ID_CHIP..ID_APP).contains(&i));
    }

    fn drop_on(&mut self, from: u32, to: u32) {
        if self.naming.is_some() {
            return;
        }
        let Some(ai) = from.checked_sub(ID_APP).and_then(|i| self.app_of(i as usize)) else { return };
        let spec = self.apps[ai].spec.clone();
        if to == ID_SEARCH {
            self.naming = Some(spec);
            self.query.clear();
            self.focus = true;
        } else if (ID_CHIP..ID_APP).contains(&to) {
            let c = (to - ID_CHIP) as usize;
            if !self.cats.contains(&c) {
                return;
            }
            let key = if c < CATS.len() { CATS[c].0.to_owned() } else { format!("folder:{}", self.group_label(c)) };
            self.assign_group(spec, key);
        } else if self.query.is_empty() && to >= ID_APP + self.recent.len() as u32 {
            if let Some(bi) = self.app_of((to - ID_APP) as usize) {
                if ai == bi {
                    return;
                }
                self.arrange(ai, bi);
            }
        }
    }
    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        if self.naming.is_some() {
            return Cmd::None;
        }
        match id {
            ID_SEARCH => {
                self.focus = true;
                self.blink = Instant::now();
                Cmd::None
            }
            ID_MORE => Cmd::Settings,
            _ if (ID_CHIP..ID_APP).contains(&id) => {
                let c = (id - ID_CHIP) as usize;
                self.set_cat(if self.cat == Some(c) { None } else { Some(c) });
                Cmd::None
            }
            _ => match id.checked_sub(ID_APP).and_then(|i| self.app_of(i as usize)) {
                Some(ai) => self.launch(ai),
                None => Cmd::None,
            },
        }
    }

    fn right_click_at(&mut self, id: u32, screen: (i32, i32)) -> Cmd {
        match id.checked_sub(ID_APP).filter(|_| id >= ID_APP).and_then(|i| self.app_of(i as usize)) {
            Some(ai) => {
                if self.apps[ai].spec == "macdock:settings" {
                    Cmd::Settings
                } else {
                    Cmd::Manage(self.apps[ai].spec.clone(), self.cat_of[ai], screen)
                }
            }
            None => Cmd::None,
        }
    }

    fn wheel(&mut self, delta: i32) {
        let touch = delta % 120 != 0 || self.touch.is_some();
        if self.over_chips && self.chip_max > 0.0 {
            self.chip_scroll =
                (self.chip_scroll - delta as f32 * if touch { TOUCH } else { NOTCH / 120.0 }).clamp(0.0, self.chip_max);
            return;
        }
        let d = -delta as f32 * if touch { TOUCH } else { NOTCH / 120.0 };
        self.scroll_by(d, touch && self.motion);
    }

    fn hwheel(&mut self, delta: i32) {
        if self.chip_max > 0.0 {
            self.chip_scroll = (self.chip_scroll + delta as f32 * TOUCH).clamp(0.0, self.chip_max);
        }
    }

    fn commit(&mut self, s: &str) {
        if self.naming.is_some() {
            self.query = crate::flyout::ime::append(&self.query, s, 16);
        } else {
            self.set_query(crate::flyout::ime::append(&self.query, s, 40));
        }
    }

    fn char(&mut self, c: char) -> Cmd {
        if self.naming.is_some() {
            match c {
                '\r' if !self.query.trim().is_empty() => {
                    let key = format!("folder:{}", self.query.trim());
                    // 保存失败时保留输入和目标，用户仍可重试或按 Esc 取消。
                    if let Some(spec) = self.naming.clone() {
                        self.assign_group(spec, key);
                    }
                }
                '\u{8}' => {
                    self.query.pop();
                }
                c if !c.is_control() && self.query.chars().count() < 16 => self.query.push(c),
                _ => {}
            }
            return Cmd::None;
        }
        match c {
            '\u{8}' => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(q);
            }
            '\r' => {
                if let Some(ai) = self.app_of(self.sel).filter(|_| self.kb || !self.query.is_empty()) {
                    return self.launch(ai);
                }
            }
            '\t' => {}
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
            0x25 => self.move_sel(-1),
            0x27 => self.move_sel(1),
            0x26 => self.move_sel(-(self.cols as i32)),
            0x28 => self.move_sel(self.cols as i32),
            0x21 => self.scroll_by(-(self.height - GRID_Y) * 0.8, false),
            0x22 => self.scroll_by((self.height - GRID_Y) * 0.8, false),
            0x24 => self.scroll_by(-self.max_scroll - 100.0, false),
            0x23 => self.scroll_by(self.max_scroll + 100.0, false),
            _ => {}
        }
        Cmd::None
    }

    fn escape(&mut self) -> Cmd {
        if self.naming.take().is_some() {
            self.set_query(String::new());
            return Cmd::None;
        }
        if !self.query.is_empty() {
            self.set_query(String::new());
            self.focus = true;
            Cmd::None
        } else if self.cat.is_some() {
            self.set_cat(None);
            Cmd::None
        } else {
            Cmd::Close
        }
    }
}

#[cfg(test)]
mod tests;
