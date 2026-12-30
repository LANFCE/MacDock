//! Optional local AI usage statistics. Claude limit requests require a separate opt-in.
//!
//! - Claude Code: `%USERPROFILE%\.claude\projects\**\*.jsonl`, one line per API message with `message.usage`.
//!   A message streamed in several blocks repeats the same usage on several lines, so lines are deduped by
//!   `message.id`. Tokens counted = input + cache writes + output (cache reads are cheap and would swamp it).
//!   Claude Code logs no limit, so a percentage only exists when config.json sets `ClaudeLimit5h` (tokens per
//!   5-hour block). Blocks follow ccusage: start at the hour of the first message, last 5 h.
//! - Codex: `%USERPROFILE%\.codex\sessions\**\*.jsonl`, `event_msg` / `token_count` lines with the turn's
//!   `last_token_usage` and the server's own `rate_limits` (used_percent, window_minutes, resets_at).
//!   Tokens counted = uncached input + output.
//!
//! A worker thread reads only what was appended since the last pass (byte offset per file), keeps 7 days of
//! events and publishes a `Summary` that the menu bar and the flyout read.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

mod antigravity;
mod providers;
use providers::{provider, State};

const KEEP_SECS: i64 = 7 * 86400;
const BLOCK_SECS: i64 = 5 * 3600;

#[derive(Clone, Debug, Default)]
pub struct Limit {
    /// "5-hour", "Weekly", "30-day", …
    pub label: String,
    pub used: f64,
    /// unix seconds; 0 = unknown
    pub resets_at: i64,
    /// percentage points used in the last 5 / 30 minutes
    pub d5: f64,
    pub d30: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Provider {
    pub name: &'static str,
    /// unix seconds of the newest event
    pub last: i64,
    /// tokens in the last 5 / 30 minutes
    pub tok5: u64,
    pub tok30: u64,
    pub today: u64,
    /// Claude: current 5 h block (start, tokens)
    pub block: Option<(i64, u64)>,
    pub limits: Vec<Limit>,
    pub plan: Option<String>,
    /// why the limits are missing (Claude usage endpoint errors)
    pub note: Option<String>,
    /// tokens per hour, oldest first, the last entry is the current hour
    pub hourly: [u64; 24],
}

impl Provider {
    pub fn rate5(&self) -> f64 {
        self.tok5 as f64 / 300.0
    }
    pub fn rate30(&self) -> f64 {
        self.tok30 as f64 / 1800.0
    }
    /// The limit closest to running out.
    pub fn worst(&self) -> Option<&Limit> {
        self.limits.iter().max_by(|a, b| a.used.total_cmp(&b.used))
    }
}

/// One agent session (a Claude Code conversation with its subagents, or a Codex thread).
#[derive(Clone, Debug, Default)]
pub struct Session {
    pub provider: &'static str,
    /// the agent's own title, else the project folder
    pub title: String,
    pub project: String,
    pub model: Option<String>,
    pub branch: Option<String>,
    pub last: i64,
    pub tok5: u64,
    pub tok30: u64,
    /// tokens over the last 7 days
    pub total: u64,
}

impl Session {
    pub fn rate5(&self) -> f64 {
        self.tok5 as f64 / 300.0
    }
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub now: i64,
    pub claude: Option<Provider>,
    pub codex: Option<Provider>,
    pub antigravity: Option<Provider>,
    pub ag_stats: antigravity::Stats,
    /// sessions with tokens in the last 30 minutes, newest first
    pub sessions: Vec<Session>,
}

impl Summary {
    pub fn providers(&self) -> impl Iterator<Item = &Provider> {
        self.codex.iter().chain(self.antigravity.iter()).chain(self.claude.iter())
    }
    pub fn rate5(&self) -> f64 {
        self.providers().map(|p| p.rate5()).sum()
    }
    pub fn rate30(&self) -> f64 {
        self.providers().map(|p| p.rate30()).sum()
    }
    pub fn active_rate(&self) -> Option<f64> {
        let rate = self.rate5();
        (rate > 0.0).then_some(rate)
    }
    /// Highest used percentage across all known limits.
    pub fn worst_pct(&self) -> Option<f64> {
        self.providers().filter_map(|p| p.worst().map(|l| l.used)).reduce(f64::max)
    }
    /// What the menu bar shows changes only with these.
    fn key(&self) -> (Option<u64>, u64, u64, i64, usize) {
        let pct = self.worst_pct().map(|p| (p * 10.0) as u64).unwrap_or(u64::MAX);
        let today: u64 = self.providers().map(|p| p.today).sum();
        (self.active_rate().map(|r| r.round() as u64), pct, today, self.now / 60, self.sessions.len())
    }
}

static SUMMARY: Mutex<Option<Arc<Summary>>> = Mutex::new(None);
static GEN: AtomicU64 = AtomicU64::new(0);
static PAUSED: AtomicBool = AtomicBool::new(false);
static STARTED: OnceLock<()> = OnceLock::new();
// The user's choice is independent of temporary fullscreen power saving.
static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn disable() {
    ENABLED.store(false, Ordering::Release);
    *SUMMARY.lock().unwrap() = None;
    GEN.fetch_add(1, Ordering::Relaxed);
}

pub fn summary() -> Option<Arc<Summary>> {
    SUMMARY.lock().ok()?.clone()
}

/// Bumped on every publish, so readers can tell whether to redraw.
pub fn generation() -> u64 {
    GEN.load(Ordering::Relaxed)
}

/// Stop reading while a game is fullscreen.
pub fn set_paused(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
}

/// Start the worker once. `claude_limit` = tokens per 5 h block, for an estimated Claude percentage;
/// `claude_oauth` = ask Anthropic for the real limits (claude_oauth.rs).
/// `notify` is called after each publish that changed something.
pub fn start(claude_limit: Option<u64>, claude_oauth: bool, notify: impl Fn() + Send + 'static) {
    ENABLED.store(true, Ordering::Release);
    if STARTED.set(()).is_err() {
        return;
    }
    std::thread::Builder::new()
        .name("ai-usage".into())
        .spawn(move || {
            let mut st = State::new(claude_limit);
            st.oauth = claude_oauth;
            let mut last_key = None;
            loop {
                if ENABLED.load(Ordering::Acquire) && !PAUSED.load(Ordering::Relaxed) {
                    let s = st.pass();
                    let key = s.key();
                    {
                        let mut current = SUMMARY.lock().unwrap();
                        // An in-flight read might finish after the user switched it off.
                        if !ENABLED.load(Ordering::Acquire) {
                            last_key = None;
                            continue;
                        }
                        if current.is_none() {
                            last_key = None;
                        }
                        *current = Some(Arc::new(s));
                    }
                    if Some(key) != last_key {
                        last_key = Some(key);
                        GEN.fetch_add(1, Ordering::Relaxed);
                        notify();
                    }
                }
                // on battery read less often
                std::thread::sleep(Duration::from_secs(if on_battery() { 30 } else { 10 }));
            }
        })
        .ok();
}

fn on_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut ps).is_ok() && ps.ACLineStatus == 0 }
}

// ------------------------------------------------------------------ time

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Seconds east of UTC for the local zone (now).
fn utc_offset() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
    -(bias as i64) * 60
}

/// "2026-11-03T12:59:55.662Z" → unix seconds.
pub fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    // days from civil (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut t = days * 86400 + h * 3600 + mi * 60 + se;
    // a "+07:00" style suffix
    if let Some(tz) = s.get(19..).map(|r| r.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit())) {
        if let (Some(sign), Some(hh), Some(mm)) = (tz.chars().next(), tz.get(1..3), tz.get(4..6)) {
            if sign == '+' || sign == '-' {
                let off = hh.parse::<i64>().ok()? * 3600 + mm.parse::<i64>().ok()? * 60;
                t -= if sign == '+' { off } else { -off };
            }
        }
    }
    Some(t)
}

// ------------------------------------------------------------------ formatting

/// "claude-opus-5-5" -> "Opus 5.5", "claude-sonnet-4-5-20250929" -> "Sonnet 4.5"; others unchanged.
pub fn model_name(m: &str) -> String {
    let Some(rest) = m.strip_prefix("claude-") else { return m.to_string() };
    let parts: Vec<&str> =
        rest.split('-').filter(|p| !(p.len() == 8 && p.bytes().all(|b| b.is_ascii_digit()))).collect();
    let Some((name, ver)) = parts.split_first() else { return m.to_string() };
    let mut n = name.to_string();
    if let Some(c) = n.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    if ver.is_empty() {
        n
    } else {
        format!("{n} {}", ver.join("."))
    }
}

/// 950 → "950", 12_300 → "12.3k", 4_500_000 → "4.5M"
pub fn compact(n: f64) -> String {
    if crate::i18n::lang() == crate::i18n::Lang::ZhCn {
        return if n >= 1e8 {
            format!("{:.1}亿", n / 1e8)
        } else if n >= 1e4 {
            format!("{:.1}万", n / 1e4)
        } else {
            format!("{n:.0}")
        };
    }
    let a = n.abs();
    if a >= 1e9 {
        format!("{:.1}B", n / 1e9)
    } else if a >= 1e6 {
        format!("{:.1}M", n / 1e6)
    } else if a >= 1e4 {
        format!("{:.0}k", n / 1e3)
    } else if a >= 1e3 {
        format!("{:.1}k", n / 1e3)
    } else {
        format!("{n:.0}")
    }
}

/// 8100 s → "2h 15m", 300 → "5m", 3 days → "3d 4h"
pub fn span(secs: i64) -> String {
    let s = secs.max(0);
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        crate::i18n::fmt!("{d}d {h}h", "{d}天{h}小时")
    } else if h > 0 {
        crate::i18n::fmt!("{h}h {m:02}m", "{h}小时{m:02}分")
    } else {
        crate::i18n::fmt!("{}m", "{}分钟", m.max(if s > 0 { 1 } else { 0 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bar_detects_activity_even_below_one_token_per_second() {
        let mut s = Summary { codex: Some(Provider::default()), ..Summary::default() };
        let idle_key = s.key();
        assert_eq!(s.active_rate(), None);
        s.codex.as_mut().unwrap().tok5 = 1;
        assert_eq!(s.active_rate(), Some(1.0 / 300.0));
        assert_ne!(s.key(), idle_key);
    }

    #[test]
    fn iso() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2026-11-03T12:59:55.662Z"), Some(1793710795));
        assert_eq!(parse_iso("2026-11-03T19:59:55+07:00"), Some(1793710795));
    }

    #[test]
    fn names() {
        assert_eq!(model_name("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_name("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(model_name("gpt-5.5-codex"), "gpt-5.5-codex");
        assert_eq!(providers::folder_name_for_test("D:\\Project\\MacDock\\"), "MacDock");
    }
}
