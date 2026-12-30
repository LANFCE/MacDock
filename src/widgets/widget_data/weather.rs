//! 桌面天气与降雪共用的预报解析和刷新调度。缓存和在途请求由 weather_cache 维护。
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use super::{notify, weather_cache, PAUSED};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Weather {
    pub(crate) place: String,
    pub(crate) temp: f64,
    /// WMO weather code
    pub(crate) code: u32,
    pub(crate) day: bool,
    pub(crate) dusk: f32,
    pub(crate) hi: f64,
    pub(crate) lo: f64,
    /// rain falling now, mm in the last 15 minutes
    pub(crate) precip: f64,
    pub(crate) wind_x: f32,
    /// the next hour (0..=23) in the coming 12 where rain is likely (chance >= 50%), with that chance
    pub(crate) rain_at: Option<(u32, u32)>,
}

/// The first hour after the current one in which rain is likely, from Open-Meteo's hourly forecast.
fn next_rain(f: &serde_json::Value) -> Option<(u32, u32)> {
    let hour_of = |s: &str| s.get(11..13).and_then(|h| h.parse::<u32>().ok());
    let now = f["current"]["time"].as_str()?;
    let (now_day, now_h) = (now.get(..10)?, hour_of(now)?);
    let h = &f["hourly"];
    let times = h["time"].as_array()?;
    for (i, t) in times.iter().enumerate() {
        let t = t.as_str()?;
        let later = t.get(..10)? > now_day || (t.get(..10)? == now_day && hour_of(t)? > now_h);
        if !later {
            continue;
        }
        let prob = h["precipitation_probability"][i].as_u64().unwrap_or(0) as u32;
        let code = h["weather_code"][i].as_u64().unwrap_or(0);
        let mm = h["precipitation"][i].as_f64().unwrap_or(0.0);
        if prob >= 50 && (code >= 51 || mm >= 0.2) {
            return Some((hour_of(t)?, prob));
        }
    }
    None
}

static WEATHER: std::sync::LazyLock<weather_cache::Cache> = std::sync::LazyLock::new(Default::default);
static WEATHER_GEN: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(in crate::widgets) fn seed_rain() {
    for lang in ["zh", "en"] {
        let wx = Weather {
            dusk: 0.,
            place: "Rain probe".into(),
            temp: 8.,
            code: 61,
            day: true,
            hi: 11.,
            lo: 7.,
            precip: 0.5,
            wind_x: 0.15,
            rain_at: None,
        };
        WEATHER.put(format!("{lang}:rain probe"), Ok(wx), Instant::now());
    }
}

pub(super) fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub(super) fn fetch_weather(city: &str, lang: &str) -> Result<Weather, String> {
    let get = |host: &str, path: &str| -> Result<serde_json::Value, String> {
        let (status, body) = crate::claude_oauth::get(host, path, "Accept: application/json\r\n")?;
        if status != 200 {
            return Err(crate::i18n::fmt!("weather service answered {status}", "天气服务返回状态码 {status}"));
        }
        serde_json::from_str(&body).map_err(|_| "bad answer".to_string())
    };
    let g = get(
        "geocoding-api.open-meteo.com",
        &format!("/v1/search?name={}&count=1&language={lang}&format=json", enc(city.trim())),
    )?;
    let r = g["results"].get(0).ok_or("city not found")?;
    let (lat, lon) =
        (r["latitude"].as_f64().ok_or("city not found")?, r["longitude"].as_f64().ok_or("city not found")?);
    let place = r["name"].as_str().unwrap_or(city).to_string();
    let f = get(
        "api.open-meteo.com",
        &format!("/v1/forecast?latitude={lat:.3}&longitude={lon:.3}&current=temperature_2m,weather_code,is_day,precipitation,wind_speed_10m,wind_direction_10m&hourly=weather_code,precipitation_probability,precipitation&forecast_hours=13&daily=temperature_2m_max,temperature_2m_min,sunset&timezone=auto&forecast_days=1"),
    )?;
    let c = &f["current"];
    Ok(Weather {
        place,
        temp: c["temperature_2m"].as_f64().ok_or("no reading")?,
        code: c["weather_code"].as_u64().unwrap_or(0) as u32,
        dusk: dusk_light(c["time"].as_str(), f["daily"]["sunset"][0].as_str()),
        day: c["is_day"].as_u64().unwrap_or(1) == 1,
        hi: f["daily"]["temperature_2m_max"][0].as_f64().unwrap_or(f64::NAN),
        lo: f["daily"]["temperature_2m_min"][0].as_f64().unwrap_or(f64::NAN),
        precip: c["precipitation"].as_f64().unwrap_or(0.0),
        wind_x: crosswind(c["wind_speed_10m"].as_f64(), c["wind_direction_10m"].as_f64()),
        rain_at: next_rain(&f),
    })
}

// Both timestamps use the forecast city's timezone, including when travelling.
fn dusk_light(now: Option<&str>, sunset: Option<&str>) -> f32 {
    fn minute(t: &str) -> Option<i32> {
        let hour = t.get(11..13)?.parse::<i32>().ok()?;
        let min = t.get(14..16)?.parse::<i32>().ok()?;
        ((0..24).contains(&hour) && (0..60).contains(&min)).then_some(hour * 60 + min)
    }
    let (Some(a), Some(b)) = (now, sunset) else { return 0. };
    if a.get(..10) != b.get(..10) {
        return 0.;
    }
    let (Some(a), Some(b)) = (minute(a), minute(b)) else { return 0. };
    let t = (1. - (a - b).abs() as f32 / 65.).max(0.);
    t * t * (3. - 2. * t)
}

#[test]
fn dusk_uses_the_forecast_day() {
    let t = Some("2026-12-19T17:05");
    assert_eq!(dusk_light(t, t), 1.);
    assert_eq!(dusk_light(t, None), 0.);
    assert_eq!(dusk_light(Some("2026-12-18T17:05"), t), 0.);
    assert_eq!(dusk_light(Some("2026-12-19T13:05"), t), 0.);
    assert!(dusk_light(Some("2026-12-19T17:30"), t) > 0.5);
}

fn crosswind(speed: Option<f64>, from: Option<f64>) -> f32 {
    match (speed, from) {
        (Some(kmh), Some(angle)) => (-kmh * angle.to_radians().sin() / 35.).clamp(-1., 1.) as f32,
        _ => 0.,
    }
}

#[test]
fn wind_from_the_west_moves_right() {
    assert_eq!(crosswind(Some(90.), Some(270.)), 1.);
    assert_eq!(crosswind(Some(35.), Some(90.)), -1.);
    assert_eq!(crosswind(None, None), 0.);
}

/// The last reading for a city (None while the first one is on its way), and a number that changes with any
/// reading. Asks again after 30 minutes, or 5 after a failure.
pub(crate) fn weather(city: &str) -> (Option<Result<Weather, String>>, u64) {
    let city = city.trim();
    let lang = if crate::i18n::lang() == crate::i18n::Lang::ZhCn { "zh" } else { "en" };
    let gen = WEATHER_GEN.load(Ordering::Relaxed);
    if city.is_empty() {
        return (None, gen);
    }
    let key = format!("{lang}:{}", city.to_lowercase());
    let (current, request) = WEATHER.lookup(key, !PAUSED.load(Ordering::Acquire), Instant::now());
    if let Some(request) = request {
        let city = city.to_string();
        let started = std::thread::Builder::new().name("widget-weather".into()).spawn(move || {
            request.publish(fetch_weather(&city, lang));
            WEATHER_GEN.fetch_add(1, Ordering::Relaxed);
            notify();
        });
        if let Err(error) = started {
            crate::platform::report_error("start widget weather", error.kind());
        }
    }
    (current, gen)
}

/// (label, kind of picture) for a WMO code. Pictures: 0 sun, 1 sun behind a cloud, 2 cloud, 3 fog, 4 rain,
/// 5 snow, 6 thunder.
pub(crate) fn describe(code: u32) -> (&'static str, u8) {
    match code {
        0 => ("Clear", 0),
        1 => ("Mostly Clear", 1),
        2 => ("Partly Cloudy", 1),
        3 => ("Cloudy", 2),
        45 | 48 => ("Fog", 3),
        51 => ("Light Drizzle", 4),
        53 | 55 => ("Drizzle", 4),
        56 | 57 => ("Freezing Drizzle", 4),
        61 => ("Light Rain", 4),
        63 => ("Rain", 4),
        65 => ("Heavy Rain", 4),
        66 | 67 => ("Freezing Rain", 4),
        71..=77 => ("Snow", 5),
        80 => ("Light Showers", 4),
        81 => ("Showers", 4),
        82 => ("Heavy Showers", 4),
        85 | 86 => ("Snow Showers", 5),
        95..=99 => ("Thunderstorm", 6),
        _ => ("Cloudy", 2),
    }
}
