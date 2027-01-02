//! What the desktop widgets show that takes more than a cheap call: now playing (a media session read on a
//! shared worker every 2 s while the Dock or a Now Playing tile needs it), the weather (Open-Meteo, no key, fetched on a worker
//! at most every 30 minutes per city), and the notes and daily tasks, which are plain text files beside
//! config.json (notes.txt, tasks.txt) so any editor can change them; they are read again only when the
//! file's time changes. Workers post WM_WIDGET_DATA to the widget window when something new arrived.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub const WM_WIDGET_DATA: u32 = WM_APP + 7;

mod notifications;
use notifications::notify;
pub(super) use notifications::{forget_notify, notify as notify_widgets, set_notify};
static PAUSED: AtomicBool = AtomicBool::new(false);

/// A game is fullscreen: the workers stop reading.
pub fn set_paused(on: bool) {
    if PAUSED.swap(on, Ordering::AcqRel) != on {
        kick_media();
    }
}

/// 先撤销所有异步接收者，再唤醒工作线程退出。UI 不等待网络、COM 或正在执行的读取。
pub(super) fn shutdown() {
    notifications::close();
    PAUSED.store(true, Ordering::Release);
    MEDIA_KICK.close();
}

mod counters;
mod note_file;
mod stocks;
mod task_file;
#[cfg(test)]
mod tests;
mod weather;
mod weather_cache;

pub(crate) use crate::config::tasks_path;
pub(super) use counters::readout;
pub(super) use note_file::{edit_file, notes};
pub(crate) use note_file::{notes_path, notes_saved};
pub(crate) use stocks::{
    save_watchlist_entries, search_stocks, stocks, watchlist_entries, QuoteSource, SearchHit, StockBoard, StockQuote,
};
pub(super) use task_file::{tasks, tasks_header, toggle_task};
#[cfg(test)]
pub(super) use weather::seed_rain;
pub(crate) use weather::{describe, weather, Weather};

// ------------------------------------------------------------------ now playing

impl Media {
    pub fn can(&self, index: u8) -> bool {
        index < 3 && self.buttons & (1 << index) != 0
    }
}
#[derive(Clone)]
pub struct Media {
    pub buttons: u8,
    pub(crate) source: String,
    pub liked: Option<bool>,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub art: Option<Arc<Pixmap>>,
}

static MEDIA: Mutex<Option<Media>> = Mutex::new(None);
static MEDIA_GEN: AtomicU64 = AtomicU64::new(0);
static MEDIA_WANT: AtomicBool = AtomicBool::new(false);
mod media_wake;
static MEDIA_KICK: media_wake::Signal = media_wake::Signal::new();

pub(crate) fn kick_media() {
    MEDIA_KICK.notify();
}
// 播放器可能先公布曲名、稍后才发布同一曲目的封面。播放/暂停通知不触发解码。
static ART_CHANGED: AtomicBool = AtomicBool::new(false);
static MEDIA_STARTED: AtomicBool = AtomicBool::new(false);
static DOCK_MEDIA: Mutex<Option<Media>> = Mutex::new(None);
static DOCK_GEN: AtomicU64 = AtomicU64::new(0);

// 状态随任务所有权移动。线程启动失败、回调提前退出时，销毁闭包也会释放名额。
struct InFlight(&'static AtomicBool);

impl InFlight {
    fn begin(busy: &'static AtomicBool) -> Option<Self> {
        busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).ok()?;
        Some(Self(busy))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn ensure_media() {
    ensure_ncm_bridge();
    if MEDIA_KICK.is_closed() {
        return;
    }
    let Some(running) = InFlight::begin(&MEDIA_STARTED) else { return };
    let worker = move || {
        let _running = running;
        media_worker();
    };
    if let Err(error) = std::thread::Builder::new().name("widget-media".into()).spawn(worker) {
        crate::platform::report_error("start widget media", error.kind());
    }
}

#[test]
fn media_slot_recovers_after_cancellation_and_completion() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    let pending = InFlight::begin(&BUSY).unwrap();
    let cancelled = move || drop(pending);
    assert!(InFlight::begin(&BUSY).is_none());
    // 模拟启动失败，操作系统丢弃未执行的任务。
    drop(cancelled);
    let running = InFlight::begin(&BUSY).unwrap();
    std::thread::spawn(move || {
        assert!(InFlight::begin(&BUSY).is_none());
        drop(running);
    })
    .join()
    .unwrap();
    assert!(InFlight::begin(&BUSY).is_some());
}

// Separate consumers so closing the widget does not stop visible Dock players.
pub fn dock_listen(hwnd: HWND, on: bool) {
    let (start, stopped) = notifications::listen(hwnd, on);
    if start {
        ensure_media();
    }
    if start || stopped {
        kick_media();
    }
}

pub fn song_changed(generation: u64) -> bool {
    DOCK_GEN.load(Ordering::Acquire) != generation
}

pub fn dock_song(generation: &mut u64, current: &mut Option<Media>) {
    let next = DOCK_GEN.load(Ordering::Acquire);
    if next != *generation {
        *current = DOCK_MEDIA.lock().unwrap().clone();
        *generation = next;
    }
}

type MusicSession = windows::Media::Control::GlobalSystemMediaTransportControlsSession;
fn read_media(s: &MusicSession, prev: Option<&Media>, retry_art: bool) -> Option<Media> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback;
    use windows::Storage::Streams::DataReader;
    let source = s.SourceAppUserModelId().ok()?.to_string();
    let p = crate::music::wait(s.TryGetMediaPropertiesAsync().ok()?, 700)?;
    let title = p.Title().ok()?.to_string();
    if title.trim().is_empty() {
        return None;
    }
    let mut artist = p.Artist().map(|a| a.to_string()).unwrap_or_default();
    if artist.trim().is_empty() {
        if let Some(old) = prev.filter(|m| m.source == source && m.title == title) {
            artist = old.artist.clone();
        }
    }
    if artist.is_empty() {
        let id = s.SourceAppUserModelId().map(|a| a.to_string()).unwrap_or_default();
        artist = crate::shell::friendly_name(None, Some(&id), &id);
    }
    let info = s.GetPlaybackInfo().ok()?;
    let playing = info.PlaybackStatus().ok()? == Playback::Playing;
    let buttons = info
        .Controls()
        .map(|c| {
            let prev = c.IsPreviousEnabled().unwrap_or(false);
            let toggle = c.IsPlayPauseToggleEnabled().unwrap_or(false)
                || if playing { c.IsPauseEnabled().unwrap_or(false) } else { c.IsPlayEnabled().unwrap_or(false) };
            let next = c.IsNextEnabled().unwrap_or(false);
            (prev as u8) | (toggle as u8) << 1 | (next as u8) << 2
        })
        .unwrap_or(7);
    let previous = prev.filter(|m| m.source == source && m.title == title && m.artist == artist);
    let art = artwork::resolve(previous, retry_art, || {
        let stream = crate::music::wait(p.Thumbnail().ok()?.OpenReadAsync().ok()?, 350)?;
        let size = u32::try_from(stream.Size().ok()?).ok()?;
        if size == 0 || size > 8 << 20 {
            return None;
        }
        let r = DataReader::CreateDataReader(&stream).ok()?;
        if crate::music::wait(
            windows::core::Interface::cast::<windows::Foundation::IAsyncOperation<u32>>(&r.LoadAsync(size).ok()?)
                .ok()?,
            450,
        )? != size
        {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        r.ReadBytes(&mut buf).ok()?;
        crate::gfx::image_bytes(&buf, 256).map(Arc::new)
    });
    let ncm_id = p.Genres().ok().and_then(|genres| {
        let count = genres.Size().ok()?;
        for idx in 0..count {
            if let Ok(g) = genres.GetAt(idx) {
                let s = g.to_string();
                if let Some(id_str) = s.strip_prefix("NCM-") {
                    if let Ok(id) = id_str.trim().parse::<u64>() {
                        return Some(id);
                    }
                }
            }
        }
        None
    });
    if let Some(id) = ncm_id {
        let mut map = NCM_IDS.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= 64 {
            map.clear();
        }
        map.insert((source.clone(), artist.clone(), title.clone()), id);
    }
    Some(Media { source, title, artist, playing, art, liked: None, buttons })
}

#[cfg(test)]
pub fn test_song() -> Option<Media> {
    let s = crate::fly_cc::music_session(None)?;
    let m = read_media(&s, None, true)?;
    update_clock(Some(&s), Some(&m));
    Some(m)
}

fn same(a: &Option<Media>, b: &Option<Media>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.source == b.source
                && a.title == b.title
                && a.artist == b.artist
                && a.playing == b.playing
                && a.buttons == b.buttons
                && a.liked == b.liked
                && artwork::unchanged(a.art.as_ref(), b.art.as_ref())
        }
        _ => false,
    }
}

mod artwork;
mod likes;

// Notify the existing worker, never touch the database on a WinRT callback.
struct Watch(
    MusicSession,
    windows::Foundation::EventRegistrationToken,
    Option<windows::Foundation::EventRegistrationToken>,
);
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.0.RemoveMediaPropertiesChanged(self.1);
        if let Some(token) = self.2 {
            let _ = self.0.RemovePlaybackInfoChanged(token);
        }
    }
}
impl Watch {
    fn new(s: &MusicSession) -> Option<Self> {
        use windows::Media::Control::MediaPropertiesChangedEventArgs;
        let handler =
            windows::Foundation::TypedEventHandler::<MusicSession, MediaPropertiesChangedEventArgs>::new(|_, _| {
                ART_CHANGED.store(true, Ordering::Release);
                kick_media();
                Ok(())
            });
        let changed = s.MediaPropertiesChanged(&handler).ok()?;
        let playback = windows::Foundation::TypedEventHandler::<
            MusicSession,
            windows::Media::Control::PlaybackInfoChangedEventArgs,
        >::new(|_, _| {
            kick_media();
            Ok(())
        });
        Some(Self(s.clone(), changed, s.PlaybackInfoChanged(&playback).ok()))
    }
}

// Only the existing media worker accesses WinRT and local lyric files.
pub(crate) type Lines = Arc<Vec<(u64, String)>>;
struct Clock {
    key: (String, String, String),
    sample: Instant,
    pos: u64,
    end: u64,
    playing: bool,
    lines: Lines,
}
static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static NCM_IDS: std::sync::LazyLock<Mutex<std::collections::HashMap<(String, String, String), u64>>> =
    std::sync::LazyLock::new(Default::default);
static LYRIC_CACHE: std::sync::LazyLock<Mutex<std::collections::HashMap<(String, String, Option<u64>), Lines>>> =
    std::sync::LazyLock::new(Default::default);
static LYRIC_BUSY: AtomicBool = AtomicBool::new(false);

fn fetch_online_lyrics(title: &str, artist: &str, ncm_id: Option<u64>) -> Lines {
    if let Some(id) = ncm_id {
        if let Ok((200, body)) = crate::claude_oauth::get(
            "music.163.com",
            &format!("/api/song/lyric?id={id}&lv=1&tv=1"),
            "User-Agent: Mozilla/5.0\r\nAccept: application/json\r\n",
        ) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
                if let Some(raw) = v["lrc"]["lyric"].as_str() {
                    let parsed = parse_lrc(raw);
                    if !parsed.is_empty() {
                        return parsed;
                    }
                }
            }
        }
    }
    let path = format!(
        "/api/get?artist_name={}&track_name={}",
        weather::enc(artist.trim()),
        weather::enc(title.trim())
    );
    if let Ok((200, body)) = crate::claude_oauth::get(
        "lrclib.net",
        &path,
        "User-Agent: MacDock/1.0\r\nAccept: application/json\r\n",
    ) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(raw) = v["syncedLyrics"].as_str() {
                let parsed = parse_lrc(raw);
                if !parsed.is_empty() {
                    return parsed;
                }
            }
        }
    }
    Arc::default()
}

fn ensure_online_lyrics(key: (String, String, String), ncm_id: Option<u64>) {
    if PAUSED.load(Ordering::Acquire) {
        return;
    }
    let cache_key = (key.1.clone(), key.2.clone(), ncm_id);
    if let Ok(guard) = LYRIC_CACHE.lock() {
        if guard.contains_key(&cache_key) {
            return;
        }
    }
    let Some(flight) = InFlight::begin(&LYRIC_BUSY) else { return };
    let worker = move || {
        let _flight = flight;
        let fetched = fetch_online_lyrics(&key.2, &key.1, ncm_id);
        {
            let mut cache = LYRIC_CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= 64 {
                cache.clear();
            }
            cache.insert(cache_key, fetched.clone());
        }
        if !fetched.is_empty() {
            let mut updated = false;
            if let Ok(mut clock) = CLOCK.lock() {
                if let Some(c) = clock.as_mut().filter(|c| c.key == key && c.lines.is_empty()) {
                    c.lines = fetched;
                    updated = true;
                }
            }
            if updated {
                MEDIA_GEN.fetch_add(1, Ordering::Release);
                notify();
            }
        }
    };
    let _ = std::thread::Builder::new().name("widget-lyrics".into()).spawn(worker);
}

fn parse_lrc(text: &str) -> Lines {
    let mut out = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().take(2000) {
        let mut tail = line.trim();
        let mut stamps = Vec::new();
        while let Some((stamp, rest)) = tail.strip_prefix('[').and_then(|s| s.split_once(']')) {
            tail = rest;
            if let Some((min, sec)) = stamp.split_once(':') {
                if let (Ok(m), Ok(s)) = (min.parse::<u32>(), sec.parse::<f64>()) {
                    if m < 1440 && (0.0..60.0).contains(&s) {
                        stamps.push(m as u64 * 60000 + (s * 1000.).round() as u64);
                    }
                }
            }
            if stamps.len() >= 12 {
                break;
            }
        }
        for ms in stamps {
            out.push((ms, tail.trim().chars().take(128).collect()));
            if out.len() >= 2000 {
                break;
            }
        }
        if out.len() >= 2000 {
            break;
        }
    }
    out.sort_by_key(|x| x.0);
    Arc::new(out)
}

fn local_lines(m: &Media) -> Lines {
    use std::io::Read;
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let dir = std::path::PathBuf::from(home).join("Music");
        for name in [format!("{} - {}", m.artist, m.title), m.title.clone()] {
            if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name.len() > 240 {
                continue;
            }
            let mut data = String::new();
            if let Ok(f) = std::fs::File::open(dir.join(format!("{name}.lrc"))) {
                if f.take(262144).read_to_string(&mut data).is_ok() {
                    return parse_lrc(&data);
                }
            }
        }
    }
    Arc::default()
}

fn update_clock(session: Option<&MusicSession>, music: Option<&Media>) {
    let reading = (|| {
        let m = music?;
        let t = session?.GetTimelineProperties().ok()?;
        let start = t.StartTime().ok()?.Duration;
        let end = t.EndTime().ok()?.Duration.saturating_sub(start) / 10000;
        if end <= 0 {
            return None;
        }
        let pos = (t.Position().ok()?.Duration.saturating_sub(start) / 10000).clamp(0, end) as u64;
        let key = (m.source.clone(), m.artist.clone(), m.title.clone());
        let mut sample = Instant::now();
        let saved = CLOCK.lock().unwrap().as_ref().filter(|c| c.key == key).map(|c| {
            if c.playing && m.playing && c.pos == pos && c.end == end as u64 {
                sample = c.sample;
            }
            c.lines.clone()
        });
        let lines = saved.filter(|l| !l.is_empty()).unwrap_or_else(|| {
            let local = local_lines(m);
            if !local.is_empty() {
                return local;
            }
            let ncm_id = NCM_IDS.lock().ok().and_then(|g| g.get(&key).copied());
            let cache_key = (m.artist.clone(), m.title.clone(), ncm_id);
            if let Some(cached) = LYRIC_CACHE.lock().ok().and_then(|g| g.get(&cache_key).cloned()) {
                return cached;
            }
            ensure_online_lyrics(key.clone(), ncm_id);
            Arc::default()
        });
        Some(Clock {
            key,
            sample,
            pos,
            end: end as u64,
            playing: m.playing,
            lines,
        })
    })();
    let mut clock = CLOCK.lock().unwrap();
    if reading.is_none()
        && music.is_some_and(|m| {
            clock.as_ref().is_some_and(|c| {
                c.key.0 == m.source
                    && c.key.1 == m.artist
                    && c.key.2 == m.title
                    && c.playing == m.playing
                    && c.sample.elapsed() < Duration::from_secs(3)
            })
        })
    {
        return;
    }
    *clock = reading;
}

pub fn dock_times(m: &Media) -> Option<(u64, u64)> {
    let guard = CLOCK.try_lock().ok()?;
    let c = guard.as_ref()?;
    if c.key.0 != m.source || c.key.1 != m.artist || c.key.2 != m.title || c.end == 0 {
        return None;
    }
    let elapsed = if c.playing { c.sample.elapsed().as_millis() as u64 } else { 0 };
    Some((c.pos.saturating_add(elapsed).min(c.end), c.end))
}

pub fn dock_progress(m: &Media) -> Option<(f32, Lines, usize)> {
    let guard = CLOCK.try_lock().ok()?;
    let c = guard.as_ref()?;
    if c.key.0 != m.source || c.key.1 != m.artist || c.key.2 != m.title {
        return None;
    }
    let ms = (c.pos + if c.playing { c.sample.elapsed().as_millis() as u64 } else { 0 }).min(c.end);
    Some((ms as f32 / c.end as f32, c.lines.clone(), c.lines.partition_point(|l| l.0 <= ms)))
}

/// Non-empty synced lyric lines for the desktop Now Playing widget: (progress 0..1, filtered lines, active line idx).
pub(crate) fn widget_lyrics(m: &Media) -> Option<(f32, Vec<String>, Option<usize>)> {
    let (progress, lines, passed) = dock_progress(m)?;
    let mut text_lines = Vec::new();
    let mut active = None;
    for (idx, (_, line)) in lines.iter().enumerate() {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        if idx < passed {
            active = Some(text_lines.len());
        }
        text_lines.push(s.to_string());
    }
    Some((progress, text_lines, active))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlaylistTrack {
    pub(crate) id: Option<u64>,
    pub(crate) title: String,
    pub(crate) artist: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct PlaylistState {
    pub(crate) tracks: Vec<PlaylistTrack>,
    pub(crate) current: Option<usize>,
}

struct QueueCache {
    mtime: Option<std::time::SystemTime>,
    tracks: Vec<PlaylistTrack>,
}

static QUEUE_CACHE: std::sync::LazyLock<Mutex<Option<QueueCache>>> = std::sync::LazyLock::new(Default::default);

/// Read the complete playlist from NetEase CloudMusic's local `playingList` (read-only, cached by mtime).
pub(crate) fn full_playlist(m: Option<&Media>) -> PlaylistState {
    let Some(local_app) = std::env::var_os("LOCALAPPDATA") else { return PlaylistState::default() };
    let path = std::path::PathBuf::from(local_app).join("NetEase/CloudMusic/webdata/file/playingList");
    let mtime = std::fs::metadata(&path).and_then(|meta| meta.modified()).ok();
    let tracks = {
        let mut guard = QUEUE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_none_or(|c| c.mtime != mtime) {
            let mut parsed: Vec<(i64, PlaylistTrack)> = Vec::new();
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(arr) = v["list"].as_array() {
                        for (idx, entry) in arr.iter().enumerate() {
                            let order = entry["displayOrder"].as_i64().unwrap_or(idx as i64);
                            let id = entry["resourceId"]
                                .as_str()
                                .and_then(|s| s.parse::<u64>().ok())
                                .or_else(|| entry["id"].as_str().and_then(|s| s.parse::<u64>().ok()))
                                .or_else(|| entry["id"].as_u64())
                                .or_else(|| entry["track"]["id"].as_str().and_then(|s| s.parse::<u64>().ok()))
                                .or_else(|| entry["track"]["id"].as_u64());
                            let track = &entry["track"];
                            let title = track["name"].as_str().unwrap_or("").trim().to_string();
                            if title.is_empty() {
                                continue;
                            }
                            let artist = track["artists"]
                                .as_array()
                                .map(|a| {
                                    a.iter()
                                        .filter_map(|x| x["name"].as_str())
                                        .collect::<Vec<_>>()
                                        .join(" / ")
                                })
                                .unwrap_or_default();
                            parsed.push((order, PlaylistTrack { id, title, artist }));
                        }
                    }
                }
            }
            parsed.sort_by_key(|x| x.0);
            let tracks = parsed.into_iter().map(|(_, t)| t).collect();
            *guard = Some(QueueCache { mtime, tracks });
        }
        guard.as_ref().unwrap().tracks.clone()
    };
    if tracks.is_empty() {
        return PlaylistState::default();
    }
    let current = m.and_then(|song| {
        let key = (song.source.clone(), song.artist.clone(), song.title.clone());
        let ncm_id = NCM_IDS.lock().ok().and_then(|g| g.get(&key).copied());
        if let Some(id) = ncm_id {
            if let Some(pos) = tracks.iter().position(|t| t.id == Some(id)) {
                return Some(pos);
            }
        }
        tracks.iter().position(|t| t.title.eq_ignore_ascii_case(song.title.trim()))
    });
    PlaylistState { tracks, current }
}

fn betterncm_dir() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("BETTERNCM_PATH")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\betterncm"));
    dir.is_dir().then_some(dir)
}

static BRIDGE_STARTED: AtomicBool = AtomicBool::new(false);
static BRIDGE_WAITERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static BRIDGE_BUS: std::sync::LazyLock<(Mutex<std::collections::VecDeque<String>>, std::sync::Condvar)> =
    std::sync::LazyLock::new(|| (Mutex::new(std::collections::VecDeque::new()), std::sync::Condvar::new()));

/// 启动仅监听 127.0.0.1 的轻量 HTTP 长轮询推送服务，绕开 CEF 后台定时器节流，实现毫秒级切歌。
fn ensure_ncm_bridge() {
    let Some(dir) = betterncm_dir() else { return };
    if BRIDGE_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new().name("ncm-bridge".into()).spawn(move || {
        use std::io::{Read, Write};
        let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else {
            BRIDGE_STARTED.store(false, Ordering::Release);
            return;
        };
        let Ok(addr) = listener.local_addr() else { return };
        let tmp = dir.join("macdock_bridge_port.tmp");
        let dst = dir.join("macdock_bridge_port.txt");
        if std::fs::write(&tmp, addr.port().to_string().as_bytes()).is_ok() {
            let _ = std::fs::rename(&tmp, &dst).or_else(|_| {
                let _ = std::fs::remove_file(&dst);
                std::fs::rename(&tmp, &dst)
            });
        }
        for incoming in listener.incoming() {
            let Ok(mut stream) = incoming else { continue };
            let _ = std::thread::Builder::new().name("ncm-poll".into()).spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(1200)));
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                BRIDGE_WAITERS.fetch_add(1, Ordering::AcqRel);
                let payload = {
                    let (mu, cv) = &*BRIDGE_BUS;
                    let mut q = mu.lock().unwrap_or_else(|e| e.into_inner());
                    if q.is_empty() {
                        let (guard, _) = cv.wait_timeout(q, Duration::from_secs(20)).unwrap_or_else(|e| e.into_inner());
                        q = guard;
                    }
                    q.pop_front()
                };
                BRIDGE_WAITERS.fetch_sub(1, Ordering::AcqRel);
                let resp = match payload {
                    Some(body) => format!(
                        "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    ),
                    None => "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".to_string(),
                };
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            });
        }
    });
}

fn push_ncm_bridge(json: String) -> bool {
    ensure_ncm_bridge();
    if BRIDGE_WAITERS.load(Ordering::Acquire) == 0 {
        return false;
    }
    let (mu, cv) = &*BRIDGE_BUS;
    {
        let mut q = mu.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= 8 {
            q.pop_front();
        }
        q.push_back(json);
    }
    cv.notify_all();
    true
}

fn burst_media_refresh() {
    static BURST_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = BURST_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
    let _ = std::thread::Builder::new().name("media-burst".into()).spawn(move || {
        for ms in [80u64, 180, 320] {
            std::thread::sleep(Duration::from_millis(ms));
            if BURST_SEQ.load(Ordering::Acquire) != seq {
                return;
            }
            ART_CHANGED.store(true, Ordering::Release);
            kick_media();
        }
    });
}

/// Switch NetEase CloudMusic to the clicked track silently via the instant local BetterNCM bridge,
/// falling back to the file trigger or `orpheus://` URL scheme if the bridge is not connected.
pub(crate) fn play_playlist_track(id: Option<u64>, index: usize) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let id_json = id.map(|v| format!("\"{v}\"")).unwrap_or_else(|| "null".into());
    let payload = format!("{{\"cmd\":\"play\",\"id\":{id_json},\"index\":{index},\"ts\":{ts}}}");
    if push_ncm_bridge(payload.clone()) {
        burst_media_refresh();
        return;
    }
    if let Some(bncm_dir) = betterncm_dir() {
        let tmp = bncm_dir.join("macdock_play_cmd.tmp");
        let dst = bncm_dir.join("macdock_play_cmd.json");
        if std::fs::write(&tmp, payload.as_bytes()).is_ok() {
            let _ = std::fs::rename(&tmp, &dst).or_else(|_| {
                let _ = std::fs::remove_file(&dst);
                std::fs::rename(&tmp, &dst)
            });
            burst_media_refresh();
            return;
        }
    }
    if let Some(song_id) = id {
        let uri = format!("orpheus://song/{song_id}");
        let wide: Vec<u16> = uri.encode_utf16().chain(std::iter::once(0)).collect();
        let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            windows::Win32::UI::Shell::ShellExecuteW(
                HWND::default(),
                windows::core::PCWSTR(verb.as_ptr()),
                windows::core::PCWSTR(wide.as_ptr()),
                windows::core::PCWSTR::null(),
                windows::core::PCWSTR::null(),
                windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            );
        }
        burst_media_refresh();
    }
}

#[test]
fn synced_lines_are_sorted_and_bounded() {
    let l = parse_lrc("[ar:test]\n[01:03.1][00:01.02]abc\n[00:62]bad\n[00:02.5]def");
    assert_eq!(l.iter().map(|v| v.0).collect::<Vec<_>>(), [1020, 2500, 63100]);
}

static CC_WANT: AtomicBool = AtomicBool::new(false);
pub fn control_song() -> Option<Media> {
    if !notifications::has_docks() && !MEDIA_WANT.load(Ordering::Relaxed) {
        CC_WANT.store(true, Ordering::Relaxed);
        ensure_media();
        kick_media();
    }
    DOCK_MEDIA.lock().unwrap().clone()
}

// One gap deadline, never extended by repeated empty metadata callbacks.
fn keep_last(since: &mut Option<Instant>, gap: bool, now: Instant) -> bool {
    if !gap {
        *since = None;
        return false;
    }
    now.saturating_duration_since(*since.get_or_insert(now)) < Duration::from_millis(3200)
}
#[test]
fn media_gap_expires_and_resets() {
    let mut since = None;
    let t = Instant::now();
    assert!(keep_last(&mut since, true, t));
    assert!(keep_last(&mut since, true, t + Duration::from_secs(3)));
    assert!(!keep_last(&mut since, true, t + Duration::from_millis(3200)));
    assert!(!keep_last(&mut since, false, t + Duration::from_secs(4)));
    assert!(keep_last(&mut since, true, t + Duration::from_secs(5)));
}

fn media_demand(paused: bool, dock: bool, wanted: bool, request: &AtomicBool) -> (bool, bool) {
    // 暂停时保留控制中心的一次性请求，恢复通知会重新评估所有订阅。
    let control = !paused && request.swap(false, Ordering::AcqRel);
    (!paused && (dock || wanted || control), control)
}

#[test]
fn paused_subscription_changes_preserve_control_requests_until_resume() {
    let pending = AtomicBool::new(true);
    assert_eq!(media_demand(true, true, false, &pending), (false, false));
    assert_eq!(media_demand(true, false, true, &pending), (false, false));
    assert_eq!(media_demand(false, false, false, &pending), (true, true));
    assert_eq!(media_demand(false, false, false, &pending), (false, false));
    assert_eq!(media_demand(false, true, false, &pending), (true, false));
    assert_eq!(media_demand(false, false, true, &pending), (true, false));
}

fn media_worker() {
    let _com = crate::platform::com::mta();
    let mut gap: Option<Instant> = None;
    let mut checks = artwork::Checks::default();
    let mut reader = likes::Reader::default();
    let mut watch: Option<Watch> = None;
    while !MEDIA_KICK.is_closed() {
        let wanted = MEDIA_WANT.load(Ordering::Acquire);
        let dock = notifications::has_docks();
        let paused = PAUSED.load(Ordering::Acquire);
        let (active, cc) = media_demand(paused, dock, wanted, &CC_WANT);
        let mut retry = false;
        if active {
            let prev = DOCK_MEDIA.lock().unwrap().clone();
            let fallback = prev.is_none() || gap.is_some_and(|t| t.elapsed() >= Duration::from_millis(3200));
            let mut session = None;
            let mut now = None;
            let changed = ART_CHANGED.swap(false, Ordering::AcqRel);
            let refresh = checks.due(Instant::now()) || changed;
            for candidate in crate::music::candidates(fallback) {
                if let Some(track) = read_media(&candidate, prev.as_ref(), refresh) {
                    session = Some(candidate);
                    now = Some(track);
                    break;
                }
            }
            retry = keep_last(&mut gap, prev.is_some() && now.is_none(), Instant::now());
            if retry && cc {
                CC_WANT.store(true, Ordering::Relaxed);
            }
            if !retry {
                update_clock(session.as_ref(), now.as_ref());
                if let Some(m) = now.as_mut() {
                    crate::music::confirmed(&m.source);
                    if let Some(s) = &session {
                        if watch.as_ref().is_none_or(|old| old.0 != *s) {
                            watch = Watch::new(s);
                        }
                    }
                    if netease(&m.source) {
                        m.liked = reader.lookup(m);
                    } else {
                        reader = likes::Reader::default();
                    }
                } else {
                    watch = None;
                    reader = likes::Reader::default();
                }
                checks.observe(prev.as_ref(), now.as_ref(), Instant::now());
                if !same(&prev, &now) {
                    *DOCK_MEDIA.lock().unwrap() = now.clone();
                    DOCK_GEN.fetch_add(1, Ordering::Release);
                    notifications::notify_docks();
                }
                if wanted && !same(&MEDIA.lock().unwrap(), &now) {
                    *MEDIA.lock().unwrap() = now;
                    MEDIA_GEN.fetch_add(1, Ordering::Release);
                    notify();
                }
            }
        } else {
            watch = None;
            checks = Default::default();
            gap = None;
        }
        // With both subscriptions live we only need a slow safety poll during
        // genuine inactivity. Song, play/pause and heart events signal immediately.
        let observed = watch.as_ref().is_some_and(|w| w.2.is_some()) && !wanted;
        let mut delay = 2;
        if observed {
            use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
            let mut input = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
            unsafe {
                if GetLastInputInfo(&mut input).as_bool()
                    && windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(input.dwTime) > 12_000
                {
                    delay = 8;
                }
            }
        }
        let interval = active.then(|| {
            if retry {
                Duration::from_millis(400)
            } else {
                checks.delay(Instant::now(), Duration::from_secs(delay))
            }
        });
        MEDIA_KICK.wait(interval);
    }
}

/// The song playing now, and a number that changes with it. Asking with want = true starts the reader;
/// false lets it idle.
pub fn media(want: bool) -> (Option<Media>, u64) {
    let was = MEDIA_WANT.swap(want, Ordering::AcqRel);
    if want {
        ensure_media();
    }
    if want != was {
        kick_media();
    }
    (MEDIA.lock().unwrap().clone(), MEDIA_GEN.load(Ordering::Relaxed))
}

/// 0 previous, 1 play / pause, 2 next.
pub fn media_cmd(which: u8) {
    let media = MEDIA.lock().unwrap_or_else(|e| e.into_inner()).clone();
    music_cmd(which, media.as_ref());
}

pub fn netease(id: &str) -> bool {
    let name = id.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    matches!(name.strip_suffix(".exe").unwrap_or(&name), "cloudmusic" | "netease.cloudmusic" | "网易云音乐")
        || ["netease.cloudmusic_", "netease.163music_", "cloudmusic!"].iter().any(|p| name.starts_with(p))
}

fn heart_ready(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(1500))
}

// Check the bound session again on click: the Dock metadata can be one poll old.
pub fn toggle_heart(media: Option<&Media>) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let Some(m) = media.filter(|m| netease(&m.source)) else { return };
    let Ok(mut last) = LAST.lock() else { return };
    let now = Instant::now();
    if !heart_ready(*last, now) {
        return;
    }
    *last = Some(now);
    drop(last);
    let (id, title, artist) = (m.source.clone(), m.title.clone(), m.artist.clone());
    let started = std::thread::Builder::new().name("widget-heart".into()).spawn(move || {
        let _com = crate::platform::com::mta();
        let Some(s) = crate::fly_cc::music_session(Some(&id)) else { return };
        let Some(p) = s.TryGetMediaPropertiesAsync().ok().and_then(|op| crate::music::wait(op, 600)) else { return };
        let (Ok(t), Ok(a)) = (p.Title(), p.Artist()) else { return };
        if t != title || (!a.is_empty() && a != artist) || now.elapsed() > Duration::from_millis(750) {
            return;
        }
        unsafe {
            use windows::Win32::UI::Input::KeyboardAndMouse::*;
            let l = VIRTUAL_KEY(b'L' as u16);
            if [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, l].iter().any(|k| GetAsyncKeyState(k.0 as i32) < 0) {
                return;
            }
            // Don't send the chord to the foreground app if the global binding is off.
            if RegisterHotKey(HWND::default(), 42, MOD_CONTROL | MOD_ALT, l.0 as u32).is_ok() {
                let _ = UnregisterHotKey(HWND::default(), 42);
                return;
            }
            if windows::Win32::Foundation::GetLastError().0 != 1409 {
                return;
            }
            let key = |vk, up: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                        ..Default::default()
                    },
                },
            };
            let keys = [
                key(VK_CONTROL, false),
                key(VK_MENU, false),
                key(l, false),
                key(l, true),
                key(VK_MENU, true),
                key(VK_CONTROL, true),
            ];
            let n = SendInput(&keys, std::mem::size_of::<INPUT>() as i32);
            if n == 6 {
                for _ in 0..3 {
                    std::thread::sleep(Duration::from_millis(550));
                    kick_media();
                }
            }
            if n > 0 && n < 6 {
                let _ = SendInput(&keys[3..], std::mem::size_of::<INPUT>() as i32);
            }
        }
    });
    if let Err(error) = started {
        if let Ok(mut last) = LAST.lock() {
            if *last == Some(now) {
                *last = None;
            }
        }
        crate::platform::report_error("start widget heart", error.kind());
    }
}

#[test]
#[ignore = "Requires NetEase playing and its global Like shortcut registered. Never sends keys."]
fn netease_binding_live() {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let _com = crate::platform::com::mta();
    let m = test_song().unwrap();
    assert!(netease(&m.source));
    let s = crate::fly_cc::music_session(Some(&m.source)).unwrap();
    assert_eq!(s.TryGetMediaPropertiesAsync().unwrap().get().unwrap().Title().unwrap().to_string(), m.title);
    unsafe {
        if RegisterHotKey(HWND::default(), 42, MOD_CONTROL | MOD_ALT, b'L' as u32).is_ok() {
            let _ = UnregisterHotKey(HWND::default(), 42);
            panic!("shortcut unbound");
        }
        assert_eq!(windows::Win32::Foundation::GetLastError().0, 1409);
    }
}

#[test]
fn heart_is_scoped_and_debounced() {
    assert!(netease(r"D:\Music\CloudMusic.exe"));
    for id in ["QQMusic.exe", "browser.cloudmusic.exe", "chrome.exe", ""] {
        assert!(!netease(id));
    }
    let t = Instant::now();
    assert!(heart_ready(None, t));
    assert!(!heart_ready(Some(t), t + Duration::from_millis(1499)));
    assert!(heart_ready(Some(t), t + Duration::from_millis(1500)));
}

pub fn music_cmd(which: u8, media: Option<&Media>) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    let Some(m) = media.filter(|m| m.can(which)) else { return };
    if netease(&m.source) {
        let cmd = match which {
            0 => "prev",
            2 => "next",
            _ => "toggle",
        };
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        if push_ncm_bridge(format!("{{\"cmd\":\"{cmd}\",\"ts\":{ts}}}")) {
            burst_media_refresh();
            return;
        }
    }
    let Some(control) = InFlight::begin(&BUSY) else { return };
    let id = m.source.clone();
    if let Err(error) = std::thread::Builder::new().name("music-control".into()).spawn(move || {
        let _com = crate::platform::com::mta();
        if let Some(s)=crate::music::select(Some(&id)) {
            let op=match which {
                0=>s.TrySkipPreviousAsync(),
                2=>s.TrySkipNextAsync(),
                _=>match s.GetPlaybackInfo() {
                    Ok(info) if info.Controls().and_then(|c|c.IsPlayPauseToggleEnabled()).ok()==Some(false)=>{
                        if info.PlaybackStatus().ok()==Some(windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                            {s.TryPauseAsync()}else{s.TryPlayAsync()}
                    }
                    _=>s.TryTogglePlayPauseAsync()
                }
            };
            if let Ok(op)=op{let _=crate::music::wait(op,900);}
        }
        drop(control);
        ART_CHANGED.store(true, Ordering::Release);
        kick_media();
        burst_media_refresh();
    }) {
        crate::platform::report_error("start music control", error.kind());
    }
}

#[test]
#[ignore = "Read only: samples the current Windows media session for 15 seconds"]
fn stable_player_live() {
    let _com = crate::platform::com::mta();
    let start = Instant::now();
    let mut prev = None;
    let mut gap = None;
    let (mut polls, mut hits, mut drops, mut covers) = (0, 0, 0, 0);
    while start.elapsed() < Duration::from_secs(15) {
        let session = crate::music::select(None);
        let next = session.as_ref().and_then(|s| read_media(s, prev.as_ref(), true));
        polls += 1;
        hits += next.is_some() as usize;
        covers += next.as_ref().is_some_and(|m| m.art.is_some()) as usize;
        if !keep_last(&mut gap, prev.is_some() && next.is_none(), Instant::now()) {
            drops += (prev.is_some() && next.is_none()) as usize;
            prev = next;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    println!("polls={polls}, valid={hits}, covers={covers}, visible_losses={drops}");
    assert!(hits > 0 && drops == 0);
}
