//! On-demand window overview. Only the visible page owns DWM thumbnails.
mod layout;
mod paint;

#[cfg(test)]
use layout::grid;
use layout::{fit, height, inside, move_monitor, opening_rect, rect, width};
use paint::DragPreview;
pub(crate) use paint::{expand, label, opening, opening_frame, panel};

use crate::platform::capture::{owns_capture, release_if_owned, try_capture};
use crate::{gfx, shell, spaces::Spaces};
use std::time::Instant;
use tiny_skia::{Color, FillRule, Paint, Pixmap, PixmapPaint, Transform};
use windows::core::w;
use windows::core::GUID;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static VIEW: std::cell::RefCell<Option<View>> = const { std::cell::RefCell::new(None) };
}
const THUMB_FLAGS: u32 = DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE;

struct Thumb(isize);

impl Thumb {
    fn register(host: HWND, source: HWND) -> Option<Self> {
        if host.is_invalid() || source.is_invalid() || host == source {
            return None;
        }
        // SAFETY: 概览线程拥有宿主。只有成功登记的非零句柄可以进入卡片或拖动图层。
        let handle = unsafe { DwmRegisterThumbnail(host, source) }.ok()?;
        (handle != 0).then(|| Self(handle))
    }

    fn update(&self, props: &DWM_THUMBNAIL_PROPERTIES) -> bool {
        // SAFETY: 句柄未转移所有权，属性结构仅在同步调用期间借用。
        unsafe { DwmUpdateThumbnailProperties(self.0, props).is_ok() }
    }
}

impl Drop for Thumb {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: Thumb 不可复制，所有退出路径都由这里注销一次。
            unsafe {
                let _ = DwmUnregisterThumbnail(self.0);
            }
        }
    }
}

struct Card {
    image: Option<Thumb>,
    still: Option<Pixmap>,
    start: RECT,
    end: RECT,
}
struct View {
    hwnd: HWND,
    screen: RECT,
    scale: i32,
    surface: gfx::Surface,
    wallpaper: Option<Pixmap>,
    windows: Vec<shell::AppWindow>,
    cards: Vec<Card>,
    selected: usize,
    page: usize,
    cols: usize,
    cap: usize,
    began: Instant,
    moving: bool,
    preview: bool,
    names: std::collections::HashMap<GUID, String>,
    hover_space: Option<usize>,
    edit: Option<(usize, Vec<u16>)>,
    exiting: Option<Action>,
    controls: Vec<(RECT, Action)>,
    ids: Vec<GUID>,
    current: GUID,
    first: usize,
    layout: Vec<(GUID, HWND, u32)>,
    minis: Vec<(GUID, RECT, Option<Thumb>)>,
    ghost: Option<DragPreview>,
    drag: Option<(usize, i32, i32, bool)>,
    failed: bool,
    discard_release: bool,
    layer_failed: bool,
}
#[derive(Clone, Copy)]
enum Action {
    Remove(GUID, GUID),
    Dismiss,
    Space(usize),
    New,
    Scroll(i32),
    Pick(HWND, u32),
    Cancel,
    Keys(&'static [u8]),
    Page(i32),
}

impl View {
    fn manage(&mut self, key: usize) -> Option<Action> {
        let i = self.hover_space?;
        let id = *self.ids.get(i)?;
        let api = Spaces::read()?;
        if api.ids() != self.ids || api.current != self.current {
            self.failed = true;
            self.draw();
            return None;
        }
        match key {
            113 => {
                self.edit = Some((i, Vec::new()));
            }
            46 if self.ids.len() > 1 => return Some(Action::Remove(id, self.current)),
            37 | 39 => {
                let j = if key == 37 { i.saturating_sub(1) } else { (i + 1).min(self.ids.len() - 1) };
                if i != j && api.reorder(id, j) {
                    if let Some(api) = Spaces::read() {
                        self.ids = api.ids();
                        self.names = api.names();
                        self.hover_space = self.ids.iter().position(|v| *v == id);
                        self.first = j.saturating_sub(1);
                        self.strip();
                    }
                }
            }
            _ => {}
        }
        self.draw();
        None
    }
    fn typing(&mut self, ch: usize) {
        let Some((i, s)) = &mut self.edit else { return };
        match ch {
            8 => {
                if s.pop().is_some_and(|v| (0xdc00..=0xdfff).contains(&v)) {
                    s.pop();
                }
            }
            13 => {
                let name = String::from_utf16_lossy(s);
                let id = self.ids[*i];
                if !name.trim().is_empty() {
                    self.failed = !Spaces::read().is_some_and(|api| api.rename(id, name.trim()));
                    if !self.failed {
                        self.names.insert(id, name.trim().to_owned());
                    }
                }
                self.edit = None;
            }
            27 => self.edit = None,
            32..=65535 if s.len() < 32 => s.push(ch as u16),
            _ => return,
        }
        self.draw();
    }
    fn scroll(&mut self, d: i32) {
        self.hover_space = None;
        self.first = self.first.saturating_add_signed(d as isize);
        self.strip();
        self.draw();
    }
    fn drop_card(&mut self, index: usize, target: Action) -> bool {
        let Some(w) = self.windows.get(index) else { return false };
        let (h, pid) = (w.hwnd, w.pid);
        let Some(s) = Spaces::read() else { return false };
        if self.current != s.current || s.of(h) != Some(s.current) || shell::window_pid(h) != pid {
            return false;
        }
        let dest = match target {
            Action::Space(i) => self.ids[i],
            Action::New => {
                let Some(g) = s.create() else { return false };
                self.ids.push(g);
                self.hover_space = None;
                self.first = self.ids.len() - 1;
                g
            }
            _ => return false,
        };
        if dest == s.current {
            return true;
        }
        let Some(api) = Spaces::read() else { return false };
        self.ids = api.ids();
        if api.current != self.current || !api.move_to(h, pid, dest) || api.of(h) != Some(dest) {
            self.strip();
            return false;
        }
        self.windows.remove(index);
        for v in &mut self.layout {
            if v.1 == h && v.2 == pid {
                v.0 = dest;
            }
        }
        self.selected = self.selected.min(self.windows.len().saturating_sub(1));
        self.page = self.selected / self.cap;
        self.load();
        true
    }
    fn select(&mut self, i: usize) {
        if i == self.selected || i >= self.windows.len() {
            return;
        }
        if self.moving {
            self.moving = false;
            unsafe {
                let _ = KillTimer(self.hwnd, 1);
            }
        }
        self.selected = i;
        if self.page != i / self.cap {
            self.page = i / self.cap;
            self.load();
        } else {
            self.draw();
        }
    }
    fn page_by(&mut self, d: i32) {
        let pages = self.windows.len().div_ceil(self.cap);
        if pages > 1 {
            self.select((self.page as i32 + d).rem_euclid(pages as i32) as usize * self.cap);
        }
    }
    fn pick(&self, i: usize) -> Option<Action> {
        self.windows.get(i).map(|w| Action::Pick(w.hwnd, w.pid))
    }
    fn finish_drag(&mut self) -> bool {
        let held = self.drag.take().is_some();
        self.ghost = None;
        held && release_if_owned(self.hwnd)
    }

    fn event(&mut self, msg: u32, wp: usize, lp: isize) -> Option<Action> {
        if msg == WM_LBUTTONDOWN {
            self.discard_release = false;
        } else if msg == WM_LBUTTONUP && std::mem::take(&mut self.discard_release) {
            // 已取消的拖动可能在桌面按钮上收到迟到的抬键，不能转成新建或切换桌面。
            return None;
        }
        if self.exiting.is_some() && !matches!(msg, WM_ACTIVATE | WM_CLOSE | WM_DISPLAYCHANGE | WM_DPICHANGED) {
            return None;
        }
        if self.edit.is_some() {
            match msg {
                WM_CHAR => {
                    self.typing(wp);
                    return None;
                }
                WM_KEYDOWN | WM_MOUSEMOVE | WM_MOUSEWHEEL => return None,
                WM_LBUTTONDOWN => {
                    self.edit = None;
                    self.draw();
                }
                _ => {}
            }
        }
        match msg {
            WM_CLOSE | WM_DISPLAYCHANGE | WM_DPICHANGED => return Some(Action::Cancel),
            WM_ACTIVATE if wp & 65535 == 0 => return Some(Action::Cancel),
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                if self.drag.is_some() && (msg == WM_CANCELMODE || !owns_capture(self.hwnd)) {
                    self.finish_drag();
                    self.discard_release = true;
                    self.draw();
                }
            }
            WM_RBUTTONUP if self.drag.is_none() && self.edit.is_none() => {
                let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                if self.preview {
                    self.preview = false;
                } else if let Some(i) = self.cards.iter().position(|c| inside(c.end, x, y)) {
                    self.selected = self.page * self.cap + i;
                    self.preview = true;
                    self.hover_space = None;
                } else {
                    return None;
                }
                self.moving = false;
                self.draw();
            }
            WM_MOUSEWHEEL => {
                let d = -((wp >> 16) as i16 as i32).signum();
                if self.preview && !self.windows.is_empty() {
                    self.select((self.selected as i32 + d).rem_euclid(self.windows.len() as i32) as usize);
                    return None;
                }
                if (lp >> 16) as i16 as i32 - self.screen.top < 108 * self.scale && self.ids.len() > 1 {
                    self.scroll(d);
                } else if self.drag.is_none() {
                    self.page_by(d);
                }
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
                let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                if let Some(r) = self.zoom() {
                    if msg == WM_LBUTTONUP {
                        if inside(r, x, y) {
                            return self.pick(self.selected);
                        }
                        self.preview = false;
                        self.draw();
                    }
                    return None;
                }
                let card = self.cards.iter().position(|c| inside(c.end, x, y));
                let hit = |v: &Self, x, y| v.controls.iter().position(|(r, _)| inside(*r, x, y));
                let target = hit(self, x, y).map(|i| self.controls[i].1);
                if msg == WM_MOUSEMOVE && self.drag.is_none() {
                    let hover = if let Some(Action::Space(i)) = target { Some(i) } else { None };
                    if self.hover_space != hover {
                        self.hover_space = hover;
                        if !self.moving {
                            self.draw();
                        }
                    }
                }
                if let Some((i, a, b, active)) = self.drag {
                    if !owns_capture(self.hwnd) {
                        self.finish_drag();
                        self.discard_release = msg != WM_LBUTTONUP;
                        self.draw();
                        return None;
                    }
                    if msg == WM_LBUTTONUP {
                        if !self.finish_drag() {
                            self.draw();
                            return None;
                        }
                        if !active && card == Some(i) {
                            return self.pick(self.page * self.cap + i);
                        }
                        if active && !inside(rect(0, 0, width(self.screen), height(self.screen)), x, y) {
                            let win = &self.windows[self.page * self.cap + i];
                            let point = POINT { x: self.screen.left + x, y: self.screen.top + y };
                            if move_monitor(win.hwnd, win.pid, point, self.screen) {
                                return Some(Action::Dismiss);
                            }
                            self.failed = true;
                        }
                        if let Some(t @ (Action::Space(_) | Action::New)) = target {
                            if active && self.drop_card(self.page * self.cap + i, t) {
                                self.draw();
                                return None;
                            }
                            self.failed = active;
                        }
                        self.draw();
                    } else if active || (x - a).abs().max((y - b).abs()) >= 5 * self.scale {
                        let redraw = !active || hit(self, a, b) != hit(self, x, y);
                        self.drag = Some((i, x, y, true));
                        if !active {
                            let win = &self.windows[self.page * self.cap + i];
                            self.ghost = DragPreview::new(win.hwnd, win.pid);
                        }
                        if redraw {
                            self.draw();
                        }
                        let point = POINT { x: x + self.screen.left, y: y + self.screen.top };
                        if self.ghost.as_mut().is_some_and(|g| !g.follow(point, self.cards[i].end)) {
                            // 拖影失败只撤销拖影，手势和原窗口状态保持不变。
                            self.ghost = None;
                        }
                    }
                } else if msg == WM_LBUTTONUP {
                    if let Some(Action::Scroll(d)) = target {
                        self.scroll(d);
                    } else if card.is_none() {
                        return target.or(Some(Action::Cancel));
                    }
                } else if let Some(i) = card {
                    let idx = self.page * self.cap + i;
                    if msg == WM_LBUTTONDOWN {
                        if self.moving {
                            self.moving = false;
                            unsafe {
                                let _ = KillTimer(self.hwnd, 1);
                            }
                            self.draw();
                        }
                        if !try_capture(self.hwnd) {
                            self.discard_release = true;
                            return None;
                        }
                        self.failed = false;
                        self.select(idx);
                        self.drag = Some((i, x, y, false));
                    } else if !self.moving {
                        self.select(idx);
                    }
                }
            }
            WM_KEYDOWN if self.drag.is_some() && wp != 27 => {}
            WM_KEYDOWN => {
                if (wp == 32 || wp == 27 && self.preview) && !self.cards.is_empty() {
                    if lp & (1 << 30) == 0 {
                        self.hover_space = None;
                        self.moving = false;
                        self.preview = !self.preview;
                        self.draw();
                    }
                    return None;
                }
                if self.hover_space.is_some()
                    && (matches!(wp, 113 | 46)
                        || matches!(wp, 37 | 39)
                            && unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(17) < 0 })
                {
                    return self.manage(wp);
                }
                if matches!(wp, 37 | 39)
                    && self.ids.len() > 1
                    && unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(17) < 0 }
                {
                    if let Some(i) = self.ids.iter().position(|&id| id == self.current) {
                        let next = i.saturating_add_signed(if wp == 37 { -1 } else { 1 });
                        return (next != i && next < self.ids.len()).then_some(Action::Space(next));
                    }
                }
                let n = self.windows.len().max(1) as i32;
                let d = match wp {
                    27 => return Some(Action::Cancel),
                    13 => return self.pick(self.selected),
                    33 => return Some(Action::Page(-1)),
                    34 => return Some(Action::Page(1)),
                    9 if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(16) < 0 } => -1,
                    36 => {
                        self.select(0);
                        return None;
                    }
                    35 => {
                        self.select(n as usize - 1);
                        return None;
                    }
                    37 => -1,
                    39 | 9 => 1,
                    38 => -(self.cols as i32),
                    40 => self.cols as i32,
                    _ => 0,
                };
                self.select((self.selected as i32 + d).rem_euclid(n) as usize);
            }
            _ => {}
        }
        None
    }
}
fn with<R>(f: impl FnOnce(&mut View) -> R) -> Option<R> {
    VIEW.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}
pub fn awake() -> bool {
    with(|v| v.moving).unwrap_or(false)
}
pub fn frame() {
    let done = with(|v| {
        if !v.moving {
            return None;
        }
        v.animate();
        if v.layer_failed {
            Some(Action::Cancel)
        } else if v.moving {
            None
        } else {
            v.exiting.take()
        }
    })
    .flatten();
    if let Some(action) = done {
        let dest = if let Action::Space(i) = action { with(|v| v.ids.get(i).copied()).flatten() } else { None };
        close();
        if let Some(id) = dest {
            let _ = Spaces::read().and_then(|s| s.switch(id));
        }
        if let Action::Pick(h, pid) = action {
            if pid != 0 && shell::window_pid(h) == pid {
                crate::push(crate::Ev::OverviewPick(h, pid));
            }
        }
    }
}
fn retire(mut v: View) {
    let hwnd = v.hwnd;
    v.finish_drag();
    // 先释放所有子缩略图和拖影。销毁宿主会同步派发消息，外层已释放 VIEW 的可变借用。
    drop(v);
    if !hwnd.is_invalid() {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

pub fn close() {
    if let Some(v) = VIEW.with(|cell| cell.try_borrow_mut().ok()?.take()) {
        retire(v);
    }
}

fn close_failed_layer() -> bool {
    if with(|v| v.layer_failed) == Some(true) {
        close();
        true
    } else {
        false
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(
        msg,
        WM_CHAR
            | WM_CLOSE
            | WM_DISPLAYCHANGE
            | WM_DPICHANGED
            | WM_ACTIVATE
            | WM_RBUTTONUP
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
            | WM_LBUTTONDOWN
            | WM_MOUSEWHEEL
            | WM_MOUSEMOVE
            | WM_LBUTTONUP
            | WM_KEYDOWN
    ) {
        let action = with(|v| v.event(msg, w.0, l.0)).flatten();
        if close_failed_layer() {
            return LRESULT(0);
        }
        if let Some(action) = action {
            if matches!(action, Action::Cancel | Action::Pick(..) | Action::Space(_))
                && matches!(msg, WM_KEYDOWN | WM_LBUTTONUP)
                && crate::flyout::motion()
                && with(|v| {
                    if v.drag.is_some() || v.moving || !v.cards.iter().any(|c| c.image.is_some()) {
                        return false;
                    }
                    v.exiting = Some(action);
                    v.moving = true;
                    v.draw();
                    !v.layer_failed
                }) == Some(true)
            {
                return LRESULT(0);
            }
            if let Action::Page(n) = action {
                with(|v| v.page_by(n));
                close_failed_layer();
                return LRESULT(0);
            }
            let dest = if let Action::Space(i) = action { with(|v| v.ids[i]) } else { None };
            close();
            if let Some(id) = dest {
                let _ = Spaces::read().and_then(|s| s.switch(id));
            }
            match action {
                Action::Pick(win, pid) if pid != 0 && shell::window_pid(win) == pid => {
                    crate::push(crate::Ev::OverviewPick(win, pid))
                }
                Action::Remove(id, base) if id != base => {
                    if MessageBoxW(
                        HWND::default(),
                        w!("移除此桌面？其中的窗口将转到当前桌面。"),
                        w!("桌面概览"),
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                    ) == IDYES
                    {
                        if let Some(api) = Spaces::read() {
                            api.remove(id, base);
                        }
                    }
                }
                Action::New => {
                    if let Some(api) = Spaces::read() {
                        if let Some(id) = api.create() {
                            let _ = Spaces::read().and_then(|s| s.switch(id));
                        }
                    } else {
                        crate::menubar::key(&[0x5b, 0x11, b'D']);
                    }
                }
                Action::Keys(k) => crate::menubar::key(k),
                _ => {}
            }
        }
        return LRESULT(0);
    }
    DefWindowProcW(h, msg, w, l)
}
pub fn open() {
    if with(|_| ()).is_some() {
        close();
        return;
    }
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let display = crate::display::at_point(cursor);
    let screen = display.rect;
    let (w, h) = (width(screen), height(screen));
    let s = (display.scale.round() as i32).clamp(1, (w / 650).min(h / 600).max(1));
    if w < 1 || h < 1 {
        return;
    }
    let Some(surface) = gfx::Surface::new(w as u32, h as u32) else { return };
    let api = Spaces::read();
    let ids = api.as_ref().map(Spaces::ids).unwrap_or_default();
    let current = api.as_ref().map_or(GUID::zeroed(), |s| s.current);
    let first = ids.iter().position(|g| *g == current).unwrap_or(0).saturating_sub(1);
    #[cfg(not(test))]
    let windows = shell::Shell::overview_windows(ids.len() > 1);
    #[cfg(test)]
    let windows = TEST_WINS.with(|w| w.take());
    let mut layout = Vec::new();
    let windows = windows
        .into_iter()
        .filter(|win| {
            let id = api.as_ref().and_then(|s| s.of(win.hwnd)).unwrap_or(current);
            layout.push((id, win.hwnd, win.pid));
            id == current || !ids.contains(&id)
        })
        .collect();
    let mut wallpaper = gfx::wallpaper_on(Some(screen), (w / 4).max(1) as u32, (h / 4).max(1) as u32);
    if let Some(img) = &mut wallpaper {
        gfx::blur(img, 2.);
    }
    unsafe {
        let Ok(inst) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst.into(),
            lpszClassName: w!("DockWindowOverview"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            w!("DockWindowOverview"),
            w!("桌面概览"),
            WS_POPUP,
            screen.left,
            screen.top,
            w,
            h,
            HWND::default(),
            HMENU::default(),
            inst,
            None,
        ) else {
            return;
        };
        let mut v = View {
            hwnd,
            screen,
            scale: s,
            surface,
            wallpaper,
            windows,
            cards: vec![],
            selected: 0,
            page: 0,
            preview: false,
            cols: 1,
            cap: ((w / (270 * s)).max(1) * ((h - 160 * s) / (190 * s)).max(1)).clamp(1, 12) as usize,
            began: Instant::now(),
            moving: crate::flyout::motion(),
            names: api.as_ref().map(Spaces::names).unwrap_or_default(),
            hover_space: None,
            edit: None,
            exiting: None,
            controls: vec![],
            ids,
            current,
            first,
            layout,
            minis: vec![],
            drag: None,
            ghost: None,
            failed: false,
            discard_release: false,
            layer_failed: false,
        };
        v.load();
        if v.layer_failed {
            retire(v);
            return;
        }
        // The main DWM-paced frame loop drives entry and exit.
        VIEW.with(|c| *c.borrow_mut() = Some(v));
        let _ = ShowWindow(hwnd, SW_SHOW);
        if !IsWindowVisible(hwnd).as_bool() {
            close();
            return;
        }
        let _ = SetForegroundWindow(hwnd);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE);
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
    }
}

#[cfg(test)]
thread_local! {static TEST_WINS: std::cell::RefCell<Vec<shell::AppWindow>> = const { std::cell::RefCell::new(Vec::new()) };}
#[cfg(test)]
mod tests;
