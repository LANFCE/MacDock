//! Window fan: hovering a dock icon whose app has two or more windows fans pictures of them out above the
//! icon, like a hand of cards on an arc. Hovering a card lifts it out of the hand, in front of the others; a
//! click brings that window up (through the dock, so a minimized one comes back with the genie). The fan
//! goes away once the pointer has been off the cards, the icon and the way between them for a moment.
//!
//! Its own thread and window (layered, topmost, never activates), like the switcher: taking the pictures
//! (PrintWindow, ~15-25 ms a window) and drawing the cards stay off the dock's frame loop.

use super::preview_worker::{post_pick, valid_source, Command, Mailbox, WM_PREVIEW_HIDE, WM_PREVIEW_SHOW};
use std::time::Instant;

use tiny_skia::Pixmap;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{self, Font, Surface};

pub(crate) use super::preview_worker::{Request, WM_FAN_PICK};

mod cards;
mod layout;
const OPEN_SECS: f32 = 0.26;
const LINGER_SECS: f32 = 0.28; // off the fan this long and it closes

static WORKER: Mailbox = Mailbox::new();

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

struct Card {
    hwnd: isize,
    pid: u32,
    img: Pixmap,
    shadow: Option<(Pixmap, f32, f32)>,
    angle: f32, // at rest, degrees
    lift: f32,  // 0..1, follows the hover
}

struct Fan {
    hwnd: HWND,
    cards: Vec<Card>,
    s: f32,
    pos: (i32, i32),
    size: (u32, u32),
    pivot: (f32, f32), // window px
    anchor: RECT,      // screen px
    low: f32,          // lowest card corner at rest, screen px
    open: f32,         // 0..1
    closing: bool,
    motion: bool,
    hovered: Option<usize>,
    top: Option<usize>, // drawn last: the hovered card, or the one settling back
    off_since: Option<Instant>,
    last: Instant,
    dock: isize,
    side: i8,
    surface: Option<Surface>,
    drawn: bool,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<Fan>> = const { std::cell::RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Fan) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut b| b.as_mut().map(f)))
}

/// Cut a title to fit room px, with an ellipsis.
pub(crate) fn fit(title: &str, font: Font, room: f32) -> String {
    if gfx::measure(title, font).0 as f32 <= room {
        return title.to_string();
    }
    let mut chars: Vec<char> = title.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let s: String = chars.iter().collect::<String>().trim_end().to_string() + "…";
        if gfx::measure(&s, font).0 as f32 <= room {
            return s;
        }
    }
    String::new()
}

impl Fan {
    fn start(&mut self, r: Request) {
        let s = r.scale.max(0.5);
        self.s = s;
        self.motion = r.motion;
        self.dock = r.dock;
        self.side = r.side;
        self.anchor = r.anchor;
        self.cards = cards::build(r.wins, r.icon.as_ref(), s);
        if self.cards.is_empty() {
            self.finish();
            return;
        }
        self.layout(r.monitor);
        if !self.render() {
            return;
        }
        // 首帧即使透明，也必须已提交到本线程的窗口。显示失败时停止动画并撤销打开状态。
        let shown = unsafe {
            SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)
                .is_ok()
                && IsWindowVisible(self.hwnd).as_bool()
        };
        if !shown {
            self.finish();
        }
        // from here the thread's loop ticks once per screen refresh until finish() empties the cards
    }

    fn close(&mut self) {
        if self.cards.is_empty() {
            self.finish();
            return;
        }
        self.closing = true;
        self.hovered = None;
        if !self.motion {
            self.finish();
        }
    }

    fn finish(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.cards.clear();
        self.surface = None;
        // 关闭后仍可能收到已入队的鼠标消息，旧的置顶索引不能再参与命中测试。
        self.hovered = None;
        self.top = None;
        self.off_since = None;
        self.open = 0.0;
        self.drawn = false;
        self.closing = false;
        WORKER.finished(self.hwnd);
    }

    fn tick(&mut self) {
        if self.cards.is_empty() {
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        let mut moving = false;
        if self.closing {
            self.open = (self.open - dt / (OPEN_SECS * 0.6)).max(0.0);
            if self.open <= 0.0 {
                self.finish();
                return;
            }
            moving = true;
        } else if self.open < 1.0 {
            self.open = (self.open + dt / OPEN_SECS).min(1.0);
            moving = true;
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        if !self.closing {
            if self.pointer_near(p) {
                self.off_since = None;
            } else if self.off_since.get_or_insert(now).elapsed().as_secs_f32() > LINGER_SECS {
                self.close();
                if self.cards.is_empty() {
                    return;
                }
            }
        }
        let hov = if self.closing || self.open < 0.7 {
            None
        } else {
            self.hover_at((p.x - self.pos.0) as f32, (p.y - self.pos.1) as f32)
        };
        if hov != self.hovered {
            self.hovered = hov;
            moving = true;
        }
        if hov.is_some() {
            self.top = hov;
        }
        let k = if self.motion { 1.0 - (-dt * 16.0).exp() } else { 1.0 };
        for (i, c) in self.cards.iter_mut().enumerate() {
            let want = if Some(i) == hov { 1.0 } else { 0.0 };
            let next = if (c.lift - want).abs() < 0.002 { want } else { c.lift + (want - c.lift) * k };
            if next != c.lift {
                c.lift = next;
                moving = true;
            }
        }
        if hov.is_none() && self.top.is_some_and(|t| self.cards[t].lift == 0.0) {
            self.top = None;
        }
        if moving || !self.drawn {
            self.render();
        }
    }

    fn click(&mut self, x: f32, y: f32) {
        if self.closing || self.cards.is_empty() {
            return;
        }
        // the lifted card is the one the user is looking at; else whatever is drawn under the pointer
        if let Some(i) = self.hovered.or_else(|| self.card_at(x, y, 0.0)) {
            let c = &self.cards[i];
            if post_pick(self.dock, c.hwnd, c.pid) {
                self.close();
            } else {
                self.finish();
            }
        }
    }
}

fn dispatch_request(hwnd: HWND) {
    // Win32 回调可重入。先取得独占状态，再取走命令，忙时留给消息泵下一轮处理。
    with(|f| match WORKER.take(hwnd) {
        Some(Command::Show(request)) => f.start(request),
        Some(Command::Hide) => f.close(),
        None => {}
    });
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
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
        WM_RBUTTONUP => {
            let (x, y) = ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
            let target = with(|f| {
                if f.closing || f.open < 0.9 {
                    return None;
                }
                let i = f.card_at(x, y, 0.)?;
                let card = &f.cards[i];
                Some((HWND(card.hwnd as *mut _), card.pid))
            })
            .flatten();
            if let Some((win, pid)) = target {
                if pid == 0 || crate::shell::window_pid(win) != pid {
                    return LRESULT(0);
                }
                let mut title = [0u16; 256];
                let count = GetWindowTextW(win, &mut title).max(0) as usize;
                let q = format!("{}?\n{}", crate::i18n::t("Close Window"), String::from_utf16_lossy(&title[..count]));
                let msg = crate::shell::wide(&q);
                with(|f| f.finish());
                if MessageBoxW(
                    HWND::default(),
                    windows::core::PCWSTR(msg.as_ptr()),
                    w!("Dock"),
                    MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST,
                ) == IDOK
                    && crate::shell::window_pid(win) == pid
                {
                    crate::shell::close(win);
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
            with(|f| f.click(x, y));
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// Start the fan's thread: its window and a message loop.
pub(crate) fn start() {
    if let Err(error) = std::thread::Builder::new().name("fan".into()).spawn(|| unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("MacDockFan"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("MacDockFan"),
            w!("MacDock Windows"),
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
        STATE.with(|st| {
            *st.borrow_mut() = Some(Fan {
                hwnd,
                cards: Vec::new(),
                s: 1.0,
                pos: (0, 0),
                size: (1, 1),
                pivot: (0.0, 0.0),
                anchor: RECT::default(),
                low: 0.0,
                open: 0.0,
                closing: false,
                motion: true,
                hovered: None,
                top: None,
                off_since: None,
                last: Instant::now(),
                dock: 0,
                side: 0,
                surface: None,
                drawn: false,
            })
        });
        let _running = WORKER.attach(hwnd);
        let open = || with(|f| !f.cards.is_empty()).unwrap_or(false);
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
                    with(|f| f.finish());
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if open() {
                // One step per screen refresh, in step with it: the 15 ms timer this replaces runs at 64 Hz, so on
                // a 60 Hz screen a few steps a second never showed (judder) and at 144 Hz it ran at under half.
                // at most every 10 ms: every refresh at 60 Hz, every other one at 144-165 Hz
                let t = Instant::now();
                if with(|f| t.duration_since(f.last).as_millis() >= 10).unwrap_or(false) {
                    with(|f| f.tick());
                }
                let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                // no compositor wait (screen off, remote session): don't spin
                if let Some(rest) = std::time::Duration::from_millis(4).checked_sub(t.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
        }
    }) {
        crate::platform::report_error("start fan worker", error);
    }
}

#[cfg(test)]
mod tests;
