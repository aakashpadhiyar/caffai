use serde::Deserialize;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const NAME: &str = "Aakash Padhiyar";
pub const WEBSITE: &str = "https://aakashpadhiyar.github.io/";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LID_LABEL: &str = "io.github.aakashpadhiyar.caffai.lid";
/// What to call the computer in messages.
pub const MACHINE: &str = if cfg!(target_os = "macos") { "Mac" } else { "computer" };

pub type Res<T> = Result<T, String>;

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

/// Socket, ledger, config and log. CAFFAI_SUPPORT points tests at their own copy, so they never reach a running app.
pub fn support() -> PathBuf {
    let p = std::env::var_os("CAFFAI_SUPPORT").map(PathBuf::from).unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            home().join("Library/Application Support/caffai")
        } else {
            std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/state")).join("caffai")
        }
    });
    let _ = fs::create_dir_all(&p);
    p
}
pub fn sock_path() -> PathBuf { support().join("ctl.sock") }
pub fn ledger_path() -> PathBuf { support().join("ledger.json") }
pub fn log_path() -> PathBuf { support().join("log.jsonl") }
pub fn config_path() -> PathBuf { support().join("config.json") }
/// Safety limits (signals allow-list, temperature, lid cap). Only the core reads this file; the Swift app never writes it.
pub fn config_toml_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("caffai/config.toml")
}
pub fn profiles_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("caffai/profiles.toml")
}

/// Written by the app's Settings; the core only reads it. Unknown and missing keys are fine.
#[derive(Deserialize)]
#[serde(default)]
pub struct Config {
    pub floor: i64, // end a session on battery below this percent; 0 disables
    pub hot: String,
    /// End a closed-lid session when a coding agent runs out of its allowance and none is working.
    #[serde(rename = "sleepOnLimit")]
    pub sleep_on_limit: bool,
    /// The agents the user says they are working on. Empty: whichever worked in the session.
    pub agents: Vec<String>,
}
impl Default for Config {
    fn default() -> Self { Config { floor: 20, hot: "end".into(), sleep_on_limit: true, agents: vec![] } }
}
impl Config {
    pub fn load() -> Config {
        fs::read(config_path()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
}

/// Changes one setting and keeps the rest, which belong to the app.
pub fn set_config(key: &str, value: serde_json::Value) -> Res<()> {
    let mut all = match fs::read(config_path()) {
        Ok(d) => serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&d).map_err(|e| format!("can't read {}: {e}", config_path().display()))?,
        Err(_) => Default::default(),
    };
    all.insert(key.into(), value);
    fs::write(config_path(), serde_json::Value::Object(all).to_string()).map_err(|e| e.to_string())
}

pub const LOG_LIMIT: u64 = 1_000_000;

pub fn log_event(event: &str, detail: &str) {
    let line = serde_json::json!({ "t": iso(now()), "event": event, "detail": detail }).to_string();
    // keep the history from growing without end: one older file (log.jsonl.1) is kept
    if fs::metadata(log_path()).map(|m| m.len()).unwrap_or(0) > LOG_LIMIT { let _ = fs::rename(log_path(), log_path().with_extension("jsonl.1")); }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log_path()) {
        let _ = writeln!(f, "{line}");
    }
}

pub fn fmt_left(secs: i64) -> String {
    let s = secs.max(0);
    if s >= 3600 { format!("{}h {}m", s / 3600, s % 3600 / 60) } else if s >= 60 { format!("{}m", s / 60) } else { format!("{s}s") }
}

/// Lowercase letters and digits only: "Visual Studio Code" and "visual-studio-code" compare equal.
pub fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

pub fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            cur.push((prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1])));
        }
        prev = cur;
    }
    prev[b.len()]
}

// MARK: time (whole seconds since 1970; local time through libc so both platforms agree with `date`)

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// "2026-12-21T11:39:17Z", the form Swift's .iso8601 coder reads and writes.
pub fn iso(t: i64) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::gmtime_r(&(t as libc::time_t), &mut tm) };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

pub fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' { return None }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i32>().ok();
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = n(0..4)? - 1900;
    tm.tm_mon = n(5..7)? - 1;
    tm.tm_mday = n(8..10)?;
    tm.tm_hour = n(11..13)?;
    tm.tm_min = n(14..16)?;
    tm.tm_sec = n(17..19)?;
    Some(unsafe { libc::timegm(&mut tm) } as i64)
}

pub fn local(t: i64) -> libc::tm {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&(t as libc::time_t), &mut tm) };
    tm
}

pub fn mktime(tm: &mut libc::tm) -> i64 {
    tm.tm_isdst = -1;
    unsafe { libc::mktime(tm) as i64 }
}

pub fn strftime(t: i64, fmt: &str) -> String {
    let tm = local(t);
    let mut buf = [0u8; 64];
    let f = std::ffi::CString::new(fmt).unwrap_or_default();
    let n = unsafe { libc::strftime(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), f.as_ptr(), &tm) };
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// serde for Option<i64> seconds stored as ISO 8601 text.
pub mod iso_opt {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
        match v { Some(t) => s.serialize_str(&super::iso(*t)), None => s.serialize_none() }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        Ok(Option::<String>::deserialize(d)?.and_then(|s| super::parse_iso(&s)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text() {
        assert_eq!(edit_distance("focs", "focus"), 1);
        assert_eq!(norm("Visual Studio Code"), "visualstudiocode");
        assert_eq!(fmt_left(5400), "1h 30m");
    }
    #[test]
    fn iso_round_trip() {
        assert_eq!(iso(1_798_198_757), "2026-12-25T11:39:17Z");
        assert_eq!(parse_iso("2026-12-25T11:39:17Z"), Some(1_798_198_757));
        assert_eq!(parse_iso("nope"), None);
    }
    #[test]
    fn old_config_still_loads() {
        let c: Config = serde_json::from_str(r#"{"betaFocus":true,"floor":35,"draft":{"dur":"1h","keep":["iTerm"]}}"#).unwrap();
        assert_eq!((c.floor, c.hot.as_str()), (35, "end"));
    }
}
