//! Control Center (port of ControlCenter.cs): connectivity, appearance, power mode, display, sound and now playing.

mod paint;
mod system;
use system::OutputChange;

use std::sync::{Arc, Mutex};

pub(crate) use crate::music::select as music_session;
use crate::widget_data::Media;
#[cfg(test)]
use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;

use crate::flyout::{Cmd, Content, Ui};
use crate::sysctl;

const OFF: (u8, u8, u8, u8) = (255, 255, 255, 0x30);

const ID_WIFI_DOT: u32 = 1;
const ID_WIFI_TEXT: u32 = 2;
const ID_BT_DOT: u32 = 3;
const ID_BT_TEXT: u32 = 4;
const ID_DARK: u32 = 5;
const ID_POWER_DOT: u32 = 6;
const ID_POWER_TEXT: u32 = 7;
const ID_BRIGHT: u32 = 8;
const ID_VOL: u32 = 9;
const ID_PREV: u32 = 10;
const ID_PLAY: u32 = 11;
const ID_NEXT: u32 = 12;
const ID_DISPLAY_TEXT: u32 = 13;
const ID_SOUND_TEXT: u32 = 14;
const ID_SAVER_DOT: u32 = 15;
const ID_SAVER_TEXT: u32 = 16;
const ID_MIXER: u32 = 17;
const ID_NOTIFICATIONS: u32 = 18;
const ID_OVERVIEW: u32 = 19;
const ID_MIC: u32 = 23;
const ID_ENERGY: u32 = 24;
const ID_STAGE: u32 = 22;
const ID_BACK: u32 = 20;
const ID_FOOTER: u32 = 21;
/// detail pages: power modes, output devices, monitor sliders, paired Bluetooth devices
const ID_PM: u32 = 30;
const ID_OUT: u32 = 40;
const ID_MON: u32 = 60;
const ID_BT_DEV: u32 = 100;
const MAX_ROWS: usize = 16;

/// The panel shows one page at a time; a tile's text opens its page, the chevron comes back (macOS).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Main,
    Bluetooth,
    Power,
    Display,
    Sound,
}

/// what the slow reads said last time (Energy Saver ~90 ms, the Wi-Fi name ~30 ms), shown while they run again
static LAST_SAVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LAST_WIFI: Mutex<String> = Mutex::new(String::new());

#[cfg(test)]
use crate::music::known as player;
#[test]
fn dock_player_excludes_browser_sessions() {
    for id in [
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "Chrome.123.Music",
        "browser.cloudmusic.exe",
        "",
        "Mozilla.Firefox_abc!spotify",
    ] {
        assert!(!player(id));
    }
    for id in
        ["cloudmusic.exe", r"D:\Music\cloudmusic.exe", "QQMusic.exe", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"]
    {
        assert!(player(id));
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn dock_player_probe() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let m = Manager::RequestAsync().unwrap().get().unwrap();
    let list = m.GetSessions().unwrap();
    println!("sessions {}", list.Size().unwrap());
    for i in 0..list.Size().unwrap() {
        let s = list.GetAt(i).unwrap();
        println!("source={:?}", s.SourceAppUserModelId());
    }
    println!("native music selected={}", music_session(None).is_some());
}

#[derive(Default)]
struct State {
    mic: Option<f32>,
    input_revision: u64,
    devices: Vec<crate::wireless::Device>,
    sampling: bool,
    paired_at: Option<std::time::Instant>,
    output_change: OutputChange,
    pc: Option<String>,
    revisions: [u64; 2],
    polling: [bool; 2],
    wifi_on: Option<bool>,
    wifi_sub: String,
    bt: Option<bool>, // None = no radio
    bt_looked: bool,
    brightness: Option<f32>,
    volume: Option<f32>,
    media: Option<Media>,
    /// Energy Saver holding the power mode, once read on the worker
    saver: Option<bool>,
    /// Energy Saver's own on/off switch as Windows reports it; None on a machine without one (no tile)
    saver_tile: Option<bool>,
    /// external monitors with DDC/CI brightness (None: not read yet)
    monitors: Option<Vec<sysctl::Monitor>>,
    /// playback devices, read when the Sound page opens
    outputs: Option<Vec<sysctl::AudioOut>>,
    /// paired Bluetooth devices, read when the Bluetooth page opens
    bt_devs: Option<Vec<sysctl::BtDevice>>,
}

type Job<T> = Arc<Mutex<(Option<T>, bool)>>;

pub struct ControlCenter {
    offer: bool,
    transition: Option<(std::time::Instant, f32)>,
    mic_job: Job<f32>,
    hwnd: isize,
    st: Arc<Mutex<State>>,
    dark: bool,
    power: usize,
    /// Energy Saver holds the system at Efficiency over `power`
    saver: bool,
    /// slider values while dragging (the worker's reads must not fight the mouse)
    drag: Option<(u32, f32)>,
    lift: Option<(u32, std::time::Instant, f32, bool)>,
    hovered: Option<u32>,
    wheel_delta: i32,
    bright_job: Job<u8>,
    vol_job: Job<f32>,
    mon_job: Job<(usize, u8)>,
    page: Page,
}

impl ControlCenter {
    pub fn new() -> ControlCenter {
        // only cheap reads here: the panel opens at once and the worker fills in the rest
        let st = State { wifi_on: None, wifi_sub: LAST_WIFI.lock().unwrap().clone(), bt: None, ..Default::default() };
        ControlCenter {
            offer: false,
            transition: None,
            mic_job: Arc::new(Mutex::new((None, false))),
            hwnd: 0,
            st: Arc::new(Mutex::new(st)),
            dark: sysctl::dark(),
            power: sysctl::power_mode(),
            saver: LAST_SAVER.load(std::sync::atomic::Ordering::Relaxed),
            drag: None,
            lift: None,
            hovered: None,
            wheel_delta: 0,
            bright_job: Arc::new(Mutex::new((None, false))),
            vol_job: Arc::new(Mutex::new((None, false))),
            mon_job: Arc::new(Mutex::new((None, false))),
            page: Page::Main,
        }
    }

    fn slider_value(&self, id: u32, fx: f32, w: f32) -> f32 {
        let _ = id;
        ((fx * w - TRACK_INSET - THUMB) / (w - TRACK_INSET - 2. * THUMB).max(1.)).clamp(0., 1.)
    }

    fn elevation(&self, id: u32) -> f32 {
        let Some((active, start, from, down)) = self.lift else { return 0. };
        if active != id {
            return 0.;
        }
        let t = if crate::flyout::motion() { start.elapsed().as_secs_f32() } else { 1. };
        let target = if down { 1. } else { 0. };
        if t >= 0.21 {
            return target;
        }
        target + (from - target) * (-26. * t).exp() * (29. * t).cos()
    }

    fn set_slider(&mut self, id: u32, v: f32) {
        if self.drag == Some((id, v)) {
            return;
        }
        {
            let mut st = self.st.lock().unwrap();
            if id == ID_BRIGHT
                && st.brightness.is_none()
                && (st.polling[0] || st.monitors.as_ref().is_none_or(Vec::is_empty))
            {
                return;
            }
            if id != ID_MIC {
                st.revisions[usize::from(id == ID_VOL)] += 1;
            }
        }
        self.drag = Some((id, v));
        let pct = (v * 100.0).round() as u8;
        if id == ID_MIC {
            {
                let mut s = self.st.lock().unwrap();
                s.mic = Some(v);
                s.input_revision += 1;
            }
            self.push_job(&self.mic_job.clone(), v, sysctl::set_microphone);
        } else if id == ID_VOL {
            self.st.lock().unwrap().volume = Some(v);
            self.push_job(&self.vol_job.clone(), v, sysctl::set_volume);
        } else if id >= ID_MON && id < ID_MON + MAX_ROWS as u32 {
            let i = (id - ID_MON) as usize;
            if let Some(m) = self.st.lock().unwrap().monitors.as_mut().and_then(|m| m.get_mut(i)) {
                m.level = pct;
            }
            self.push_job(&self.mon_job.clone(), (i, pct), sysctl::set_monitor_brightness);
        } else {
            let mut st = self.st.lock().unwrap();
            if st.brightness.is_some() {
                st.brightness = Some(v);
                drop(st);
                self.push_job(&self.bright_job.clone(), pct, sysctl::set_brightness);
            } else {
                // a desktop: the Display tile drives every external monitor together
                for m in st.monitors.iter_mut().flatten() {
                    m.level = pct;
                }
                drop(st);
                self.push_job(&self.mon_job.clone(), (usize::MAX, pct), sysctl::set_monitor_brightness);
            }
        }
    }

    fn is_slider(id: u32) -> bool {
        id == ID_MIC || id == ID_BRIGHT || id == ID_VOL || (ID_MON..ID_MON + MAX_ROWS as u32).contains(&id)
    }

    fn open_page(&mut self, p: Page) {
        if self.page != p && crate::flyout::motion() {
            self.transition = Some((std::time::Instant::now(), if p == Page::Main { -1. } else { 1. }));
        }
        self.page = p;
        self.hover(None);
        match p {
            Page::Sound => self.work(|st| {
                let (rev, output) = {
                    let s = st.lock().unwrap();
                    (s.input_revision, s.output_change.snapshot())
                };
                let mic = sysctl::microphone();
                let outs = output.map(|_| sysctl::audio_outputs());
                let mut s = st.lock().unwrap();
                if s.input_revision == rev {
                    s.mic = mic;
                }
                if s.output_change.accepts(output) {
                    s.outputs = outs;
                }
            }),
            Page::Bluetooth => self.work(|st| {
                let devs = sysctl::bt_paired();
                st.lock().unwrap().bt_devs = Some(devs);
            }),
            Page::Display => self.work(|st| {
                let mons = sysctl::monitors();
                st.lock().unwrap().monitors = Some(mons);
            }),
            Page::Power | Page::Main => {}
        }
    }
}

const PANEL_W: f32 = 368.;
const PAD: f32 = 12.;
const SLIDER_W: f32 = PANEL_W - 2. * (crate::flyout::MARGIN + PAD + 10.);
const TRACK_INSET: f32 = 0.;
const THUMB: f32 = 13.;

impl Content for ControlCenter {
    fn width(&self) -> f32 {
        PANEL_W
    }
    fn padding(&self) -> (f32, f32) {
        (PAD, PAD)
    }
    fn period_ms(&self) -> u32 {
        2000
    }
    fn opened(&mut self, hwnd: isize) {
        self.offer = crate::support::offer();
        self.hwnd = hwnd;
        self.refresh();
        self.sample_devices();
        self.load_radios();
    }
    fn tick(&mut self) {
        self.sample_devices();
        match self.page {
            // a device connecting or dropping shows within a couple of seconds
            Page::Bluetooth => self.work(|st| {
                let devs = sysctl::bt_paired();
                st.lock().unwrap().bt_devs = Some(devs);
            }),
            _ => self.refresh(),
        }
    }
    fn escape(&mut self) -> Cmd {
        if self.page == Page::Main {
            return Cmd::Close;
        }
        self.open_page(Page::Main);
        self.hover(None);
        Cmd::None
    }

    fn hover(&mut self, id: Option<u32>) {
        if id != self.hovered {
            self.wheel_delta = 0;
        }
        self.hovered = id;
    }

    fn wheel(&mut self, delta: i32) {
        let Some(id) = self.hovered.filter(|&id| Self::is_slider(id)) else { return };
        if self.drag.is_some() {
            return;
        }
        let value = {
            let s = self.st.lock().unwrap();
            let monitor = |i: usize| s.monitors.as_ref()?.get(i).map(|m| m.level as f32 / 100.);
            match id {
                ID_MIC => s.mic,
                ID_VOL => s.volume,
                ID_BRIGHT => s.brightness.or_else(|| monitor(0)),
                _ => monitor((id - ID_MON) as usize),
            }
        };
        let Some(v) = value else { return };
        self.wheel_delta = self.wheel_delta.saturating_add(delta);
        let steps = self.wheel_delta / 120;
        self.wheel_delta %= 120;
        if steps != 0 {
            let next = (v + steps as f32 * 0.02).clamp(0., 1.);
            if next != v {
                self.set_slider(id, next);
                self.drag = None;
                self.lift = Some((id, std::time::Instant::now(), 0.65, false));
            }
        }
    }

    fn animating(&self) -> bool {
        self.transition.is_some_and(|(start, _)| start.elapsed().as_millis() < 200)
            || crate::flyout::motion() && self.lift.is_some_and(|(_, start, _, _)| start.elapsed().as_millis() < 210)
    }

    fn press(&mut self, id: u32, fx: f32) {
        if Self::is_slider(id) {
            self.lift = Some((id, std::time::Instant::now(), self.elevation(id), true));
        }
        if Self::is_slider(id) {
            let v = self.slider_value(id, fx, SLIDER_W);
            self.set_slider(id, v);
        }
    }
    fn drag(&mut self, id: u32, fx: f32) {
        if Self::is_slider(id) {
            let v = self.slider_value(id, fx, SLIDER_W);
            self.set_slider(id, v);
        }
    }
    fn release(&mut self, id: u32, fx: f32) {
        if Self::is_slider(id) {
            let v = self.slider_value(id, fx, SLIDER_W);
            if self.drag != Some((id, v)) {
                self.set_slider(id, v);
            }
            self.lift = Some((id, std::time::Instant::now(), self.elevation(id), false));
        }
        self.drag = None;
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        if self.offer && matches!(id, 8101 | 8102) {
            self.offer = false;
            if id == 8101 {
                crate::support::open();
            }
            return Cmd::None;
        }
        match id {
            ID_WIFI_DOT => self.toggle_wifi(),
            ID_WIFI_TEXT => return Cmd::OpenWifi,
            ID_BT_DOT => self.toggle_bt(),
            ID_BT_TEXT => self.open_page(Page::Bluetooth),
            ID_POWER_TEXT => self.open_page(Page::Power),
            ID_DISPLAY_TEXT => self.open_page(Page::Display),
            ID_SOUND_TEXT => self.open_page(Page::Sound),
            ID_OVERVIEW => return Cmd::Overview,
            ID_STAGE => return Cmd::Stage,
            ID_MIXER => return Cmd::Launch("ms-settings:apps-volume".into()),
            ID_NOTIFICATIONS => return Cmd::Launch("ms-settings:notifications".into()),
            ID_BACK => self.open_page(Page::Main),
            ID_ENERGY => self.open_page(Page::Power),
            ID_FOOTER => {
                return Cmd::Launch(
                    match self.page {
                        Page::Bluetooth => "ms-settings:bluetooth",
                        Page::Power => "ms-settings:powersleep",
                        Page::Display => "ms-settings:display",
                        _ => "ms-settings:sound",
                    }
                    .into(),
                )
            }
            id if (ID_PM..ID_PM + 3).contains(&id) => self.apply_power_mode((id - ID_PM) as usize),
            id if (ID_OUT..ID_OUT + MAX_ROWS as u32).contains(&id) => self.switch_output((id - ID_OUT) as usize),
            // connecting goes through Windows for now: the row opens the Bluetooth page of Settings
            id if (ID_BT_DEV..ID_BT_DEV + MAX_ROWS as u32).contains(&id) => {
                return Cmd::Launch("ms-settings:bluetooth".into())
            }
            ID_DARK => {
                self.dark = !self.dark;
                let d = self.dark;
                std::thread::spawn(move || sysctl::set_dark(d));
            }
            ID_POWER_DOT => self.apply_power_mode((sysctl::power_mode() + 1) % 3),
            // Windows has no supported call that switches Energy Saver on or off, so the tile opens its page
            ID_SAVER_DOT | ID_SAVER_TEXT => return Cmd::Launch("ms-settings:batterysaver".into()),
            ID_PREV | ID_PLAY | ID_NEXT => self.media_cmd(id),
            _ => {}
        }
        Cmd::None
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        let arc = self.st.clone();
        let st = arc.lock().unwrap();
        if let Some((start, dir)) = self.transition {
            let tail = (1. - start.elapsed().as_secs_f32() / 0.20).max(0.).powi(3);
            ui.flow_offset(12. * dir * tail);
        }
        match self.page {
            Page::Main => self.draw_main(ui, &st),
            Page::Power => self.draw_power(ui, &st),
            Page::Sound => self.draw_sound(ui, &st),
            Page::Display => self.draw_display(ui, &st),
            Page::Bluetooth => self.draw_bluetooth(ui, &st),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_switch_coalesces_requests_and_rejects_late_samples() {
        let mut change = OutputChange::default();
        let before = change.snapshot();
        assert!(change.enqueue("speaker".into()));
        let during = change.snapshot();
        assert!(!change.enqueue("monitor".into()));
        assert!(!change.enqueue("headphones".into()));
        assert_eq!(change.pending.take().as_deref(), Some("headphones"));
        change.running = false;
        assert!(!change.accepts(before));
        assert!(!change.accepts(during));
        assert!(change.accepts(change.snapshot()));
    }

    #[test]
    fn wheel_and_escape_do_not_leak_between_controls() {
        let mut cc = ControlCenter::new();
        cc.page = Page::Display;
        cc.st.lock().unwrap().volume = Some(0.5);
        cc.hover(Some(ID_VOL));
        cc.wheel(60);
        assert_eq!(cc.wheel_delta, 60);
        cc.hover(Some(ID_BRIGHT));
        assert_eq!(cc.wheel_delta, 0);
        cc.set_slider(ID_BRIGHT, 0.2);
        assert!(cc.drag.is_none());
        assert!(matches!(cc.escape(), Cmd::None));
        assert!(cc.hovered.is_none());
        assert!(matches!(cc.escape(), Cmd::Close));
    }

    #[test]
    #[ignore = "render control center to local preview"]
    fn tahoe_controls_live() {
        crate::i18n::set("zh-CN");
        let mut cc = ControlCenter::new();
        {
            let mut st = cc.st.lock().unwrap();
            st.wifi_on = Some(true);
            st.wifi_sub = "Tahoe_5G".into();
            st.bt = Some(true);
            st.saver_tile = Some(false);
            st.brightness = Some(0.7);
            st.volume = Some(0.42);
            st.mic = Some(0.63);
            st.pc = Some("PC  86%".to_string());
            st.devices.push(crate::wireless::Device {
                id: "bt:1".into(),
                name: "Buds".into(),
                kind: crate::wireless::Kind::Headset,
                level: 72,
                known: true,
                charging: false,
                asleep: false,
            });
            st.outputs = Some(vec![
                sysctl::AudioOut { id: "preview".into(), name: "Buds".into(), default: true },
                sysctl::AudioOut { id: "speaker".into(), name: "扬声器 (Realtek Audio)".into(), default: false },
            ]);
            st.media = Some(Media {
                source: String::new(),
                buttons: 7,
                liked: None,
                title: "夜曲".into(),
                artist: "周杰伦".into(),
                playing: false,
                art: None,
            });
        }
        for scale in [1., 1.25, 1.5, 2.] {
            let (pm, spots) = crate::flyout::control_preview(&mut cc, scale);
            for id in [
                ID_MIC,
                ID_OUT,
                ID_OUT + 1,
                ID_ENERGY,
                ID_BRIGHT,
                ID_VOL,
                ID_MIXER,
                ID_OVERVIEW,
                ID_STAGE,
                ID_NOTIFICATIONS,
                ID_PLAY,
                ID_POWER_DOT,
                ID_WIFI_DOT,
                ID_BT_DOT,
                ID_SAVER_DOT,
            ] {
                let hit = spots.iter().find(|s| s.id == id).unwrap();
                assert!(hit.x >= 0. && hit.x + hit.w <= PANEL_W - 2. * (PAD + crate::flyout::MARGIN) + 0.1);
                assert_eq!(
                    spots
                        .iter()
                        .rev()
                        .find(|s| (hit.x + hit.w / 2. - s.x).abs() <= s.w
                            && hit.x + hit.w / 2. >= s.x
                            && hit.y + hit.h / 2. >= s.y
                            && hit.y + hit.h / 2. < s.y + s.h)
                        .unwrap()
                        .id,
                    id
                );
            }
            if scale == 1.5 {
                assert!(crate::gfx::save_png("target/cc-tahoe.png", pm.width(), pm.height(), pm.data()));
                for (id, file) in [
                    (ID_MIC, "mic"),
                    (ID_BT_DOT, "hover"),
                    (ID_DARK, "moon"),
                    (ID_DISPLAY_TEXT, "display"),
                    (ID_BRIGHT, "sun"),
                    (ID_VOL, "volume"),
                ] {
                    let s = spots.iter().find(|s| s.id == id).unwrap();
                    let down = ControlCenter::is_slider(id).then_some(id);
                    let x = if id == ID_DARK {
                        s.x + 26.
                    } else if down.is_none() {
                        s.x + s.w / 2.
                    } else {
                        s.x + THUMB + (s.w - 2. * THUMB) * if id == ID_VOL { 0.42 } else { 0.7 }
                    };
                    cc.lift = down.map(|key| (key, std::time::Instant::now(), 1., true));
                    let (lit, hits) = crate::flyout::pointer_preview(&mut cc, scale, Some((x, s.y + s.h / 2.)), down);
                    assert_eq!(hits.len(), spots.len());
                    assert_ne!(pm.data(), lit.data());
                    assert!(crate::gfx::save_png(
                        &format!("target/cc-{file}.png"),
                        lit.width(),
                        lit.height(),
                        lit.data()
                    ));
                }
                cc.lift = None;
            }
        }
    }

    #[test]
    fn slider_thumb_and_pointer_agree() {
        let cc = ControlCenter::new();
        for v in [0., 0.02, 0.25, 0.5, 0.9, 1.] {
            let fx = (TRACK_INSET + THUMB + (SLIDER_W - TRACK_INSET - 2. * THUMB) * v) / SLIDER_W;
            assert!((cc.slider_value(ID_VOL, fx, SLIDER_W) - v).abs() < 0.0001);
        }
    }

    /// Render every page with this machine's real devices to target/cc_<page>.png
    /// (cargo test --release cc_snapshot -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn home_devices_read_only() {
        unsafe {
            let _ =
                windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let mut cc = ControlCenter::new();
        let mut st = cc.st.lock().unwrap();
        st.mic = sysctl::microphone();
        st.outputs = Some(sysctl::audio_outputs());
        st.bt_devs = Some(sysctl::bt_paired());
        st.devices = crate::wireless::bluetooth();
        st.bt = Some(true);
        let outputs = st.outputs.as_ref().unwrap().len();
        let mic = st.mic.is_some();
        let connected = st.bt_devs.iter().flatten().filter(|d| d.connected).count();
        let batteries = st.devices.len();
        println!("outputs={outputs}, mic={mic}, connected={connected}, bluetooth_levels={batteries}");
        drop(st);
        let (_, hits) = crate::flyout::control_preview(&mut cc, 1.25);
        assert_eq!(hits.iter().any(|h| h.id == ID_MIC), mic);
        assert_eq!(
            hits.iter().filter(|h| (ID_OUT..ID_OUT + MAX_ROWS as u32).contains(&h.id)).count(),
            outputs.min(MAX_ROWS)
        );
        assert_eq!(hits.iter().any(|h| h.id == ID_ENERGY), connected + batteries > 0);
    }

    #[test]
    #[ignore]
    fn cc_snapshot() {
        unsafe {
            let _ =
                windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let outs = sysctl::audio_outputs();
        let mons = sysctl::monitors();
        let devs = sysctl::bt_paired();
        println!("outputs: {:?}", outs.iter().map(|o| (&o.name, o.default)).collect::<Vec<_>>());
        println!("monitors: {:?}", mons.iter().map(|m| (&m.name, m.level)).collect::<Vec<_>>());
        println!("energy saver: {:?}", sysctl::energy_saver_on());
        println!("bt: {:?}", devs.iter().map(|d| (&d.name, d.connected)).collect::<Vec<_>>());
        for (lang, sfx) in [("en", ""), ("id", "_id")] {
            crate::i18n::set(lang);
            let mut cc = ControlCenter::new();
            {
                let mut s = cc.st.lock().unwrap();
                s.wifi_on = Some(true);
                s.wifi_sub = "Home".into();
                s.bt = Some(true);
                s.bt_looked = true;
                s.volume = sysctl::volume();
                s.brightness = sysctl::brightness().map(|b| b as f32 / 100.0);
                s.saver = Some(false);
                // this machine's Energy Saver, or an off tile where it has none, so the row is always in the picture
                s.saver_tile = sysctl::energy_saver_on().or(Some(false));
                s.monitors = Some(sysctl::monitors());
                s.outputs = Some(sysctl::audio_outputs());
                s.bt_devs = Some(sysctl::bt_paired());
            }
            for (page, name) in [
                (Page::Main, "main"),
                (Page::Power, "power"),
                (Page::Sound, "sound"),
                (Page::Display, "display"),
                (Page::Bluetooth, "bluetooth"),
            ] {
                cc.page = page;
                let (w, h, px) = crate::flyout::snapshot(&mut cc, 1.25);
                let path = format!(r"{}\target\cc_{name}{sfx}.png", env!("CARGO_MANIFEST_DIR"));
                assert!(crate::gfx::save_png(&path, w, h, &px));
            }
        }
        crate::i18n::set("en");
    }
}
