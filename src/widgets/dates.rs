//! 公历日期、星期、月份天数及倒数日目标计算。

pub(super) const DAYS: [&str; 7] = ["SUNDAY", "MONDAY", "TUESDAY", "WEDNESDAY", "THURSDAY", "FRIDAY", "SATURDAY"];
pub(super) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Days since 1970-01-01 (Howard Hinnant's days_from_civil).
pub fn civil(y: i32, m: i32, d: i32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub(super) fn weekday(y: i32, m: i32, d: i32) -> usize {
    (civil(y, m, d) + 4).rem_euclid(7) as usize // 1970-01-01 was a Thursday
}

pub(super) fn days_in(y: i32, m: i32) -> i32 {
    (civil(if m == 12 { y + 1 } else { y }, if m == 12 { 1 } else { m + 1 }, 1) - civil(y, m, 1)) as i32
}

/// A countdown's target from its date setting: "YYYY-MM-DD" once, "MM-DD" every year (the next one), and
/// Christmas when empty. Returns (y, m, d) or None if it doesn't parse.
pub fn countdown_target(date: &str, today: (i32, i32, i32)) -> Option<(i32, i32, i32)> {
    let date = date.trim();
    let p: Vec<i32> = if date.is_empty() {
        Vec::new()
    } else {
        match date.split(['-', '/', '.']).map(|x| x.trim().parse()).collect::<Result<_, _>>() {
            Ok(p) => p,
            Err(_) => return None,
        }
    };
    let (y, m, d) = match p.as_slice() {
        [] => (None, 12, 25),
        [m, d] => (None, *m, *d),
        [y, m, d] if *y > 31 => (Some(*y), *m, *d),
        [d, m, y] if *y > 31 => (Some(*y), *m, *d),
        _ => return None,
    };
    if !(1..=12).contains(&m) || d < 1 || d > days_in(y.unwrap_or(2000), m) {
        return None;
    }
    Some(match y {
        Some(y) => (y, m, d),
        None if civil(today.0, m, d) >= civil(today.0, today.1, today.2) => (today.0, m, d),
        None => (today.0 + 1, m, d),
    })
}
