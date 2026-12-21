//! One live keep-awake session, owned by `caffai serve`. tick() runs once a second on the server's thread.
use crate::duration::{parse_duration, UntilSpec};
use crate::focus::{self, FocusRun};
use crate::proto::{describe, until_text, Req, Resp, SessionSpec, Status};
use crate::sys::{self, dimmer, thermal_name, Awake, Hold};
use crate::util::{log_event, now, Config, Res, MACHINE};
use std::collections::HashMap;
use std::time::Instant;

#[derive(Default)]
pub struct Engine {
    spec: Option<SessionSpec>,
    since: Option<i64>,
    last_end: Option<String>,
    signals: HashMap<String, i64>, // name → expiry
    pub focus: FocusRun,
    holds: Vec<Awake>,
    lid_held: bool,
    n: u64,
    quiet_since: Option<Instant>,
    last_cpu: HashMap<i32, u64>,
    last_sample: Option<Instant>,
    signal_seen: bool,
    file_size: Option<u64>,
    file_since: i64,
    warned_hot: bool,
}

impl Engine {
    pub fn active(&self) -> bool { self.spec.is_some() }
    pub fn live_signals(&self) -> bool { self.signals.values().any(|t| *t > now()) }

    pub fn start(&mut self, s: SessionSpec, by: &str) -> Res<()> {
        if s.until.kind == "quiet" && s.keep.is_empty() { return Err("'quiet' needs kept apps: add --keep \"App\"".into()) }
        if s.until.kind == "pid" {
            let p = s.until.pid.unwrap_or(0);
            if p <= 0 || unsafe { libc::kill(p, 0) } != 0 { return Err(format!("no process with pid {p}")) }
        }
        let floor = s.floor.unwrap_or_else(|| Config::load().floor);
        if let Some((pct, false)) = sys::power() {
            if floor > 0 && pct < floor { return Err(format!("battery is at {pct}%, below the {floor}% floor. Plug in, or lower it with --floor")) }
        }
        if s.hot == "end" && sys::heat() >= 2 {
            return Err(format!("the {MACHINE} is running hot ({}). Let it cool first", thermal_name(sys::heat())));
        }
        let label = s.profile.clone().unwrap_or_else(|| by.to_string());
        let mut holds = vec![Awake::new(Hold::System, &format!("caffai: {label}"))?];
        if s.display_awake { holds.push(Awake::new(Hold::Display, &format!("caffai: {label}"))?) }
        if s.lid { holds.push(Awake::new(Hold::Lid, &format!("caffai: lid closed ({label})"))?) }
        self.end_session();
        self.holds = holds;
        self.lid_held = s.lid;
        self.signal_seen = s.until.kind == "signal" && self.signals.get(s.until.name.as_deref().unwrap_or("")).is_some_and(|t| *t > now());
        self.spec = Some(s);
        self.since = Some(now());
        self.last_end = None;
        self.quiet_since = None;
        self.last_cpu.clear();
        self.last_sample = None;
        self.file_size = None;
        self.file_since = now();
        self.warned_hot = false;
        log_event("start", &describe(&self.status()).join(" | "));
        self.heavy_tick();
        Ok(())
    }

    pub fn stop(&mut self, reason: &str) {
        if self.spec.is_none() { return }
        self.end_session();
        self.last_end = Some(reason.into());
        log_event("stop", reason);
    }

    fn end_session(&mut self) {
        self.holds.clear();
        self.lid_held = false;
        dimmer::restore();
        self.focus.restore_all();
        self.spec = None;
        self.since = None;
    }

    pub fn signal(&mut self, name: &str, on: bool, ttl: i64) {
        if on { self.signals.insert(name.into(), now() + ttl); } else { self.signals.remove(name); }
    }

    pub fn status(&self) -> Status {
        let mut signals: Vec<String> = self.signals.iter().filter(|(_, t)| **t > now()).map(|(n, _)| n.clone()).collect();
        signals.sort();
        Status {
            on: self.spec.is_some(),
            until_text: self.spec.as_ref().map(|s| until_text(&s.until)).unwrap_or_default(),
            spec: self.spec.clone(),
            since: self.since,
            lid_held: self.lid_held,
            helper: sys::lid_ready(),
            slowed: self.focus.slowed_apps(),
            paused: self.focus.paused_apps(),
            states: self.focus.states(),
            signals,
            last_end: self.last_end.clone(),
        }
    }

    pub fn handle(&mut self, r: &Req) -> Resp {
        let ok = |e: &Engine, msg: String| Resp { ok: true, msg, status: Some(e.status()) };
        match r.cmd.as_str() {
            "status" => ok(self, String::new()),
            "start" => {
                let Some(mut s) = r.spec.clone() else { return Resp { msg: "missing session".into(), ..Default::default() } };
                if let Some(d) = &r.dur {
                    match parse_duration(d, now()) { Some((u, _)) => s.until = u, None => return Resp { msg: format!("can't read '{d}' as a duration"), ..Default::default() } }
                }
                match self.start(s, "menu bar") {
                    Ok(()) => ok(self, describe(&self.status()).join("\n")),
                    Err(e) => Resp { msg: e, ..Default::default() },
                }
            }
            "stop" => {
                let was = self.active();
                self.stop("stopped");
                ok(self, if was { "off · sleeps normally again" } else { "already off" }.into())
            }
            "signal" => {
                let Some(name) = r.name.clone() else { return Resp { msg: "missing signal name".into(), ..Default::default() } };
                let on = r.on.unwrap_or(true);
                self.signal(&name, on, r.ttl.unwrap_or(120));
                if on && !self.active() {
                    // a hook fired with nothing running: use the caller's profile of that name, ending when the signal lapses
                    let mut s = r.spec.clone().unwrap_or_default();
                    s.until = UntilSpec { name: Some(name.clone()), ..UntilSpec::of("signal") };
                    if let Err(e) = self.start(s, &format!("signal {name}")) { return Resp { msg: e, ..Default::default() } }
                }
                ok(self, format!("signal {name} {}", if on { "on" } else { "off" }))
            }
            c => Resp { msg: format!("unknown command {c}"), ..Default::default() },
        }
    }

    pub fn tick(&mut self) {
        self.n += 1;
        let Some(s) = self.spec.clone() else { return };
        let t = now();
        if s.lid { dimmer::follow(sys::clamshell_closed()) }
        if !self.focus.ledger.is_empty() { self.focus.thaw_frontmost() }

        match s.until.kind.as_str() {
            "at" if s.until.date.is_some_and(|d| t >= d) => return self.stop("timer finished"),
            "pid" => {
                let p = s.until.pid.unwrap_or(0);
                if unsafe { libc::kill(p, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                    return self.stop(&format!("process {p} exited"));
                }
            }
            "signal" => {
                let name = s.until.name.clone().unwrap_or_default();
                if self.signals.get(&name).is_some_and(|x| *x > t) { self.signal_seen = true }
                else if self.signal_seen || t - self.since.unwrap_or(t) > 120 {
                    // never seen within 2 minutes counts as lapsed too: a missing hook shouldn't keep the computer awake forever
                    return self.stop(&format!("signal '{name}' lapsed"));
                }
            }
            _ => {}
        }

        if self.n % 5 == 0 {
            if let Some((pct, false)) = sys::power() {
                let floor = s.floor.unwrap_or_else(|| Config::load().floor);
                if floor > 0 && pct < floor { return self.stop(&format!("battery {pct}% is below the {floor}% floor")) }
            }
            let heat = sys::heat();
            if heat >= 2 {
                if s.hot == "end" { return self.stop(&format!("the {MACHINE} is running hot ({})", thermal_name(heat))) }
                if !self.warned_hot { self.warned_hot = true; log_event("warn", "thermal state serious") }
            }
        }
        if s.until.kind == "file" && self.n % 10 == 0 {
            let path = s.until.name.clone().unwrap_or_default();
            let size = std::fs::metadata(&path).ok().map(|m| m.len());
            if size != self.file_size { self.file_size = size; self.file_since = t }
            else if t - self.file_since >= 30 {
                return self.stop(&format!("{} stopped growing", path.rsplit('/').next().unwrap_or(&path)));
            }
        }
        if self.n % 3 == 0 { self.heavy_tick() }
    }

    fn heavy_tick(&mut self) {
        let Some(s) = self.spec.clone() else { return };
        let focus_on = !s.keep.is_empty() || !s.pause.is_empty();
        if !focus_on && s.until.kind != "app" && s.until.kind != "quiet" { return }
        let procs = sys::list_procs();
        if focus_on { self.focus.apply(&s, &procs) }

        if s.until.kind == "app" {
            let a = s.until.name.clone().unwrap_or_default();
            if !procs.iter().any(|p| p.app.as_ref().is_some_and(|x| focus::matches(x, &a))) { return self.stop(&format!("{a} quit")) }
        }
        if s.until.kind == "quiet" {
            let mins = s.until.minutes.unwrap_or(10);
            let kept = focus::kept(&s.keep, &procs);
            let at = Instant::now();
            let first = self.last_sample.is_none();
            let mut delta = 0u64;
            let mut cur = HashMap::new();
            for pid in kept {
                if let Some(c) = sys::cpu_nanos(pid) {
                    if let Some(o) = self.last_cpu.get(&pid) { delta += c.saturating_sub(*o) }
                    cur.insert(pid, c);
                }
            }
            let wall = self.last_sample.map(|l| at.duration_since(l).as_nanos() as f64).unwrap_or(0.0);
            self.last_cpu = cur;
            self.last_sample = Some(at);
            if first { return } // no baseline yet: don't count this sample as quiet
            let pct = if wall > 0.0 { delta as f64 / wall * 100.0 } else { 100.0 };
            // ponytail: 2% of one core is a guess for "idle"; make it a profile key if agents idle higher
            if pct < 2.0 { self.quiet_since.get_or_insert(at); } else { self.quiet_since = None }
            if self.quiet_since.is_some_and(|q| at.duration_since(q).as_secs() as i64 >= mins * 60) {
                self.stop(&format!("kept apps quiet for {mins} min"))
            }
        }
    }
}
