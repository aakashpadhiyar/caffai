//! Focus Run. Kept apps run normally; other apps are slowed (macOS: background band, low CPU priority and
//! throttled disk I/O; Linux: cgroup CPU and IO weight 1) or, if asked, paused with SIGSTOP.
//! Measured on macOS 2026-12-21: the background band did not reliably cut a download's share of the link,
//! so no network claim is made; Freeze does stop an app's traffic.
//! Every change is written to a ledger so it can always be undone, even after a crash.
use crate::proto::SessionSpec;
use crate::sys::{self, dimmer, Proc};
use crate::util::{ledger_path, norm};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Entry {
    pub pid: i32,
    pub start: i64,
    pub name: String,
    pub action: String, // slow | freeze
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

pub const PROTECTED: [&str; 8] = ["finder", "dock", "systemuiserver", "loginwindow", "controlcenter", "notificationcenter", "caffai", "caffaiapp"];

pub fn matches(app: &str, key: &str) -> bool {
    let (a, k) = (norm(app), norm(key));
    match k.as_str() {
        "" => false,
        "vscode" | "code" => a.starts_with("visualstudiocode") || a == "code", // the app on macOS, the binary on Linux
        "term" => a.starts_with("terminal"),
        _ => a == k || a.starts_with(&k),
    }
}

/// Kept apps plus every process descended from them (shells, extension hosts, language servers, agents).
pub fn kept(keep: &[String], procs: &[Proc]) -> HashSet<i32> {
    if keep.is_empty() { return HashSet::new() }
    let mut set: HashSet<i32> = procs.iter().filter(|p| p.app.as_ref().is_some_and(|a| keep.iter().any(|k| matches(a, k)))).map(|p| p.pid).collect();
    let mut kids: HashMap<i32, Vec<i32>> = HashMap::new();
    for p in procs { kids.entry(p.ppid).or_default().push(p.pid) }
    let mut q: Vec<i32> = set.iter().copied().collect();
    while let Some(x) = q.pop() {
        for c in kids.get(&x).into_iter().flatten() { if set.insert(*c) { q.push(*c) } }
    }
    set
}

pub fn load_ledger() -> Vec<Entry> {
    std::fs::read(ledger_path()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

/// Undo whatever an earlier run left behind (crash, kill). Returns how many processes were restored.
pub fn restore_orphans() -> usize {
    dimmer::restore(); // brightness left down by a run that died with the lid shut
    let mut f = FocusRun::default();
    f.ledger = load_ledger().into_iter().map(|e| (e.pid, e)).collect();
    let n = f.ledger.len();
    f.restore_all();
    n
}

#[derive(Default)]
pub struct FocusRun {
    pub ledger: HashMap<i32, Entry>,
    thawed: HashSet<String>, // apps the user opened while frozen: not frozen again this session
}

impl FocusRun {
    fn save(&self) {
        if self.ledger.is_empty() { let _ = std::fs::remove_file(ledger_path()); return }
        let v: Vec<&Entry> = self.ledger.values().collect();
        if let Ok(d) = serde_json::to_vec(&v) {
            let tmp = ledger_path().with_extension("tmp");
            if std::fs::write(&tmp, d).is_ok() { let _ = std::fs::rename(tmp, ledger_path()); }
        }
    }

    fn undo(e: &Entry) {
        if sys::proc_start(e.pid) != Some(e.start) { return } // gone, or the pid was reused
        if e.action == "freeze" { sys::freeze(e.pid, false); } else { sys::slow_pid(e.pid, e.unit.as_deref(), false); }
    }

    fn perform(action: &str, p: &Proc) -> bool {
        if action == "freeze" { sys::freeze(p.pid, true) } else { sys::slow(p, true) }
    }

    pub fn restore_all(&mut self) {
        for e in self.ledger.values() { Self::undo(e) }
        self.ledger.clear();
        self.thawed.clear();
        self.save();
    }

    /// Opening a paused app brings it back at once and keeps it running for the rest of the session.
    pub fn thaw_frontmost(&mut self) {
        if !self.ledger.values().any(|e| e.action == "freeze") { return }
        let Some(front) = sys::front_app() else { return };
        let frozen: Vec<i32> = self.ledger.values().filter(|e| e.action == "freeze" && e.name == front).map(|e| e.pid).collect();
        if frozen.is_empty() { return }
        self.thawed.insert(front);
        for pid in frozen {
            if let Some(e) = self.ledger.get_mut(&pid) {
                Self::undo(e);
                sys::slow_pid(pid, e.unit.as_deref(), true);
                e.action = "slow".into();
            }
        }
        self.save();
    }

    pub fn apply(&mut self, s: &SessionSpec, procs: &[Proc]) {
        let kept = kept(&s.keep, procs);
        let media: HashSet<String> = { let m = sys::media_pids(); procs.iter().filter(|p| m.contains(&p.pid)).filter_map(|p| p.app.clone()).collect() };
        let by: HashMap<i32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        let me = std::process::id() as i32;

        // drop entries for processes that are gone; give kept ones back
        let gone: Vec<i32> = self.ledger.iter().filter(|(pid, e)| by.get(pid).is_none_or(|p| p.start != e.start) || kept.contains(pid)).map(|(p, _)| *p).collect();
        for pid in gone {
            if let Some(e) = self.ledger.remove(&pid) { if kept.contains(&pid) { Self::undo(&e) } }
        }
        // with nothing kept, "others" would mean every app, including the one running this: only explicit pauses apply
        let others = if s.keep.is_empty() { "leave" } else { s.others.as_str() };
        if others != "leave" || !s.pause.is_empty() {
            let front = if others == "freeze" || !s.pause.is_empty() { sys::front_app() } else { None };
            for p in procs {
                let Some(app) = &p.app else { continue };
                if kept.contains(&p.pid) || p.pid == me || PROTECTED.contains(&norm(app).as_str()) { continue }
                let safe = media.contains(app) || self.thawed.contains(app) || front.as_deref() == Some(app);
                let want = if s.pause.iter().any(|k| matches(app, k)) || others == "freeze" { if safe { "slow" } else { "freeze" } } else if others == "slow" { "slow" } else { continue };
                if self.ledger.get(&p.pid).is_some_and(|e| e.action == want) { continue }
                if let Some(old) = self.ledger.get(&p.pid) { Self::undo(old) }
                if Self::perform(want, p) {
                    self.ledger.insert(p.pid, Entry { pid: p.pid, start: p.start, name: app.clone(), action: want.into(), unit: p.unit.clone() });
                }
            }
        }
        self.save();
    }

    fn apps(&self, action: &str) -> usize { self.ledger.values().filter(|e| e.action == action).map(|e| &e.name).collect::<HashSet<_>>().len() }
    pub fn slowed_apps(&self) -> usize { self.apps("slow") }
    pub fn paused_apps(&self) -> usize { self.apps("freeze") }
    /// app → its strongest state (freeze beats slow), for the menu's app list.
    pub fn states(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        for e in self.ledger.values() {
            let cur = m.entry(e.name.clone()).or_insert_with(|| e.action.clone());
            if e.action == "freeze" { *cur = "freeze".into() }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(pid: i32, ppid: i32, app: Option<&str>) -> Proc { Proc { pid, ppid, start: 1, path: String::new(), app: app.map(str::to_string), unit: None } }

    #[test]
    fn matching_and_kept_tree() {
        assert!(matches("Visual Studio Code", "vscode") && matches("Visual Studio Code", "code") && matches("code", "code"));
        assert!(matches("Google Chrome", "google") && !matches("Safari", "chrome"));
        let procs = [p(10, 1, Some("Visual Studio Code")), p(11, 10, None), p(12, 11, None), p(20, 1, Some("Safari"))];
        let k = kept(&["vscode".into()], &procs);
        assert!(k.contains(&10) && k.contains(&12) && !k.contains(&20), "kept app and its whole tree: {k:?}");
    }
}
