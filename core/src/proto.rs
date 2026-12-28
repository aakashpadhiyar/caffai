//! What travels over the control socket: one JSON line each way. Field names match the Swift app's Codable types.
use crate::duration::UntilSpec;
use crate::util::{fmt_left, local, now, strftime};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct SessionSpec {
    pub until: UntilSpec,
    pub display_awake: bool, // false: the display may sleep
    pub lid: bool,           // keep running with the lid closed
    pub keep: Vec<String>,   // Focus Run: apps that keep working
    pub others: String,      // leave | slow | freeze
    pub pause: Vec<String>,  // apps frozen while Focus Run is on
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floor: Option<i64>, // None: use the config default
    pub hot: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}
impl Default for SessionSpec {
    fn default() -> Self {
        SessionSpec {
            until: UntilSpec::default(), display_awake: false, lid: false, keep: vec![], others: "slow".into(),
            pause: vec![], floor: None, hot: "end".into(), profile: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Req {
    pub cmd: String, // status | start | update | stop | signal | quit
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<SessionSpec>,
    /// For start: a duration like "1h" or "quiet 10m", parsed here so the app needs no parser of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dur: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<i64>,
    /// Which of several senders of one signal this is (an agent's session id): each one's off ends only its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Who is asking ("terminal"); the menu bar app leaves it out. Shown in status and used to word the quit prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}
impl Req {
    pub fn cmd(c: &str) -> Req { Req { cmd: c.into(), ..Default::default() } }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Resp {
    pub ok: bool,
    pub msg: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Status {
    pub on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<SessionSpec>,
    #[serde(with = "crate::util::iso_opt", skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    pub lid_held: bool,
    pub helper: bool,
    pub slowed: usize,
    pub paused: usize,
    pub signals: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_end: Option<String>,
    /// app name → slow | freeze, for the app list in the menu.
    pub states: BTreeMap<String, String>,
    /// Ready-made "until 18:30 (2h left)" for the menu.
    pub until_text: String,
    /// ready | missing | untrusted | stopped: whether closed-lid mode will really work for this copy of caffai.
    pub helper_state: String,
    /// Something the user should know now, e.g. the lid helper didn't respond.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Battery floor, thermal level, lease and lid cap, in words.
    pub safety: Vec<String>,
    /// Who started the session: "menu bar", "signal agent", or "terminal".
    pub by: String,
}

pub fn until_text(u: &UntilSpec) -> String {
    let file = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    match u.kind.as_str() {
        "at" => match u.date {
            Some(d) => {
                let (a, b) = (local(d), local(now()));
                let tomorrow = (a.tm_year, a.tm_yday) != (b.tm_year, b.tm_yday);
                format!("until {}{} ({} left)", strftime(d, "%H:%M"), if tomorrow { " tomorrow" } else { "" }, fmt_left(d - now()))
            }
            None => "until ?".into(),
        },
        "quiet" => format!("until kept apps are quiet for {} min", u.minutes.unwrap_or(10)),
        "signal" => format!("while signal '{}' is active", u.name.as_deref().unwrap_or("")),
        "pid" => format!("while pid {} runs", u.pid.unwrap_or(0)),
        "app" => format!("while {} runs", u.name.as_deref().unwrap_or("")),
        "file" => format!("while {} is growing", file(u.name.as_deref().unwrap_or(""))),
        _ => "until you stop it".into(),
    }
}

pub fn describe(s: &Status) -> Vec<String> {
    let Some(sp) = s.spec.as_ref().filter(|_| s.on) else {
        let mut l = vec!["off · sleeps normally".to_string()];
        if let Some(e) = &s.last_end { l.push(format!("last session ended: {e}")) }
        return l;
    };
    let mut l = vec![format!("awake · {}{}", until_text(&sp.until), sp.profile.as_ref().map(|p| format!(" · profile {p}")).unwrap_or_default())];
    l.push(if sp.display_awake { "display stays awake" } else { "display may sleep" }.into());
    if !sp.keep.is_empty() || !sp.pause.is_empty() {
        let verb = match sp.others.as_str() { "leave" => "leaving others alone", "freeze" => "pausing others", _ => "slowing others" };
        l.push(format!("focus run: keeping {} · {verb} · slowed {}, paused {}", sp.keep.join(", "), s.slowed, s.paused));
    }
    if sp.lid {
        l.push(if s.helper_state == "ready" || (s.helper_state.is_empty() && s.helper) {
            if cfg!(target_os = "macos") { "lid: can close (helper ready)".into() } else { "lid: can close (logind lid switch inhibited)".into() }
        } else {
            let why = match s.helper_state.as_str() {
                "untrusted" => "the helper doesn't trust this copy of caffai, so the lid would not stay awake. Run: caffai lid install",
                "stopped" => "the helper is installed but not running. Run: caffai lid install",
                _ => "the helper isn't installed. Run: caffai lid install",
            };
            format!("lid: requested, but {why}")
        });
    }
    if let Some(w) = &s.warning { l.push(format!("warning: {w}")) }
    for x in &s.safety { l.push(format!("safety: {x}")) }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swift_shaped_spec_decodes() {
        // what the Swift app sends: optional keys left out
        let s: SessionSpec = serde_json::from_str(r#"{"until":{"kind":"forever"},"displayAwake":true,"lid":false,"keep":["Code"],"others":"freeze","pause":[],"hot":"end"}"#).unwrap();
        assert!(s.display_awake && s.keep == ["Code"] && s.others == "freeze" && s.floor.is_none());
        let j = serde_json::to_string(&Status { on: true, since: Some(0), ..Default::default() }).unwrap();
        assert!(j.contains(r#""since":"1970-01-01T00:00:00Z""#) && j.contains(r#""lidHeld":false"#), "{j}");
    }
}
