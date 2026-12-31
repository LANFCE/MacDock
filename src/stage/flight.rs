//! 切换动画及合成交接。Flight 拥有动画宿主和轨迹，窗口焦点与分组意图仍由 Rail 裁决。
use super::{
    contains, height, local, rect, timer, width, Axis, Entry, Group, Id, Pose, Rail, Thumb, ICONS_ONLY, LIMIT,
    MAX_RESTORE_WAIT, RESTORE_CHECK, SETTLE, TRAVEL,
};
use crate::gfx;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub(super) fn fit(slot: RECT, bounds: RECT) -> RECT {
    let ratio =
        (width(slot) as f32 / width(bounds).max(1) as f32).min(height(slot) as f32 / height(bounds).max(1) as f32);
    let h = (height(bounds) as f32 * ratio).round() as i32;
    rect(slot.left, slot.top + (height(slot) - h) / 2, (width(bounds) as f32 * ratio).round() as i32, h)
}
pub(super) fn dock_pose(icon: RECT, screen: RECT, window: RECT) -> Option<Pose> {
    if width(icon) <= 0 || height(icon) <= 0 {
        return None;
    }
    let center = POINT { x: icon.left + width(icon) / 2, y: icon.top + height(icon) / 2 };
    // A Dock on a different monitor cannot be drawn by this monitor's overlay.
    if !contains(screen, center) {
        return None;
    }
    let icon = local(icon, screen);
    let mut start = fit(icon, window);
    let dx = (width(icon) - width(start)) / 2;
    start.left += dx;
    start.right += dx;
    Some(Pose::new(start))
}

// A live DWM thumbnail also mirrors blank frames from a restoring app.
// Retain only the composited destination pixels during this handoff.
pub(super) struct Still(HWND);
impl Drop for Still {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
// Read back only the destination rectangle. Never wait on a driver or
// transfer an HDC between threads. Dropping the receiver cancels delivery.
struct Handoff {
    start: Instant,
    pixels: std::sync::mpsc::Receiver<(i32, i32, u32, u32, Vec<u8>)>,
}
impl Handoff {
    fn read_frame(copied: bool, flushed: bool, elapsed_ms: u128, read: impl FnOnce() -> Vec<u8>) -> Option<Vec<u8>> {
        // GDI 可能延后执行 BitBlt。未完成时继续使用实时预览，不能读取未提交的帧。
        if !copied || !flushed || elapsed_ms > 48 {
            return None;
        }
        let mut data = read();
        for pixel in data.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        Some(data)
    }

    unsafe fn begin(host: HWND, dest: RECT) -> Option<Self> {
        #[link(name = "user32")]
        extern "system" {
            fn GetThreadDesktop(id: u32) -> isize;
            fn SetThreadDesktop(desktop: isize) -> i32;
        }
        let desktop = GetThreadDesktop(windows::Win32::System::Threading::GetCurrentThreadId());
        let mut bounds = RECT::default();
        GetWindowRect(host, &mut bounds).ok()?;
        let left = dest.left.max(0);
        let top = dest.top.max(0);
        let w = dest.right.min(width(bounds)) - left;
        let h = dest.bottom.min(height(bounds)) - top;
        if desktop == 0 || w < 32 || h < 32 || w as i64 * h as i64 > 4_194_304 {
            return None;
        }
        let (x, y) = (bounds.left + left, bounds.top + top);
        static READING: AtomicBool = AtomicBool::new(false);
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                READING.store(false, Ordering::Release);
            }
        }
        if READING.swap(true, Ordering::AcqRel) {
            return None;
        }
        let guard = Guard;
        let (tx, pixels) = std::sync::mpsc::channel();
        let start = Instant::now();
        let owner = host.0 as isize;
        std::thread::Builder::new()
            .name("stage-handoff".into())
            .spawn(move || {
                use windows::Win32::Graphics::Gdi::*;
                let _guard = guard;
                if SetThreadDesktop(desktop) == 0 {
                    return;
                }
                let owner = Id(HWND(owner as *mut _), std::process::id());
                if DwmFlush().is_err()
                    || start.elapsed().as_millis() > 40
                    || !owner.valid()
                    || !IsWindowVisible(owner.0).as_bool()
                {
                    return;
                }
                let Some(mut sf) = gfx::Surface::new(w as u32, h as u32) else {
                    return;
                };
                let dc = GetDC(HWND::default());
                if dc.is_invalid() {
                    return;
                }
                // SAFETY: 屏幕 DC 和 Surface 均在此线程获取和释放，接收端只拿到自有像素副本。
                let copied = BitBlt(sf.dc(), 0, 0, w, h, dc, x, y, SRCCOPY | CAPTUREBLT).is_ok();
                let flushed = GdiFlush().as_bool();
                ReleaseDC(HWND::default(), dc);
                if !owner.valid() {
                    return;
                }
                let Some(data) =
                    Self::read_frame(copied, flushed, start.elapsed().as_millis(), move || sf.bytes().to_vec())
                else {
                    return;
                };
                let _ = tx.send((x, y, w as u32, h as u32, data));
            })
            .ok()?;
        Some(Self { start, pixels })
    }
}
#[test]
fn handoff_reads_only_a_completed_frame_within_its_deadline() {
    for (copied, flushed, elapsed) in [(false, true, 1), (true, false, 1), (false, false, 1), (true, true, 49)] {
        assert!(Handoff::read_frame(copied, flushed, elapsed, || panic!("read an incomplete frame")).is_none());
    }
    let pixels = Handoff::read_frame(true, true, 48, || vec![1, 2, 3, 0, 8, 9, 10, 120]).unwrap();
    assert_eq!(pixels, [1, 2, 3, 255, 8, 9, 10, 255]);
}

impl Still {
    unsafe fn present(host: HWND, (x, y, w, h, data): (i32, i32, u32, u32, Vec<u8>)) -> Option<Self> {
        let mut sf = gfx::Surface::new(w, h)?;
        sf.bytes().copy_from_slice(&data);
        drop(data);
        let (w, h) = (w as i32, h as i32);
        let layer = Self(
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Stage handoff"),
                WS_POPUP,
                x,
                y,
                w,
                h,
                host,
                None,
                GetModuleHandleW(None).ok()?,
                None,
            )
            .ok()?,
        );
        layer.submit(&sf, x, y)
    }

    fn submit(self, surface: &gfx::Surface, x: i32, y: i32) -> Option<Self> {
        // 只有交接层实际可见时才能遮住目标缩略图。失败时由 Drop 回收窗口，保留实时预览。
        if !surface.try_present(self.0, x, y, 255) {
            return None;
        }
        // SAFETY: 该层由当前 UI 线程创建并独占。ShowWindow 的返回值只表示先前的可见状态。
        unsafe {
            let _ = ShowWindow(self.0, SW_SHOWNOACTIVATE);
            IsWindowVisible(self.0).as_bool().then_some(self)
        }
    }
}

#[test]
fn failed_handoff_layer_cannot_cover_the_live_thumbnail() {
    let frame = gfx::Surface::new(2, 2).unwrap();
    // 空 HWND 使 UpdateLayeredWindow 走真实失败分支，无需创建桌面窗口。
    assert!(Still(HWND::default()).submit(&frame, 0, 0).is_none());
}

pub(super) struct Track {
    thumb: Thumb,
    pub(super) id: Id,
    pub(super) leaving: bool,
    pub(super) origin: Pose,
    pub(super) dest: RECT,
    pub(super) last: std::cell::Cell<Pose>,
    alpha: std::cell::Cell<Option<u8>>,
}
impl Track {
    fn new(host: HWND, e: &Entry, from: RECT, dest: RECT) -> Option<Self> {
        let origin = Pose::new(from);
        Some(Self {
            thumb: Thumb::new(host, e)?,
            id: e.id,
            leaving: false,
            origin,
            dest,
            last: std::cell::Cell::new(origin),
            alpha: std::cell::Cell::new(None),
        })
    }
    fn present(&self, t: f32, leaving: bool, fade: Option<Axis>, covered: bool) {
        let mut pose = self.origin.sample(self.dest, t, leaving);
        if let Some(alpha) = fade.filter(|_| !leaving) {
            pose.alpha = alpha;
        }
        let alpha = if covered { 0 } else { (255. * pose.alpha.value).round() as u8 };
        // The DWM surface remains live without re-submitting identical properties.
        if (self.alpha.get() == Some(alpha) && self.last.get().bounds == pose.bounds)
            || self.thumb.show(pose.bounds, alpha)
        {
            self.alpha.set(Some(alpha));
            self.last.set(pose);
        }
    }
}

pub(super) struct Flight {
    handoff: Option<Handoff>,
    pub(super) waiting: bool,
    pub(super) host: HWND,
    pub(super) tracks: Vec<Track>,
    pub(super) start: Instant,
    // A -> B -> C keeps A travelling to its card. These tracks have no right
    // to restore windows or focus them, even when a window is selected again.
    pub(super) retiring: Vec<(Track, Instant)>,
    pub(super) landed: Option<Instant>,
    pub(super) outgoing: Option<Id>,
    sliding_out: bool,
    pub(super) priming: bool,
    pub(super) submitted: bool,
    pub(super) restoring: Option<Instant>,
    pub(super) still: Option<Still>,
    arrived: bool,
}
impl Drop for Flight {
    fn drop(&mut self) {
        self.still = None;
        self.tracks.clear();
        self.retiring.clear();
        unsafe {
            let _ = DestroyWindow(self.host);
        }
    }
}
impl Flight {
    pub(super) fn sweep(s: RECT, group: &Group, back: bool, previous: Option<Self>) -> Option<Self> {
        if ICONS_ONLY.get() || !crate::flyout::motion() {
            return None;
        }
        // The rail owns the host. A wallpaper gesture can interrupt a group
        // switch, and a Dock click can redirect the gesture on the next frame.
        let mut f = match previous {
            Some(f) => f,
            None => Self::host(s)?,
        };
        if back && !group.first().is_some_and(|e| e.id.parked()) {
            return None;
        }
        let mut next = Vec::with_capacity(group.len().min(6));
        for e in group.iter().take(6).rev().filter(|e| !back || e.id.parked()) {
            let a = local(e.bounds, s);
            let x = if a.left + a.right <= width(s) { -width(a) } else { width(s) };
            let b = rect(x, a.top, width(a), height(a));
            let (start, end) = if back { (b, a) } else { (a, b) };
            if let Some(t) = Track::new(f.host, e, start, end) {
                next.push(t);
            }
        }
        if next.is_empty() {
            return None;
        }
        if f.tracks.is_empty() {
            f.tracks = next;
            f.launch_frame(None);
        } else {
            f.replace_tracks(next);
        }
        f.sliding_out = !back;
        Some(f)
    }
    #[cfg(test)]
    pub(super) fn start(
        s: RECT,
        from: Pose,
        to: RECT,
        out: Option<&Entry>,
        incoming: &Entry,
        previous: Option<&Self>,
    ) -> Option<Self> {
        Self::group(s, from, to, out.map_or(&[], std::slice::from_ref), std::slice::from_ref(incoming), previous)
    }
    pub(super) fn group(
        s: RECT,
        from: Pose,
        to: RECT,
        out: &[Entry],
        incoming: &[Entry],
        previous: Option<&Self>,
    ) -> Option<Self> {
        if ICONS_ONLY.get() || !crate::flyout::motion() {
            return None;
        }
        let mut f = Self::host(s)?;
        f.tracks = Self::pair(f.host, s, from, to, out, incoming)?;
        f.outgoing = f.tracks.iter().rfind(|t| t.leaving).map(|t| t.id);
        f.launch_frame(previous);
        Some(f)
    }
    // Preserve z order within a group. The representative lands last, above
    // its peers. Live peers of a Shift-joined group stay where they are.
    fn pair(host: HWND, s: RECT, from: Pose, to: RECT, out: &[Entry], incoming: &[Entry]) -> Option<Vec<Track>> {
        let lead = incoming.first()?;
        let mut tracks = Vec::with_capacity((out.len() + incoming.len()).min(12));
        for e in out.iter().take(6).rev().filter(|e| e.id != lead.id) {
            if let Some(mut t) = Track::new(host, e, local(e.bounds, s), fit(to, e.bounds)) {
                t.leaving = true;
                tracks.push(t);
            }
        }
        for e in incoming.iter().skip(1).take(5).rev().filter(|e| e.id.parked()) {
            if let Some(mut t) = Track::new(host, e, fit(from.bounds, e.bounds), local(e.bounds, s)) {
                t.origin.alpha = Axis::at(0.);
                t.last.set(t.origin);
                tracks.push(t);
            }
        }
        let mut landing = Track::new(host, lead, from.bounds, local(lead.bounds, s))?;
        landing.origin = from;
        landing.last.set(from);
        tracks.push(landing);
        Some(tracks)
    }
    fn launch_frame(&mut self, previous: Option<&Self>) {
        if let Some(prev) = previous {
            for t in &mut self.tracks {
                prev.inherit(t);
            }
        }
        self.start = Instant::now();
        self.draw(0.);
        unsafe {
            let _ = ShowWindow(self.host, SW_SHOWNOACTIVATE);
        }
    }
    pub(super) fn find(&self, id: Id) -> Option<&Track> {
        self.tracks.iter().chain(self.retiring.iter().map(|v| &v.0)).find(|v| v.id == id)
    }
    fn inherit(&self, track: &mut Track) {
        if let Some(prev) = self.find(track.id) {
            track.origin = prev.last.get();
            // During the final dissolve the live application underneath the
            // preview is already opaque. Preserve their combined coverage.
            if self.landed.is_some() && !prev.leaving && !track.id.marked() {
                track.origin.alpha = Axis::at(1.);
            }
            track.last.set(track.origin);
        }
    }
    pub(super) fn card_alpha(&self, id: Id) -> f32 {
        if self.outgoing == Some(id) {
            return self.find(id).map_or(1., |t| 1. - t.last.get().alpha.value);
        }
        self.retiring.iter().find(|v| v.0.leaving && v.0.id == id).map_or(1., |v| 1. - v.0.last.get().alpha.value)
    }
    // Keep the host. Re-register each pair in z order, drawing the new pair
    // before releasing the old DWM handles. No wall-clock extrapolation.
    pub(super) fn redirect(&mut self, screen: RECT, from: Pose, to: RECT, out: &[Entry], incoming: &[Entry]) -> bool {
        if !crate::flyout::motion() {
            return false;
        }
        let mut bounds = RECT::default();
        if unsafe { GetWindowRect(self.host, &mut bounds) }.is_err() || bounds != screen {
            return false;
        }
        let Some(next) = Self::pair(self.host, screen, from, to, out, incoming) else {
            return false;
        };
        self.replace_tracks(next);
        true
    }
    // The system already revealed the new foreground. Retire only the layers
    // still covering it. Reuse their DWM handles and the last submitted pose.
    pub(super) fn yield_to(&mut self, foreground: &[Entry], slot: RECT) -> bool {
        let moving =
            |t: &Track| t.id.valid() && t.last.get().alpha.value > 0. && !foreground.iter().any(|e| e.id == t.id);
        self.tracks.retain(moving);
        self.retiring.retain(|(t, _)| moving(t));
        // Leaving tracks continue on their original clock in replace_tracks.
        let mut returning = Vec::new();
        while let Some(i) = self.tracks.iter().position(|t| !t.leaving) {
            let mut track = self.tracks.remove(i);
            track.origin = track.last.get();
            if self.landed.is_some() && !track.id.marked() {
                track.origin.alpha = Axis::at(1.);
            }
            track.leaving = true;
            track.dest = fit(slot, track.dest);
            returning.push(track);
        }
        self.replace_tracks(returning);
        !self.tracks.is_empty() || !self.retiring.is_empty()
    }
    fn replace_tracks(&mut self, mut next: Vec<Track>) {
        for t in &mut next {
            self.inherit(t);
        }
        let old = std::mem::replace(&mut self.tracks, next);
        let old_still = self.still.take();
        let needed = |v: &Track| v.last.get().alpha.value > 0. && !self.tracks.iter().any(|n| n.id == v.id);
        self.retiring.retain(|(v, at)| needed(v) && at.elapsed().as_secs_f32() < TRAVEL);
        let mut old = old;
        while let Some(i) = old.iter().position(|t| (t.leaving || self.sliding_out) && needed(t)) {
            let t = old.remove(i);
            if self.retiring.len() >= LIMIT {
                self.retiring.remove(0);
            }
            self.retiring.push((t, self.start));
        }
        self.outgoing = self.tracks.iter().rfind(|t| t.leaving).map(|t| t.id);
        self.start = Instant::now();
        self.sliding_out = false;
        self.arrived = false;
        self.handoff = None;
        self.restoring = None;
        self.waiting = false;
        self.landed = None;
        self.priming = false;
        self.submitted = false;
        self.draw(0.);
        drop(old_still);
        drop(old);
    }
    fn host(s: RECT) -> Option<Self> {
        unsafe {
            let host = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
                    | WS_EX_TOPMOST
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Stage motion"),
                WS_POPUP,
                s.left,
                s.top,
                width(s),
                height(s),
                None,
                None,
                GetModuleHandleW(None).ok()?,
                None,
            )
            .ok()?;
            let f = Self {
                host,
                handoff: None,
                waiting: false,
                tracks: Vec::new(),
                retiring: Vec::new(),
                start: Instant::now(),
                landed: None,
                outgoing: None,
                sliding_out: false,
                priming: false,
                submitted: false,
                restoring: None,
                still: None,
                arrived: false,
            };
            SetLayeredWindowAttributes(host, COLORREF(0), 255, LWA_ALPHA).ok()?;
            Some(f)
        }
    }
    pub(super) fn progress(&self) -> f32 {
        (self.start.elapsed().as_secs_f32() / TRAVEL).min(1.)
    }
    pub(super) fn step(&self) -> bool {
        self.draw(if self.priming { 0. } else { self.progress() })
    }
    fn draw(&self, t: f32) -> bool {
        let fade = self.landed.map(|at| {
            let hold = if self.still.is_some() { 0.056 } else { 0.024 };
            let t = ((at.elapsed().as_secs_f32() - hold) / 0.072).clamp(0., 1.);
            Axis { value: 1. - t * t * (3. - 2. * t), speed: -6. * t * (1. - t) / 0.072 }
        });
        if let Some(ref still) = self.still {
            gfx::set_alpha(still.0, (fade.map_or(1., |a| a.value) * 255.).round() as u8);
        }
        for track in &self.tracks {
            let covered = self.still.is_some() && self.tracks.last().is_some_and(|last| last.id == track.id);
            track.present(t, track.leaving, fade, covered);
        }
        for (track, start) in &self.retiring {
            // At redirection the existing DWM registrations still contain
            // the exact previous frame. Advance them on the next tick.
            if t > 0. && track.last.get().alpha.value > 0. {
                track.present((start.elapsed().as_secs_f32() / TRAVEL).min(1.), track.leaving, None, false);
            }
        }
        t < 1. || fade.is_some_and(|a| a.value > 0.)
    }
}

impl Rail {
    pub(super) fn motion_tick(&mut self) {
        if let Some((id, focus)) = self.intent {
            if !id.valid() {
                self.target_gone();
                return;
            }
            if !self.groups.first().is_some_and(|g| g[0].id == id) {
                self.intent = None;
                self.flight = None;
                return;
            }
            if !unsafe { IsIconic(id.0).as_bool() } {
                if self
                    .follow
                    .is_some_and(|other| other != id && other.valid() && unsafe { GetForegroundWindow() } == other.0)
                {
                    self.follow();
                    return;
                }
                self.accept_visible(focus && self.focus.current());
                return;
            }
        }
        let Some(f) = self.flight.as_mut() else {
            return;
        };
        // WM_DESTROY can arrive after the logical switch but while the last
        // composited frame still covers the real window. Only this generation
        // may recover its predecessor, and never while a newer group is active.
        if (f.restoring.is_some() || f.landed.is_some())
            && f.tracks.last().is_some_and(|t| !t.id.valid() && self.groups.first().is_some_and(|g| g[0].id == t.id))
        {
            self.target_gone();
            return;
        }
        if !crate::flyout::motion() {
            let target = self.intent.take();
            self.flight = None;
            if let Some((_, focus)) = target {
                self.apply(focus && self.focus.current());
            }
            if self.open {
                self.paint();
            }
            self.sync_sidebar();
            return;
        }
        if f.priming {
            // The main loop flushes DWM once between this frame and the next.
            f.priming = false;
            f.start = Instant::now();
            self.park_background();
            return;
        }
        if let Some(at) = f.restoring {
            let elapsed = at.elapsed();
            if elapsed < MAX_RESTORE_WAIT
                && f.tracks.iter().any(|t| {
                    !t.leaving
                        && self.restoring.iter().any(|v| v.0 == t.id)
                        && t.id.valid()
                        && unsafe { IsIconic(t.id.0).as_bool() }
                })
            {
                // React on the next refresh for normal apps. For a slow client keep the
                // existing compositor frame and wake on demand, not on every vblank.
                if elapsed.as_millis() >= 32 && !self.animating {
                    f.waiting = unsafe { SetTimer(self.host, RESTORE_CHECK, 20, None) != 0 };
                }
                return;
            }
            self.restoring.retain(|&(id, _)| id.valid() && unsafe { IsIconic(id.0).as_bool() });
            f.restoring = None;
            f.landed = Some(Instant::now());
        }
        let more = f.step();
        if !more {
            if self.intent.is_some() && f.outgoing.is_some() && !f.arrived {
                // Allow the final geometry to reach the compositor first.
                f.arrived = true;
                if let Some((id, _)) = self.intent {
                    if id.parked() {
                        if let Some(track) = f.tracks.iter().find(|v| v.id == id) {
                            f.handoff = unsafe { Handoff::begin(f.host, track.dest) };
                        }
                    }
                }
                return;
            }
            if let Some(read) = f.handoff.take() {
                match read.pixels.try_recv() {
                    Ok(pixels)
                        if read.start.elapsed().as_millis() <= 64 && self.intent.is_some_and(|(id, _)| id.parked()) =>
                    {
                        f.still = unsafe { Still::present(f.host, pixels) };
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) if read.start.elapsed().as_millis() < 40 => {
                        f.handoff = Some(read);
                        return;
                    }
                    _ => {} // The live DWM thumbnail remains through the fade.
                }
            }
            if self.intent.is_some()
                && self.follow.is_some_and(|other| {
                    other.valid()
                        && self.intent.map(|v| v.0) != Some(other)
                        && unsafe { GetForegroundWindow() } == other.0
                })
            {
                self.follow();
                return;
            }
            if let Some((id, focus)) = self.intent.take() {
                if id.valid() && self.groups.first().is_some_and(|g| g[0].id == id) {
                    // Keep the last frame opaque through asynchronous restore.
                    f.restoring = Some(Instant::now());
                    self.apply(focus && self.focus.current());
                    if self.open {
                        self.paint();
                    }
                    self.sync_sidebar();
                    timer(self.host, SETTLE, 110);
                    return;
                }
                self.flight = None;
                self.begin();
                return;
            }
            let refresh = f.landed.is_none() && (f.outgoing.is_some() || !f.retiring.is_empty());
            self.flight = None;
            if refresh && self.open {
                self.paint();
            }
        } else if f.landed.is_none()
            && (f.outgoing.is_some() && f.progress() > 0.68 || !f.retiring.is_empty())
            && self.open
            && !self.closing
            && !self.animating
        {
            self.paint();
        }
    }
}
