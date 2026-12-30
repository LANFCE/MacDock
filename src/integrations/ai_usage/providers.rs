//! Claude Code 与 Codex 本地 JSONL 日志增量解析、有界记录读取与限额窗口聚合。

use super::*;

// Keep the hot path small. A single response_item (e.g. an inline screenshot)
// can exceed 70 MiB. Never grow a Vec to match it or parse its body as Value.
const LOG_CHUNK: usize = 64 * 1024;
const MAX_METADATA: usize = 256 * 1024;
/// Passes between full walks of the log folders (passes are 10 s apart on AC, 30 s on battery).
const WALK_EVERY: u32 = 6;

#[derive(Default)]
struct CompactRecord {
    bytes: Vec<u8>,
    string_start: Option<usize>,
    escaped: bool,
    dropping: bool,
    overflow: bool,
}

impl CompactRecord {
    // Only needed for oversized lines. Replace long JSON strings with "" so
    // metadata *after* content (notably Claude message.usage) stays readable.
    fn push(&mut self, chunk: &[u8]) {
        for &b in chunk {
            if self.overflow {
                break;
            }
            if let Some(start) = self.string_start {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == b'"' {
                    self.string_start = None;
                    self.dropping = false;
                }
                if self.string_start.is_some() && self.bytes.len() - start >= 8192 {
                    self.bytes.truncate(start);
                    self.dropping = true;
                }
            } else if b == b'"' {
                self.string_start = Some(self.bytes.len() + 1);
            }
            if !self.dropping {
                if self.bytes.len() == MAX_METADATA {
                    self.overflow = true;
                    break;
                }
                self.bytes.push(b);
            }
        }
    }
}

// Return only the byte count through the last newline, even on short reads.
// For large non-usage Codex records skip directly to LF with BufRead's fast path.
fn visit_lines(mut r: impl BufRead, codex: bool, mut visit: impl FnMut(&str)) -> u64 {
    let mut chunk = Vec::new();
    let mut done = 0u64;
    'lines: loop {
        chunk.clear();
        let Ok(n) = (&mut r).take(LOG_CHUNK as u64).read_until(b'\n', &mut chunk) else { break };
        if n == 0 {
            break;
        }
        if chunk.last() == Some(&b'\n') {
            if let Ok(s) = std::str::from_utf8(&chunk) {
                visit(s);
            }
            done += n as u64;
            continue;
        }
        if n < LOG_CHUNK {
            break;
        }
        let skip = codex
            && chunk.starts_with(br#"{"timestamp":""#)
            && chunk.splitn(2, |&b| b == b',').nth(1).is_some_and(|rest| {
                rest.starts_with(br#""type":"response_item","#) || rest.starts_with(br#""type":"compacted","#)
            });
        let mut record = CompactRecord::default();
        if !skip {
            record.push(&chunk);
        }
        let mut total = n as u64;
        loop {
            chunk.clear();
            let Ok(n) = (&mut r).take(LOG_CHUNK as u64).read_until(b'\n', &mut chunk) else { break 'lines };
            if n == 0 {
                break 'lines;
            }
            total += n as u64;
            if !skip {
                record.push(&chunk);
            }
            if chunk.last() == Some(&b'\n') {
                break;
            }
        }
        if !skip && !record.overflow {
            if let Ok(s) = std::str::from_utf8(&record.bytes) {
                visit(s);
            }
        }
        done += total;
    }
    done
}

#[derive(Default)]
struct Tail {
    offset: u64,
}

/// A rate-limit report (Codex's own, or Claude's usage endpoint).
#[derive(Clone, Copy)]
struct RlSample {
    ts: i64,
    /// which window of that provider (0 = primary / 5-hour, 1 = secondary / weekly, …)
    slot: u8,
    /// fixed label, else one from window_min
    label: &'static str,
    used: f64,
    window_min: i64,
    resets_at: i64,
}

#[derive(Default)]
struct SessState {
    title: Option<String>,
    /// the user renamed it (custom-title beats ai-title)
    custom: bool,
    cwd: Option<String>,
    model: Option<String>,
    branch: Option<String>,
    /// (ts, tokens) of the last 30 minutes
    recent: Vec<(i64, u64)>,
    /// (ts, tokens) for the 7-day total
    total: Vec<(i64, u64)>,
    last: i64,
}

impl SessState {
    fn add(&mut self, ts: i64, tok: u64) {
        self.recent.push((ts, tok));
        self.total.push((ts, tok));
        self.last = self.last.max(ts);
    }
}

pub(super) struct State {
    home: PathBuf,
    ag: antigravity::Reader,
    /// key "c:<sessionId>" (Claude) / "x:<thread id>" (Codex)
    sessions: HashMap<String, SessState>,
    /// Codex file -> its thread id (from the file's session_meta line)
    codex_ids: HashMap<PathBuf, String>,
    codex_titles: HashMap<String, String>,
    claude_limit: Option<u64>,
    pub(super) oauth: bool,
    oauth_next: i64,
    oauth_err: Option<String>,
    claude_rl: Vec<RlSample>,
    tails: HashMap<PathBuf, Tail>,
    claude: Vec<(i64, u64)>,
    claude_ids: HashSet<String>,
    codex: Vec<(i64, u64)>,
    /// last cumulative total per Codex file, to drop repeated token_count lines
    codex_seen: HashMap<PathBuf, u64>,
    rl: Vec<RlSample>,
    codex_plan: Option<String>,
    have_claude: bool,
    have_codex: bool,
    /// passes since the last full walk of the log folders
    since_walk: u32,
    /// logs written in the hour before the last full walk (true = Claude), re-read every pass in between
    hot: Vec<(PathBuf, bool)>,
}

impl State {
    pub(super) fn new(claude_limit: Option<u64>) -> State {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        State {
            home,
            ag: Default::default(),
            sessions: HashMap::new(),
            codex_ids: HashMap::new(),
            codex_titles: HashMap::new(),
            claude_limit,
            oauth: false,
            oauth_next: 0,
            oauth_err: None,
            claude_rl: Vec::new(),
            tails: HashMap::new(),
            claude: Vec::new(),
            claude_ids: HashSet::new(),
            codex: Vec::new(),
            codex_seen: HashMap::new(),
            rl: Vec::new(),
            codex_plan: None,
            have_claude: false,
            have_codex: false,
            since_walk: u32::MAX,
            hot: Vec::new(),
        }
    }

    pub(super) fn pass(&mut self) -> Summary {
        let now = now();
        let since = SystemTime::now() - Duration::from_secs(KEEP_SECS as u64);
        let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.home.join(".claude"))
            .join("projects");
        let codex_dir = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.home.join(".codex"))
            .join("sessions");
        self.have_claude = claude_dir.is_dir();
        self.have_codex = codex_dir.is_dir();

        // Walking ~/.claude/projects cost ~80 ms a pass (hundreds of project folders, most holding only memory/),
        // so the full walk that finds new logs runs every WALK_EVERY passes; in between only the logs written
        // lately are read again. A new session shows up within a minute.
        self.since_walk = self.since_walk.saturating_add(1);
        if self.since_walk >= WALK_EVERY {
            self.since_walk = 0;
            self.hot.clear();
            let recent = SystemTime::now() - Duration::from_secs(3600);
            let mut live: HashSet<PathBuf> = HashSet::new();
            for (dir, claude) in [(&claude_dir, true), (&codex_dir, false)] {
                let mut files = Vec::new();
                walk(dir, since, &mut files);
                for (f, t) in files {
                    self.read(&f, claude);
                    if t >= recent {
                        self.hot.push((f.clone(), claude));
                    }
                    live.insert(f);
                }
            }
            // logs that went quiet before the kept window hold nothing that is still counted: forget them, or a
            // dock that runs for weeks keeps one entry per session ever written (if one is written to again, it is
            // read from the start, and its old lines fall outside the window)
            let index = codex_dir.with_file_name("session_index.jsonl");
            self.tails.retain(|p, _| live.contains(p) || *p == index);
            self.codex_seen.retain(|p, _| live.contains(p));
            self.codex_ids.retain(|p, _| live.contains(p));
        } else {
            for (f, claude) in std::mem::take(&mut self.hot) {
                self.read(&f, claude);
                self.hot.push((f, claude));
            }
        }
        self.read_codex_titles(&codex_dir.with_file_name("session_index.jsonl"));

        let cut = now - KEEP_SECS;
        self.claude.retain(|e| e.0 >= cut);
        self.codex.retain(|e| e.0 >= cut);
        self.rl.retain(|e| e.ts >= cut);
        if self.claude_ids.len() > 200_000 {
            self.claude_ids.clear(); // old ids only matter for lines being re-read, which offsets prevent
        }
        self.claude.sort_unstable_by_key(|e| e.0);
        self.codex.sort_unstable_by_key(|e| e.0);
        self.rl.sort_unstable_by_key(|e| e.ts);

        let off = utc_offset();
        let mut s = Summary { now, ..Default::default() };
        self.sessions.retain(|_, st| st.last >= cut || st.last == 0);
        for (key, st) in self.sessions.iter_mut() {
            st.recent.retain(|e| e.0 >= now - 1800);
            st.total.retain(|e| e.0 >= cut);
            if st.recent.is_empty() {
                continue;
            }
            let codex = key.starts_with("x:");
            let project = st.cwd.as_deref().map(folder_name).unwrap_or_default();
            let title = if codex { self.codex_titles.get(&key[2..]).cloned() } else { st.title.clone() };
            s.sessions.push(Session {
                provider: if codex { "Codex" } else { "Claude Code" },
                title: title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| {
                    if project.is_empty() {
                        crate::i18n::t("Session").into()
                    } else {
                        project.clone()
                    }
                }),
                project,
                model: st.model.clone(),
                branch: st.branch.clone(),
                last: st.last,
                tok5: st.recent.iter().filter(|e| e.0 >= now - 300).map(|e| e.1).sum(),
                tok30: st.recent.iter().map(|e| e.1).sum(),
                total: st.total.iter().map(|e| e.1).sum(),
            });
        }
        self.ag.update(&self.home, &mut s, off);
        s.sessions.sort_by(|a, b| b.last.cmp(&a.last));
        if self.oauth && now >= self.oauth_next {
            match crate::claude_oauth::fetch(&self.home, now) {
                Ok(ws) => {
                    for (i, w) in ws.iter().enumerate() {
                        self.claude_rl.push(RlSample {
                            ts: now,
                            slot: i as u8,
                            label: w.label,
                            used: w.used,
                            window_min: w.window_min,
                            resets_at: w.resets_at,
                        });
                    }
                    self.oauth_err = None;
                    self.oauth_next = now + 120;
                }
                Err(e) => {
                    self.oauth_err = Some(e);
                    self.oauth_next = now + 600;
                }
            }
            self.claude_rl.retain(|e| e.ts >= cut);
        }
        if self.have_claude && !self.claude.is_empty() {
            let mut p = provider("Claude Code", &self.claude, now, off);
            p.block = current_block(&self.claude, now);
            p.note = if self.oauth { self.oauth_err.clone() } else { None };
            if self.oauth && !self.claude_rl.is_empty() {
                p.limits = rl_limits(&self.claude_rl, now);
            } else if let (Some(lim), Some((start, tok))) = (self.claude_limit.filter(|l| *l > 0), p.block) {
                let pct = |t: u64| t as f64 * 100.0 / lim as f64;
                p.limits.push(Limit {
                    label: "5-hour".into(),
                    used: pct(tok),
                    resets_at: start + BLOCK_SECS,
                    d5: pct(p.tok5),
                    d30: pct(p.tok30),
                });
            }
            s.claude = Some(p);
        }
        if self.have_codex && (!self.codex.is_empty() || !self.rl.is_empty()) {
            let mut p = provider("Codex", &self.codex, now, off);
            p.limits = rl_limits(&self.rl, now);
            p.plan = self.codex_plan.clone();
            s.codex = Some(p);
        }
        s
    }

    fn read(&mut self, path: &Path, claude: bool) {
        let Ok(mut f) = std::fs::File::open(path) else { return };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let tail = self.tails.entry(path.to_path_buf()).or_default();
        if len < tail.offset {
            tail.offset = 0; // rewritten
        }
        if len == tail.offset || f.seek(SeekFrom::Start(tail.offset)).is_err() {
            return;
        }
        let start = tail.offset;
        let r = BufReader::with_capacity(LOG_CHUNK, (&mut f).take(len - start));
        let done = visit_lines(r, !claude, |s| {
            if claude {
                self.claude_line(s);
            } else {
                self.codex_line(s, path);
            }
        });
        if let Some(t) = self.tails.get_mut(path) {
            t.offset = start + done;
        }
    }

    fn claude_line(&mut self, s: &str) {
        if s.contains("\"type\":\"ai-title\"") || s.contains("\"type\":\"custom-title\"") {
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                let custom = v["type"] == "custom-title";
                let t = if custom { v["customTitle"].as_str() } else { v["aiTitle"].as_str() };
                if let (Some(id), Some(t)) = (v["sessionId"].as_str(), t) {
                    let st = self.sessions.entry(format!("c:{id}")).or_default();
                    if custom || !st.custom {
                        st.title = Some(t.to_string());
                        st.custom |= custom;
                    }
                }
            }
            return;
        }
        if !s.contains("\"type\":\"assistant\"") || !s.contains("\"usage\"") {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(s) else { return };
        if v["type"] != "assistant" {
            return;
        }
        let m = &v["message"];
        let u = &m["usage"];
        if !u.is_object() {
            return;
        }
        let Some(ts) = v["timestamp"].as_str().and_then(parse_iso) else { return };
        if let Some(id) = m["id"].as_str() {
            let key = format!("{id}:{}", v["requestId"].as_str().unwrap_or(""));
            if !self.claude_ids.insert(key) {
                return;
            }
        }
        let g = |k: &str| u[k].as_u64().unwrap_or(0);
        let tok = g("input_tokens") + g("cache_creation_input_tokens") + g("output_tokens");
        if tok > 0 {
            self.claude.push((ts, tok));
            if let Some(id) = v["sessionId"].as_str() {
                let st = self.sessions.entry(format!("c:{id}")).or_default();
                st.add(ts, tok);
                // subagent lines carry the parent's session id: keep the main conversation's cwd / model
                if v["isSidechain"] != true || st.cwd.is_none() {
                    if let Some(c) = v["cwd"].as_str() {
                        st.cwd = Some(c.to_string());
                    }
                    if let Some(md) = m["model"].as_str().filter(|md| !md.starts_with('<')) {
                        st.model = Some(md.to_string());
                    }
                    st.branch = v["gitBranch"].as_str().filter(|b| !b.is_empty() && *b != "HEAD").map(String::from);
                }
            }
        }
    }

    fn codex_line(&mut self, s: &str, path: &Path) {
        if s.contains("\"type\":\"session_meta\"") || s.contains("\"type\":\"turn_context\"") {
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                let p = &v["payload"];
                if v["type"] == "session_meta" {
                    if let Some(id) = p["id"].as_str() {
                        self.codex_ids.insert(path.to_path_buf(), id.to_string());
                        let st = self.sessions.entry(format!("x:{id}")).or_default();
                        st.cwd = p["cwd"].as_str().map(String::from);
                        st.branch = p["git"]["branch"].as_str().map(String::from);
                    }
                } else if v["type"] == "turn_context" {
                    if let Some(id) = self.codex_ids.get(path) {
                        let st = self.sessions.entry(format!("x:{id}")).or_default();
                        if let Some(md) = p["model"].as_str() {
                            st.model = Some(md.to_string());
                        }
                        if let Some(c) = p["cwd"].as_str() {
                            st.cwd = Some(c.to_string());
                        }
                    }
                }
            }
            return;
        }
        if !s.contains("\"token_count\"") {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(s) else { return };
        let p = &v["payload"];
        if p["type"] != "token_count" {
            return;
        }
        let Some(ts) = v["timestamp"].as_str().and_then(parse_iso) else { return };
        let info = &p["info"];
        if let Some(total) = info["total_token_usage"]["total_tokens"].as_u64() {
            let prev = self.codex_seen.insert(path.to_path_buf(), total);
            if prev != Some(total) {
                let u = &info["last_token_usage"];
                let g = |k: &str| u[k].as_u64().unwrap_or(0);
                let tok = g("input_tokens").saturating_sub(g("cached_input_tokens")) + g("output_tokens");
                if tok > 0 {
                    self.codex.push((ts, tok));
                    if let Some(id) = self.codex_ids.get(path) {
                        self.sessions.entry(format!("x:{id}")).or_default().add(ts, tok);
                    }
                }
            }
        }
        let rl = &p["rate_limits"];
        if let Some(plan) = rl["plan_type"].as_str() {
            self.codex_plan = Some(plan.to_string());
        }
        for (key, slot) in [("primary", 0), ("secondary", 1)] {
            let w = &rl[key];
            if let Some(used) = w["used_percent"].as_f64() {
                self.rl.push(RlSample {
                    ts,
                    slot,
                    label: "",
                    used,
                    window_min: w["window_minutes"].as_i64().unwrap_or(0),
                    resets_at: w["resets_at"].as_i64().unwrap_or(0),
                });
            }
        }
    }

    /// ~/.codex/session_index.jsonl: {"id", "thread_name", "updated_at"} per line, appended on rename.
    fn read_codex_titles(&mut self, path: &Path) {
        let Ok(mut f) = std::fs::File::open(path) else { return };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let tail = self.tails.entry(path.to_path_buf()).or_default();
        if len < tail.offset {
            tail.offset = 0;
        }
        if len == tail.offset || f.seek(SeekFrom::Start(tail.offset)).is_err() {
            return;
        }
        let r = BufReader::with_capacity(LOG_CHUNK, (&mut f).take(len - tail.offset));
        tail.offset += visit_lines(r, false, |line| {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                if let (Some(id), Some(t)) = (v["id"].as_str(), v["thread_name"].as_str()) {
                    self.codex_titles.insert(id.to_string(), t.to_string());
                }
            }
        });
    }
}

/// Last component of a path ("D:\\Project\\MacDock" -> "MacDock").
#[cfg(test)]
pub(super) fn folder_name_for_test(p: &str) -> String {
    folder_name(p)
}

fn folder_name(p: &str) -> String {
    let t = p.trim_end_matches(['\\', '/']);
    t.rsplit(['\\', '/']).next().unwrap_or(t).to_string()
}

/// *.jsonl under `dir` modified since `since`, with their modified time.
fn walk(dir: &Path, since: SystemTime, out: &mut Vec<(PathBuf, SystemTime)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            // Claude Code keeps no logs in these (memory notes, saved tool output), and every project folder
            // has a memory/: skipping them halves the walk
            let n = e.file_name();
            if n != "memory" && n != "tool-results" {
                walk(&e.path(), since, out);
            }
            continue;
        }
        let p = e.path();
        if p.extension().is_some_and(|x| x == "jsonl") {
            if let Some(t) = e.metadata().and_then(|m| m.modified()).ok().filter(|t| *t >= since) {
                out.push((p, t));
            }
        }
    }
}

pub(super) fn provider(name: &'static str, ev: &[(i64, u64)], now: i64, off: i64) -> Provider {
    let day_start = (now + off).div_euclid(86400) * 86400 - off;
    let hour = now.div_euclid(3600) * 3600;
    let mut p = Provider { name, last: ev.last().map(|e| e.0).unwrap_or(0), ..Default::default() };
    for &(ts, tok) in ev {
        if ts >= now - 300 {
            p.tok5 += tok;
        }
        if ts >= now - 1800 {
            p.tok30 += tok;
        }
        if ts >= day_start {
            p.today += tok;
        }
        let h = (hour - ts.div_euclid(3600) * 3600) / 3600;
        if (0..24).contains(&h) {
            p.hourly[23 - h as usize] += tok;
        }
    }
    p
}

/// ccusage-style 5 h blocks: one starts at the hour of the first message after the previous block ended.
fn current_block(ev: &[(i64, u64)], now: i64) -> Option<(i64, u64)> {
    let mut cur: Option<(i64, u64)> = None;
    for &(ts, tok) in ev {
        match cur {
            Some((start, ref mut t)) if ts < start + BLOCK_SECS => *t += tok,
            _ => cur = Some((ts.div_euclid(3600) * 3600, tok)),
        }
    }
    cur.filter(|(start, _)| now < start + BLOCK_SECS)
}

fn window_label(min: i64) -> String {
    match min {
        300 => "5-hour".into(),
        10080 => "Weekly".into(),
        43200 => "30-day".into(),
        m if m > 0 && m % 1440 == 0 => crate::i18n::fmt!("{}-day", "{} 天", m / 1440),
        m if m > 0 && m % 60 == 0 => crate::i18n::fmt!("{}-hour", "{} 小时", m / 60),
        m if m > 0 => crate::i18n::fmt!("{m}-min", "{m} 分钟"),
        _ => "Limit".into(),
    }
}

/// Latest report per window, plus how many points it moved in the last 5 / 30 minutes.
fn rl_limits(rl: &[RlSample], now: i64) -> Vec<Limit> {
    // the same window can report a reset time a few seconds apart between calls
    let same = |a: i64, b: i64| a == 0 || b == 0 || (a - b).abs() < 120;
    let mut out = Vec::new();
    for slot in 0..8u8 {
        let s: Vec<&RlSample> = rl.iter().filter(|r| r.slot == slot).collect();
        let Some(last) = s.last() else { continue };
        let label = if last.label.is_empty() { window_label(last.window_min) } else { last.label.to_string() };
        if last.resets_at > 0 && last.resets_at <= now {
            // the window rolled over since the last report: it starts from zero
            out.push(Limit { label, used: 0.0, resets_at: 0, d5: 0.0, d30: 0.0 });
            continue;
        }
        // value at `t`: newest report at or before t in the same window (a reset in between counts from 0)
        let at = |t: i64| -> f64 {
            match s.iter().rev().find(|r| r.ts <= t) {
                Some(r) if same(r.resets_at, last.resets_at) => r.used,
                Some(_) => 0.0,
                None => s.first().filter(|r| same(r.resets_at, last.resets_at)).map(|r| r.used).unwrap_or(0.0),
            }
        };
        let d = |secs: i64| (last.used - at(now - secs)).max(0.0);
        out.push(Limit { label, used: last.used, resets_at: last.resets_at, d5: d(300), d30: d(1800) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_log_preserves_metadata_and_retries_partial_lines() {
        let mut state = State::new(None);
        let path = Path::new("demo.jsonl");
        let junk = "a".repeat(LOG_CHUNK * 3);
        let first = format!(r#"{{"timestamp":"2026-12-24","type":"response_item","payload":"{junk}"}}"#);
        let next = format!(r#"{{"type":"session_meta","payload":{{"body":"{junk}\"\\","id":"x","cwd":"C:/demo"}}}}"#);
        let partial = format!("{first}\n{next}");
        let n = visit_lines(partial.as_bytes(), true, |_| panic!("incomplete record"));
        assert_eq!(n, first.len() as u64 + 1);
        let complete = format!("{partial}\r\n");
        let rest = &complete.as_bytes()[n as usize..];
        assert_eq!(visit_lines(rest, true, |s| state.codex_line(s, path)), rest.len() as u64);
        assert_eq!(state.codex_ids[path], "x");

        let message = format!(
            r#"{{"type":"assistant","timestamp":"2026-12-24T11:07:10Z","message":{{"content":"{junk}","usage":{{"input_tokens":7,"output_tokens":6}}}}}}"#
        );
        visit_lines(format!("{message}\n").as_bytes(), false, |s| state.claude_line(s));
        assert_eq!(state.claude[0].1, 13);
    }

    #[test]
    fn compacted_history_is_not_a_new_usage_event() {
        let mut buf = br#"{"timestamp":"2026-12-24T11:07:10Z","type":"compacted","payload":{"data":""#.to_vec();
        buf.resize(LOG_CHUNK * 4, b'a');
        buf.extend_from_slice(b"\"}}\n{}\n");
        let mut count = 0;
        let n = visit_lines(&buf[..], true, |s| {
            assert_eq!(s, "{}\n");
            count += 1;
        });
        assert_eq!((n, count), (buf.len() as u64, 1));
    }

    #[test]
    fn malformed_large_record_does_not_swallow_following_lines() {
        let data = format!("{}\n{{}}\n", "x".repeat(MAX_METADATA * 2));
        let mut count = 0;
        let n = visit_lines(data.as_bytes(), false, |s| {
            assert_eq!(s, "{}\n");
            count += 1;
        });
        assert_eq!(count, 1);
        assert_eq!(n, data.len() as u64);
    }

    #[test]
    #[ignore = "isolated process peak probe with generated JSONL fixture"]
    fn large_usage_probe() {
        let mut state = State::new(None);
        let path = PathBuf::from(std::env::var_os("MACDOCK_SYNTHETIC_JSONL").unwrap());
        let start = std::time::Instant::now();
        state.read(&path, false);
        assert_eq!(state.codex.len(), 1);
        assert_eq!(state.codex[0].1, 13);
        assert_eq!(state.tails[&path].offset, std::fs::metadata(&path).unwrap().len());
        println!("elapsed={:?}", start.elapsed());
        std::thread::sleep(Duration::from_millis(350));
    }

    #[test]
    fn blocks() {
        let h = 3600;
        let ev = [(10 * h + 120, 5), (12 * h, 5), (16 * h, 1)];
        // 10:00-15:00 block ends; 16:00 starts a new one
        assert_eq!(current_block(&ev, 16 * h + 10), Some((16 * h, 1)));
        assert_eq!(current_block(&ev[..2], 12 * h + 10), Some((10 * h, 10)));
        assert_eq!(current_block(&ev[..2], 15 * h + 1), None);
    }

    #[test]
    fn codex_deltas() {
        let r = |ts, used| RlSample { ts, slot: 0, label: "", used, window_min: 300, resets_at: 100_000 };
        let rl = [r(1000, 10.0), r(2000, 14.0), r(2700, 15.0), r(2900, 17.0)];
        let l = rl_limits(&rl, 3000);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].used, 17.0);
        assert_eq!(l[0].d5, 2.0); // at 2700 it was 15
        assert_eq!(l[0].d30, 7.0); // at 1200 it was 10
    }

    #[test]
    #[ignore] // reads the real logs: cargo test --release ai_real -- --ignored --nocapture
    fn ai_real() {
        let t = std::time::Instant::now();
        let mut st = State::new(None);
        let s = st.pass();
        println!("first pass {:?}", t.elapsed());
        for _ in 0..4 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let t = std::time::Instant::now();
            let _ = st.pass();
            println!("next pass {:?}", t.elapsed());
        }
        let since = SystemTime::now() - Duration::from_secs(KEEP_SECS as u64);
        for d in [st.home.join(".claude").join("projects"), st.home.join(".codex").join("sessions")] {
            let t = std::time::Instant::now();
            let mut v = Vec::new();
            walk(&d, since, &mut v);
            println!("walk {} {:?} ({} files)", d.display(), t.elapsed(), v.len());
        }
        let _ = s;
    }
}
