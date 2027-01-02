//! 自选股行情数据：支持编辑 `stocks.txt` 或组件内自选列表，优先读取本机 moomoo OpenD 实时桥接
//! (`moomoo_quotes.json`)，未运行 OpenD 时自动回退到内置 Yahoo Finance 日内行情与 5 分钟走势线。
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use super::{notify, InFlight, PAUSED};

const MAX_SYMBOLS: usize = 12;
const REFRESH_TTL: Duration = Duration::from_secs(30);
const RETRY_TTL: Duration = Duration::from_secs(12);
const OPEND_FRESH_SECS: u64 = 90;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum QuoteSource {
    OpenD,
    Live,
    Loading,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StockQuote {
    pub(crate) symbol: String,
    pub(crate) display_code: String,
    pub(crate) name: String,
    pub(crate) market: String,
    pub(crate) currency: String,
    pub(crate) price: Option<f64>,
    pub(crate) prev_close: Option<f64>,
    pub(crate) change_pct: Option<f64>,
    pub(crate) spark: Vec<f32>,
    pub(crate) source: QuoteSource,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StockBoard {
    pub(crate) items: Vec<StockQuote>,
    pub(crate) opend_active: bool,
    pub(crate) updated_hhmm: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchHit {
    pub(crate) canonical: String,
    pub(crate) display_code: String,
    pub(crate) name: String,
    pub(crate) exchange: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WatchItem {
    /// Canonical key (e.g. "JP.7203", "US.NVDA", "^N225", "JPY=X")
    canonical: String,
    /// Yahoo Finance chart symbol (e.g. "7203.T", "NVDA", "^N225", "JPY=X")
    yahoo: String,
    /// Compact code shown on the left (e.g. "7203", "NVDA", "N225", "USD/JPY")
    display_code: String,
    /// Short market badge (e.g. "JP", "US", "HK", "IDX", "FX")
    market: String,
    /// Optional user-specified label
    alias: String,
}

struct CachedQuote {
    name: String,
    currency: String,
    price: Option<f64>,
    prev_close: Option<f64>,
    change_pct: Option<f64>,
    spark: Vec<f32>,
    fetched_at: Instant,
    ok: bool,
}

#[derive(Clone)]
struct OpenDEntry {
    name: Option<String>,
    currency: Option<String>,
    price: f64,
    prev_close: Option<f64>,
    change_pct: Option<f64>,
    spark: Vec<f32>,
}

struct FileSnap {
    mtime: Option<SystemTime>,
    items: Vec<WatchItem>,
}

struct OpenDSnap {
    mtime: Option<SystemTime>,
    fresh: bool,
    updated_hhmm: String,
    map: HashMap<String, OpenDEntry>,
}

static CACHE: std::sync::LazyLock<Mutex<HashMap<String, CachedQuote>>> = std::sync::LazyLock::new(Default::default);
static FILE_CACHE: std::sync::LazyLock<Mutex<Option<FileSnap>>> = std::sync::LazyLock::new(Default::default);
static OPEND_CACHE: std::sync::LazyLock<Mutex<Option<OpenDSnap>>> = std::sync::LazyLock::new(Default::default);
static STOCKS_GEN: AtomicU64 = AtomicU64::new(1);
static STOCKS_BUSY: AtomicBool = AtomicBool::new(false);

pub(crate) fn stocks_path() -> String {
    format!("{}\\stocks.txt", crate::config::dir())
}

pub(crate) fn moomoo_live_path() -> String {
    format!("{}\\moomoo_quotes.json", crate::config::dir())
}

pub(crate) fn stocks_header() -> &'static str {
    "# 自选行情列表：每行一只，格式为「代码」或「代码,名称」（支持 moomoo 与 Yahoo 格式）\r\n\
# 例：JP.7203 或 7203.T、US.NVDA 或 NVDA、HK.00700、^N225、JPY=X\r\n\
# 保存后桌面小组件自动刷新；若本机运行 moomoo OpenD 桥接将自动切换为实时数据\r\n\
JP.7203, 丰田汽车\r\n\
JP.9984, 软银集团\r\n\
JP.6758, 索尼\r\n\
JP.8035, 东京电子\r\n\
US.NVDA, 英伟达\r\n\
US.AAPL, 苹果\r\n\
^N225, 日经225\r\n\
JPY=X, 美元/日元\r\n"
}

fn default_watchlist() -> Vec<WatchItem> {
    parse_watchlist(stocks_header())
}

fn normalize_symbol(raw: &str, alias: &str) -> Option<WatchItem> {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('#') || s.starts_with("//") {
        return None;
    }
    let up = s.to_ascii_uppercase();
    let alias = alias.trim().to_string();

    if up == "JPY=X" || up == "USDJPY=X" || up == "USD/JPY" || up == "FX.USDJPY" {
        return Some(WatchItem {
            canonical: "JPY=X".into(),
            yahoo: "JPY=X".into(),
            display_code: "USD/JPY".into(),
            market: "FX".into(),
            alias,
        });
    }
    if up == "^N225" || up == "N225" || up == "JP.N225" || up == "NIKKEI" {
        return Some(WatchItem {
            canonical: "^N225".into(),
            yahoo: "^N225".into(),
            display_code: "N225".into(),
            market: "IDX".into(),
            alias,
        });
    }
    if let Some(code) = up.strip_prefix("JP.") {
        if code.is_empty() {
            return None;
        }
        return Some(WatchItem {
            canonical: format!("JP.{code}"),
            yahoo: format!("{code}.T"),
            display_code: code.into(),
            market: "JP".into(),
            alias,
        });
    }
    if let Some(code) = up.strip_suffix(".T") {
        if code.is_empty() {
            return None;
        }
        return Some(WatchItem {
            canonical: format!("JP.{code}"),
            yahoo: format!("{code}.T"),
            display_code: code.into(),
            market: "JP".into(),
            alias,
        });
    }
    if let Some(code) = up.strip_prefix("US.") {
        if code.is_empty() {
            return None;
        }
        return Some(WatchItem {
            canonical: format!("US.{code}"),
            yahoo: code.into(),
            display_code: code.into(),
            market: "US".into(),
            alias,
        });
    }
    if let Some(code) = up.strip_prefix("HK.") {
        if code.is_empty() {
            return None;
        }
        let trimmed = code.trim_start_matches('0');
        let yahoo_num = if trimmed.len() <= 4 {
            format!("{:0>4}", trimmed)
        } else {
            trimmed.to_string()
        };
        return Some(WatchItem {
            canonical: format!("HK.{code}"),
            yahoo: format!("{yahoo_num}.HK"),
            display_code: code.into(),
            market: "HK".into(),
            alias,
        });
    }
    if let Some(code) = up.strip_suffix(".HK") {
        if code.is_empty() {
            return None;
        }
        let padded = format!("{:0>5}", code.trim_start_matches('0'));
        return Some(WatchItem {
            canonical: format!("HK.{padded}"),
            yahoo: format!("{code}.HK"),
            display_code: padded,
            market: "HK".into(),
            alias,
        });
    }
    // Pure 4-digit Japanese TSE code (e.g. "7203" or "7203A")
    if up.len() == 4 && up.bytes().all(|b| b.is_ascii_digit()) {
        return Some(WatchItem {
            canonical: format!("JP.{up}"),
            yahoo: format!("{up}.T"),
            display_code: up,
            market: "JP".into(),
            alias,
        });
    }
    if up.starts_with('^') {
        let code = up.trim_start_matches('^').to_string();
        return Some(WatchItem {
            canonical: up.clone(),
            yahoo: up,
            display_code: code,
            market: "IDX".into(),
            alias,
        });
    }
    // Default: US equity or generic Yahoo symbol
    Some(WatchItem {
        canonical: format!("US.{up}"),
        yahoo: up.clone(),
        display_code: up,
        market: "US".into(),
        alias,
    })
}

fn parse_watchlist(text: &str) -> Vec<WatchItem> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        // Single-line override like "JP.7203, NVDA, AAPL" vs file line "JP.7203, 丰田汽车"
        let (sym, alias) = if let Some((a, b)) = line.split_once(|c| c == ',' || c == '，' || c == ':' || c == '：') {
            (a.trim(), b.trim())
        } else {
            (line, "")
        };
        if let Some(item) = normalize_symbol(sym, alias) {
            if !out.iter().any(|x: &WatchItem| x.canonical == item.canonical) {
                out.push(item);
                if out.len() >= MAX_SYMBOLS {
                    break;
                }
            }
        }
    }
    out
}

fn parse_inline_override(text: &str) -> Vec<WatchItem> {
    let mut out = Vec::new();
    for part in text.split(|c| c == ',' || c == '，' || c == ';' || c == '；' || c == '\n') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (sym, alias) = if let Some((a, b)) = part.split_once(|c| c == ':' || c == '：' || c == '=') {
            // Preserve FX pairs like "JPY=X"
            if part.to_ascii_uppercase().ends_with("=X") {
                (part, "")
            } else {
                (a.trim(), b.trim())
            }
        } else {
            (part, "")
        };
        if let Some(item) = normalize_symbol(sym, alias) {
            if !out.iter().any(|x: &WatchItem| x.canonical == item.canonical) {
                out.push(item);
                if out.len() >= MAX_SYMBOLS {
                    break;
                }
            }
        }
    }
    out
}

fn load_watchlist(override_text: &str) -> (Vec<WatchItem>, u64) {
    let trimmed = override_text.trim();
    if !trimmed.is_empty() {
        let items = parse_inline_override(trimmed);
        if !items.is_empty() {
            return (items, 0);
        }
    }
    let path = stocks_path();
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let stamp = mtime
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    let mut guard = FILE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_none_or(|s| s.mtime != mtime) {
        let items = match std::fs::read_to_string(&path) {
            Ok(raw) => {
                let parsed = parse_watchlist(&raw);
                if parsed.is_empty() { default_watchlist() } else { parsed }
            }
            Err(_) => default_watchlist(),
        };
        *guard = Some(FileSnap { mtime, items });
    }
    (guard.as_ref().unwrap().items.clone(), stamp)
}

fn parse_moomoo_json(raw: &str) -> (String, HashMap<String, OpenDEntry>) {
    let mut map = HashMap::new();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return (String::new(), map);
    };
    let hhmm = v["updated_hhmm"].as_str().unwrap_or("").to_string();
    let arr = v["quotes"].as_array().or_else(|| v.as_array());
    if let Some(list) = arr {
        for q in list {
            let Some(sym) = q["symbol"].as_str().or_else(|| q["code"].as_str()) else { continue };
            let Some(norm) = normalize_symbol(sym, "") else { continue };
            let Some(price) = q["price"].as_f64().or_else(|| q["last_price"].as_f64()) else { continue };
            if !price.is_finite() {
                continue;
            }
            let prev = q["prev_close"].as_f64().filter(|x| x.is_finite() && *x > 0.0);
            let change_pct = q["change_pct"]
                .as_f64()
                .filter(|x| x.is_finite())
                .or_else(|| prev.map(|p| (price - p) / p * 100.0));
            let spark = q["spark"]
                .as_array()
                .map(|a| a.iter().filter_map(|n| n.as_f64().map(|f| f as f32)).collect())
                .unwrap_or_default();
            map.insert(
                norm.canonical,
                OpenDEntry {
                    name: q["name"].as_str().map(str::to_string),
                    currency: q["currency"].as_str().map(str::to_string),
                    price,
                    prev_close: prev,
                    change_pct,
                    spark,
                },
            );
        }
    }
    (hhmm, map)
}

fn load_opend() -> (bool, String, HashMap<String, OpenDEntry>, u64) {
    let path = moomoo_live_path();
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let fresh = mtime
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age.as_secs() <= OPEND_FRESH_SECS);
    let stamp = mtime
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let mut guard = OPEND_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_none_or(|s| s.mtime != mtime || s.fresh != fresh) {
        let (hhmm, map) = if fresh {
            std::fs::read_to_string(&path).map(|s| parse_moomoo_json(&s)).unwrap_or_default()
        } else {
            (String::new(), HashMap::new())
        };
        *guard = Some(OpenDSnap { mtime, fresh, updated_hhmm: hhmm, map });
    }
    let snap = guard.as_ref().unwrap();
    (snap.fresh && !snap.map.is_empty(), snap.updated_hhmm.clone(), snap.map.clone(), stamp)
}

fn downsample(points: &[f32], max_len: usize) -> Vec<f32> {
    if points.len() <= max_len || max_len < 2 {
        return points.to_vec();
    }
    let last = points.len() - 1;
    (0..max_len).map(|i| points[i * last / (max_len - 1)]).collect()
}

fn parse_yahoo_chart(body: &str) -> Option<(String, String, f64, Option<f64>, Vec<f32>)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let res = v["chart"]["result"].get(0)?;
    let meta = &res["meta"];
    let price = meta["regularMarketPrice"].as_f64().filter(|x| x.is_finite())?;
    let prev = meta["chartPreviousClose"]
        .as_f64()
        .or_else(|| meta["previousClose"].as_f64())
        .filter(|x| x.is_finite() && *x > 0.0);
    let currency = meta["currency"].as_str().unwrap_or("").to_string();
    let name = meta["shortName"]
        .as_str()
        .or_else(|| meta["longName"].as_str())
        .unwrap_or("")
        .to_string();
    let mut pts = Vec::new();
    if let Some(arr) = res["indicators"]["quote"].get(0).and_then(|q| q["close"].as_array()) {
        for p in arr {
            if let Some(val) = p.as_f64().filter(|x| x.is_finite()) {
                pts.push(val as f32);
            }
        }
    }
    if pts.is_empty() {
        if let Some(p) = prev {
            pts.push(p as f32);
        }
        pts.push(price as f32);
    }
    Some((name, currency, price, prev, downsample(&pts, 32)))
}

fn fetch_one(yahoo_sym: &str) -> Option<(String, String, f64, Option<f64>, Vec<f32>)> {
    let encoded = super::weather::enc(yahoo_sym);
    let path = format!("/v8/finance/chart/{encoded}?range=1d&interval=5m");
    let (status, body) = crate::claude_oauth::get(
        "query1.finance.yahoo.com",
        &path,
        "User-Agent: Mozilla/5.0\r\nAccept: application/json\r\n",
    )
    .ok()?;
    if status != 200 {
        return None;
    }
    parse_yahoo_chart(&body)
}

fn spawn_fetch(items: Vec<WatchItem>) {
    if PAUSED.load(Ordering::Acquire) || items.is_empty() {
        return;
    }
    let Some(flight) = InFlight::begin(&STOCKS_BUSY) else { return };
    let worker = move || {
        let _flight = flight;
        let mut changed = false;
        for item in items {
            if PAUSED.load(Ordering::Acquire) {
                break;
            }
            let fetched = fetch_one(&item.yahoo);
            let now = Instant::now();
            let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((name, currency, price, prev, spark)) = fetched {
                let change_pct = prev.map(|p| (price - p) / p * 100.0);
                cache.insert(
                    item.canonical,
                    CachedQuote { name, currency, price: Some(price), prev_close: prev, change_pct, spark, fetched_at: now, ok: true },
                );
                changed = true;
            } else {
                cache
                    .entry(item.canonical)
                    .and_modify(|e| {
                        e.fetched_at = now;
                        e.ok = false;
                    })
                    .or_insert(CachedQuote {
                        name: String::new(),
                        currency: String::new(),
                        price: None,
                        prev_close: None,
                        change_pct: None,
                        spark: Vec::new(),
                        fetched_at: now,
                        ok: false,
                    });
            }
        }
        if changed {
            STOCKS_GEN.fetch_add(1, Ordering::Release);
            notify();
        }
    };
    let _ = std::thread::Builder::new().name("widget-stocks".into()).spawn(worker);
}

fn local_hhmm() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

/// Current editable watchlist entries as (canonical, display_code, alias).
pub(crate) fn watchlist_entries() -> Vec<(String, String, String)> {
    let (items, _) = load_watchlist("");
    items.into_iter().map(|w| (w.canonical, w.display_code, w.alias)).collect()
}

/// Persist the edited watchlist to `stocks.txt`, invalidate cache, and refresh desktop widgets.
pub(crate) fn save_watchlist_entries(entries: &[(String, String)]) {
    let path = stocks_path();
    let _ = std::fs::create_dir_all(crate::config::dir());
    let mut out = String::from("# 自选行情列表（由 MacDock 编辑小组件自动维护，也兼容 moomoo OpenD 桥接）\r\n");
    for (sym, alias) in entries.iter().take(MAX_SYMBOLS) {
        let s = sym.trim();
        let a = alias.trim().replace([',', '，', '\r', '\n'], " ");
        if s.is_empty() {
            continue;
        }
        if a.is_empty() {
            out.push_str(&format!("{s}\r\n"));
        } else {
            out.push_str(&format!("{s}, {a}\r\n"));
        }
    }
    let _ = std::fs::write(&path, out.as_bytes());
    if let Ok(mut guard) = FILE_CACHE.lock() {
        *guard = None;
    }
    STOCKS_GEN.fetch_add(1, Ordering::Release);
    notify();
}

/// Built-in CN/JP/US quick alias table so searching "苹果", "丰田", "英伟达" etc. works instantly.
const KNOWN_ALIASES: &[(&[&str], &str, &str, &str)] = &[
    (&["苹果", "apple", "aapl"], "US.AAPL", "苹果", "NASDAQ"),
    (&["英伟达", "辉达", "nvidia", "nvda"], "US.NVDA", "英伟达", "NASDAQ"),
    (&["特斯拉", "tesla", "tsla"], "US.TSLA", "特斯拉", "NASDAQ"),
    (&["微软", "microsoft", "msft"], "US.MSFT", "微软", "NASDAQ"),
    (&["谷歌", "alphabet", "google", "googl", "goog"], "US.GOOGL", "谷歌", "NASDAQ"),
    (&["亚马逊", "amazon", "amzn"], "US.AMZN", "亚马逊", "NASDAQ"),
    (&["meta", "脸书", "facebook"], "US.META", "Meta", "NASDAQ"),
    (&["台积电", "tsmc", "tsm"], "US.TSM", "台积电", "NYSE"),
    (&["amd", "超威"], "US.AMD", "AMD", "NASDAQ"),
    (&["英特尔", "intel", "intc"], "US.INTC", "英特尔", "NASDAQ"),
    (&["博通", "broadcom", "avgo"], "US.AVGO", "博通", "NASDAQ"),
    (&["奈飞", "网飞", "netflix", "nflx"], "US.NFLX", "奈飞", "NASDAQ"),
    (&["丰田", "トヨタ", "toyota", "7203"], "JP.7203", "丰田汽车", "TSE"),
    (&["软银", "ソフトバンク", "softbank", "9984"], "JP.9984", "软银集团", "TSE"),
    (&["索尼", "ソニー", "sony", "6758"], "JP.6758", "索尼", "TSE"),
    (&["东京电子", "東京エレクトロン", "8035"], "JP.8035", "东京电子", "TSE"),
    (&["任天堂", "nintendo", "7974"], "JP.7974", "任天堂", "TSE"),
    (&["三菱商事", "三菱", "mitsubishi", "8058"], "JP.8058", "三菱商事", "TSE"),
    (&["三菱重工", "7011"], "JP.7011", "三菱重工", "TSE"),
    (&["三菱ufj", "mufg", "8306"], "JP.8306", "三菱UFJ", "TSE"),
    (&["优衣库", "迅销", "ファーストリテイリング", "uniqlo", "9983"], "JP.9983", "迅销(优衣库)", "TSE"),
    (&["日立", "hitachi", "6501"], "JP.6501", "日立制作所", "TSE"),
    (&["本田", "honda", "7267"], "JP.7267", "本田汽车", "TSE"),
    (&["爱德万", "advantest", "6857"], "JP.6857", "爱德万测试", "TSE"),
    (&["基恩士", "keyence", "6861"], "JP.6861", "基恩士", "TSE"),
    (&["日经", "日经225", "日経", "nikkei", "n225"], "^N225", "日经225", "IDX"),
    (&["标普", "标普500", "sp500", "spx", "spy"], "US.SPY", "标普500 ETF", "NYSE"),
    (&["纳指", "纳斯达克", "qqq", "nasdaq"], "US.QQQ", "纳指100 ETF", "NASDAQ"),
    (&["美元", "日元", "汇率", "usdjpy", "jpy"], "JPY=X", "美元/日元", "FX"),
    (&["腾讯", "tencent", "00700", "0700"], "HK.00700", "腾讯控股", "HKEX"),
    (&["阿里", "阿里巴巴", "alibaba", "baba"], "US.BABA", "阿里巴巴", "NYSE"),
    (&["比亚迪", "byd", "01211", "1211"], "HK.01211", "比亚迪", "HKEX"),
    (&["小米", "xiaomi", "01810", "1810"], "HK.01810", "小米集团", "HKEX"),
    (&["比特币", "btc", "bitcoin"], "BTC-USD", "比特币", "CRYPTO"),
];

pub(crate) fn search_stocks(query: &str) -> Vec<SearchHit> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let ql = q.to_lowercase();
    let mut hits = Vec::new();
    let mut push_unique = |hit: SearchHit| {
        if !hits.iter().any(|h: &SearchHit| h.canonical == hit.canonical) && hits.len() < 5 {
            hits.push(hit);
        }
    };

    // 1. Instant local CN/JP/US dictionary matches
    for &(keys, canonical, name, exch) in KNOWN_ALIASES {
        if keys.iter().any(|k| k.contains(&ql) || ql.contains(k)) {
            if let Some(norm) = normalize_symbol(canonical, name) {
                push_unique(SearchHit {
                    canonical: norm.canonical,
                    display_code: norm.display_code,
                    name: name.into(),
                    exchange: exch.into(),
                });
            }
        }
    }

    // 2. Live Yahoo Finance global symbol search (works for any US/JP/HK ticker or company name)
    let yahoo_query = if let Some(rest) = q.to_ascii_uppercase().strip_prefix("JP.") {
        format!("{rest}.T")
    } else if let Some(rest) = q.to_ascii_uppercase().strip_prefix("US.") {
        rest.to_string()
    } else if let Some(rest) = q.to_ascii_uppercase().strip_prefix("HK.") {
        format!("{}.HK", rest.trim_start_matches('0'))
    } else {
        q.to_string()
    };
    let path = format!("/v1/finance/search?q={}&quotesCount=6&newsCount=0", super::weather::enc(&yahoo_query));
    if let Ok((200, body)) = crate::claude_oauth::get(
        "query1.finance.yahoo.com",
        &path,
        "User-Agent: Mozilla/5.0\r\nAccept: application/json\r\n",
    ) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(arr) = v["quotes"].as_array() {
                for item in arr {
                    let Some(sym) = item["symbol"].as_str() else { continue };
                    let Some(norm) = normalize_symbol(sym, "") else { continue };
                    let name = item["shortname"]
                        .as_str()
                        .or_else(|| item["longname"].as_str())
                        .unwrap_or(&norm.display_code)
                        .to_string();
                    let exch = item["exchDisp"].as_str().unwrap_or(&norm.market).to_string();
                    push_unique(SearchHit {
                        canonical: norm.canonical,
                        display_code: norm.display_code,
                        name,
                        exchange: exch,
                    });
                }
            }
        }
    }

    // 3. Direct ticker fallback if user typed a raw code not returned above
    drop(push_unique);
    if hits.is_empty() && q.is_ascii() && !q.contains(' ') {
        if let Some(norm) = normalize_symbol(q, "") {
            hits.push(SearchHit {
                canonical: norm.canonical,
                display_code: norm.display_code,
                name: norm.yahoo,
                exchange: norm.market,
            });
        }
    }
    hits
}

pub(crate) fn stocks(override_text: &str) -> (StockBoard, u64) {
    let (watch, file_stamp) = load_watchlist(override_text);
    let (opend_active, opend_hhmm, opend_map, opend_stamp) = load_opend();
    let now = Instant::now();
    let mut due = Vec::new();
    let mut out = Vec::with_capacity(watch.len());
    let mut any_live = false;
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        for w in &watch {
            let cached = cache.get(&w.canonical);
            if let Some(od) = opend_map.get(&w.canonical) {
                let spark = if !od.spark.is_empty() {
                    od.spark.clone()
                } else {
                    cached.map(|c| c.spark.clone()).unwrap_or_default()
                };
                let name = if !w.alias.is_empty() {
                    w.alias.clone()
                } else if let Some(n) = &od.name {
                    n.clone()
                } else {
                    cached.map(|c| c.name.clone()).unwrap_or_default()
                };
                let currency = od
                    .currency
                    .clone()
                    .or_else(|| cached.map(|c| c.currency.clone()).filter(|s| !s.is_empty()))
                    .unwrap_or_else(|| if w.market == "JP" || w.market == "FX" { "JPY".into() } else { "USD".into() });
                out.push(StockQuote {
                    symbol: w.canonical.clone(),
                    display_code: w.display_code.clone(),
                    name,
                    market: w.market.clone(),
                    currency,
                    price: Some(od.price),
                    prev_close: od.prev_close,
                    change_pct: od.change_pct,
                    spark,
                    source: QuoteSource::OpenD,
                });
                continue;
            }
            let stale = match cached {
                None => true,
                Some(c) => now.saturating_duration_since(c.fetched_at) >= if c.ok { REFRESH_TTL } else { RETRY_TTL },
            };
            if stale {
                due.push(w.clone());
            }
            if let Some(c) = cached.filter(|c| c.price.is_some()) {
                any_live = true;
                let name = if !w.alias.is_empty() { w.alias.clone() } else { c.name.clone() };
                let currency = if !c.currency.is_empty() {
                    c.currency.clone()
                } else if w.market == "JP" || w.market == "FX" {
                    "JPY".into()
                } else {
                    "USD".into()
                };
                out.push(StockQuote {
                    symbol: w.canonical.clone(),
                    display_code: w.display_code.clone(),
                    name,
                    market: w.market.clone(),
                    currency,
                    price: c.price,
                    prev_close: c.prev_close,
                    change_pct: c.change_pct,
                    spark: c.spark.clone(),
                    source: QuoteSource::Live,
                });
            } else {
                out.push(StockQuote {
                    symbol: w.canonical.clone(),
                    display_code: w.display_code.clone(),
                    name: w.alias.clone(),
                    market: w.market.clone(),
                    currency: if w.market == "JP" || w.market == "FX" { "JPY".into() } else { "USD".into() },
                    price: None,
                    prev_close: None,
                    change_pct: None,
                    spark: Vec::new(),
                    source: QuoteSource::Loading,
                });
            }
        }
    }
    if !due.is_empty() {
        spawn_fetch(due);
    }
    let updated_hhmm = if opend_active && !opend_hhmm.is_empty() {
        opend_hhmm
    } else if any_live || opend_active {
        local_hhmm()
    } else {
        String::new()
    };
    let gen = STOCKS_GEN.load(Ordering::Acquire) ^ file_stamp.rotate_left(17) ^ opend_stamp.rotate_left(31);
    (StockBoard { items: out, opend_active, updated_hhmm }, gen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_moomoo_and_yahoo_symbols() {
        let jp1 = normalize_symbol("JP.7203", "丰田").unwrap();
        let jp2 = normalize_symbol("7203.T", "丰田").unwrap();
        let jp3 = normalize_symbol("7203", "丰田").unwrap();
        assert_eq!(jp1.canonical, "JP.7203");
        assert_eq!(jp1.yahoo, "7203.T");
        assert_eq!(jp1.display_code, "7203");
        assert_eq!(jp2.canonical, jp1.canonical);
        assert_eq!(jp3.canonical, jp1.canonical);

        let us = normalize_symbol("US.NVDA", "").unwrap();
        assert_eq!(us.canonical, "US.NVDA");
        assert_eq!(us.yahoo, "NVDA");
        assert_eq!(us.market, "US");

        let hk = normalize_symbol("HK.00700", "").unwrap();
        assert_eq!(hk.yahoo, "0700.HK");

        let fx = normalize_symbol("JPY=X", "美元/日元").unwrap();
        assert_eq!(fx.display_code, "USD/JPY");
    }

    #[test]
    fn parses_watchlist_and_inline_overrides() {
        let list = parse_watchlist("# comment\nJP.7203, 丰田\nUS.NVDA\nJP.7203, 重复\n");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].alias, "丰田");
        assert_eq!(list[1].canonical, "US.NVDA");

        let inline = parse_inline_override("JP.7203:丰田, NVDA, JPY=X");
        assert_eq!(inline.len(), 3);
        assert_eq!(inline[0].alias, "丰田");
        assert_eq!(inline[2].canonical, "JPY=X");
    }

    #[test]
    fn parses_yahoo_and_moomoo_payloads() {
        let yahoo = r#"{"chart":{"result":[{"meta":{"regularMarketPrice":3627.0,"chartPreviousClose":3554.0,"currency":"JPY","shortName":"TOYOTA MOTOR CORP"},"indicators":{"quote":[{"close":[3560.0,null,3600.0,3627.0]}]}}]}}"#;
        let (name, cur, price, prev, spark) = parse_yahoo_chart(yahoo).unwrap();
        assert_eq!(name, "TOYOTA MOTOR CORP");
        assert_eq!(cur, "JPY");
        assert_eq!(price, 3627.0);
        assert_eq!(prev, Some(3554.0));
        assert_eq!(spark.len(), 3);

        let moomoo = r#"{"updated_hhmm":"14:32","quotes":[{"symbol":"JP.7203","name":"トヨタ","price":3650.0,"prev_close":3554.0,"spark":[3560,3620,3650]}]}"#;
        let (hhmm, map) = parse_moomoo_json(moomoo);
        assert_eq!(hhmm, "14:32");
        let q = map.get("JP.7203").unwrap();
        assert_eq!(q.price, 3650.0);
        assert!(q.change_pct.unwrap() > 2.5);
    }
}
