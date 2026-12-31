//! 一轮 Z 序快照，按 HMONITOR 分发。基于 Rido-codes 的 #42 边界与过滤规则。
use crate::{class_of, shell};
use windows::Win32::{
    Foundation::{BOOL, HWND, LPARAM, RECT},
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
        Gdi::*,
    },
    UI::WindowsAndMessaging::*,
};

#[cfg(test)]
pub(crate) mod alignment;
use super::{fills, FullscreenHistory};
#[cfg(test)]
pub(crate) mod metrics;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Owner {
    pub monitor: HMONITOR,
    pub rect: RECT,
    pub hwnd: HWND,
    pub pid: u32,
}

#[derive(Default)]
struct Screen {
    id: HMONITOR,
    rect: RECT,
    work: RECT,
    primary: bool,
    resolved: bool,
    owner: Option<Owner>,
    // 同一次枚举中最上方的有效普通窗口。不要用工作区或前台窗口推测别的屏幕。
    front: Option<RECT>,
}

impl Screen {
    fn crowded(&self) -> bool {
        let Some(r) = self.front else { return false };
        // 容纳不可见边框和游戏居中留下的窄缝，拒绝正常工作区和跨屏窗口。
        const FRAME_GAP: u32 = 16;
        let m = self.rect;
        self.owner.is_none()
            && r != self.work
            && r.left.abs_diff(m.left) <= FRAME_GAP
            && r.right.abs_diff(m.right) <= FRAME_GAP
            && r.top.abs_diff(m.top) <= FRAME_GAP
            && r.bottom.abs_diff(m.bottom) <= FRAME_GAP
    }
    fn accept(&mut self, hwnd: HWND, pid: u32, frame: RECT, caption: bool) {
        if self.resolved {
            return;
        }
        self.resolved = true; // 普通窗口也占住此屏的第一个有效位置。
        self.front = Some(frame);
        if is_fullscreen_candidate(frame, self.rect, self.work, caption) {
            self.owner = Some(Owner { monitor: self.id, rect: self.rect, hwnd, pid });
        }
    }
}

#[derive(Default)]
pub(crate) struct Snapshot {
    screens: Vec<Screen>,
    pub covered: bool,
    desktop: bool,
}

impl Snapshot {
    /// 部分 Windows 11 版本会最小化应用但不置顶 WorkerW。仅供前台确实为桌面时恢复自有图层。
    pub(crate) fn desktop_exposed(&self) -> bool {
        self.desktop || (!self.screens.is_empty() && self.screens.iter().all(|s| !s.resolved))
    }
    pub fn owners(&self) -> impl Iterator<Item = Owner> + '_ {
        self.screens.iter().filter_map(|s| s.owner)
    }
    pub fn on(&self, id: HMONITOR) -> bool {
        self.owners().any(|o| o.monitor == id)
    }
    // 有标题的窗口化游戏可能只留几像素边缘，客户区并未全屏。
    // 只让本屏两栏临时退到边缘，不让它拥有 Stage 或暂停桌面动画。
    pub fn crowded(&self, id: HMONITOR) -> bool {
        !self.desktop && self.screens.iter().any(|s| s.id == id && s.crowded())
    }
    pub fn primary_overlap(&self, height: i32) -> (bool, bool) {
        if self.desktop {
            return (false, false);
        }
        let Some(s) = self.screens.iter().find(|s| s.primary) else { return (false, false) };
        let overlaps = s.front.is_some_and(|r| {
            r.top < s.rect.top.saturating_add(height)
                && r.bottom > s.rect.top
                && r.left < s.rect.right
                && r.right > s.rect.left
        });
        (overlaps, s.crowded())
    }
    pub fn policy(&self, fg: HWND, fg_pid: u32, exclusive: bool, over: bool) -> Policy {
        let primary = self.screens.iter().any(|s| s.primary && s.owner.is_some());
        let interactive = self.owners().any(|o| o.hwnd == fg && o.pid == fg_pid);
        Policy {
            pause: exclusive || interactive,
            hide_bar: exclusive || (primary && !over),
            overlay: !exclusive && primary && over,
        }
    }
    pub fn has_screen(&self, monitor: HMONITOR, rect: RECT) -> bool {
        self.screens.iter().any(|s| s.id == monitor && s.rect == rect)
    }
}

pub(crate) struct Policy {
    pub pause: bool,
    pub hide_bar: bool,
    pub overlay: bool,
}

// Win32 PMv2 下全部使用物理像素。向内只容许舍入；向外允许隐藏的可调整边框。
pub(crate) fn covers_monitor(frame: RECT, mon: RECT) -> bool {
    let edge = |a: i32, b: i32| (-2..=16).contains(&(i64::from(a) - i64::from(b)));
    frame.right > frame.left
        && frame.bottom > frame.top
        && edge(mon.left, frame.left)
        && edge(mon.top, frame.top)
        && edge(frame.right, mon.right)
        && edge(frame.bottom, mon.bottom)
}

pub(crate) fn is_fullscreen_candidate(frame: RECT, mon: RECT, work: RECT, caption: bool) -> bool {
    covers_monitor(frame, mon) && if work == mon { !caption } else { frame != work }
}

pub(super) fn frame(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    #[cfg(test)]
    metrics::dwm();
    // SAFETY: DWM 按指定属性写入本地 RECT，调用返回后不持有指针。
    unsafe {
        if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut r as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
            && r.right > r.left
            && r.bottom > r.top
        {
            return Some(r);
        }
        GetWindowRect(h, &mut r).ok()?;
    }
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

fn cloaked(h: HWND) -> bool {
    let mut value = 0u32;
    #[cfg(test)]
    metrics::dwm();
    // SAFETY: DWMWA_CLOAKED 接收一个 DWORD。
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut value as *mut u32).cast(), 4);
    }
    value != 0
}

fn overlay(name: &str) -> bool {
    [
        "ScreenClippingHost.exe",
        "SnippingTool.exe",
        "ScreenSketch.exe",
        "ShareX.exe",
        "Lightshot.exe",
        "Greenshot.exe",
        "PowerToys.ScreenRuler.exe",
        "PowerToys.PowerOCR.exe",
        "PowerToys.ColorPickerUI.exe",
    ]
    .iter()
    .any(|o| shell::eq_ic(o, name))
}

#[derive(Default)]
struct Scan {
    history: FullscreenHistory,
    result: Snapshot,
    bar_px: Option<i32>,
    // 每次扫描独立的 PID 结果缓存。只保存是否命中，包括失败时的 false。
    ignored: Vec<(u32, bool)>,
    stopped: bool,
}

impl Scan {
    fn skip_process(&mut self, pid: u32, lookup: impl FnOnce(u32) -> Option<String>) -> bool {
        if let Some((_, skip)) = self.ignored.iter().find(|x| x.0 == pid) {
            return *skip;
        }
        #[cfg(test)]
        metrics::path();
        let skip = lookup(pid).as_deref().is_some_and(overlay);
        self.ignored.push((pid, skip));
        skip
    }
    fn complete(&self) -> bool {
        self.result.desktop
            || (self.result.screens.iter().all(|s| s.resolved)
                && (self.bar_px.is_none()
                    || self.result.covered
                    || self.result.screens.iter().any(|s| s.primary && s.owner.is_some())))
    }
    fn visit(&mut self, h: HWND) {
        #[cfg(test)]
        metrics::window();
        // SAFETY: EnumWindows 给出瞬时借用的 HWND。仅查询，失效或跨进程复用时跳过。
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return;
            }
            let pid = shell::window_pid(h);
            if pid == 0 || pid == std::process::id() {
                return;
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOPMOST.0 != 0 && crate::is_desktop(h) && !cloaked(h) {
                self.result.desktop = true;
                for screen in &mut self.result.screens {
                    screen.owner = None;
                }
                return;
            }
            if ex & WS_EX_TRANSPARENT.0 != 0 || (ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0) {
                return;
            }
            let id = MonitorFromWindow(h, MONITOR_DEFAULTTONULL);
            let Some(i) = self.result.screens.iter().position(|s| s.id == id) else {
                return;
            };
            let screen = &self.result.screens[i];
            let bar = self.bar_px.filter(|_| screen.primary && !self.result.covered && ex & WS_EX_TOOLWINDOW.0 == 0);
            if screen.resolved && bar.is_none() {
                return;
            }
            let eligible = !screen.resolved
                && (ex & WS_EX_APPWINDOW.0 != 0
                    || (ex & WS_EX_TOOLWINDOW.0 == 0 && !GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())));
            if !eligible && bar.is_none() {
                return;
            }
            let cls = class_of(h);
            if matches!(
                cls.as_str(),
                "" | "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow"
            ) {
                return;
            }
            // 实色顶栏沿用 #37 的“任意可见覆盖者”语义，不局限于全屏候选。
            let cover = bar.is_some_and(|px| {
                let mut r = RECT::default();
                GetWindowRect(h, &mut r).is_ok() && covers_bar(r, screen.rect, px)
            });
            if (!eligible && !cover) || cloaked(h) {
                return;
            }
            self.result.covered |= cover;
            if !eligible || self.skip_process(pid, shell::exe_name) {
                return;
            }
            let s = &mut self.result.screens[i];
            if shell::window_pid(h) == pid {
                let Some(r) = frame(h) else {
                    s.resolved = true;
                    return;
                };
                let full = qualifies(h, pid, r, s.rect, s.work, &mut self.history);
                if shell::window_pid(h) == pid {
                    if full {
                        s.accept(h, pid, r, false);
                    } else {
                        s.front = Some(r);
                        s.resolved = true;
                    }
                }
            }
        }
    }
}

fn covers_bar(r: RECT, m: RECT, px: i32) -> bool {
    r.left <= m.left + 16 && r.right >= m.right - 16 && r.top <= m.top + px + 2 && r.bottom > m.top + px
}

pub(crate) fn scan(bar_px: Option<i32>, history: &mut FullscreenHistory) -> Option<Snapshot> {
    #[cfg(test)]
    let _timed = metrics::scan();
    unsafe extern "system" fn monitor(id: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(id, &mut mi).as_bool() {
            return false.into();
        }
        (*(data.0 as *mut Scan)).result.screens.push(Screen {
            id,
            rect: mi.rcMonitor,
            work: mi.rcWork,
            primary: mi.dwFlags & 1 != 0,
            ..Default::default()
        });
        true.into()
    }
    unsafe extern "system" fn window(h: HWND, data: LPARAM) -> BOOL {
        let scan = &mut *(data.0 as *mut Scan);
        scan.visit(h);
        scan.stopped = scan.complete();
        (!scan.stopped).into()
    }
    let mut state = Scan { bar_px, ..Default::default() };
    let data = LPARAM((&mut state as *mut Scan) as isize);
    // SAFETY: 两个枚举都同步完成，回调只借用本次栈帧。EnumWindows 避免手走
    // GW_HWNDNEXT 时因销毁或 Z 序反复重排而回到先前的窗口。
    unsafe {
        if !EnumDisplayMonitors(HDC::default(), None, Some(monitor), data).as_bool()
            || !state.result.screens.iter().any(|s| s.primary)
        {
            return None;
        }
        std::mem::swap(history, &mut state.history);
        let result = EnumWindows(Some(window), data);
        std::mem::swap(history, &mut state.history);
        if result.is_err() && !state.stopped {
            return None;
        }
    }
    Some(state.result)
}

// AppBar 预留大于取整容差时，客户区仍覆盖整屏是独立证据，支持程序启动前已经进入 F11。
// 无预留时保留 V2 的最大化切换历史，不能仅凭窗口外框下结论。
fn classify_client(
    history: &mut FullscreenHistory,
    id: (isize, u32),
    style: u32,
    zoomed: bool,
    full: bool,
    screen: RECT,
    work: RECT,
) -> bool {
    let across_reservation = full && !fills(work, screen);
    let popup = full && !zoomed && style & WS_POPUP.0 != 0;
    let effective_style = if across_reservation || popup { style & !WS_CAPTION.0 } else { style };
    history.classify(id, effective_style, zoomed, full, across_reservation)
}

// V2 保留客户区校验及最大化切换证据。标题样式本身无法区分自绘窗口和普通最大化。
pub(super) fn qualifies(h: HWND, pid: u32, r: RECT, screen: RECT, work: RECT, history: &mut FullscreenHistory) -> bool {
    // SAFETY: 同步读取句柄，客户区输出只借用栈内对象。调用方在提交前重新检查 PID。
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let zoomed = IsZoomed(h).as_bool();
        let id = (h.0 as isize, pid);
        let mut client = RECT::default();
        let mut origin = windows::Win32::Foundation::POINT::default();
        let full = is_fullscreen_candidate(r, screen, work, false)
            && GetClientRect(h, &mut client).is_ok()
            && ClientToScreen(h, &mut origin).as_bool()
            && fills(
                RECT {
                    left: origin.x,
                    top: origin.y,
                    right: origin.x.saturating_add(client.right),
                    bottom: origin.y.saturating_add(client.bottom),
                },
                screen,
            );
        classify_client(history, id, style, zoomed, full, screen, work)
    }
}
