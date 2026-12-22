use crate::util::{local, mktime};
use serde::{Deserialize, Serialize};

/// When a session ends. JSON shape is shared with the Swift app.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct UntilSpec {
    pub kind: String, // forever | at | quiet | signal | pid | app | file
    #[serde(with = "crate::util::iso_opt", skip_serializing_if = "Option::is_none")]
    pub date: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minutes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>, // signal name, app name or file path
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<i32>,
}
impl Default for UntilSpec {
    fn default() -> Self { UntilSpec { kind: "forever".into(), date: None, minutes: None, name: None, pid: None } }
}
impl UntilSpec {
    pub fn of(kind: &str) -> Self { UntilSpec { kind: kind.into(), ..Default::default() } }
}

/// The longest `caffai on` will take: a typo like 99999d shouldn't mean "forever" (and shouldn't overflow a date).
pub const MAX_DURATION: i64 = 30 * 86400;

/// "90m", "1h30", "2d", "1m30", "1.5h", "45s", "90". A bare number is minutes, or seconds right after minutes.
pub fn parse_seconds(raw: &str) -> Option<i64> {
    let s: Vec<char> = raw.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if s.is_empty() { return None }
    let (mut total, mut i, mut last) = (0f64, 0, None::<char>);
    while i < s.len() {
        let mut j = i;
        while j < s.len() && (s[j].is_ascii_digit() || s[j] == '.') { j += 1 }
        if j == i { return None }
        let n: f64 = s[i..j].iter().collect::<String>().parse().ok()?;
        let mut k = j;
        while k < s.len() && s[k].is_alphabetic() { k += 1 }
        let unit = (k > j).then(|| s[j]);
        total += match unit {
            Some('d') => n * 86400.0,
            Some('h') => n * 3600.0,
            Some('m') => n * 60.0,
            Some('s') => n,
            None if last == Some('m') => n,
            None => n * 60.0,
            _ => return None,
        };
        last = unit;
        i = k;
    }
    Some(total.round() as i64)
}

/// "18:30", "6pm", "6:30am" → the next time the local clock shows it. The bool says it rolled to tomorrow.
pub fn parse_clock(raw: &str, now: i64) -> Option<(i64, bool)> { parse_clock_for(raw, now, false) }

/// Like parse_clock; `tomorrow` forces the next day even if the time hasn't passed yet today.
pub fn parse_clock_for(raw: &str, now: i64, tomorrow: bool) -> Option<(i64, bool)> {
    let s: String = raw.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let (body, ap) = match (s.strip_suffix("am"), s.strip_suffix("pm")) {
        (Some(b), _) => (b, Some(false)),
        (_, Some(b)) => (b, Some(true)),
        _ => (s.as_str(), None),
    };
    let (hs, ms) = match body.split_once(':') { Some((h, m)) => (h, Some(m)), None => (body, None) };
    let digits = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
    if !digits(hs) || hs.len() > 2 { return None }
    let mi: i32 = match ms { Some(m) if digits(m) && m.len() == 2 => m.parse().ok()?, Some(_) => return None, None => 0 };
    let mut h: i32 = hs.parse().ok()?;
    match ap {
        Some(pm) => {
            if !(1..=12).contains(&h) { return None }
            h = h % 12 + if pm { 12 } else { 0 };
        }
        None if h > 23 => return None,
        None => {}
    }
    if mi >= 60 { return None }
    let at = |extra_day: i32| {
        let mut tm = local(now);
        tm.tm_hour = h;
        tm.tm_min = mi;
        tm.tm_sec = 0;
        tm.tm_mday += extra_day;
        mktime(&mut tm)
    };
    if tomorrow { return Some((at(1), false)) }
    let d = at(0);
    if d > now { Some((d, false)) } else { Some((at(1), true)) } // already passed today: tomorrow
}

/// Everything `caffai on <...>` and a profile's `until` accept. The bool says a clock time rolled to tomorrow.
pub fn parse_duration(raw: &str, now: i64) -> Option<(UntilSpec, bool)> {
    let t = raw.trim().to_lowercase();
    if ["", "forever", "inf", "∞", "indefinitely"].contains(&t.as_str()) { return Some((UntilSpec::default(), false)) }
    if let Some(rest) = t.strip_prefix("quiet") {
        let mins = if rest.trim().is_empty() { 10 } else { (parse_seconds(rest)? / 60).max(1) };
        return Some((UntilSpec { minutes: Some(mins), ..UntilSpec::of("quiet") }, false));
    }
    if let Some(n) = t.strip_prefix("signal ") {
        let n = n.trim();
        return (!n.is_empty()).then(|| (UntilSpec { name: Some(n.into()), ..UntilSpec::of("signal") }, false));
    }
    let clock = ["until ", "till ", "at "].iter().find_map(|p| t.strip_prefix(p).map(str::to_string))
        .or_else(|| (t.contains(':') || t.ends_with("am") || t.ends_with("pm")).then(|| t.clone()));
    if let Some(c) = clock {
        let (c, tomorrow) = match c.strip_prefix("tomorrow") { Some(rest) => (rest.trim().to_string(), true), None => (c, false) };
        let (d, rolled) = parse_clock_for(&c, now, tomorrow)?;
        return Some((UntilSpec { date: Some(d), ..UntilSpec::of("at") }, rolled));
    }
    let s = parse_seconds(&t).filter(|s| (1..=MAX_DURATION).contains(s))?;
    Some((UntilSpec { date: Some(now + s), ..UntilSpec::of("at") }, false))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    extern "C" { fn tzset(); }
    /// Fixed local time zone for clock tests (every test sets the same value, so parallel runs agree).
    pub fn utc() { std::env::set_var("TZ", "UTC"); unsafe { tzset() } }
    const NINE: i64 = 1_798_189_200; // 2026-12-25 09:00 UTC
    const NINETEEN: i64 = NINE + 10 * 3600;

    #[test]
    fn seconds() {
        for (s, want) in [("90m", 5400), ("1h30", 5400), ("1.5h", 5400), ("45s", 45), ("90", 5400), ("1m30", 90)] {
            assert_eq!(parse_seconds(s), Some(want), "{s}");
        }
        assert_eq!(parse_seconds("soon"), None);
    }

    #[test]
    fn durations() {
        utc();
        assert_eq!(parse_duration("90m", NINE).unwrap().0.date, Some(NINE + 5400));
        let (six, rolled) = parse_duration("until 6pm", NINE).unwrap();
        assert_eq!((six.date, rolled), (Some(NINE + 9 * 3600), false), "6pm today");
        let (past, rolled) = parse_duration("until 6pm", NINETEEN).unwrap();
        assert_eq!((past.date, rolled), (Some(NINE + 33 * 3600), true), "6pm rolls to tomorrow");
        assert_eq!(parse_duration("17:30", NINE).unwrap().0.kind, "at");
        assert_eq!(parse_duration("1d", NINE).unwrap().0.date, Some(NINE + 86400));
        assert_eq!(parse_duration("1d12h", NINE).unwrap().0.date, Some(NINE + 86400 + 12 * 3600));
        assert!(parse_duration("31d", NINE).is_none() && parse_duration("99999999999d", NINE).is_none(), "more than 30 days is refused");
        assert_eq!(parse_duration("until 10am", NINE).unwrap().0.date, Some(NINE + 3600), "today");
        let (tm, rolled) = parse_duration("until tomorrow 10am", NINE).unwrap();
        assert_eq!((tm.date, rolled), (Some(NINE + 25 * 3600), false), "tomorrow 10am is a day later even though 10am hasn't passed");
        assert_eq!(parse_duration("tomorrow 9:30", NINE).unwrap().0.date, Some(NINE + 24 * 3600 + 1800));
        assert!(parse_duration("until tomorrow", NINE).is_none() && parse_duration("tomorrow", NINE).is_none());
        assert!(parse_duration("till 25:00", NINE).is_none());
        assert_eq!(parse_duration("quiet 10m", NINE).unwrap().0.minutes, Some(10));
        assert_eq!(parse_duration("quiet", NINE).unwrap().0.minutes, Some(10));
        assert_eq!(parse_duration("signal agent", NINE).unwrap().0.name.as_deref(), Some("agent"));
        assert_eq!(parse_duration("forever", NINE).unwrap().0.kind, "forever");
        assert!(parse_duration("bogus", NINE).is_none());
    }
}
