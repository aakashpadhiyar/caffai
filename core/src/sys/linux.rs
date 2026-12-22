//! Linux: systemd-logind inhibitors, /proc, /sys, and systemd user units for slowing apps.
use super::{Hold, Proc};
use crate::util::Res;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

fn has(cmd: &str) -> bool {
    std::env::var("PATH").unwrap_or_default().split(':').any(|d| std::path::Path::new(d).join(cmd).is_file())
}

/// A logind inhibitor held by a `systemd-inhibit` child. The child also watches our pid (`tail --pid`),
/// so the inhibitor can never outlive caffai, even after a crash.
pub struct Awake(Child);
impl Awake {
    pub fn new(h: Hold, reason: &str) -> Res<Awake> {
        if !has("systemd-inhibit") { return Err("needs systemd-inhibit (systemd-logind) to keep this computer awake".into()) }
        // ponytail: "idle" stops screen blanking on desktops that honour logind idle inhibitors (KDE, most others);
        // GNOME only honours its own session inhibitor, add it over D-Bus if that matters.
        let what = match h { Hold::System => "sleep", Hold::Display => "idle", Hold::Lid => "handle-lid-switch" };
        let mut c = Command::new("systemd-inhibit")
            .args([&format!("--what={what}"), "--who=caffai", &format!("--why={reason}"), "--mode=block"])
            .args(["tail", &format!("--pid={}", std::process::id()), "-f", "/dev/null"])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())
            .spawn().map_err(|e| format!("can't run systemd-inhibit: {e}"))?;
        std::thread::sleep(std::time::Duration::from_millis(150));
        if let Ok(Some(_)) = c.try_wait() {
            let mut err = String::new();
            if let Some(mut e) = c.stderr.take() { let _ = std::io::Read::read_to_string(&mut e, &mut err); }
            return Err(format!("logind refused the inhibitor: {}", err.trim()));
        }
        Ok(Awake(c))
    }
}
impl Drop for Awake {
    fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
}

/// What is keeping the computer awake: logind's inhibitor list.
pub fn why_lines() -> Vec<String> {
    let Ok(o) = Command::new("systemd-inhibit").args(["--list", "--no-legend", "--no-pager"]).output() else { return vec![] };
    String::from_utf8_lossy(&o.stdout).lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| l.contains("block") && (l.contains("sleep") || l.contains("idle"))).collect()
}

// ponytail: no portable "is playing audio" signal on Linux; apps are slowed or frozen as asked.
pub fn media_pids() -> Vec<i32> { vec![] }

fn read(p: &str) -> Option<String> { fs::read_to_string(p).ok().map(|s| s.trim().to_string()) }

pub fn battery() -> Option<(i64, bool)> {
    let (mut pct, mut ac) = (None, false);
    for e in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let d = e.path().display().to_string();
        match read(&format!("{d}/type")).as_deref() {
            Some("Battery") if pct.is_none() => pct = read(&format!("{d}/capacity")).and_then(|c| c.parse().ok()),
            Some("Mains") => ac |= read(&format!("{d}/online")).as_deref() == Some("1"),
            _ => {}
        }
    }
    pct.map(|p| (p, ac))
}

// ponytail: Linux has no system-wide thermal pressure level like macOS; the heat stop is off here.
pub fn thermal() -> u8 { 0 }

pub fn clamshell_closed() -> bool {
    fs::read_dir("/proc/acpi/button/lid").into_iter().flatten().flatten()
        .any(|e| read(&format!("{}/state", e.path().display())).is_some_and(|s| s.contains("closed")))
}

fn backlight() -> Option<String> {
    fs::read_dir("/sys/class/backlight").ok()?.flatten().next().map(|e| e.path().display().to_string())
}

pub fn brightness() -> Option<f32> {
    let d = backlight()?;
    let (cur, max): (f32, f32) = (read(&format!("{d}/brightness"))?.parse().ok()?, read(&format!("{d}/max_brightness"))?.parse().ok()?);
    (max > 0.0).then(|| cur / max)
}

/// Needs write access to the backlight (a udev rule, or the video group on many distros); false otherwise.
pub fn set_brightness(b: f32) -> bool {
    let Some(d) = backlight() else { return false };
    let Some(max) = read(&format!("{d}/max_brightness")).and_then(|m| m.parse::<f32>().ok()) else { return false };
    fs::write(format!("{d}/brightness"), ((b * max).round() as i64).to_string()).is_ok()
}

/// Lid mode needs nothing installed on Linux: logind's handle-lid-switch inhibitor does it.
pub fn lid_ready() -> bool { has("systemd-inhibit") }

// MARK: processes

fn stat(pid: i32) -> Option<Vec<String>> {
    let s = read(&format!("/proc/{pid}/stat"))?;
    let rest = &s[s.rfind(')')? + 2..]; // the name may hold spaces and parentheses
    Some(rest.split(' ').map(str::to_string).collect())
}

pub fn proc_start(pid: i32) -> Option<i64> { stat(pid)?.get(19)?.parse().ok() } // field 22: start time in ticks

pub fn cpu_nanos(pid: i32) -> Option<u64> {
    let f = stat(pid)?;
    let ticks: u64 = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    Some(ticks * 1_000_000_000 / (unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64))
}

/// The systemd user unit of a desktop app: app-….scope or app-….service, as desktops launch apps today.
fn app_unit(pid: i32) -> Option<String> {
    let cg = read(&format!("/proc/{pid}/cgroup"))?;
    let unit = cg.lines().find_map(|l| l.strip_prefix("0::"))?.rsplit('/').next()?.to_string();
    (unit.starts_with("app-") && (unit.ends_with(".scope") || unit.ends_with(".service"))).then_some(unit)
}

/// Processes of the current user. An app is a desktop app unit (named after its first process), so the shell,
/// the desktop itself and system services are never touched. CAFFAI_APP_ROOTS (exe path prefixes) is for tests.
pub fn list_procs() -> Vec<Proc> {
    let uid = unsafe { libc::getuid() };
    let roots: Option<Vec<String>> = std::env::var("CAFFAI_APP_ROOTS").ok().map(|r| r.split(':').filter(|s| !s.is_empty()).map(str::to_string).collect());
    let mut out: Vec<Proc> = vec![];
    for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<i32>() else { continue };
        if std::os::unix::fs::MetadataExt::uid(&match e.metadata() { Ok(m) => m, Err(_) => continue }) != uid { continue }
        let Some(f) = stat(pid) else { continue };
        let path = fs::read_link(format!("/proc/{pid}/exe")).map(|p| p.display().to_string()).unwrap_or_default();
        let unit = if roots.is_some() { None } else { app_unit(pid) };
        let app = match &roots {
            Some(r) => r.iter().any(|x| path.starts_with(x.as_str())).then(|| path.rsplit('/').next().unwrap_or("").to_string()),
            None => None,
        };
        out.push(Proc { pid, ppid: f.get(1).and_then(|x| x.parse().ok()).unwrap_or(0), start: f.get(19).and_then(|x| x.parse().ok()).unwrap_or(0), path, app, unit });
    }
    // name each app unit after its oldest process ("firefox", "code", "chrome")
    let mut names: BTreeMap<String, (i32, String)> = BTreeMap::new();
    for p in &out {
        if let Some(u) = &p.unit {
            let n = p.path.rsplit('/').next().unwrap_or("").to_string();
            let e = names.entry(u.clone()).or_insert((p.pid, n.clone()));
            if p.pid < e.0 { *e = (p.pid, n) }
        }
    }
    for p in &mut out { if let Some(u) = &p.unit { p.app = names.get(u).map(|x| x.1.clone()).filter(|n| !n.is_empty()) } }
    out
}

/// Units slowed, and units already put back, by this process: one systemctl call per app, not per process.
static UNITS: Mutex<Option<(HashSet<String>, HashSet<String>)>> = Mutex::new(None);

fn set_weight(unit: &str, w: u32) -> bool {
    Command::new("systemctl").args(["--user", "set-property", "--runtime", unit, &format!("CPUWeight={w}"), &format!("IOWeight={w}")])
        .stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Linux slows a whole app unit through cgroup weights (unprivileged and fully reversible, unlike nice).
pub fn slow(p: &Proc, on: bool) -> bool { slow_pid(p.pid, p.unit.as_deref(), on) }
pub fn slow_pid(pid: i32, unit: Option<&str>, on: bool) -> bool {
    let Some(unit) = unit else {
        // ponytail: test apps outside a unit use nice, which only root can undo; real apps always have a unit
        return unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, if on { 19 } else { 0 }) == 0 };
    };
    let mut g = UNITS.lock().unwrap_or_else(|e| e.into_inner());
    let (slowed, reset) = g.get_or_insert_with(Default::default);
    if on {
        if slowed.contains(unit) { return true }
        reset.remove(unit);
        let ok = set_weight(unit, 1);
        if ok { slowed.insert(unit.to_string()); }
        ok
    } else {
        if reset.contains(unit) { return true }
        slowed.remove(unit);
        reset.insert(unit.to_string());
        set_weight(unit, 100) // the default weight
    }
}

// ponytail: Wayland has no portable "frontmost app"; a frozen app is resumed with `caffai off` or by keeping it.
pub fn front_app() -> Option<String> { None }

/// Battery temperature in °C from the power supply class (tenths of a degree), if the battery reports one.
pub fn battery_temp() -> Option<f64> {
    std::fs::read_dir("/sys/class/power_supply").ok()?.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("BAT"))
        .find_map(|e| std::fs::read_to_string(e.path().join("temp")).ok()?.trim().parse::<f64>().ok())
        .map(|t| t / 10.0)
}

/// Linux has no equivalent of `pmset disablesleep`: logind's lid inhibitor is a normal inhibitor, so nothing to check.
pub fn sleep_disabled() -> Option<bool> { None }

pub fn notify_now(msg: &str) {
    let _ = std::process::Command::new("notify-send").args(["caffai", msg]).spawn().map(|mut c| { std::thread::spawn(move || { let _ = c.wait(); }); });
}
