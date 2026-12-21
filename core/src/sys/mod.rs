//! Everything that differs between macOS and Linux. Each platform file provides the same functions:
//! Awake (a keep-awake hold, released on drop), held/why_lines, battery, thermal, clamshell_closed,
//! brightness/set_brightness, lid_ready, list_procs, proc_start, cpu_nanos, slow, front_app.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use mac::*;

use crate::util::{log_event, support};

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    /// Process start time. With the pid it names one process: pids get reused.
    pub start: i64,
    pub path: String,
    /// The app this process belongs to. None for anything caffai must never touch.
    pub app: Option<String>,
    /// Linux: the systemd unit (app-….scope) the app runs in. Slowing works on the whole unit there.
    pub unit: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Hold { System, Display, Lid }

/// Battery as the engine sees it. CAFFAI_FAKE_BATTERY=15 means 15% on battery, so tests can check the floor while plugged in.
pub fn power() -> Option<(i64, bool)> {
    match std::env::var("CAFFAI_FAKE_BATTERY") { Ok(v) => v.parse().ok().map(|p| (p, false)), Err(_) => battery() }
}

/// Thermal level as the engine sees it. CAFFAI_FAKE_HEAT=2 (serious) lets tests check the heat stop.
pub fn heat() -> u8 {
    std::env::var("CAFFAI_FAKE_HEAT").ok().and_then(|v| v.parse().ok()).unwrap_or_else(thermal)
}

pub fn thermal_name(level: u8) -> &'static str {
    ["nominal", "fair", "serious", "critical"][level.min(3) as usize]
}

pub fn freeze(pid: i32, on: bool) -> bool {
    unsafe { libc::kill(pid, if on { libc::SIGSTOP } else { libc::SIGCONT }) == 0 }
}

/// App hosting a process (walks up the parent chain). Used to keep the terminal that runs `caffai`.
pub fn hosting_app(pid: i32, procs: &[Proc]) -> Option<String> {
    let by: std::collections::HashMap<i32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut cur = pid;
    for _ in 0..64 {
        let p = by.get(&cur)?;
        if let Some(a) = &p.app { return Some(a.clone()) }
        cur = p.ppid;
    }
    None
}

/// Turns the built-in display down while the lid is shut in a lid session, and back to the user's level when it opens.
/// The saved level lives in a file, so a crash with the lid shut is undone at the next start (see focus::restore_orphans).
pub mod dimmer {
    use super::*;
    fn file() -> std::path::PathBuf { support().join("brightness") }

    pub fn follow(lid_closed: bool) { if lid_closed { dim() } else { restore() } }

    pub fn dim() {
        if file().exists() { return }
        let Some(b) = brightness().filter(|b| *b > 0.01) else { return };
        if std::fs::write(file(), b.to_string()).is_err() { return }
        if set_brightness(0.0) { log_event("dim", &format!("lid closed, brightness {b} saved")) } else { let _ = std::fs::remove_file(file()); }
    }

    pub fn restore() {
        let Some(b) = std::fs::read_to_string(file()).ok().and_then(|t| t.trim().parse::<f32>().ok()) else { return };
        if set_brightness(b) {
            let _ = std::fs::remove_file(file());
            log_event("dim", &format!("brightness restored to {b}"));
        }
    }
}
