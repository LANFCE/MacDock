//! Window picker: resting on a dock icon whose app has two or more windows shows them in a row above the
//! icon, the Windows taskbar's previews in the dock's own glass. Each has its title, a live picture (DWM draws
//! the window itself into the panel, so a video keeps playing in it) and a close button. A click brings that
//! window up (through the dock, so a minimized one comes out of the icon with the genie); the × or a middle
//! click closes just that window and the row closes up around it. The picker goes away once the pointer has
//! been off the panel, the icon and the way between them for a moment.
//!
//! Its own thread and window (layered, topmost, never activates), like the fan and the switcher: the screen
//! capture and blur for the glass and reading a minimized window's saved picture stay off the dock's frame loop.

use super::preview_worker::{Command, Mailbox, WM_PREVIEW_HIDE, WM_PREVIEW_SHOW};
use std::time::Instant;

use tiny_skia::Pixmap;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmUpdateThumbnailProperties;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::preview_worker::{post_pick, valid_source, Request};
use crate::gfx::{self, Surface};

mod layout;
mod paint;
mod picture;
use layout::{layout, place};
use paint::build_glass;
use picture::Picture;

/// Posted to the dock when the picker closed a window: look at the app's windows again now.
pub(crate) const WM_DOCK_REFRESH: u32 = WM_APP + 41;

// DIPs

const HEAD_H: f32 = 26.0; // the title row

const CELL_PAD: f32 = 7.0; // inside a cell, around title and picture

const MARGIN: f32 = 28.0; // room for the shadow around the panel

const CLOSE_R: f32 = 9.0; // the close button

const OPEN_SECS: f32 = 0.145;
const LINGER_SECS: f32 = 0.30; // off the picker this long and it closes
const CHECK_SECS: f32 = 0.12; // how often the windows are looked at again (one closed? minimized?)

static WORKER: Mailbox = Mailbox::new();

pub(crate) fn running() -> bool {
    WORKER.running()
}

pub(crate) fn show(request: Request) {
    WORKER.show(request);
}

pub(crate) fn hide() {
    WORKER.hide();
}

pub(crate) fn is_open() -> bool {
    WORKER.is_open()
}

pub(crate) fn open_for(key: &str) -> bool {
    WORKER.open_for(key)
}

struct Cell {
    hwnd: isize,
    pid: u32,
    title: String,
    /// the title cut to the cell's width and rasterized (for the width it was last laid out at)
    text: Option<(u32, Pixmap)>,
    picture: Picture,
    /// 首次登记或更新失败后，下一次窗口检查再试一次。最小化状态改变后重新允许尝试。
    retry: bool,
    /// asked to close, at this time: dimmed until it goes (or turns out to stay: an unsaved document)
    closing: Option<Instant>,
}

/// Where things are, in window px.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Layout {
    panel: (f32, f32, f32, f32),
    cell_w: f32,
    cell_h: f32,
    /// the picture box inside a cell: offset from the cell's corner, and size
    thumb: (f32, f32, f32, f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Cell(usize),
    Close(usize),
}

struct Picker {
    hwnd: HWND,
    cells: Vec<Cell>,
    icon: Option<Pixmap>,
    s: f32,
    pos: (i32, i32),  // the window at rest, screen px
    size: (u32, u32), // fixed while it is up: the panel shrinks inside it as windows close
    lay: Layout,
    anchor: RECT,  // the icon, screen px
    monitor: RECT, // screen px
    side: i8,      // 0 above, 1 to the right, -1 to the left
    /// what was on the screen under the window when it opened, blurred: what the glass shows
    under: Option<Pixmap>,
    /// shadow and glass panel for the current layout
    glass: Option<Pixmap>,
    open: f32, // 0..1
    closing: bool,
    motion: bool,
    hover: Option<Hit>,
    off_since: Option<Instant>,
    last: Instant,
    checked: Instant,
    dock: isize,
    surface: Option<Surface>,
    drawn: bool,
    /// the opacity, layout, and closing-cell bitmask the DWM thumbnails were last given
    thumbs_at: Option<(u8, Layout, u64)>,
    /// where the panel was (screen px) before a window was closed from it. The row closes up towards the icon, which
    /// can take it out from under the pointer (the last preview's close button always does): while the pointer
    /// stays where the panel was, the picker stays open for the next pick
    keep: Option<(f32, f32, f32, f32)>,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<Picker>> = const { std::cell::RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Picker) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn ease_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    gfx::reveal(x)
}

fn hwnd_of(h: isize) -> HWND {
    HWND(h as *mut _)
}

impl Picker {
    fn start(&mut self, r: Request) {
        // one already up goes first, and off the screen: the glass is made from what is on screen under it
        let was_up = !self.cells.is_empty();
        self.thumbs_at = None;
        self.cells.clear();
        if was_up {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let _ = windows::Win32::Graphics::Dwm::DwmFlush();
            }
        }
        let s = r.scale.max(0.5);
        (self.s, self.motion, self.dock, self.anchor, self.monitor, self.icon, self.side) =
            (s, r.motion, r.dock, r.anchor, r.monitor, r.icon, r.side);
        let wins: Vec<_> = r.wins.into_iter().filter(|(h, pid, _)| valid_source(*h, *pid)).collect();
        if wins.is_empty() {
            self.finish();
            return;
        }
        let (n, pos, size, lay) = layout(wins.len(), s, self.anchor, self.monitor, self.side);
        (self.pos, self.size, self.lay) = (pos, size, lay);
        self.under = gfx::capture_screen(pos.0, pos.1, size.0, size.1).map(|mut p| {
            gfx::blur(&mut p, 30.0 * s);
            p
        });
        self.cells = wins
            .into_iter()
            .take(n)
            .map(|(hwnd, pid, title)| Cell {
                hwnd,
                pid,
                title,
                text: None,
                picture: Picture::Icon,
                retry: true,
                closing: None,
            })
            .collect();
        for i in 0..self.cells.len() {
            let iconic = unsafe { IsIconic(hwnd_of(self.cells[i].hwnd)) }.as_bool();
            self.picture(i, iconic);
        }
        self.glass = build_glass(self.under.as_ref(), size, s, lay.panel);
        self.surface = Surface::new(size.0, size.1);
        self.open = if self.motion { 0.0 } else { 1.0 };
        (self.closing, self.hover, self.off_since, self.drawn) = (false, None, None, false);
        self.keep = None;
        self.last = Instant::now();
        self.checked = self.last;
        if !self.submit(true) {
            return;
        }
        let shown = unsafe {
            SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)
                .is_ok()
                && IsWindowVisible(self.hwnd).as_bool()
        };
        if !shown {
            self.finish();
        }
        // from here the thread's loop ticks once per screen refresh until finish() empties the cells
    }

    /// The panel's opacity now: fading in as it opens, out as it closes.
    fn alpha(&self) -> u8 {
        (ease_out(self.open) * 255.0).round() as u8
    }

    fn close(&mut self) {
        if self.cells.is_empty() {
            self.finish();
            return;
        }
        self.closing = true;
        self.hover = None;
        if !self.motion {
            self.finish();
        }
    }

    fn finish(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.thumbs_at = None;
        self.cells.clear();
        (self.surface, self.glass, self.under, self.icon) = (None, None, None, None);
        self.hover = None;
        self.keep = None;
        self.off_since = None;
        self.open = 0.0;
        self.drawn = false;
        self.closing = false;
        WORKER.finished(self.hwnd);
    }

    /// The row got shorter: the same cells in a narrower panel, in the same window (so the glass still has the
    /// screen behind it to show).
    fn relayout(&mut self) {
        let (_, _, _, lay) = layout(self.cells.len(), self.s, self.anchor, self.monitor, self.side);
        let m = (MARGIN * self.s).ceil();
        let ((wx, wy), _) = place(lay.panel.2, lay.panel.3, m, self.s, self.anchor, self.monitor, self.side);
        // the new panel, in the window as it stands
        let panel = ((wx - self.pos.0) as f32 + m, (wy - self.pos.1) as f32 + m, lay.panel.2, lay.panel.3);
        let fits = panel.0 >= 0.0
            && panel.1 >= 0.0
            && panel.0 + panel.2 <= self.size.0 as f32
            && panel.1 + panel.3 <= self.size.1 as f32;
        if !fits || lay.cell_w != self.lay.cell_w {
            // cells that had been shrunk to fit grow back: a new window, with the screen behind it read again
            let wins = self.cells.iter().map(|c| (c.hwnd, c.pid, c.title.clone())).collect();
            let r = Request {
                // 内部重排沿用当前请求，不发布或覆盖已排队的 Dock 键。
                key: String::new(),
                wins,
                icon: self.icon.take(),
                anchor: self.anchor,
                monitor: self.monitor,
                scale: self.s,
                motion: false,
                dock: self.dock,
                side: self.side,
            };
            let motion = self.motion;
            self.start(r);
            self.motion = motion;
            return;
        }
        let (ox, oy, ow, oh) = self.lay.panel;
        self.keep.get_or_insert((ox + self.pos.0 as f32, oy + self.pos.1 as f32, ow, oh));
        self.lay = Layout { panel, ..lay };
        self.glass = build_glass(self.under.as_ref(), self.size, self.s, panel);
        self.hover = None;
        self.thumbs_at = None;
        self.drawn = false;
    }

    fn tick(&mut self) {
        if self.cells.is_empty() {
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        let mut moving = false;
        if self.closing {
            self.open = (self.open - dt / (OPEN_SECS * 0.7)).max(0.0);
            if self.open <= 0.0 {
                self.finish();
                return;
            }
            moving = true;
        } else if self.open < 1.0 {
            self.open = (self.open + dt / OPEN_SECS).min(1.0);
            moving = true;
        }
        if !self.closing && now.duration_since(self.checked).as_secs_f32() >= CHECK_SECS {
            self.checked = now;
            self.check_windows();
            if self.cells.is_empty() {
                return;
            }
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        if !self.closing {
            // once the pointer has left where the panel used to be, that place no longer counts
            if self.keep.is_some_and(|(kx, ky, kw, kh)| {
                !(p.x as f32 >= kx && p.x as f32 <= kx + kw && p.y as f32 >= ky && p.y as f32 <= ky + kh)
            }) {
                self.keep = None;
            }
            if self.pointer_near(p) {
                self.off_since = None;
            } else if self.off_since.get_or_insert(now).elapsed().as_secs_f32() > LINGER_SECS {
                self.close();
                if self.cells.is_empty() {
                    return;
                }
            }
        }
        let hover = if self.closing || self.open < 0.6 {
            None
        } else {
            self.hit((p.x - self.pos.0) as f32, (p.y - self.pos.1) as f32)
        };
        if hover != self.hover {
            self.hover = hover;
            self.drawn = false;
        }
        self.submit(moving);
    }

    fn submit(&mut self, moving: bool) -> bool {
        if (moving || !self.drawn) && !self.render() {
            return false;
        }
        // SAFETY: sync_thumbs 在回调期间持有相应的 Thumbnail，提交属性只在同步调用期间借用。
        self.sync_thumbs(|t, props| unsafe { DwmUpdateThumbnailProperties(t, props).is_ok() });
        // 某格更新失败时立即改画该格图标，成功的实时预览不用再次提交。
        self.drawn || self.render()
    }

    /// A click (left: `close` false, wheel button: true) at a window point.
    fn click(&mut self, x: f32, y: f32, close: bool) {
        if self.closing || self.cells.is_empty() {
            return;
        }
        match (self.hit(x, y), close) {
            (Some(Hit::Close(i)), _) | (Some(Hit::Cell(i)), true) => {
                // WM_CLOSE, as its own close button sends: an app with unsaved work asks first, and then stays
                if !valid_source(self.cells[i].hwnd, self.cells[i].pid) {
                    return;
                }
                crate::shell::close(hwnd_of(self.cells[i].hwnd));
                self.cells[i].closing = Some(Instant::now());
                self.thumbs_at = None;
                self.drawn = false;
            }
            (Some(Hit::Cell(i)), false) => {
                let cell = &self.cells[i];
                if post_pick(self.dock, cell.hwnd, cell.pid) {
                    self.close();
                }
            }
            (None, _) => {}
        }
    }
}

fn dispatch_request(hwnd: HWND) {
    // Win32 回调可重入。先取得独占状态，再取走命令，忙时留给消息泵下一轮处理。
    with(|p| match WORKER.take(hwnd) {
        Some(Command::Show(request)) => p.start(request),
        Some(Command::Hide) => p.close(),
        None => {}
    });
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let at = || ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
    match msg {
        WM_PREVIEW_SHOW | WM_PREVIEW_HIDE => {
            dispatch_request(h);
            return LRESULT(0);
        }
        WM_DESTROY => {
            WORKER.destroyed(h);
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            let (x, y) = at();
            with(|p| p.click(x, y, false));
            return LRESULT(0);
        }
        WM_MBUTTONUP => {
            let (x, y) = at();
            with(|p| p.click(x, y, true));
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// Start the picker's thread: its window and a message loop.
pub(crate) fn start() {
    if let Err(error) = std::thread::Builder::new().name("picker".into()).spawn(|| unsafe {
        // a minimized window's snapshot is decoded with WIC
        let _com = crate::platform::com::mta();
        let Ok(hinst) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("MacDockPicker"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("MacDockPicker"),
            w!("MacDock Window Picker"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) else {
            return;
        };
        let now = Instant::now();
        STATE.with(|st| {
            *st.borrow_mut() = Some(Picker {
                hwnd,
                cells: Vec::new(),
                icon: None,
                s: 1.0,
                pos: (0, 0),
                size: (1, 1),
                lay: Layout::default(),
                anchor: RECT::default(),
                monitor: RECT::default(),
                side: 0,
                under: None,
                glass: None,
                open: 0.0,
                closing: false,
                motion: true,
                hover: None,
                off_since: None,
                last: now,
                checked: now,
                dock: 0,
                surface: None,
                drawn: false,
                thumbs_at: None,
                keep: None,
            })
        });
        let _running = WORKER.attach(hwnd);
        let open = || with(|p| !p.cells.is_empty()).unwrap_or(false);
        let mut msg = MSG::default();
        loop {
            // 消息队列满时隐藏请求可能未能投递，下一轮在等待前补收一次。
            dispatch_request(hwnd);
            if !open() {
                // closed: sleep until asked to show
                if !crate::platform::messages::next(&mut msg) {
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    with(|p| p.finish());
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if open() {
                // one step per screen refresh, as the fan does
                let t = Instant::now();
                if with(|p| p.closing || p.open < 1.0 || t.duration_since(p.last).as_millis() >= 12).unwrap_or(false) {
                    with(|p| p.tick());
                }
                if with(|p| p.open == 1.0 && !p.closing).unwrap_or(false) {
                    let _ = MsgWaitForMultipleObjectsEx(None, 16, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                } else {
                    let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                }
                // no compositor wait (screen off, remote session): don't spin
                if let Some(rest) = std::time::Duration::from_millis(4).checked_sub(t.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
        }
    }) {
        crate::platform::report_error("start picker worker", error);
    }
}

#[cfg(test)]
mod tests;
