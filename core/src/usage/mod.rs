//! How much of each coding agent's allowance is left, and when a closed-lid session should give up on it.
pub mod providers;
mod run;
#[cfg(test)]
mod tests;

use crate::util::{home, now, strftime, support, Config};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Window {
    pub label: String, // "5h" | "week" | "month"
    pub left: f64,     // percent
    pub resets_at: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub windows: Vec<Window>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub checked_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Snapshot {
    pub fetched_at: i64,
    pub swept_at: i64, // when every agent was last asked, which is how new logins are found
    pub agents: Vec<Agent>,
}

/// The last reading, so the menu has numbers at once. Holds percentages and reset times only.
pub fn cache_path() -> PathBuf { support().join("usage.json") }

/// What an agent is called, for messages about one we may not have read yet.
pub fn name(id: &str) -> String {
    let built = providers::ALL.iter().find(|p| p.0 == id).map(|p| p.1.to_string());
    built.or_else(|| custom().0.remove(id).and_then(|c| c.name)).unwrap_or_else(|| id.into())
}

/// Every id `caffai usage --pick` accepts.
pub fn ids() -> Vec<String> {
    let own = custom().0.into_iter().filter(|(_, c)| !c.command.is_empty()).map(|(id, _)| id);
    providers::ALL.iter().map(|p| p.0.to_string()).chain(own).collect()
}

fn out_of(a: &Agent, t: i64) -> Option<String> {
    if a.error.is_some() { return None }
    // the latest reset is the one it really waits for
    let w = a.windows.iter().filter(|w| w.left <= 0.0 && w.resets_at.is_none_or(|r| r > t)).max_by_key(|w| w.resets_at)?;
    let back = w.resets_at.map(|r| format!(", back at {}", strftime(r, if r - t < 86400 { "%H:%M" } else { "%a %H:%M" }))).unwrap_or_default();
    Some(format!("{} is out of its {} limit{back}", a.name, w.label))
}

/// Why a closed-lid session has nothing left to wait for, or None.
/// With agents picked: all of them are out. Otherwise: any one that `used` says worked in this session.
pub fn exhausted(agents: &[Agent], picked: &[String], used: &dyn Fn(&str) -> bool, t: i64) -> Option<String> {
    if picked.is_empty() { return agents.iter().filter(|a| used(&a.id)).find_map(|a| out_of(a, t)) }
    let why: Option<Vec<String>> = picked.iter().map(|id| out_of(agents.iter().find(|a| &a.id == id)?, t)).collect();
    why.map(|w| w.join("; "))
}

/// Whether an agent's reading is old enough to ask again, given when it last wrote to its log.
pub fn due(a: &Agent, last_active: i64, t: i64) -> bool {
    let age = t - a.checked_at;
    if a.windows.iter().any(|w| w.resets_at.is_some_and(|r| r > a.checked_at && r <= t)) { return true }
    if a.error.is_some() { return age >= 300 }
    if t - last_active < 300 { return age >= if a.windows.iter().any(|w| w.left <= 15.0) { 60 } else { 180 } } // working
    if last_active > a.checked_at { return age >= 60 } // stopped since we looked
    age >= 900
}

// MARK: your own agents, from ~/.config/caffai/agents.toml

#[derive(Deserialize, Default)]
#[serde(default)]
struct Custom {
    name: Option<String>,
    command: Vec<String>,  // optional (without it the entry only counts as activity); prints {"windows":[{"label":"5h","left":40,"resetsAt":"2027-01-01T00:00:00Z"}]}
    activity: Vec<String>, // files or folders the agent writes while it works
}

fn custom() -> (BTreeMap<String, Custom>, Option<String>) {
    let path = crate::util::config_toml_path().with_file_name("agents.toml");
    let Ok(text) = std::fs::read_to_string(path) else { return Default::default() };
    match toml::from_str(&text) { Ok(m) => (m, None), Err(e) => (Default::default(), Some(format!("agents.toml: {e}"))) }
}

pub(crate) fn expand(p: &str) -> PathBuf { p.strip_prefix("~/").map(|rest| home().join(rest)).unwrap_or_else(|| p.into()) }

pub fn parse_custom(text: &str) -> Result<Vec<Window>, String> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).map_err(|_| "the command didn't print JSON")?;
    let out: Vec<Window> = v["windows"].as_array().into_iter().flatten().filter_map(|w| Some(Window {
        label: w["label"].as_str()?.to_string(),
        left: w["left"].as_f64()?.clamp(0.0, 100.0),
        resets_at: providers::time(&w["resetsAt"]),
    })).collect();
    if out.is_empty() { Err("the command printed no windows".into()) } else { Ok(out) }
}

fn run_custom(c: &Custom) -> Result<Vec<Window>, String> {
    let exe = c.command.first().and_then(|n| run::find(n)).ok_or("command not found")?;
    let args: Vec<&str> = c.command[1..].iter().map(String::as_str).collect();
    parse_custom(&run::run(&exe, &args, "", None)?)
}

// MARK: reading

/// Asks every agent at the same time. Takes a few seconds, so call it off the engine's thread.
pub fn snapshot() -> Snapshot { read(true) }

/// The background check: asks only the agents that are due and keeps the last reading of the rest.
pub fn refresh() -> Snapshot { read(false) }

fn cached() -> Snapshot { std::fs::read(cache_path()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default() }

/// One check at a time across the app, the engine and the CLI.
fn lock(wait: bool) -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::create(support().join("usage.lock")).ok()?;
    let how = libc::LOCK_EX | if wait { 0 } else { libc::LOCK_NB };
    (unsafe { libc::flock(f.as_raw_fd(), how) } == 0).then_some(f)
}

fn agent(id: &str, name: String, read: Result<(Vec<Window>, Option<String>), String>) -> Agent {
    let (windows, note, error) = match read { Ok((w, n)) => (w, n, None), Err(e) => (vec![], None, Some(e)) };
    Agent { id: id.into(), name, windows, note, error, checked_at: now() }
}

/// CAFFAI_FAKE_USAGE (JSON, or @file) replaces the agents in tests.
fn read(all: bool) -> Snapshot {
    if let Ok(v) = std::env::var("CAFFAI_FAKE_USAGE") {
        let text = match v.strip_prefix('@') { Some(p) => std::fs::read_to_string(p).unwrap_or_default(), None => v.clone() };
        let mut s: Snapshot = serde_json::from_str(&text).unwrap_or_default();
        (s.fetched_at, s.swept_at) = (now(), now());
        for a in &mut s.agents { a.checked_at = now() }
        save(&s);
        return s;
    }
    let held = lock(all);
    let old = cached();
    if !all && held.is_none() { return old } // someone else is asking right now
    let t = now();
    let sweep = all || t - old.swept_at >= 900;
    let had = |id: &str| old.agents.iter().find(|a| a.id == id);
    let active = if sweep { Default::default() } else { activity() };
    let picked = Config::load().agents;
    let wanted = |id: &str| sweep || had(id).is_some_and(|a| due(a, active.get(id).copied().unwrap_or(0), t) || (picked.contains(&a.id) && t - a.checked_at >= 300));
    if !sweep && !old.agents.iter().any(|a| wanted(&a.id)) { return old }
    let (mut mine, bad) = custom();
    mine.retain(|_, c| !c.command.is_empty());
    let mut agents: Vec<Agent> = std::thread::scope(|scope| {
        let built: Vec<_> = providers::ALL.iter().map(|(id, name, ask)| {
            let kept = (!wanted(id)).then(|| had(id).cloned());
            scope.spawn(move || kept.unwrap_or_else(|| ask().map(|r| agent(id, name.to_string(), r))))
        }).collect();
        let own: Vec<_> = mine.iter().map(|(id, c)| {
            let kept = (!wanted(id)).then(|| had(id).cloned());
            scope.spawn(move || kept.unwrap_or_else(|| Some(agent(id, c.name.clone().unwrap_or_else(|| id.clone()), run_custom(c).map(|w| (w, None))))))
        }).collect();
        built.into_iter().chain(own).filter_map(|h| h.join().ok().flatten()).collect()
    });
    match bad {
        Some(e) => agents.push(agent("custom", "Your agents".into(), Err(e))),
        None if !sweep => agents.extend(had("custom").cloned()),
        None => {}
    }
    let s = Snapshot { fetched_at: t, swept_at: if sweep { t } else { old.swept_at }, agents };
    save(&s);
    s
}

fn save(s: &Snapshot) {
    let tmp = cache_path().with_extension(format!("tmp{}", std::process::id()));
    if let Ok(json) = serde_json::to_vec(s) {
        if std::fs::write(&tmp, json).is_ok() { let _ = std::fs::rename(&tmp, cache_path()); }
    }
}

// MARK: is anyone still working?

/// Seconds without a write before an agent counts as stopped. CAFFAI_QUIET_SECS shortens it for tests.
pub fn quiet_secs() -> i64 { std::env::var("CAFFAI_QUIET_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(600) }

/// The file written last under `p`, with when.
pub(crate) fn newest(p: &Path, depth: u8) -> Option<(i64, PathBuf)> {
    let m = std::fs::symlink_metadata(p).ok()?;
    if m.is_dir() {
        if depth == 0 { return None }
        return std::fs::read_dir(p).ok()?.flatten().filter_map(|e| newest(&e.path(), depth - 1)).max_by_key(|x| x.0);
    }
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some((t, p.to_path_buf()))
}

/// When each agent last wrote to its session log. Includes agents with no readable limits, so their work counts too.
/// Always-on assistants are left out: their idle writes would mean never quiet. agents.toml can add them.
pub fn activity() -> BTreeMap<String, i64> {
    let h = home();
    let env = |var: &str, default: &str| std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| h.join(default));
    let data = env("XDG_DATA_HOME", ".local/share");
    let open = std::env::var_os("OPENCODE_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| data.join("opencode"));
    // VS Code extensions, macOS and Linux
    let code = |ext: &str| [h.join("Library/Application Support"), h.join(".config")].map(|d| d.join("Code/User/globalStorage").join(ext));
    let at = |p: &str| h.join(p);
    let mut paths: Vec<(&str, Vec<PathBuf>)> = vec![
        ("claude", vec![env("CLAUDE_CONFIG_DIR", ".claude").join("projects"), at(".config/claude/projects")]),
        ("codex", vec![env("CODEX_HOME", ".codex").join("sessions")]),
        ("antigravity", ["antigravity-cli", "antigravity", "antigravity-ide"].map(|d| at(".gemini").join(d).join("conversations")).to_vec()),
        ("opencode", vec![open.join("opencode.db"), open.join("opencode.db-wal")]),
        ("grok", vec![env("GROK_HOME", ".grok").join("sessions")]),
        ("kimi", vec![env("KIMI_CODE_HOME", ".kimi-code").join("sessions"), at(".kimi/sessions")]),
        ("gemini", vec![at(".gemini/tmp")]),
        ("qwen", vec![at(".qwen/projects")]),
        ("copilot", vec![at(".copilot/session-state")]),
        ("goose", vec![data.join("goose/sessions")]),
        ("amp", vec![data.join("amp/threads")]),
        ("droid", vec![at(".factory/sessions")]),
        ("zed", vec![data.join("zed/threads"), at("Library/Application Support/Zed/threads")]),
        ("commandcode", vec![at(".commandcode/projects")]),
        ("pi", vec![at(".pi/agent/sessions"), at(".omp/agent/sessions")]),
    ];
    let mut cline = vec![at(".cline/data/sessions")];
    cline.extend(code("saoudrizwan.claude-dev/tasks"));
    let mut kilo = vec![data.join("kilo/kilo.db"), data.join("kilo/kilo.db-wal")];
    kilo.extend(code("kilocode.kilo-code/tasks"));
    paths.extend([("cline", cline), ("kilo", kilo)]);
    let mine = custom().0;
    paths.extend(mine.iter().map(|(id, c)| (id.as_str(), c.activity.iter().map(|p| expand(p)).collect())));
    let mut last = BTreeMap::new();
    for (id, list) in paths {
        let t = list.iter().filter_map(|p| newest(p, 8)).map(|x| x.0).max().unwrap_or(0);
        let e = last.entry(id.to_string()).or_insert(0);
        *e = t.max(*e);
    }
    last
}
