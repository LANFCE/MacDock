//! Bottom Dock controls. Layout and hit testing share the same DIP rectangles.
#[cfg(test)]
use crate::gfx;
use tiny_skia::{Pixmap, PixmapMut, Transform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Button {
    Previous,
    PlayPause,
    Next,
    Desktop,
    Overview,
    Heart,
    Snip,
    Lock,
    System,
}
use Button::*;

impl Button {
    pub(super) fn run(self, media: Option<&crate::widget_data::Media>) {
        match self {
            System => {}
            Previous => crate::widget_data::music_cmd(0, media),
            PlayPause => crate::widget_data::music_cmd(1, media),
            Next => crate::widget_data::music_cmd(2, media),
            Heart => crate::widget_data::toggle_heart(media),
            Desktop => {
                use windows::Win32::UI::Input::KeyboardAndMouse::*;
                // Never turn Win+D into Win+Ctrl+D (new virtual desktop).
                if [VK_SHIFT, VK_MENU, VK_CONTROL, VK_LWIN, VK_RWIN]
                    .iter()
                    .all(|k| unsafe { GetAsyncKeyState(k.0 as i32) >= 0 })
                {
                    crate::toggle_desktop();
                }
            }
            Overview => crate::overview::open(),
            Snip => crate::shell::launch("ms-screenclip:"),
            Lock => {
                // Keep the modal prompt out of the dock's input handler.
                let _ = std::thread::Builder::new().name("confirm-lock".into()).spawn(|| unsafe {
                    use windows::core::w;
                    use windows::Win32::UI::WindowsAndMessaging::*;
                    if MessageBoxW(
                        windows::Win32::Foundation::HWND::default(),
                        w!("现在锁定电脑吗？"),
                        w!("Dock"),
                        MB_OKCANCEL | MB_DEFBUTTON2 | MB_TOPMOST,
                    ) == IDOK
                    {
                        let _ = windows::Win32::System::Shutdown::LockWorkStation();
                    }
                });
            }
        }
    }
}

mod layout;
mod paint;
pub(super) use layout::{Layout, MENU_SEGMENT};
pub(super) use paint::{shoulder, spill, transmit};

pub(super) type Tint = Option<(u8, u8, u8, u8)>;

#[derive(PartialEq)]
pub(super) struct Key {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) dpi: u32,
    pub(super) extra: u32,
    pub(super) scene: u64,
    pub(super) track: u64,
    pub(super) tint: Tint,
}

#[derive(Default)]
pub(super) struct Panels {
    pub(super) layers: [Option<(Key, Pixmap, [bool; 4], bool)>; 2],
    pub(super) status_ink: Option<((u32, u32, bool, bool), Pixmap)>,
    pub(super) caption: Option<Pixmap>,
    pub(super) outgoing: Option<Pixmap>,
    pub(super) detail: Option<(usize, Pixmap)>,
    pub inside: bool,
    pub(super) status: Option<(u16, u16, u16, u16, Option<(u8, bool, bool)>, Option<crate::menubar::Net>)>,
    pub widths: Option<[f32; 4]>,
    pub(super) pointer: Option<(usize, f32, f32)>,
    pub(super) lights: [(f32, f32, f32); 2],
    pub(super) edge: [f32; 2],
    pub(super) target_edge: [f32; 2],
    pub(super) accent: [u8; 3],
    pub(super) old_accent: [u8; 3],
    pub(super) pending_skip: Option<(std::time::Instant, f32)>,
    pub(super) caption_key: Option<(u64, u32, u32, u32, bool)>,
    pub(super) mini: Option<((u64, u32, u32, bool, u64, u64, u32), Pixmap)>,
    pub(super) motion: Motion,
    pub revision: u64,
    pub(super) last_composite: Option<u64>,
    pub beat_timer: bool,
    pub beat: u64,
    pub(super) previous: Option<std::sync::Arc<Pixmap>>,
    pub listening: bool,
    pub track: u64,
    pub media: Option<crate::widget_data::Media>,
}

#[derive(Default)]
pub(super) struct Motion {
    pub(super) dwell: f32,
    pub(super) lift: f32,
    pub(super) speed: f32,
    pub(super) direction: f32,
    pub(super) hot: [f32; 8],
    pub(super) press: [f32; 8],
    pub(super) wing: f32,
    pub(super) velocity: f32,
    pub(super) hold: f32,
    pub(super) love: f32,
    pub(super) ambient: f32,
    pub(super) tint: f32,
    pub(super) play: f32,
    pub(super) reveal: f32,
    pub(super) controls: f32,
}

fn approach(v: &mut f32, on: bool, rate: f32) -> bool {
    let goal = if on { 1. } else { 0. };
    if *v == goal {
        return false;
    }
    *v = goal + (*v - goal) * rate;
    if (*v - goal).abs() < 0.004 {
        *v = goal;
    }
    true
}

// Sample a fixed grid once per cover. Prioritise saturated midtones over borders.
pub(super) fn palette(art: Option<&Pixmap>) -> [u8; 3] {
    let mut rgb = [0u32; 3];
    let mut weight = 0;
    if let Some(p) = art {
        for y in 0..10 {
            for x in 0..10 {
                let i = (((2 * y + 1) * p.height() / 20) * p.width() + (2 * x + 1) * p.width() / 20) as usize * 4;
                let c = &p.data()[i..i + 4];
                if c[3] < 180 {
                    continue;
                }
                let hi = *c[..3].iter().max().unwrap();
                let lo = *c[..3].iter().min().unwrap();
                let w = ((hi - lo) as u32).pow(2) / 64;
                for n in 0..3 {
                    rgb[n] += w * c[2 - n] as u32;
                }
                weight += w;
            }
        }
    }
    if weight < 60 {
        return [118, 177, 249];
    }
    let peak = *rgb.iter().max().unwrap();
    rgb.map(|v| (24 + (v as u64 * 220 / peak as u64)) as u8)
}

impl Panels {
    pub fn ambient(&self) -> [u8; 4] {
        let m = &self.motion;
        if m.ambient <= 0. {
            return [0; 4];
        }
        let t = m.tint * m.tint * (3. - 2. * m.tint);
        let [r, g, b] =
            std::array::from_fn(|i| (self.accent[i] as f32 * (1. - t) + self.old_accent[i] as f32 * t).round() as u8);
        [r, g, b, ((88. + 32. * m.play) * m.ambient) as u8]
    }
    pub fn edge_light(&self) -> [f32; 2] {
        self.edge
    }
    pub fn proximity(&mut self, layout: Option<Layout>, x: f64, y: f64) {
        let mut next = [0.; 2];
        if let Some(l) = layout {
            for (i, cx) in [l.free - 8., l.right].into_iter().enumerate() {
                if i == 0 && l.solo {
                    continue;
                }
                let dist = ((x - cx) / 128.).hypot((y - l.cy) / (l.height * 1.22));
                let t = (1. - dist).clamp(0., 1.) as f32;
                next[i] = t * t * (3. - 2. * t);
            }
        }
        self.target_edge = next;
    }
    pub fn lift(&self) -> f32 {
        self.motion.lift
    }
    pub fn skip(&mut self, b: Button) {
        if matches!(b, Previous | Next) {
            self.pending_skip = Some((std::time::Instant::now(), if b == Previous { -1. } else { 1. }));
        }
    }
    pub fn update_status(&mut self) -> bool {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let now = (t.wMonth, t.wDay, t.wHour, t.wMinute, crate::menubar::power(), crate::menubar::dock_net());
        if self.status == Some(now) {
            return false;
        }
        self.status = Some(now);
        self.status_ink = None;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub fn resize(&mut self, target: [bool; 4], dt: f32, reduce: bool) -> bool {
        let Some(widths) = self.widths.as_mut() else { return false };
        let mut changed = false;
        for (x, on) in widths.iter_mut().zip(target) {
            changed |= approach(x, on, if reduce { 0. } else { (-dt * 23.).exp() });
        }
        if changed {
            self.revision = self.revision.wrapping_add(1)
        } else {
            self.widths = None
        }
        changed
    }
    pub fn wing(&self) -> f32 {
        self.motion.wing
    }
    pub fn point(&mut self, p: Option<(usize, f32, f32)>) {
        if self.pointer != p {
            self.pointer = p;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    // Finite transitions settle independently of playback cadence.
    pub fn advance(&mut self, dt: f32, hover: Option<Button>, press: Option<Button>, reduce: bool) -> bool {
        let m = &mut self.motion;
        let playing = self.media.as_ref().is_some_and(|x| x.playing);
        let smooth = if reduce { 0. } else { (-dt * 18.).exp() };
        let mut changed = approach(&mut m.play, playing, smooth);
        let art = self.media.as_ref().is_some_and(|s| s.art.is_some());
        changed |= approach(&mut m.ambient, art, if reduce { 0. } else { (-dt * 7.).exp() });
        if m.tint > 0. {
            m.tint = if reduce { 0. } else { (m.tint - dt * 1.55).max(0.) };
            changed = true;
        }
        changed |= approach(&mut m.controls, self.inside, smooth);
        let inside = self.inside && self.media.is_some();
        m.dwell = if inside { (m.dwell + dt).min(0.36) } else { 0. };
        changed |= inside && m.dwell < 0.36;
        let target = if inside && (reduce || m.dwell >= 0.36) { 1. } else { 0. };
        if m.lift != target || m.speed != 0. {
            let delta = m.lift - target;
            let j = m.speed + 23. * delta;
            let decay = (-23. * dt).exp();
            m.lift = target + (delta + j * dt) * decay;
            m.speed = (m.speed - 23. * j * dt) * decay;
            if reduce || ((m.lift - target).abs() < 0.002 && m.speed.abs() < 0.05) {
                m.lift = target;
                m.speed = 0.;
            }
            changed = true;
        }
        // Analytic damped spring: preserve velocity through direction reversals.
        let goal = if self.pointer.is_some_and(|p| p.0 == 1) { 1. } else { 0. };
        if m.wing != goal || m.velocity != 0. {
            let delta = m.wing - goal;
            let (s, c) = (dt * 16.).sin_cos();
            let decay = (-dt * 20.).exp();
            m.wing = goal + decay * (delta * c + (m.velocity + 20. * delta) * s / 16.);
            m.velocity = decay * (m.velocity * c - (20. * m.velocity + 656. * delta) * s / 16.);
            if reduce || ((m.wing - goal).abs() < 0.002 && m.velocity.abs() < 0.05) {
                m.wing = goal;
                m.velocity = 0.;
            }
            changed = true;
        }
        let prev = m.hold;
        m.hold = if hover == Some(Lock) && press == Some(Lock) {
            if reduce {
                1.
            } else {
                (prev + dt * 1.65).min(1.)
            }
        } else {
            0.
        };
        changed |= m.hold != prev;
        if m.love > 0. {
            m.love = if reduce { 0. } else { (m.love - dt * 2.3).max(0.) };
            changed = true;
        }
        for (i, (x, y, alpha)) in self.lights.iter_mut().enumerate() {
            let target = self.pointer.filter(|p| p.0 == i);
            if let Some((_, tx, ty)) = target {
                for (val, to) in [(x, tx), (y, ty)] {
                    if *val != to {
                        *val = if *alpha == 0. || (*val - to).abs() < 0.08 {
                            to
                        } else {
                            to + (*val - to) * smooth * smooth
                        };
                        changed = true;
                    }
                }
            }
            changed |=
                approach(alpha, target.is_some(), if target.is_none() && !reduce { (-dt * 10.).exp() } else { smooth });
        }
        for (v, goal) in self.edge.iter_mut().zip(self.target_edge) {
            if *v != goal {
                *v = if reduce || (*v - goal).abs() < 0.005 { goal } else { goal + (*v - goal) * smooth };
                changed = true;
            }
        }
        for i in 0..8 {
            let hot = hover.is_some_and(|b| b as usize == i);

            changed |= approach(&mut m.hot[i], hot, smooth);
            changed |= approach(&mut m.press[i], hot && press == hover, smooth * smooth);
        }
        if m.reveal > 0. {
            let d = if reduce { 2. } else { dt };
            m.reveal = (m.reveal - d * 2.8).max(0.);

            changed = true;
        }
        if m.reveal == 0. {
            self.previous = None;
            self.outgoing = None;
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed && !reduce
    }

    pub fn sync(&mut self, hwnd: windows::Win32::Foundation::HWND, want: bool) {
        if self.listening != want {
            crate::widget_data::dock_listen(hwnd, want);
            self.listening = want;
            if !want {
                self.track = 0;
                self.media = None;
                self.clear();
            }
        }
        if want {
            let last = self.track;
            let liked = self.media.as_ref().and_then(|s| s.liked);
            let old_art = self.media.as_ref().and_then(|s| s.art.clone());
            if !crate::widget_data::song_changed(last) {
                return;
            }
            let old = self.media.clone();
            crate::widget_data::dock_song(&mut self.track, &mut self.media);
            if last != self.track {
                if old
                    .as_ref()
                    .zip(self.media.as_ref())
                    .is_some_and(|(a, b)| a.source != b.source || a.title != b.title || a.artist != b.artist)
                {
                    self.motion.direction =
                        self.pending_skip.take().filter(|(t, _)| t.elapsed().as_secs_f32() < 2.).map_or(1., |v| v.1);
                    self.outgoing = self.caption.take();
                    self.motion.reveal = 1.;
                    self.previous = old_art.clone();
                }
                let art = self.media.as_ref().and_then(|s| s.art.as_ref());
                if liked == Some(false)
                    && self.media.as_ref().is_some_and(|s| s.liked == Some(true))
                    && old
                        .as_ref()
                        .zip(self.media.as_ref())
                        .is_some_and(|(a, b)| a.source == b.source && a.title == b.title && a.artist == b.artist)
                {
                    self.motion.love = 1.;
                }
                if art.is_some() && old_art.as_ref().map(std::sync::Arc::as_ptr) != art.map(std::sync::Arc::as_ptr) {
                    let next = palette(art.map(|a| a.as_ref()));
                    let [r, g, b, _] = self.ambient();
                    self.old_accent = if self.motion.ambient > 0. { [r, g, b] } else { next };
                    self.accent = next;
                    self.motion.tint = 1.;
                    self.previous = old_art;
                    self.motion.reveal = 1.;
                }
            }
        }
    }

    pub fn ready(&self) -> bool {
        self.motion.controls > 0.48
    }

    pub fn clear(&mut self) {
        self.caption_key = None;
        self.mini = None;
        self.layers = [None, None];
        self.status_ink = None;
        self.caption = None;
        self.outgoing = None;
        self.previous = None;
        self.detail = None;
    }

    pub fn draw(
        &mut self,
        layout: Layout,
        pm: &mut PixmapMut,
        base: Transform,
        dpi: f32,
        scene: Option<(&Pixmap, f32, f32)>,
        generation: u64,
        tint: Tint,
    ) {
        self.prepare(layout, base, dpi, scene, generation, tint);
        self.composite(layout, pm, dpi, 2);
        self.last_composite = Some(self.revision);
    }
}

#[test]
fn motion_settles_and_respects_reduced_motion() {
    let mut p = Panels::default();
    p.media = Some(crate::widget_data::Media {
        buttons: 7,
        source: String::new(),
        title: "Test".into(),
        artist: String::new(),
        playing: true,
        art: None,
        liked: None,
    });
    assert!(p.advance(0.016, Some(Next), None, false));
    assert!(p.motion.hot[2] > 0. && p.motion.hot[2] < 1.);
    for _ in 0..90 {
        p.advance(0.016, Some(Next), None, false);
    }
    assert!(!p.advance(0.016, Some(Next), None, false));
    assert_eq!(p.motion.play, 1.);
    assert!(!p.advance(0.016, None, None, true));
    assert_eq!(p.motion.hot, [0.; 8]);
}

#[test]
fn hidden_groups_release_layers() {
    let mut panels = Panels::default();
    for (free, status, weights, expected) in [
        (300., false, [1.; 4], [true, true]),
        (300., false, [0.; 4], [true, false]),
        (95., true, [1.; 4], [false, true]),
    ] {
        let layout = Layout::for_dock(960., 40., 58., free, weights, status).unwrap();
        panels.prepare(layout, Transform::identity(), 1., None, 0, None);
        assert_eq!(panels.layers.each_ref().map(Option::is_some), expected);
    }
}

#[test]
fn reversing_wing_settles_and_cancels_press() {
    let mut p = Panels::default();
    for frames in [2, 5, 12, 30] {
        p.point(Some((1, 40., 22.)));
        for _ in 0..frames {
            p.advance(0.016, Some(Desktop), None, false);
        }
        let w = p.wing();
        p.point(None);
        p.advance(0.016, None, None, false);
        assert!((w - p.wing()).abs() < 0.25);
        for _ in 0..65 {
            p.advance(0.016, None, None, false);
        }
        assert_eq!(p.wing(), 0.);
        assert!(!p.advance(0.016, None, None, false));
    }
    for _ in 0..50 {
        p.advance(0.016, Some(Lock), Some(Lock), false);
    }
    assert_eq!(p.motion.hold, 1.);
    p.advance(0.016, None, None, true);
    assert_eq!(p.motion.hold, 0.);
}

#[test]
fn rapid_transfers_settle_without_idle_repaint() {
    let mut p = Panels::default();
    let layout = Layout::new(1920., 80., 61., 330.).unwrap();
    p.media = Some(crate::widget_data::Media {
        buttons: 7,
        source: String::new(),
        title: "Test".into(),
        artist: String::new(),
        playing: true,
        art: Some(std::sync::Arc::new(Pixmap::new(4, 4).unwrap())),
        liked: None,
    });
    p.old_accent = [250, 128, 36];
    p.accent = [35, 100, 244];
    p.motion.tint = 1.;
    for n in 0..1200 {
        let x = if n % 40 < 20 { layout.free - 8. } else { layout.right };
        p.proximity(Some(layout), x, 80.);
        p.point(layout.light_at(x, 80.));
        p.advance(0.008, None, None, false);
        assert!(p.edge.iter().all(|v| (0.0..=1.0).contains(v)));
    }
    assert_eq!(p.ambient(), [35, 100, 244, 120]);
    p.proximity(None, 0., 0.);
    p.point(None);
    p.media = None;
    for _ in 0..180 {
        p.advance(0.016, None, None, false);
    }
    let rev = p.revision;
    assert_eq!(p.ambient(), [0; 4]);
    assert_eq!(p.edge, [0., 0.]);
    assert!(!p.advance(0.016, None, None, false));
    assert_eq!(rev, p.revision);
}

#[test]
#[ignore = "isolated desktop, synthetic media only"]
fn autohide_controls_live() {
    use super::{Config, Display, Dock, Item};
    use std::time::Instant;
    crate::platform::require_fixture_desktop();
    let h = super::create_window();
    let mut cfg = Config::default();
    cfg.live_glass = false;
    cfg.auto_hide = true;
    cfg.music_controls = true;
    cfg.hide_delay_ms = 0.;
    cfg.dock_position = "bottom".into();
    let mut d = Dock::new(h, cfg, Display::primary());
    d.items.push(Item::new("test".into(), "test".into(), None, 0.));
    // 不连接用户的播放器。给左右两翼留足宽度，先布置主托板。
    d.panels.listening = true;
    d.fit_window();
    d.win_w = 1100.;
    d.peek_until = Instant::now() + std::time::Duration::from_secs(1);
    d.frame_at((-1000., -1000.));
    d.peek_until = Instant::now();
    for (auto, maximized) in [(true, false), (false, true)] {
        d.cfg.auto_hide = auto;
        d.cfg.hide_maximized = maximized;
        d.maximized = maximized;
        for buttons in [None, Some(2), Some(7)] {
            d.panels.media = buttons.map(|buttons| crate::widget_data::Media {
                buttons,
                source: "test".into(),
                title: "test".into(),
                artist: String::new(),
                playing: false,
                art: None,
                liked: None,
            });
            let l = d.controls().expect("visible panels");
            for (i, btn) in [Previous, PlayPause, Next].into_iter().enumerate() {
                let x = l.left + l.transport() + 6. + (i as f64 + 0.5) * l.spacing(0);
                d.hide = 0.75;
                d.last_t = d.clock.elapsed().as_secs_f64() - 0.032;
                d.frame_at((x, l.cy));
                assert!(d.hide < 0.75, "pointer must be able to reach a rising panel");
                d.last_t = d.clock.elapsed().as_secs_f64() - 0.9;
                d.frame_at((x, l.cy));
                assert_eq!(d.hide, 0.);
                let enabled = buttons.is_some_and(|v| v & (1 << i) != 0);
                assert_eq!(d.control_at((x, l.cy)), enabled.then_some(btn));
            }
            d.last_t = d.clock.elapsed().as_secs_f64() - 0.9;
            d.frame_at((-1000., -1000.));
            assert_eq!(d.hide, 1.);
            d.frame_at((l.left + 20., l.cy));
            assert_eq!(d.hide, 1., "hidden controls must not wake the Dock");
        }
    }
    // SAFETY: 只销毁此测试线程创建的窗口。
    unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(h).unwrap() };
}

#[test]
fn media_hover_never_collapses_at_old_threshold() {
    for height in [44., 50., 61., 64.] {
        let mut p = Panels::default();
        p.media = Some(crate::widget_data::Media {
            source: "cloudmusic.exe".into(),
            title: "Test".into(),
            artist: "Artist".into(),
            buttons: 7,
            art: None,
            playing: true,
            liked: Some(false),
        });
        let mut buf = Pixmap::new(1200, 96).unwrap();
        for n in 0..72 {
            p.inside = n % 24 < 12;
            p.advance(0.016, None, None, false);
            let free = 276. + (n as f64 * 0.2).sin() * 32.;
            let l = Layout::new(1200., 48., height, free).unwrap().expanded(true);
            assert!(l.extra > 0.);
            p.draw(l, &mut buf.as_mut(), Transform::identity(), 1., None, 0, None);
            assert!(p.caption.is_some());
        }
    }
}

#[cfg(test)]
fn preview_player() -> Panels {
    let mut art = Pixmap::new(96, 96).unwrap();
    for (i, c) in art.data_mut().chunks_exact_mut(4).enumerate() {
        let x = (i % 96) as f32;
        let y = (i / 96) as f32;
        let mut color = [195, (106. + y) as u8, 248, 255];
        if (x - 62.).hypot(y - 34.) < 17. {
            color = [184, 242, 255, 255];
        }
        for j in 0..4 {
            if y > 47. + 11. * j as f32 + 9. * (x * 0.057 + j as f32 * 2.).sin() {
                color = [180 - j * 22, 108 - j * 23, 167 - j * 41, 255];
            }
        }
        c.copy_from_slice(&color);
    }
    let mut p = Panels::default();
    p.media = Some(crate::widget_data::Media {
        buttons: 7,
        source: "cloudmusic.exe".into(),
        title: "晚风与远山".into(),
        artist: "Yunine Studio".into(),
        playing: true,
        art: Some(std::sync::Arc::new(art)),
        liked: Some(true),
    });
    p.accent = palette(p.media.as_ref().and_then(|m| m.art.as_deref()));
    p
}

#[test]
fn dwell_reverses_and_rests() {
    let mut p = preview_player();
    p.inside = true;
    for _ in 0..20 {
        p.advance(0.016, None, None, false);
    }
    assert_eq!(p.lift(), 0.);
    for _ in 0..7 {
        p.advance(0.016, None, None, false);
    }
    let t = p.lift();
    assert!(t > 0. && t < 1.);
    p.inside = false;
    p.advance(0.016, None, None, false);
    assert!((t - p.lift()).abs() < 0.16);
    for _ in 0..80 {
        p.advance(0.016, None, None, false);
    }
    assert_eq!(p.lift(), 0.);
    assert!(!p.advance(0.016, None, None, false));
    p.inside = true;
    assert!(!p.advance(0.016, None, None, true));
    assert_eq!(p.lift(), 1.);
    p.media = None;
    p.advance(0.016, None, None, true);
    assert_eq!(p.lift(), 0.);
}

#[test]
#[ignore]
fn player_stages_snapshot() {
    let mut p = preview_player();
    let mut bg = Pixmap::new(690, 640).unwrap();
    for (i, c) in bg.data_mut().chunks_exact_mut(4).enumerate() {
        let a = 1. - ((i % 690) as f32 - 130.).hypot((i / 690) as f32 - 340.) / 640.;
        c.copy_from_slice(&[(70. + 83. * a) as u8, (37. + 33. * a) as u8, (23. + 47. * a) as u8, 255]);
    }
    let mut out = bg.clone();
    for (n, (cy, frames)) in [(39., 50), (113., 16), (271., 60)].into_iter().enumerate() {
        p.inside = n > 0;
        for _ in 0..frames {
            p.advance(0.016, None, None, false);
        }
        let l = Layout::new(1200., 115.5, 61., 330.).unwrap().expanded(true).lift(p.lift());
        p.draw(
            l,
            &mut out.as_mut(),
            Transform::from_scale(2., 2.).post_translate(0., (cy - 115.5) * 2.),
            2.,
            Some((&bg, 0., 0.)),
            1,
            None,
        );
    }
    assert!(gfx::save_png("target/player-stages.png", 690, 640, out.data()));
}

#[test]
fn hidden_music_has_no_pixels_or_hit_targets_and_keeps_right_controls() {
    let wide = Layout::for_dock(1400., 90., 52., 400., [1.; 4], false).unwrap();
    let narrow = Layout::for_dock(900., 90., 52., 105., [1.; 4], true).unwrap();
    assert!(narrow.music_controls(true).solo);
    let mut panels = Panels::default();
    for enabled in [true, false, true] {
        let l = wide.music_controls(enabled).expanded(true);
        let mut pm = Pixmap::new(1400, 140).unwrap();
        panels.draw(l, &mut pm.as_mut(), Transform::identity(), 1., None, 1, None);
        let left = pm.data().chunks_exact(4).enumerate().any(|(i, p)| i % 1400 < 700 && p[3] != 0);
        assert_eq!(left, enabled);
        assert_eq!(l.hit(l.groups()[0].0 + 12., l.cy).is_some(), enabled);
        assert_eq!(l.light_at(l.left + 12., l.cy).is_some(), enabled);
        assert_eq!(l.wave_visible(), enabled);
        assert!(l.hit(l.right + 12., l.cy).is_some());
        assert!(panels.layers[1].is_some());
    }
}
