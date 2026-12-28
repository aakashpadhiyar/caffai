//! When caffai ends a session by itself, as pure functions so every edge can be unit-tested.
//! Limits come from ~/.config/caffai/config.toml (the Swift app never writes that file, so it can't wipe them).
//! The temperature ones can also be set in the app's Settings (config.json), which wins for the keys it saved.
use crate::duration::parse_seconds;
use crate::util::{config_path, config_toml_path, fmt_left};

pub const MAX_TTL: i64 = 3600; // a hook that stops reporting must not keep the machine awake for more than an hour

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    /// Names `caffai signal` may use. Empty means any name.
    pub signals: Vec<String>,
    /// Lid closed: end the session when the battery is warmer than this, in °C. 0 turns it off.
    pub max_temp: f64,
    /// Lid session cap in seconds, even if heartbeats keep arriving. 0 turns it off.
    pub lid_max: i64,
    /// Lid closed on battery: the floor is at least this percent.
    pub lid_floor: i64,
    /// Lid closed on battery: end at this thermal level (1 fair, 2 serious).
    pub lid_heat: u8,
    /// Lid open: end the session when the battery is warmer than this, in °C. 0 turns it off.
    pub open_temp: f64,
    /// Lid open: end at this thermal level (2 serious, 3 critical).
    pub open_heat: u8,
}

impl Default for Limits {
    fn default() -> Self { Limits { signals: vec![], max_temp: 45.0, lid_max: 4 * 3600, lid_floor: 30, lid_heat: 1, open_temp: 50.0, open_heat: 2 } }
}

impl Limits {
    pub fn load() -> Limits {
        let mut l = Limits::parse(&std::fs::read_to_string(config_toml_path()).unwrap_or_default()).0;
        if let Some(v) = std::fs::read(config_path()).ok().and_then(|d| serde_json::from_slice(&d).ok()) { l.overlay(&v) }
        l
    }

    /// What Settings saved, over the file and the defaults. Anything out of range is ignored.
    pub fn overlay(&mut self, v: &serde_json::Value) {
        let temp = |k: &str| v[k].as_f64().filter(|n| (0.0..150.0).contains(n));
        if let Some(t) = temp("maxTemp") { self.max_temp = t }
        if let Some(t) = temp("openTemp") { self.open_temp = t }
        match v["lidHeat"].as_str() { Some("fair") => self.lid_heat = 1, Some("serious") => self.lid_heat = 2, _ => {} }
        match v["openHeat"].as_str() { Some("serious") => self.open_heat = 2, Some("critical") => self.open_heat = 3, _ => {} }
    }

    /// Settings and the problems found in the text. A bad value is reported and its default kept.
    pub fn parse(text: &str) -> (Limits, Vec<String>) {
        let (mut l, mut bad) = (Limits::default(), vec![]);
        let v: toml::Value = match text.parse() { Ok(v) => v, Err(e) => return (l, vec![format!("config.toml: {e}")]) };
        let Some(t) = v.as_table() else { return (l, bad) };
        for (k, val) in t {
            let mut fail = |what: &str| bad.push(format!("config.toml: {k} {what}"));
            match k.as_str() {
                "signals" => match val.as_array().and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect::<Option<Vec<_>>>()) {
                    Some(s) => l.signals = s,
                    None => fail("should be a list like [\"agent\", \"build\"]"),
                },
                "max_temp" => match val.as_float().or_else(|| val.as_integer().map(|i| i as f64)).filter(|n| (0.0..150.0).contains(n)) {
                    Some(n) => l.max_temp = n,
                    None => fail("should be a number of degrees Celsius, 0 to turn it off"),
                },
                "lid_max" => match val.as_str().map(|s| if s == "off" { Some(0) } else { parse_seconds(s) }).unwrap_or_else(|| val.as_integer().filter(|i| *i == 0)) {
                    Some(n) if n >= 0 => l.lid_max = n,
                    _ => fail("should be a duration like \"4h\", or \"off\""),
                },
                "lid_floor" => match val.as_integer().filter(|n| (0..=100).contains(n)) {
                    Some(n) => l.lid_floor = n,
                    None => fail("should be 0 to 100"),
                },
                "lid_heat" => match val.as_str() {
                    Some("fair") => l.lid_heat = 1,
                    Some("serious") => l.lid_heat = 2,
                    _ => fail("should be \"fair\" or \"serious\""),
                },
                "open_temp" => match val.as_float().or_else(|| val.as_integer().map(|i| i as f64)).filter(|n| (0.0..150.0).contains(n)) {
                    Some(n) => l.open_temp = n,
                    None => fail("should be a number of degrees Celsius, 0 to turn it off"),
                },
                "open_heat" => match val.as_str() {
                    Some("serious") => l.open_heat = 2,
                    Some("critical") => l.open_heat = 3,
                    _ => fail("should be \"serious\" or \"critical\""),
                },
                other => bad.push(format!("config.toml: unknown key '{other}'")),
            }
        }
        (l, bad)
    }

    /// `caffai signal <name>` is allowed for this name.
    pub fn allows_signal(&self, name: &str) -> bool { self.signals.is_empty() || self.signals.iter().any(|s| s == name) }
}

/// What the engine knows when it decides.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub lid_session: bool,
    pub lid_closed: bool,
    /// (percent, on AC power)
    pub battery: Option<(i64, bool)>,
    pub heat: u8,
    pub temp: Option<f64>,
    pub lid_secs: i64,
    /// The session's own floor, or the default (0 turns the check off).
    pub floor: i64,
    pub hot_end: bool,
}

fn on_battery(i: &Inputs) -> Option<i64> { i.battery.filter(|b| !b.1).map(|b| b.0) }

/// The battery floor that applies right now: the lid-closed floor is never lower than the normal one.
pub fn effective_floor(l: &Limits, i: &Inputs) -> i64 {
    if i.floor == 0 { 0 } else if i.lid_session && i.lid_closed && on_battery(i).is_some() { i.floor.max(l.lid_floor) } else { i.floor }
}

/// Why the session must end now, if it must.
pub fn verdict(l: &Limits, i: &Inputs, machine: &str) -> Option<String> {
    let eff = effective_floor(l, i);
    if let Some(pct) = on_battery(i) {
        if eff > 0 && pct < eff {
            return Some(format!("battery {pct}% is below the {eff}% floor{}", if eff > i.floor { " (lid closed)" } else { "" }));
        }
    }
    let closed = i.lid_session && i.lid_closed;
    if i.hot_end {
        // a shut lid never goes past "serious", whatever the open lid allows
        if i.heat >= if closed { 2 } else { l.open_heat } { return Some(format!("the {machine} is running hot ({})", crate::sys::thermal_name(i.heat))) }
        if i.lid_session && i.lid_closed && on_battery(i).is_some() && i.heat >= l.lid_heat {
            return Some(format!("the {machine} is getting warm with the lid closed ({})", crate::sys::thermal_name(i.heat)));
        }
    }
    let limit = if closed { l.max_temp } else { l.open_temp };
    if let Some(t) = i.temp.filter(|t| limit > 0.0 && *t > limit) {
        return Some(format!("battery is at {t:.1}°C, above the {limit:.0}°C limit{}", if closed { " for a closed lid" } else { "" }));
    }
    if i.lid_session && l.lid_max > 0 && i.lid_secs >= l.lid_max {
        return Some(format!("closed-lid session reached its {} limit", fmt_left(l.lid_max)));
    }
    None
}

/// The safety state in words, for `caffai` and the menu. `lease` is the live signal's name and seconds left.
pub fn lines(l: &Limits, i: &Inputs, lease: Option<(&str, i64)>, machine: &str) -> Vec<String> {
    let mut v = vec![];
    if let Some((name, left)) = lease { v.push(format!("signal '{name}' lease: {} left (renewed by each hook call)", fmt_left(left))) }
    match i.battery {
        Some((pct, ac)) => {
            let eff = effective_floor(l, i);
            v.push(if eff == 0 { format!("battery {pct}% · no floor") } else { format!("battery {pct}% {} · ends below {eff}%", if ac { "on power" } else { "on battery" }) });
        }
        None => {}
    }
    v.push(format!("thermal: {}", crate::sys::thermal_name(i.heat)));
    if let Some(t) = i.temp {
        let limit = if i.lid_session && i.lid_closed { l.max_temp } else { l.open_temp };
        v.push(format!("battery temperature {t:.1}°C{}", if limit > 0.0 { format!(" · ends above {limit:.0}°C") } else { String::new() }));
    }
    if i.lid_session {
        if l.lid_max > 0 { v.push(format!("lid cap: {} left of {}", fmt_left(l.lid_max - i.lid_secs), fmt_left(l.lid_max))) }
        if !i.lid_closed { v.push(format!("lid is open: the {machine} limits apply once it closes")) }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    fn batt(pct: i64) -> Inputs { Inputs { battery: Some((pct, false)), floor: 20, hot_end: true, ..Default::default() } }
    fn lid(pct: i64) -> Inputs { Inputs { lid_session: true, lid_closed: true, ..batt(pct) } }
    fn v(i: &Inputs) -> Option<String> { verdict(&Limits::default(), i, "Mac") }

    #[test]
    fn floor_edges() {
        assert!(v(&batt(19)).unwrap().contains("below the 20% floor"));
        assert_eq!(v(&batt(20)), None, "at the floor is fine, below it is not");
        assert_eq!(v(&Inputs { battery: Some((5, true)), floor: 20, ..Default::default() }), None, "on power: no floor");
        assert_eq!(v(&Inputs { floor: 0, ..batt(1) }), None, "floor 0 turns it off");
    }

    #[test]
    fn closed_lid_on_battery_is_stricter() {
        assert_eq!(v(&batt(25)), None, "desk use: 25% is fine");
        assert!(v(&lid(25)).unwrap().contains("30% floor (lid closed)"), "closed lid raises the floor to 30");
        assert_eq!(v(&lid(30)), None);
        let open = Inputs { lid_closed: false, ..lid(25) };
        assert_eq!(v(&open), None, "lid session but lid still open: normal floor");
        assert_eq!(v(&Inputs { floor: 0, ..lid(25) }), None, "a floor you turned off stays off");
        assert_eq!(effective_floor(&Limits::default(), &Inputs { floor: 50, ..lid(80) }), 50, "never lowers a higher floor");
    }

    #[test]
    fn heat_levels() {
        assert!(v(&Inputs { heat: 2, ..batt(80) }).unwrap().contains("running hot"));
        assert_eq!(v(&Inputs { heat: 1, ..batt(80) }), None, "fair is fine at the desk");
        assert!(v(&Inputs { heat: 1, ..lid(80) }).unwrap().contains("warm with the lid closed"));
        let plugged = Inputs { battery: Some((80, true)), ..lid(80) };
        assert_eq!(v(&Inputs { heat: 1, ..plugged }), None, "fair with the lid closed on power: keep going");
        assert_eq!(v(&Inputs { heat: 2, hot_end: false, ..batt(80) }), None, "hot = warn only logs");
        let serious = Limits { lid_heat: 2, ..Default::default() };
        assert_eq!(verdict(&serious, &Inputs { heat: 1, ..lid(80) }, "Mac"), None, "lid_heat = serious waits for serious");
    }

    #[test]
    fn temperature_limit() {
        assert!(v(&Inputs { temp: Some(45.1), ..lid(80) }).unwrap().contains("45.1°C"));
        assert_eq!(v(&Inputs { temp: Some(45.0), ..lid(80) }), None, "the limit itself is allowed");
        assert_eq!(v(&Inputs { temp: Some(50.0), ..batt(80) }), None, "lid open: more room, 50 is still fine");
        assert!(v(&Inputs { temp: Some(50.1), ..batt(80) }).unwrap().contains("above the 50°C limit"));
        assert!(v(&Inputs { temp: Some(60.0), lid_closed: false, ..lid(80) }).is_some(), "a lid session with the lid open uses the open limit");
        let open_off = Limits { open_temp: 0.0, ..Default::default() };
        assert_eq!(verdict(&open_off, &Inputs { temp: Some(60.0), ..batt(80) }, "Mac"), None, "0 turns it off");
        assert_eq!(v(&Inputs { temp: None, ..lid(80) }), None, "no sensor, no stop");
        let off = Limits { max_temp: 0.0, ..Default::default() };
        assert_eq!(verdict(&off, &Inputs { temp: Some(90.0), ..lid(80) }, "Mac"), None);
    }

    #[test]
    fn open_heat_level() {
        let critical = Limits { open_heat: 3, ..Default::default() };
        assert_eq!(verdict(&critical, &Inputs { heat: 2, ..batt(80) }, "Mac"), None, "open = critical lets serious pass");
        assert!(verdict(&critical, &Inputs { heat: 3, ..batt(80) }, "Mac").is_some());
        let plugged = Inputs { battery: Some((80, true)), heat: 2, ..lid(80) };
        assert!(verdict(&critical, &plugged, "Mac").is_some(), "a closed lid never goes past serious");
    }

    #[test]
    fn settings_win_over_the_file() {
        let base = Limits::parse("max_temp = 40\nopen_temp = 48\nopen_heat = \"critical\"").0;
        assert_eq!((base.max_temp, base.open_temp, base.open_heat), (40.0, 48.0, 3));
        let mut l = base.clone();
        l.overlay(&serde_json::json!({ "floor": 20, "maxTemp": 42, "lidHeat": "serious" }));
        assert_eq!((l.max_temp, l.open_temp, l.lid_heat, l.open_heat), (42.0, 48.0, 2, 3), "only what Settings saved changes");
        let mut bad = base.clone();
        bad.overlay(&serde_json::json!({ "maxTemp": "hot", "openTemp": 900, "openHeat": "fair" }));
        assert_eq!(bad, base, "nonsense is ignored");
    }

    #[test]
    fn lid_time_cap() {
        let four = 4 * 3600;
        assert_eq!(v(&Inputs { lid_secs: four - 1, ..lid(80) }), None);
        assert!(v(&Inputs { lid_secs: four, ..lid(80) }).unwrap().contains("4h 0m limit"));
        assert_eq!(v(&Inputs { lid_secs: four * 9, lid_session: false, ..lid(80) }), None, "no lid, no cap");
        let off = Limits { lid_max: 0, ..Default::default() };
        assert_eq!(verdict(&off, &Inputs { lid_secs: four * 9, ..lid(80) }, "Mac"), None);
    }

    #[test]
    fn config_file() {
        let (l, bad) = Limits::parse("signals = [\"agent\"]\nmax_temp = 40\nlid_max = \"90m\"\nlid_floor = 35\nlid_heat = \"serious\"\n");
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!((l.signals.clone(), l.max_temp, l.lid_max, l.lid_floor, l.lid_heat), (vec!["agent".to_string()], 40.0, 5400, 35, 2));
        assert!(l.allows_signal("agent") && !l.allows_signal("other"));
        assert!(Limits::default().allows_signal("anything"), "no list: any name");
        assert_eq!(Limits::parse("lid_max = \"off\"").0.lid_max, 0);
        let (d, bad) = Limits::parse("max_temp = \"hot\"\nlid_floor = 400\nwat = 1\nlid_max = \"soon\"\n");
        assert_eq!(d, Limits::default(), "bad values keep the defaults");
        assert_eq!(bad.len(), 4, "{bad:?}");
        assert_eq!(Limits::parse("[broken").1.len(), 1);
        assert_eq!(Limits::parse("").0, Limits::default());
    }

    #[test]
    fn safety_state_lines() {
        let l = lines(&Limits::default(), &Inputs { temp: Some(31.0), lid_secs: 3600, ..lid(64) }, Some(("agent", 150)), "Mac");
        let t = l.join("\n");
        assert!(t.contains("signal 'agent' lease: 2m left") && t.contains("battery 64% on battery · ends below 30%") && t.contains("lid cap: 3h 0m left of 4h 0m") && t.contains("31.0°C"), "{t}");
        assert!(lines(&Limits::default(), &Inputs { lid_session: false, ..Default::default() }, None, "Mac").join(" ").contains("thermal: nominal"));
    }
}
