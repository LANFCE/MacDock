//! Independent desktop widgets. Each tile owns one layered window and a small cached surface.
//! Shared UI thread, timer, wallpaper and data workers. Grid packing seeds undragged tiles.
//! The tiles are glass over the wallpaper in one of four styles (built once, rebuilt when the wallpaper, the
//! display or the layout changes); only the contents redraw, every 5 s and only when something shown changed,
//! or at once when a worker (widget_data.rs) brings news. Nothing is read for a kind that is not on the desktop,
//! and nothing at all while a game is fullscreen.
//! Left-click opens the matching app (or ticks a task, or works the media buttons), left-drag moves the
//! selected card. Right-click to snap, resize, remove, or open the editor.

mod context_menu;
mod dates;
pub(crate) mod fly_widgets;
mod interaction;
mod layout;
mod lighting;
mod paint;
mod queue_panel;
pub(crate) mod widget_cfg;
pub(crate) mod widget_data;
mod window;

#[cfg(test)]
use self::widget_data::{Media, Weather};
use context_menu::{Act, WidgetMenu};
#[allow(unused_imports)]
pub use dates::{civil, countdown_target};
#[cfg(test)]
use dates::{days_in, weekday};
#[cfg(test)]
use lighting::card_rain;
pub(crate) use lighting::FROST_RADIUS;
use lighting::{rain_strength, sky_period, Light, TIMER_LIGHT, WM_LEAVE_CARD};
pub use paint::preview;
use paint::{dot, line, paint, Data, WHITE};
#[cfg(test)]
use tiny_skia::{Color, PixmapPaint};
use window::make_window;
pub(crate) use window::{shutdown, start};
#[cfg(test)]
use windows::Win32::Foundation::SYSTEMTIME;

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;

use tiny_skia::{Pixmap, Stroke, Transform};
use windows::core::w;
use windows::Win32::Foundation::{FILETIME, HWND, POINT, RECT};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{self, Surface};
use crate::widget_cfg::{Size, WidgetCfg};

const TILE: f32 = 164.0; // DIPs at scale 1
const GAP: f32 = 14.0;
const RADIUS: f32 = 29.0;
const MARGIN: f32 = 22.0; // shadow room
const TIMER_TICK: usize = 1;
const TIMER_LAYOUT: usize = 3;
const TIMER_SKY: usize = 4;
const TIMER_LYRIC: usize = 6;

// A work-area broadcast can arrive even when every monitor is unchanged.
// Rebuilding all refractive layers on the UI thread costs several frames.
type Geometry = Vec<(crate::display::Display, RECT)>;
thread_local! {
    static LAST_GEOMETRY: RefCell<Geometry> = const { RefCell::new(Vec::new()) };
    static WINDOW_MOTION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn window_motion(active: bool) {
    WINDOW_MOTION.with(|v| v.set(active));
}

fn geometry() -> Geometry {
    let mut screens: Geometry = std::iter::once(crate::display::Display::primary())
        .chain(crate::display::secondary())
        .map(|d| {
            let p = POINT { x: d.rect.left, y: d.rect.top };
            (d, crate::display::work_at(p).0)
        })
        .collect();
    screens.sort_by_key(|(d, _)| (d.rect.left, d.rect.top, d.id.0 as usize));
    screens
}

fn layout_changed() -> bool {
    let current = geometry();
    LAST_GEOMETRY.with(|prev| *prev.borrow() != current)
}
const TIMER_TRANSITION: usize = 5;
pub fn check_weather_animation() {
    each(|w| w.check_sky());
}

// One short burst per wallpaper change. Explorer may still be crossfading
// during the first sample. No periodic timer on a stationary desktop.
const TIMER_WALLPAPER: usize = 2;
const WALL_DELAYS: [u32; 3] = [140, 760, 1900];

pub fn work_area_settled() {
    if STARTED.with(|s| s.get()) {
        let mut moving = false;
        each(|w| moving |= w.dragging);
        if moving {
            return;
        }
        if layout_changed() {
            reload();
        } else {
            refresh_cards();
        }
    }
}

fn refresh_wallpaper() {
    gfx::forget_desktop();
    gfx::wallpaper_probe(refresh_cards);
}

fn refresh_cards() {
    each(|w| {
        if w.paused || w.dragging {
            // Resume/drop will rebuild at the final position.
            w.glass = None;
            w.shown.clear();
        } else if w.update_glass(true) {
            w.shown.clear();
            w.render();
        }
    });
}

const TICK_MS: u32 = 5000;

thread_local! {
    static STATE: RefCell<Vec<Widgets>> = const { RefCell::new(Vec::new()) };
    static STARTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PAUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// show desktop is on: the desktop window sits in the topmost band, so we must too to stay visible
    static RAISED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn with_cards<R>(f: impl FnOnce(&mut [Widgets]) -> R) -> Option<R> {
    let result = STATE.with(|st| {
        let mut list = st.try_borrow_mut().ok()?;
        Some(f(&mut list))
    })?;
    // Win32 可能在呈现期间同步关闭卡片。退出最外层借用后再更新列表和主计时器。
    window::finish_destroyed();
    Some(result)
}

fn with<R>(h: HWND, f: impl FnOnce(&mut Widgets) -> R) -> Option<R> {
    with_cards(|list| list.iter_mut().find(|w| w.hwnd == h).map(f)).flatten()
}

fn each(f: impl FnMut(&mut Widgets)) {
    with_cards(|list| list.iter_mut().for_each(f));
}

/// Follow the desktop up while show desktop is on, back to the bottom when it ends.
pub fn set_raised(on: bool) {
    // Explorer 在前台通知之后仍可能改动窗口。即使逻辑状态相同，也要重申上层位置。
    if !RAISED.with(|r| r.replace(on)) && !on {
        return;
    }
    each(|w| {
        if on {
            if !w.cfg.tiles.is_empty() {
                crate::platform::window::raise_on_desktop(w.hwnd);
            }
        } else {
            unsafe {
                let _ = SetWindowPos(w.hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    });
}

/// Read the layout again from config.json (Edit Widgets changed it) and redraw.
pub fn preserve_positions(cfg: &mut WidgetCfg) {
    each(|w| {
        if let Some(t) = cfg.tiles.get_mut(w.index) {
            if t.origin.is_none() && w.cfg.tiles.first().is_some_and(|current| current.kind == t.kind) {
                t.origin = Some(w.pos);
            }
        }
    });
}

pub fn reload() {
    if !STARTED.with(|s| s.get()) {
        return;
    }
    let cfg = WidgetCfg::load();
    let groups = cfg.groups();
    let mut visible = cfg.clone();
    visible.tiles = groups.iter().map(|g| cfg.tiles[g[0]].clone()).collect();
    let paused = PAUSE.with(|p| p.get());
    if !window::resize_hosts(groups.len(), paused, make_window) {
        return;
    }
    with_cards(|list| unsafe {
        let mut occupied = Vec::with_capacity(groups.len());
        for (i, group) in groups.iter().take(list.len()).enumerate() {
            let w = &mut list[i];
            if i == 0 {
                widget_data::set_notify(w.hwnd);
                if !paused {
                    window::start_tick(w.hwnd);
                }
            }
            let selected = group
                .iter()
                .position(|&j| j == w.index && w.cfg.tiles.first().is_some_and(|t| t.kind == cfg.tiles[j].kind))
                .unwrap_or(0);
            w.index = i;
            w.configure(&visible, &occupied);
            occupied.push(w.card());
            w.deck = group.iter().map(|&j| (j, cfg.tiles[j].clone())).collect();
            w.select_card(selected);
            w.last_priority = None;
            w.rotate_at = std::time::Instant::now() + std::time::Duration::from_secs(90);
            w.render();
            let _ = ShowWindow(w.hwnd, SW_SHOWNOACTIVATE);
        }
        LAST_GEOMETRY.with(|prev| *prev.borrow_mut() = geometry());
    });
    window::sync_media();
}

/// A game is fullscreen: no ticks, no reads, until it ends.
pub fn pause(on: bool) {
    widget_data::set_paused(on);
    PAUSE.with(|p| p.set(on));
    each(|w| {
        if w.paused == on {
            return;
        }
        if on {
            queue_panel::close_now();
            w.finish_light();
        }
        w.paused = on;
        if on {
            w.transition(true);
        }
        if on && w.sky.is_some() {
            unsafe {
                let _ = KillTimer(w.hwnd, TIMER_SKY);
            }
        }
        if on {
            unsafe {
                let _ = KillTimer(w.hwnd, TIMER_LYRIC);
            }
        }
        if w.primary {
            unsafe {
                if on {
                    let _ = KillTimer(w.hwnd, TIMER_TICK);
                } else {
                    window::start_tick(w.hwnd);
                }
            }
        }
        if !on {
            w.shown.clear();
            w.render();
        }
    });
}

#[derive(Clone, Copy, Debug)]
enum Hit {
    Task(usize, u64),
    Media(u8),
    Queue,
}

struct Spot {
    tile: usize,
    hit: Hit,
    r: (f32, f32, f32, f32),
}

thread_local! {
    static REDUCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EDITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    // WindowFromPoint synchronously asks our own WM_NCHITTEST. During a
    // render STATE is already mutably borrowed, so expose just the card
    // bounds to that nested query, never a second reference to Widgets.
    static PROBE_CARD: std::cell::Cell<Option<(HWND,RECT)>> = const {std::cell::Cell::new(None)};
    static SNAP: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
}

static LYRIC_SIZE: AtomicU8 = AtomicU8::new(85);
static LYRIC_COLOR: AtomicU32 = AtomicU32::new(0x00FF_E699);
static STOCK_SAT: AtomicU8 = AtomicU8::new(52);
static ICE_REFRACT: AtomicU32 = AtomicU32::new(194);
static ICE_GEN: AtomicU32 = AtomicU32::new(0);
static GLASS_OPACITY_PREVIEW: AtomicU8 = AtomicU8::new(255);
static GLASS_OPACITY_GEN: AtomicU32 = AtomicU32::new(0);

pub fn set_glass_opacity_preview(val: Option<u8>) {
    let raw = val.map_or(255, |v| v.min(100));
    if GLASS_OPACITY_PREVIEW.swap(raw, Ordering::AcqRel) != raw {
        GLASS_OPACITY_GEN.fetch_add(1, Ordering::AcqRel);
        each(|w| {
            w.glass = None;
            w.shown.clear();
            w.render();
        });
        widget_data::notify_widgets();
    }
}

pub(super) fn effective_glass_opacity(cfg_val: u8) -> u8 {
    let p = GLASS_OPACITY_PREVIEW.load(Ordering::Acquire);
    if p <= 100 { p } else { cfg_val.min(100) }
}

pub fn set_ice_refract(refract: u32) {
    let r = refract.clamp(0, 300);
    if ICE_REFRACT.swap(r, Ordering::AcqRel) != r {
        ICE_GEN.fetch_add(1, Ordering::AcqRel);
        each(|w| {
            if w.cfg.glass == "ice" {
                w.glass = None;
                w.shown.clear();
                w.render();
            }
        });
        widget_data::notify_widgets();
    }
}

pub(super) fn ice_refract() -> f32 {
    ICE_REFRACT.load(Ordering::Acquire) as f32 / 100.0
}

pub(super) fn ice_refract_raw() -> u32 {
    ICE_REFRACT.load(Ordering::Acquire)
}

pub fn set_appearance(lyric_size: u8, lyric_color: (u8, u8, u8), stock_sat: u8) {
    let ls = lyric_size.clamp(60, 140);
    let lc = ((lyric_color.0 as u32) << 16) | ((lyric_color.1 as u32) << 8) | (lyric_color.2 as u32);
    let ss = stock_sat.clamp(20, 100);
    let ch = LYRIC_SIZE.swap(ls, Ordering::AcqRel) != ls
        || LYRIC_COLOR.swap(lc, Ordering::AcqRel) != lc
        || STOCK_SAT.swap(ss, Ordering::AcqRel) != ss;
    if ch {
        each(|w| w.render());
        widget_data::notify_widgets();
    }
}

pub(super) fn current_appearance() -> (u8, (u8, u8, u8), u8) {
    let ls = LYRIC_SIZE.load(Ordering::Acquire);
    let lc = LYRIC_COLOR.load(Ordering::Acquire);
    let ss = STOCK_SAT.load(Ordering::Acquire);
    (ls, (((lc >> 16) & 0xFF) as u8, ((lc >> 8) & 0xFF) as u8, (lc & 0xFF) as u8), ss)
}

pub fn reduce_motion(on: bool) {
    if REDUCED.with(|e| e.replace(on)) != on {
        each(|w| {
            if on {
                w.finish_light();
                w.transition(true);
            }
            if w.sky.is_none() && !w.cfg.tiles.first().is_some_and(|t| t.kind == "weather") {
                return;
            }
            w.shown.clear();
            w.render();
        });
    }
}

pub fn editing(on: bool) {
    if EDITING.with(|e| e.replace(on)) == on {
        return;
    }
    each(|w| {
        w.stop_light();
        w.shown.clear();
        w.render();
    });
}

struct Widgets {
    sky: Option<(Pixmap, u8, std::time::Instant, bool)>,
    sky_check: std::time::Instant,
    sky_probe: usize,
    wind: f32,
    rain: f32,
    snowfall: f32,
    ambient: f32,
    minus_down: bool,
    hwnd: HWND,
    index: usize,
    primary: bool,
    deck: Vec<(usize, crate::widget_cfg::Tile)>,
    rotate_at: std::time::Instant,
    last_priority: Option<usize>,
    light: Option<Light>,
    wheel: i32,
    rate: Option<[u64; 2]>,
    disks: Vec<(char, u64, u64)>,
    wall_step: usize,
    wall_hash: u64,
    ice_gen: u32,
    opacity_gen: u32,
    blend: Option<(std::time::Instant, Vec<u8>, Pixmap)>,
    s: f32, // device px per DIP
    cfg: WidgetCfg,
    /// each tile's rect in client px
    rects: Vec<(f32, f32, f32, f32)>,
    pos: (i32, i32), // window top-left, screen px
    size: (u32, u32),
    glass: Option<Pixmap>,     // shadows + glass tiles, no content
    faces: Vec<(u32, Pixmap)>, // clock dials by diameter, without hands
    surface: Option<Surface>,
    cpu_prev: Option<(u64, u64)>, // (idle, total) 100 ns units
    cpu: f32,
    shown: String, // what the last frame displayed; same again = no repaint
    spots: Vec<Spot>,
    festive: bool,
    paused: bool,
    dragging: bool,   // left button went down on a tile
    drag_moved: bool, // ... and the mouse has since moved past the click slop, so it is a drag
    drag_start: (i32, i32),
    initial_pos: (i32, i32),
}

fn ft(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

fn next_card(current: usize, len: usize, priority: Option<usize>, last: Option<usize>) -> usize {
    priority.filter(|&i| i < len && i != current && Some(i) != last).unwrap_or((current + 1) % len.max(1))
}
#[test]
fn stack_prioritizes_new_conditions_without_starving_other_tiles() {
    assert_eq!(next_card(0, 4, Some(2), None), 2);
    assert_eq!(next_card(2, 4, Some(2), Some(2)), 3);
    assert_eq!(next_card(3, 4, Some(2), Some(2)), 0);
    assert_eq!(next_card(0, 4, Some(2), Some(2)), 1);
    assert_eq!(next_card(1, 2, Some(9), None), 0);
}
/// (percent, plugged in, charging); None without a battery.
fn power() -> Option<(u8, bool, bool)> {
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut ps).ok()? };
    if ps.BatteryFlag == 128 || ps.BatteryLifePercent > 100 {
        return None;
    }
    let ac = ps.ACLineStatus == 1;
    Some((ps.BatteryLifePercent, ac, ac && ps.BatteryFlag & 8 != 0))
}

fn memory() -> f32 {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        if GlobalMemoryStatusEx(&mut m).is_ok() {
            return m.dwMemoryLoad as f32 / 100.0;
        }
    }
    0.0
}

fn disk() -> f32 {
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        if GetDiskFreeSpaceExW(w!("C:\\"), None, Some(&mut total), Some(&mut free)).is_ok() && total > 0 {
            return 1.0 - free as f32 / total as f32;
        }
    }
    0.0
}

impl Widgets {
    fn u(&self) -> f32 {
        self.s * self.cfg.scale
    }

    fn select_card(&mut self, n: usize) {
        let Some((idx, tile)) = self.deck.get(n) else { return };
        self.index = *idx;
        self.cfg.tiles[0] = tile.clone();
        self.shown.clear();
        self.spots.clear();
        self.cpu_prev = None;
    }

    fn schedule(&mut self) {
        if self.blend.is_none() {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_TRANSITION);
            }
        } else if self.paused
            || REDUCED.with(|v| v.get())
            || unsafe { SetTimer(self.hwnd, TIMER_TRANSITION, 16, None) == 0 }
        {
            self.transition(true);
        }
    }

    fn transition(&mut self, finish: bool) {
        let progress = |t: std::time::Instant| if finish { 1. } else { gfx::reveal(t.elapsed().as_secs_f32() / 0.21) };
        if let Some((start, old, new)) = &self.blend {
            let k = (progress(*start) * 256.).round() as u16;
            if let Some(sf) = self.surface.as_mut() {
                for ((out, &a), &b) in sf.bytes().iter_mut().zip(old).zip(new.data()) {
                    *out = ((a as u16 * (256 - k) + b as u16 * k + 128) >> 8) as u8;
                }
                sf.present(self.hwnd, self.pos.0, self.pos.1);
            }
            if k == 256 {
                self.blend = None;
            }
        }
        if self.blend.is_none() {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_TRANSITION);
            }
        }
    }

    // Piggyback on the data tick. Never wake an obscured stack or advance it
    // while it is being read, dragged or edited.
    fn rotate_stack(&mut self) -> bool {
        let now = std::time::Instant::now();
        if self.deck.len() < 2
            || now < self.rotate_at
            || self.paused
            || self.dragging
            || self.blend.is_some()
            || EDITING.with(|v| v.get())
            || REDUCED.with(|v| v.get())
        {
            return false;
        }
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) }.is_err() || self.window_at(point) == self.hwnd || !self.sky_visible() {
            self.rotate_at = now + std::time::Duration::from_secs(15);
            return false;
        }
        let current = self.deck.iter().position(|t| t.0 == self.index).unwrap_or(0);
        let priority = self
            .deck
            .iter()
            .enumerate()
            .filter_map(|(i, (_, tile))| {
                let score = match tile.kind.as_str() {
                    "battery" if power().is_some_and(|(level, ac, _)| !ac && level <= 20) => 3,
                    "weather" => match widget_data::weather(&tile.text)
                        .0
                        .and_then(Result::ok)
                        .map(|w| widget_data::describe(w.code).1)
                    {
                        Some(6) => 2,
                        Some(4 | 5) => 1,
                        _ => 0,
                    },
                    _ => 0,
                };
                (score > 0).then_some((score, i))
            })
            .max()
            .map(|(_, i)| i);
        let next = next_card(current, self.deck.len(), priority, self.last_priority);
        self.last_priority = priority;
        self.rotate_at = now + std::time::Duration::from_secs(90);
        self.wheel = 0;
        self.show_stack(next);
        true
    }

    fn scroll_stack(&mut self, delta: i32) -> bool {
        if self.deck.len() < 2 || self.dragging || self.paused {
            return false;
        }
        self.rotate_at = std::time::Instant::now() + std::time::Duration::from_secs(300);
        self.wheel += delta;
        let steps = self.wheel / 120;
        self.wheel %= 120;
        if steps != 0 {
            let current = self.deck.iter().position(|t| t.0 == self.index).unwrap_or(0);
            let next = (current as i32 - steps).rem_euclid(self.deck.len() as i32);
            if next as usize != current {
                self.show_stack(next as usize);
            }
        }
        true
    }
    fn show_stack(&mut self, next: usize) {
        self.stop_light();
        // Rapid reversals start with the intermediate frame on screen.
        let old = if !REDUCED.with(|v| v.get()) && !EDITING.with(|v| v.get()) {
            self.surface.as_mut().filter(|sf| sf.w as u64 * sf.h as u64 <= 800_000).map(|sf| sf.bytes().to_vec())
        } else {
            None
        };
        self.select_card(next);
        if self.cfg.glass == "tinted" {
            self.glass = None;
        }
        self.render_from(old);
    }

    fn sample_cpu(&mut self) {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return;
        }
        let (i, t) = (ft(idle), ft(kernel) + ft(user)); // kernel time includes idle
        if let Some((pi, pt)) = self.cpu_prev {
            let dt = t.saturating_sub(pt);
            if dt > 0 {
                self.cpu = 1.0 - i.saturating_sub(pi) as f32 / dt as f32;
            }
        }
        self.cpu_prev = Some((i, t));
    }

    fn render(&mut self) {
        self.render_from(None);
    }

    fn render_from(&mut self, old: Option<Vec<u8>>) {
        if self.paused || self.cfg.tiles.is_empty() {
            return;
        }
        let cur_ice_gen = ICE_GEN.load(Ordering::Acquire);
        let cur_op_gen = GLASS_OPACITY_GEN.load(Ordering::Acquire);
        if (self.cfg.glass == "ice" && self.ice_gen != cur_ice_gen) || self.opacity_gen != cur_op_gen {
            self.ice_gen = cur_ice_gen;
            self.opacity_gen = cur_op_gen;
            self.glass = None;
            self.shown.clear();
        }
        if self.glass.is_none() {
            self.ice_gen = cur_ice_gen;
            self.opacity_gen = cur_op_gen;
            self.build_glass();
        }
        // one snapshot of everything the tiles show; the frame is redrawn only when it changes
        let need = |k: &str| self.cfg.tiles.iter().any(|t| t.kind == k);
        let (traffic, storage) = (need("traffic"), need("storage"));
        let (n_bat, n_sys, n_media, n_ai, n_notes, n_tasks) =
            (need("battery"), need("system"), need("now_playing"), need("ai_usage"), need("notes"), need("tasks"));
        let t = unsafe { GetLocalTime() };
        let mut key = format!("{}", self.glass.is_some());
        if need("clock") || need("digital_clock") {
            key += &format!(" {}:{}", t.wHour, t.wMinute);
        }
        let calendar = need("month") || need("date");
        if calendar || need("countdown") || need("digital_clock") {
            key += &format!(" day={}-{}-{}", t.wYear, t.wMonth, t.wDay);
        }
        key += &format!(" {:?} {}", crate::i18n::lang(), gfx::ui_face());
        let power = if n_bat { power() } else { None };
        key += &format!(" {power:?}");
        let (mut mem, mut dsk) = (0.0, 0.0);
        if n_sys {
            self.sample_cpu();
            (mem, dsk) = (memory(), disk());
            key += &format!(" {:.0} {:.0} {:.0}", self.cpu * 100.0, mem * 100.0, dsk * 100.0);
        }
        let (media, mgen) = if n_media { widget_data::media(true) } else { (None, 0) };
        let media_lyrics = media.as_ref().and_then(widget_data::widget_lyrics);
        let lyric_idx = media_lyrics.as_ref().and_then(|(_, _, idx)| *idx);
        let lyric_len = media_lyrics.as_ref().map_or(0, |(_, l, _)| l.len());
        let lyric_prog_bucket = media_lyrics.as_ref().map_or(0, |(p, _, _)| (p * 100.0).round() as u32);
        let want_lyric_timer = n_media
            && media.as_ref().is_some_and(|m| m.playing)
            && lyric_len > 0
            && !self.paused;
        unsafe {
            if want_lyric_timer {
                SetTimer(self.hwnd, TIMER_LYRIC, 350, None);
            } else {
                let _ = KillTimer(self.hwnd, TIMER_LYRIC);
            }
        }
        key += &format!(" m{mgen} ly{lyric_idx:?}/{lyric_len} p{lyric_prog_bucket}");
        let ai = if n_ai { crate::ai_usage::summary() } else { None };
        if n_ai {
            key += &format!(" a{}", crate::ai_usage::generation());
        }
        let (notes, nstamp) = if n_notes { widget_data::notes() } else { (Arc::new(String::new()), 0) };
        let (tasks, tstamp) = if n_tasks { widget_data::tasks() } else { (Vec::new(), 0) };
        key += &format!(" n{nstamp} t{tstamp}");
        let mut weather = Vec::with_capacity(self.cfg.tiles.len());
        let mut stocks = Vec::with_capacity(self.cfg.tiles.len());
        for tile in &self.cfg.tiles {
            if tile.kind == "weather" {
                let (w, g) = widget_data::weather(&tile.text);
                key += &format!(" w{g}");
                weather.push(w);
            } else {
                weather.push(None);
            }
            if tile.kind == "stocks" {
                let (board, g) = widget_data::stocks(&tile.text);
                key += &format!(" s{g}");
                stocks.push(Some(board));
            } else {
                stocks.push(None);
            }
        }
        if traffic {
            self.rate = widget_data::readout(true).0;
            key += &format!(" {:?}", self.rate);
        }
        if storage {
            self.disks = widget_data::readout(false).1;
            for &(id, free, total) in &self.disks {
                key += &format!(" {id} {} {total}", free >> 24);
            }
        }
        let lyric_size = LYRIC_SIZE.load(Ordering::Acquire);
        let lc = LYRIC_COLOR.load(Ordering::Acquire);
        let lyric_color = (((lc >> 16) & 0xFF) as u8, ((lc >> 8) & 0xFF) as u8, (lc & 0xFF) as u8);
        let stock_sat = STOCK_SAT.load(Ordering::Acquire);
        let ice_r = ICE_REFRACT.load(Ordering::Acquire);
        let eff_op = effective_glass_opacity(self.cfg.glass_opacity);
        let queue_open = n_media && queue_panel::is_open();
        key += &format!(" ap{lyric_size}/{lc:06x}/{stock_sat}/ir{ice_r}/op{eff_op} q{queue_open}");
        if n_media && queue_open {
            let hi = self
                .cfg
                .tiles
                .first()
                .filter(|t| t.accent != 0)
                .map_or(lyric_color, |t| Widgets::shade(t.color(), 0.36));
            queue_panel::refresh_if_open(media.as_ref(), hi, &self.cfg.glass, eff_op);
        }
        if key == self.shown {
            return;
        }
        if calendar
            && self.shown.split_whitespace().find(|s| s.starts_with("day="))
                != key.split_whitespace().find(|s| s.starts_with("day="))
        {
            self.festive = crate::config::Config::load().festive(); // a new day
        }
        self.shown = key;
        let d = Data {
            t,
            power,
            cpu: self.cpu,
            mem,
            dsk,
            media,
            media_lyrics,
            lyric_size,
            lyric_color,
            stock_sat,
            ai,
            notes,
            tasks,
            task_version: tstamp,
            weather,
            stocks,
        };
        let Some(mut pm) = self.draw_all(&d) else {
            self.shown.clear();
            return;
        };
        if self.deck.len() > 1 {
            let (x, y, w, h) = self.rects[0];
            let u = self.u();
            let spacing = (7. * u).min((h - 48. * u) / self.deck.len() as f32);
            for (i, (idx, _)) in self.deck.iter().enumerate() {
                let cy = y + h * 0.5 + (i as f32 - (self.deck.len() - 1) as f32 * 0.5) * spacing;
                dot(&mut pm, x + w - 6. * u, cy, 2.3 * u, (0, 0, 0), 60);
                dot(&mut pm, x + w - 6. * u, cy, 1.8 * u, WHITE, if *idx == self.index { 245 } else { 85 });
            }
        }
        let sky = d
            .weather
            .first()
            .and_then(Option::as_ref)
            .and_then(|v| v.as_ref().ok())
            .map(|wx| {
                self.wind = wx.wind_x;
                self.snowfall = crate::snow::snow_density(wx.code, wx.precip);
                self.ambient = crate::snow::ambient(wx.day, wx.dusk);
                self.rain = rain_strength(wx.code, wx.precip);
                widget_data::describe(wx.code).1
            })
            .filter(|p| matches!(p, 1..=6) && !REDUCED.with(|e| e.get()) && !EDITING.with(|e| e.get()));
        if EDITING.with(|e| e.get()) {
            let (x, y, w, h) = self.rects[0];
            let u = self.u();
            if let Some(border) = gfx::rrect(x, y, w, h, RADIUS * u) {
                pm.stroke_path(
                    &border,
                    &paint(WHITE, 175),
                    &Stroke { width: 1.5 * u, ..Default::default() },
                    Transform::identity(),
                    None,
                );
            }
            let (cx, cy) = (x + 10. * u, y + 10. * u);
            dot(&mut pm, cx, cy, 11. * u, (236, 239, 245), 250);
            line(&mut pm, cx - 5. * u, cy, cx + 5. * u, cy, 2. * u, (33, 36, 42), 255);
        }

        if let (Some(light), Some(glass), Some(&rect)) = (&mut self.light, &self.glass, self.rects.first()) {
            light.foreground = Some(pm);
            pm = glass.clone();
            light.paint(pm.data_mut(), glass, rect, self.s * self.cfg.scale);
        }
        if self.surface.as_ref().is_none_or(|sf| (sf.w, sf.h) != self.size) {
            self.surface = Surface::new(self.size.0, self.size.1);
        }
        if let Some(sf) = self.surface.as_mut() {
            self.blend =
                old.filter(|v| v.len() == pm.data().len()).map(|from| (std::time::Instant::now(), from, pm.clone()));
            if self.blend.is_none() {
                sf.bytes().copy_from_slice(pm.data());
                sf.present(self.hwnd, self.pos.0, self.pos.1);
            }
            self.schedule();
        } else {
            self.shown.clear();
        }
        unsafe {
            // UpdateLayeredWindow owns the presented content. Static tiles can
            // release the staging DIB until the next actual content change.
            if self.light.is_none() && sky.is_none() && self.deck.len() < 2 {
                self.surface = None;
            }
            let previous = self.sky.take();
            if previous.is_some() {
                let _ = KillTimer(self.hwnd, TIMER_SKY);
            }
            if let Some(pic) = sky {
                let start = previous.filter(|p| p.1 == pic).map_or_else(std::time::Instant::now, |p| p.2);
                self.sky_check = std::time::Instant::now();
                self.sky = Some((pm, pic, start, true));
                SetTimer(self.hwnd, TIMER_SKY, sky_period(pic, true), None);
            }
            let after = if RAISED.with(|r| r.get()) { HWND_TOPMOST } else { HWND_BOTTOM };
            let _ = SetWindowPos(self.hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    fn window_at(&self, point: POINT) -> HWND {
        PROBE_CARD.with(|slot| {
            let prev = slot.replace(Some((self.hwnd, self.card())));
            let found = unsafe { WindowFromPoint(point) };
            slot.set(prev);
            found
        })
    }
}

impl Widgets {
    fn blank(index: usize, hwnd: HWND, paused: bool) -> Self {
        Self {
            sky: None,
            sky_check: std::time::Instant::now(),
            sky_probe: 0,
            wind: 0.,
            rain: 0.,
            snowfall: 1.,
            ambient: 1.,
            minus_down: false,
            index,
            primary: index == 0,
            deck: Vec::new(),
            rotate_at: std::time::Instant::now() + std::time::Duration::from_secs(90),
            last_priority: None,
            light: None,
            wheel: 0,
            rate: None,
            disks: vec![],
            wall_step: WALL_DELAYS.len(),
            wall_hash: 0,
            ice_gen: ICE_GEN.load(Ordering::Acquire),
            opacity_gen: GLASS_OPACITY_GEN.load(Ordering::Acquire),
            blend: None,
            hwnd,
            s: 1.0,
            cfg: WidgetCfg::default(),
            rects: Vec::new(),
            pos: (0, 0),
            size: (1, 1),
            glass: None,
            faces: Vec::new(),
            surface: None,
            cpu_prev: None,
            cpu: 0.0,
            shown: String::new(),
            spots: Vec::new(),
            festive: false,
            paused,
            dragging: false,
            drag_moved: false,
            drag_start: (0, 0),
            initial_pos: (0, 0),
        }
    }
}

#[cfg(test)]
mod tests;
