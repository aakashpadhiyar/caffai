//! One function per agent. Each prefers the agent's own command; where there is none it asks the vendor's usage
//! address with the key that agent already stores. None means "not logged in, or no limits": the agent isn't listed.
use super::{newest, run, Window};
use crate::util::{home, local, mktime, now, parse_iso, support, Res};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

/// (windows, note), or why they couldn't be read.
pub type Reading = Option<Res<(Vec<Window>, Option<String>)>>;
type Provider = fn() -> Reading;

/// In the order they are listed.
pub const ALL: [(&str, &str, Provider); 6] = [
    ("claude", "Claude Code", claude), ("codex", "Codex", codex), ("antigravity", "Antigravity", antigravity),
    ("grok", "Grok", grok), ("kimi", "Kimi", kimi), ("opencode", "OpenCode Go", opencode),
];

fn plain(r: Res<Vec<Window>>) -> Reading { Some(r.map(|w| (w, None))) }

fn window(label: &str, used: f64, resets_at: Option<i64>) -> Window {
    Window { label: label.into(), left: (100.0 - used).clamp(0.0, 100.0), resets_at }
}

/// A time given as ISO text, or seconds or milliseconds since 1970.
pub fn time(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => parse_iso(s),
        Value::Number(n) => n.as_f64().map(|n| if n > 1e11 { (n / 1000.0) as i64 } else { n as i64 }),
        _ => None,
    }
}

/// Kimi sends counts as text.
fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str()?.parse().ok()) }

fn json(text: &str) -> Res<Value> {
    // some CLIs print a notice before the JSON
    let from = text.find('{').ok_or("unrecognised reply")?;
    serde_json::Deserializer::from_str(&text[from..]).into_iter::<Value>().next().and_then(|v| v.ok()).ok_or_else(|| "unrecognised reply".into())
}

fn file_json(p: PathBuf) -> Option<Value> { serde_json::from_slice(&std::fs::read(p).ok()?).ok() }
fn env_dir(var: &str, default: &str) -> PathBuf { std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| home().join(default)) }
fn env_key(var: &str) -> Option<String> { std::env::var(var).ok().filter(|k| !k.is_empty()) }

// MARK: Claude Code — `claude -p /usage`, so caffai never touches the login token. It calls no model.

fn claude() -> Reading {
    if let Some(w) = feed() { return plain(Ok(w)) } // Claude just told us itself: start nothing
    let exe = run::find("claude")?;
    let auth = match run::run(&exe, &["auth", "status"], "", None) { Ok(t) => json(&t).ok()?, Err(e) => return plain(Err(e)) };
    if auth["loggedIn"] != true || auth["authMethod"] != "claude.ai" { return None }
    // no settings (so no hooks or plugins), no MCP servers, no session file: the check must not look like agent activity
    let args = ["-p", "/usage", "--setting-sources", "", "--strict-mcp-config", "--no-session-persistence"];
    plain(run::run(&exe, &args, "", None).and_then(|t| {
        let w = parse_claude(&t, now());
        if w.is_empty() { Err("couldn't read `claude -p /usage`; update Claude Code?".into()) } else { Ok(w) }
    }))
}

// The status line is Claude Code's documented way to hand out its live limits (`caffai statusline`).

/// A figure this recent stands in for asking.
const FRESH: i64 = 180;

fn feed_path() -> PathBuf { support().join("claude-limits.json") }

pub fn parse_statusline(text: &str) -> Vec<Window> {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return vec![] };
    [("five_hour", "5h"), ("seven_day", "week")].iter().filter_map(|(k, label)| {
        let w = &v["rate_limits"][*k];
        Some(window(label, w["used_percentage"].as_f64()?, time(&w["resets_at"])))
    }).collect()
}

/// Several Claude sessions report, and an idle one repeats old figures. Within a window usage only goes up.
pub fn merge(old: &[Window], new: Vec<Window>) -> Vec<Window> {
    new.into_iter().map(|n| match old.iter().find(|o| o.label == n.label) {
        Some(o) if o.resets_at > n.resets_at || (o.resets_at == n.resets_at && o.left < n.left) => o.clone(),
        _ => n,
    }).collect()
}

fn stored() -> (i64, Vec<Window>) {
    let v = file_json(feed_path()).unwrap_or_default();
    (v["at"].as_i64().unwrap_or(0), serde_json::from_value(v["windows"].clone()).unwrap_or_default())
}

/// Saves what a status line call reports, and returns it for the status line to show.
pub fn record_statusline(text: &str) -> Option<Vec<Window>> {
    let new = parse_statusline(text);
    if new.is_empty() { return None }
    let w = merge(&stored().1, new);
    let _ = std::fs::write(feed_path(), serde_json::json!({ "at": now(), "windows": w }).to_string());
    Some(w)
}

fn feed() -> Option<Vec<Window>> {
    let (at, w) = stored();
    let t = now();
    (t - at < FRESH && w.len() == 2 && w.iter().all(|w| w.resets_at.is_none_or(|r| r > t))).then_some(w)
}

/// "Dec 28 at 4:10pm (…)", "Jan 1, 2027 at 12:30am" or "4pm", in local time.
fn reset_time(text: &str, now: i64) -> Option<i64> {
    let text = text.split('(').next()?.replace(',', " ");
    let words: Vec<&str> = text.split_whitespace().filter(|w| *w != "at").collect();
    let clock = words.last()?;
    let (hm, pm) = clock.strip_suffix("pm").map(|c| (c, 12)).or_else(|| clock.strip_suffix("am").map(|c| (c, 0)))?;
    let (h, m) = hm.split_once(':').unwrap_or((hm, "0"));
    let mut tm = local(now);
    tm.tm_hour = h.parse::<i32>().ok()? % 12 + pm;
    tm.tm_min = m.parse().ok()?;
    tm.tm_sec = 0;
    if words.len() == 1 {
        let t = mktime(&mut tm);
        return Some(if t < now { t + 86400 } else { t });
    }
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    tm.tm_mon = MONTHS.iter().position(|x| *x == words[0])? as i32;
    tm.tm_mday = words.get(1)?.parse().ok()?;
    if words.len() > 3 { tm.tm_year = words[2].parse::<i32>().ok()? - 1900 }
    let t = mktime(&mut tm);
    if words.len() > 3 || t > now - 86400 { return Some(t) }
    tm.tm_year += 1; // "Jan 1" read in late December
    Some(mktime(&mut tm))
}

pub fn parse_claude(text: &str, now: i64) -> Vec<Window> {
    let line = |label: &str, start: &str| {
        let l = text.lines().find(|l| l.trim_start().starts_with(start))?;
        let used = l.split_once(':')?.1.split('%').next()?.trim().parse::<f64>().ok()?;
        Some(window(label, used, l.split_once("resets ").and_then(|x| reset_time(x.1, now))))
    };
    let week = line("week", "Current week (all models)").or_else(|| line("week", "Current week:"));
    [line("5h", "Current session"), week].into_iter().flatten().collect()
}

// MARK: Codex — its own app-server answers account/rateLimits/read

fn codex() -> Reading {
    let auth = file_json(env_dir("CODEX_HOME", ".codex").join("auth.json"))?;
    if !auth["tokens"].is_object() { return None } // an API key has no plan limits
    if let Some(w) = codex_log() { return plain(Ok(w)) } // Codex is working and has just written its limits
    let exe = run::find("codex")?;
    let ask = concat!(
        r#"{"id":0,"method":"initialize","params":{"clientInfo":{"name":"caffai","title":"caffai","version":"0"}}}"#, "\n",
        r#"{"method":"initialized"}"#, "\n",
        r#"{"id":1,"method":"account/rateLimits/read"}"#, "\n");
    plain(run::run(&exe, &["app-server"], ask, Some("\"id\":1")).and_then(|t| parse_codex(t.lines().find(|l| l.contains("\"id\":1")).unwrap_or(""))))
}

fn codex_label(minutes: i64) -> &'static str { match minutes { ..=360 => "5h", 361..=10080 => "week", _ => "month" } }

/// The end of the session log written last.
fn codex_log() -> Option<Vec<Window>> {
    let (_, path) = newest(&env_dir("CODEX_HOME", ".codex").join("sessions"), 8)?;
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024))).ok()?;
    let mut tail = Vec::new();
    f.read_to_end(&mut tail).ok()?;
    parse_codex_log(&String::from_utf8_lossy(&tail), now())
}

pub fn parse_codex_log(text: &str, now: i64) -> Option<Vec<Window>> {
    // newest first; a line cut off at either end just doesn't parse
    let v = text.lines().rev().filter(|l| l.contains("\"rate_limits\"")).filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| {
        let r = &v["payload"]["rate_limits"];
        r["primary"].is_object() && r["limit_id"].as_str().is_none_or(|id| id == "codex")
    })?;
    if now - time(&v["timestamp"])? > FRESH { return None }
    let out: Vec<Window> = ["primary", "secondary"].iter().filter_map(|k| {
        let w = &v["payload"]["rate_limits"][*k];
        Some(window(codex_label(w["window_minutes"].as_i64()?), w["used_percent"].as_f64()?, time(&w["resets_at"])))
    }).collect();
    (!out.is_empty() && out.iter().all(|w| w.resets_at.is_none_or(|r| r > now))).then_some(out)
}

pub fn parse_codex(reply: &str) -> Res<Vec<Window>> {
    let v = json(reply)?;
    if let Some(e) = v["error"]["message"].as_str() { return Err(e.chars().take(120).collect()) }
    let out: Vec<Window> = ["primary", "secondary"].iter().filter_map(|k| {
        let w = &v["result"]["rateLimits"][*k];
        Some(window(codex_label(w["windowDurationMins"].as_i64()?), w["usedPercent"].as_f64()?, time(&w["resetsAt"])))
    }).collect();
    if out.is_empty() { Err("Codex reported no limits".into()) } else { Ok(out) }
}

// MARK: Antigravity — `agy usage --json`

fn antigravity() -> Reading {
    if !home().join(".gemini/antigravity-cli/antigravity-oauth-token").exists() { return None }
    let exe = run::find("agy")?;
    Some(run::run(&exe, &["usage", "--json"], "", None).and_then(|t| parse_antigravity(&t)))
}

/// Model groups have separate allowances. The agent can carry on while any has some left, so show the best one.
pub fn parse_antigravity(text: &str) -> Res<(Vec<Window>, Option<String>)> {
    let v = json(text)?;
    if v["status"] != "SUCCESS" { return Err("`agy usage` failed; run agy to log in".into()) }
    let groups: Vec<(Vec<Window>, String)> = v["command"]["data"]["groups"].as_array().into_iter().flatten().filter_map(|g| {
        let mut w: Vec<Window> = g["buckets"].as_array()?.iter().filter_map(|b| {
            let label = if b["window"] == "5h" { "5h" } else { "week" };
            Some(window(label, 100.0 - b["remaining_fraction"].as_f64()? * 100.0, time(&b["reset_time"])))
        }).collect();
        w.sort_by_key(|w| w.label != "5h");
        (!w.is_empty()).then(|| (w, g["name"].as_str().unwrap_or("").to_string()))
    }).collect();
    let many = groups.len() > 1;
    let least = |w: &[Window]| w.iter().map(|w| w.left).fold(100.0, f64::min);
    groups.into_iter().max_by(|a, b| least(&a.0).total_cmp(&least(&b.0))).map(|(w, name)| (w, many.then_some(name)))
        .ok_or_else(|| "`agy usage` reported no limits".into())
}

// MARK: Grok — `grok usage --json`

fn grok() -> Reading {
    if !home().join(".grok/auth.json").exists() { return None }
    let exe = run::find("grok")?;
    plain(run::run(&exe, &["usage", "--json"], "", None).and_then(|t| parse_grok(&t)))
}

pub fn parse_grok(text: &str) -> Res<Vec<Window>> {
    let v = json(text)?;
    let used = v["usedPercent"].as_f64().filter(|_| v["status"] == "ok" && v["partialFailure"].is_null()).ok_or("Grok reported no usage figure")?;
    Ok(vec![window(if v["period"] == "weekly" { "week" } else { "month" }, used, time(&v["resetsAt"]))])
}

// MARK: Kimi — the Code usage address, with an API key or the CLI's current login

fn kimi() -> Reading {
    let file = || file_json(env_dir("KIMI_CODE_HOME", ".kimi-code").join("credentials/kimi-code.json"));
    let key = env_key("KIMI_CODE_API_KEY").or_else(|| file()?["access_token"].as_str().map(str::to_string))?;
    plain(run::get("https://api.kimi.com/coding/v1/usages", &key).and_then(|(code, body)| match code {
        200 => parse_kimi(&body),
        401 => Err("login expired: run kimi to renew it".into()),
        c => Err(format!("Kimi answered {c}")),
    }))
}

pub fn parse_kimi(text: &str) -> Res<Vec<Window>> {
    let v = json(text)?;
    let counts = |label: &str, d: &Value| {
        let limit = num(&d["limit"]).filter(|l| *l > 0.0)?;
        let used = num(&d["used"]).or_else(|| Some(limit - num(&d["remaining"])?))?;
        Some(window(label, used / limit * 100.0, time(&d["resetTime"])))
    };
    let five = v["limits"].as_array().into_iter().flatten().find(|l| l["window"]["duration"] == 300).and_then(|l| counts("5h", &l["detail"]));
    let out: Vec<Window> = [five, counts("week", &v["usage"])].into_iter().flatten().collect();
    if out.is_empty() { Err("unrecognised reply from Kimi".into()) } else { Ok(out) }
}

// MARK: OpenCode Go — its documented usage address

fn opencode() -> Reading {
    let auth = || file_json(env_dir("XDG_DATA_HOME", ".local/share").join("opencode/auth.json"));
    let key = env_key("OPENCODE_API_KEY").or_else(|| {
        let a = auth()?;
        ["opencode-go", "opencode"].iter().find_map(|k| a[*k]["key"].as_str().map(str::to_string))
    })?;
    match run::get("https://opencode.ai/zen/go/v1/usage", &key) {
        // a key with no Go plan has no limits to show: documented as 403, seen as 401
        Ok((401 | 403, _)) => None,
        r => plain(r.and_then(|(code, body)| match code {
            200 => parse_opencode(&body),
            c => Err(format!("OpenCode answered {c}")),
        })),
    }
}

pub fn parse_opencode(text: &str) -> Res<Vec<Window>> {
    let v = json(text)?;
    let out: Vec<Window> = [("rolling", "5h"), ("weekly", "week"), ("monthly", "month")].iter().filter_map(|(k, label)| {
        let m = &v["usage"][*k];
        let used = if m["status"] == "rate-limited" { 100.0 } else { m["percent"].as_f64()? };
        Some(window(label, used, time(&m["resetsAt"])))
    }).collect();
    if out.is_empty() { Err("unrecognised reply from OpenCode".into()) } else { Ok(out) }
}
