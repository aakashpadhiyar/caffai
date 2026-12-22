//! caffai-lid (macOS): tiny root daemon. While a process whose executable is on the allow-list holds an assertion
//! named "caffai lid", it runs `pmset -a disablesleep 1`; the moment that assertion is gone (session ended,
//! crash) it runs `pmset -a disablesleep 0`. It accepts no other input.
//! Usage: caffai-lid [--dry] <allowed executable>...

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("caffai-lid is only needed on macOS; Linux uses logind's lid switch inhibitor");
}

#[cfg(target_os = "macos")]
fn main() {
    use caffai::sys::{held, proc_path, root_bool};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    static STOP: AtomicBool = AtomicBool::new(false);
    extern "C" fn on_signal(_: libc::c_int) { STOP.store(true, Ordering::SeqCst) }

    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--version") { println!("caffai-lid {}", env!("CARGO_PKG_VERSION")); return }
    let dry = args.first().is_some_and(|a| a == "--dry");
    if dry { args.remove(0); }
    let allowed: std::collections::HashSet<String> = args.into_iter().collect();

    let run = |a: &[&str]| {
        if dry { println!("[dry] /usr/bin/pmset {}", a.join(" ")); return }
        let _ = std::process::Command::new("/usr/bin/pmset").args(a).status();
    };
    let set_disabled = |on: bool| run(&["-a", "disablesleep", if on { "1" } else { "0" }]);
    let lid_held = || held().iter().any(|h| h.name == "caffai lid" && allowed.contains(&proc_path(h.pid)));

    // Never leave the Mac unable to sleep: reset on exit, and on start (KeepAlive restarts us after a kill).
    for sig in [libc::SIGTERM, libc::SIGINT] { unsafe { libc::signal(sig, on_signal as *const () as libc::sighandler_t) }; }
    set_disabled(false);
    let (mut disabled, mut sleep_at) = (false, None::<Instant>); // 20 s after a closed-lid session ends, sleep if the lid is still shut
    while !STOP.load(Ordering::SeqCst) {
        let h = lid_held();
        if h && !disabled { disabled = true; sleep_at = None; set_disabled(true) }
        else if !h && disabled {
            disabled = false;
            set_disabled(false);
            if root_bool("AppleClamshellState") && root_bool("AppleClamshellCausesSleep") { sleep_at = Some(Instant::now() + Duration::from_secs(20)) }
        }
        if let Some(at) = sleep_at {
            if h || !root_bool("AppleClamshellState") { sleep_at = None } // new session or lid opened: cancel
            else if Instant::now() >= at { sleep_at = None; run(&["sleepnow"]) }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    set_disabled(false);
}
