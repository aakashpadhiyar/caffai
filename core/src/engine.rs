//! One live keep-awake session, owned by `caffai serve`. tick() runs once a second on the server's thread.
use crate::duration::{parse_duration, UntilSpec};
use crate::focus::{self, FocusRun};
use crate::lid::{self, HelperState};
use crate::proto::{describe, until_text, Req, Resp, SessionSpec, Status};
use crate::safety::{self, Inputs, Limits, MAX_TTL};
use crate::sys::{self, dimmer, Awake, Hold};
use crate::usage::{self, Snapshot};
use crate::util::{log_event, now, Config, Res, MACHINE};
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Instant;

#[derive(Default)]
pub struct Engine {
    spec: Option<SessionSpec>,
    since: Option<i64>,
    last_end: Option<String>,
    signals: HashMap<(String, String), i64>, // (name, sender) → expiry; the sender is "" unless a hook said which session it is
    off: std::collections::HashSet<String>, // signals turned off on purpose (a Stop hook), as opposed to lapsed
    pub focus: FocusRun,
    holds: Vec<Awake>,
    lid_held: bool,
    n: u64,
    quiet_since: Option<Instant>,
    last_cpu: HashMap<i32, u64>,
    last_sample: Option<Instant>,
    signal_seen: bool,
    pid_start: Option<i64>, // when the watched process started: a pid can be reused, a pid and start time can't
    file_size: Option<u64>,
    file_since: i64,
    warned_hot: bool,
    by: String,
    lid_since: Option<i64>,
    lid_checked: bool,
    helper_ready_at: Option<i64>,
    warning: Option<String>,
    limits: Limits,
    /// Readings from the last safety check, so `status` (polled every second) doesn't query hardware each time.
    seen: Option<Inputs>,
    /// What each agent had left when last asked, and the answer we are waiting for.
    usage: Option<Snapshot>,
    usage_rx: Option<mpsc::Receiver<Snapshot>>,
}

/// How often the safety rules run, in ticks (seconds). CAFFAI_CHECK_EVERY=1 lets tests finish quickly.
fn check_every() -> u64 { std::env::var("CAFFAI_CHECK_EVERY").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(5) }

/// Whether the process that had this pid and start time is gone, even if another one has the pid now.
fn pid_gone(pid: i32, start: Option<i64>) -> bool {
    if unsafe { libc::kill(pid, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) { return true }
    matches!((start, sys::proc_start(pid)), (Some(then), Some(now)) if then != now)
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
        self.limits = Limits::load();
        let now_in = Self::readings(&s, &self.limits, 0);
        if let Some(why) = safety::verdict(&self.limits, &now_in, MACHINE) {
            return Err(format!("not starting: {why}. Plug in or let it cool first, or lower the limit with --floor"));
        }
        let label = s.profile.clone().unwrap_or_else(|| by.to_string());
        let mut holds = vec![Awake::new(Hold::System, &format!("caffai: {label}"))?];
        if s.display_awake { holds.push(Awake::new(Hold::Display, &format!("caffai: {label}"))?) }
        if s.lid { holds.push(Awake::new(Hold::Lid, &format!("caffai: lid closed ({label})"))?) }
        self.end_session();
        self.holds = holds;
        self.lid_held = s.lid;
        self.by = by.to_string();
        self.lid_since = s.lid.then(now);
        self.lid_checked = false;
        self.warning = if s.lid { Self::helper_warning(lid::state()) } else { None };
        self.helper_ready_at = None;
        self.seen = Some(now_in);
        self.signal_seen = s.until.kind == "signal" && self.signal_left(s.until.name.as_deref().unwrap_or("")) > 0;
        self.pid_start = s.until.pid.and_then(sys::proc_start);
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

    /// Inputs for the safety rules, read from the hardware now.
    fn readings(s: &SessionSpec, l: &Limits, lid_secs: i64) -> Inputs {
        Inputs {
            lid_session: s.lid,
            lid_closed: s.lid && sys::lid_closed(),
            battery: sys::power(),
            heat: sys::heat(),
            temp: if l.max_temp > 0.0 || l.open_temp > 0.0 { sys::temp_c() } else { None },
            lid_secs,
            floor: s.floor.unwrap_or_else(|| Config::load().floor),
            hot_end: s.hot == "end",
        }
    }

    fn helper_warning(state: HelperState) -> Option<String> {
        match state {
            HelperState::Ready => None,
            st => Some(format!("closed-lid mode won't work yet: {}", st.describe())),
        }
    }

    /// Change what a running session holds (display, lid, Focus Run) without touching when it ends:
    /// the menu's toggles use this, so flipping one can't turn "until the signal lapses" into "forever".
    pub fn update(&mut self, n: SessionSpec) -> Res<()> {
        let Some(cur) = self.spec.clone() else { return Err("nothing is running".into()) };
        let mut s = cur.clone();
        // "quiet" means nothing without kept apps: when the last one goes, the session carries on until stopped
        if s.until.kind == "quiet" && n.keep.is_empty() { s.until = UntilSpec::default() }
        s.display_awake = n.display_awake;
        s.lid = n.lid;
        s.keep = n.keep;
        s.others = n.others;
        s.pause = n.pause;
        // closing the lid on the session is the one change the start-time safety rules should still gate
        if s.lid && !cur.lid {
            let l = Limits::load();
            if let Some(why) = safety::verdict(&l, &Self::readings(&s, &l, 0), MACHINE) { return Err(format!("not turning on the lid: {why}")) }
        }
        let label = s.profile.clone().unwrap_or_else(|| self.by.clone());
        // new holds first, so there is no moment without one
        let mut holds = vec![Awake::new(Hold::System, &format!("caffai: {label}"))?];
        if s.display_awake { holds.push(Awake::new(Hold::Display, &format!("caffai: {label}"))?) }
        if s.lid { holds.push(Awake::new(Hold::Lid, &format!("caffai: lid closed ({label})"))?) }
        self.holds = holds;
        if s.lid && !cur.lid {
            self.lid_since = Some(now());
            self.lid_checked = false;
            self.helper_ready_at = None;
            self.warning = Self::helper_warning(lid::state());
        }
        if !s.lid { dimmer::restore(); self.lid_since = None; self.warning = None }
        self.lid_held = s.lid;
        if (&s.keep, &s.others, &s.pause) != (&cur.keep, &cur.others, &cur.pause) { self.focus.restore_all() }
        self.spec = Some(s);
        log_event("update", &describe(&self.status()).join(" | "));
        self.heavy_tick();
        Ok(())
    }

    /// A stop the user didn't ask for: say so on screen, not only in the log.
    fn stop_unasked(&mut self, reason: &str) {
        self.stop(reason);
        log_event("safety", reason);
        sys::notify(&format!("Your {MACHINE} will sleep normally again: {reason}"));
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
        self.lid_since = None;
        self.warning = None;
        self.seen = None;
        self.usage = None; // a new session asks again, rather than act on what an earlier one heard
        self.usage_rx = None;
        dimmer::restore();
        self.focus.restore_all();
        self.spec = None;
        self.since = None;
    }

    /// An off without a sender ends the signal for every sender.
    pub fn signal(&mut self, name: &str, from: &str, on: bool, ttl: i64) {
        let t = now();
        self.signals.retain(|(n, f), x| *x > t && (on || n != name || !(from.is_empty() || f == from)));
        if on { self.signals.insert((name.into(), from.into()), t + ttl); self.off.remove(name); }
        else if self.signal_left(name) == 0 { self.off.insert(name.into()); }
    }

    /// Seconds until the last sender's signal lapses, 0 when none is live.
    fn signal_left(&self, name: &str) -> i64 {
        self.signals.iter().filter(|((n, _), _)| n == name).map(|(_, x)| *x - now()).max().unwrap_or(0).max(0)
    }

    pub fn status(&self) -> Status {
        let mut signals: Vec<String> = self.signals.iter().filter(|(_, t)| **t > now()).map(|((n, _), _)| n.clone()).collect();
        signals.sort();
        signals.dedup();
        Status {
            on: self.spec.is_some(),
            until_text: self.spec.as_ref().map(|s| until_text(&s.until)).unwrap_or_default(),
            spec: self.spec.clone(),
            since: self.since,
            lid_held: self.lid_held,
            helper: sys::lid_ready(),
            helper_state: lid::state().key().into(),
            warning: self.warning.clone(),
            safety: self.safety_lines(),
            by: self.by.clone(),
            slowed: self.focus.slowed_apps(),
            paused: self.focus.paused_apps(),
            states: self.focus.states(),
            signals,
            last_end: self.last_end.clone(),
        }
    }

    fn safety_lines(&self) -> Vec<String> {
        let (Some(s), Some(i)) = (&self.spec, &self.seen) else { return vec![] };
        let lease = (s.until.kind == "signal").then(|| {
            let name = s.until.name.clone().unwrap_or_default();
            let left = self.signal_left(&name);
            (name, left)
        });
        let mut lines = safety::lines(&self.limits, i, lease.as_ref().map(|(n, l)| (n.as_str(), *l)), MACHINE);
        if Self::waits_on_agents(s) {
            let picked: Vec<String> = Config::load().agents.iter().map(|id| usage::name(id)).collect();
            lines.push(match picked.as_slice() {
                [] => "sleeps when an agent runs out".into(),
                [one] => format!("sleeps when {one} runs out"),
                many => format!("sleeps when {} run out", many.join(" + ")),
            });
        }
        lines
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
                match self.start(s, r.by.as_deref().unwrap_or("menu bar")) {
                    Ok(()) => ok(self, describe(&self.status()).join("\n")),
                    Err(e) => Resp { msg: e, ..Default::default() },
                }
            }
            "update" => {
                let Some(s) = r.spec.clone() else { return Resp { msg: "missing session".into(), ..Default::default() } };
                match self.update(s) {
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
                let ttl = r.ttl.unwrap_or(120);
                if on {
                    if !(1..=MAX_TTL).contains(&ttl) {
                        return Resp { msg: format!("--ttl must be between 1 second and 1h (got {ttl}s). A hook should send the signal again before it runs out"), ..Default::default() };
                    }
                    if !Limits::load().allows_signal(&name) {
                        return Resp { msg: format!("signal '{name}' isn't on the allow-list in ~/.config/caffai/config.toml"), ..Default::default() };
                    }
                }
                self.signal(&name, r.from.as_deref().unwrap_or(""), on, ttl);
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
        if s.lid { dimmer::follow(sys::clamshell_closed()) } // the real lid: a test's fake lid never touches the real brightness
        if s.lid && !self.lid_checked {
            let state = lid::state();
            self.warning = Self::helper_warning(state); // clears as soon as a reinstall fixes it
            if state != HelperState::Ready { self.helper_ready_at = None }
            else if t - *self.helper_ready_at.get_or_insert(t) >= 5 {
                // the helper was supposed to switch sleep off by now. If pmset says it didn't, tell the user while they can still act.
                self.lid_checked = true;
                if sys::sleep_off() == Some(false) {
                    let w = "the lid helper didn't respond: sleep is not disabled, so the Mac may sleep when the lid closes. Try: caffai lid install";
                    self.warning = Some(w.into());
                    log_event("warn", w);
                    sys::notify(w);
                }
            }
        }
        if !self.focus.ledger.is_empty() { self.focus.thaw_frontmost() }

        match s.until.kind.as_str() {
            "at" if s.until.date.is_some_and(|d| t >= d) => return self.stop("timer finished"),
            "pid" => {
                let p = s.until.pid.unwrap_or(0);
                if pid_gone(p, self.pid_start) {
                    return self.stop(&format!("process {p} exited"));
                }
            }
            "signal" => {
                let name = s.until.name.clone().unwrap_or_default();
                if self.signal_left(&name) > 0 { self.signal_seen = true }
                else if self.signal_seen || t - self.since.unwrap_or(t) > 120 {
                    // never seen within 2 minutes counts as lapsed too: a missing hook shouldn't keep the computer awake forever
                    // a Stop hook ending the signal is the normal way out; only a lapse is news
                    return if self.off.contains(&name) { self.stop(&format!("signal '{name}' ended")) } else { self.stop_unasked(&format!("signal '{name}' lapsed")) };
                }
            }
            _ => {}
        }

        if self.n % check_every() == 0 {
            self.limits = Limits::load();
            let secs = self.lid_since.map(|l| t - l).unwrap_or(0);
            let i = Self::readings(&s, &self.limits, secs);
            self.seen = Some(i.clone());
            if let Some(why) = safety::verdict(&self.limits, &i, MACHINE) { return self.stop_unasked(&why) }
            if i.heat >= 2 && !self.warned_hot { self.warned_hot = true; log_event("warn", "thermal state serious") } // hot = warn
            if let Some(why) = self.ran_out(&s, t) { return self.stop_unasked(&why) }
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

    /// The session waits on coding agents: it has no command, app or download of its own to wait for.
    fn waits_on_agents(s: &SessionSpec) -> bool { s.lid && matches!(s.until.kind.as_str(), "forever" | "at" | "signal") && Config::load().sleep_on_limit }

    /// Why a closed-lid session is now pointless: an agent used in it has run out, and no agent is still writing.
    /// Agents are only asked once everything is quiet, at most every 5 minutes, and never on this thread.
    fn ran_out(&mut self, s: &SessionSpec, t: i64) -> Option<String> {
        if let Some(u) = self.usage_rx.as_ref().and_then(|rx| rx.try_recv().ok()) { self.usage = Some(u); self.usage_rx = None }
        if !Self::waits_on_agents(s) || !sys::lid_closed() { return None }
        let active = usage::activity();
        if active.values().any(|last| t - last < usage::quiet_secs()) { return None }
        let since = self.since?;
        let used = |id: &str| active.get(id).is_some_and(|last| *last >= since);
        let picked = Config::load().agents;
        // nothing picked: wait until an agent has worked. Picked: give a new session the same quiet time first
        if if picked.is_empty() { !active.keys().any(|id| used(id)) } else { t - since < usage::quiet_secs() } { return None }
        let age = self.usage.as_ref().map(|u| t - u.fetched_at);
        if age.is_none_or(|a| a >= 300) && self.usage_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || { let _ = tx.send(usage::snapshot()); });
            self.usage_rx = Some(rx);
        }
        // a reading that couldn't be refreshed for 10 minutes is too old to act on
        let u = self.usage.as_ref().filter(|u| t - u.fetched_at < 600)?;
        usage::exhausted(&u.agents, &picked, &used, t)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_lifetimes_are_bounded() {
        let mut e = Engine::default();
        for ttl in [0, -5, MAX_TTL + 1, 9999 * 3600] {
            let r = e.handle(&Req { name: Some("agent".into()), on: Some(true), ttl: Some(ttl), ..Req::cmd("signal") });
            assert!(!r.ok && r.msg.contains("--ttl must be between"), "ttl {ttl}: {}", r.msg);
        }
        assert!(!e.active() && !e.live_signals(), "a refused signal starts and records nothing");
        let r = e.handle(&Req { name: Some("agent".into()), on: Some(false), ..Req::cmd("signal") });
        assert!(r.ok, "turning a signal off is always allowed");
    }

    #[test]
    fn each_sender_ends_only_its_own_signal() {
        let mut e = Engine::default();
        e.signal("agent", "one", true, 60);
        e.signal("agent", "two", true, 60);
        assert_eq!(e.status().signals, ["agent"], "one name, however many senders");
        e.signal("agent", "one", false, 0);
        assert!(e.signal_left("agent") > 0 && !e.off.contains("agent"), "two is still working; if it dies now, that is a lapse");
        e.signal("agent", "two", false, 0);
        assert!(e.signal_left("agent") == 0 && e.off.contains("agent"), "the last one out ends it on purpose");

        e.signal("agent", "one", true, 60);
        e.signal("build", "", true, 60);
        e.signal("agent", "", false, 0);
        assert_eq!(e.status().signals, ["build"], "a plain off ends every sender of that name, and no other name");
    }

    #[test]
    fn update_needs_a_session() {
        let mut e = Engine::default();
        let r = e.handle(&Req { spec: Some(SessionSpec::default()), ..Req::cmd("update") });
        assert!(!r.ok && r.msg == "nothing is running");
    }

    #[test]
    fn a_reused_pid_is_not_the_watched_process() {
        let me = std::process::id() as i32;
        let start = sys::proc_start(me);
        assert!(start.is_some());
        assert!(!pid_gone(me, start), "the same process is still running");
        assert!(pid_gone(me, start.map(|s| s - 60)), "same pid, different start time: another process");
        assert!(!pid_gone(me, None), "unknown start time: fall back to the pid alone");

        let mut child = std::process::Command::new("true").spawn().unwrap();
        let (pid, start) = (child.id() as i32, sys::proc_start(child.id() as i32));
        child.wait().unwrap();
        assert!(pid_gone(pid, start), "the process exited");
    }
}
