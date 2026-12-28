use caffai::duration::{parse_duration, parse_seconds, UntilSpec};
use caffai::focus::{self, load_ledger, restore_orphans, PROTECTED};
use caffai::lid;
use caffai::profiles::{Profiles, TEMPLATE};
use caffai::proto::{describe, until_text, Req, Resp, SessionSpec, Status};
use caffai::server;
use caffai::sys;
use caffai::usage;
use caffai::util::*;
use std::collections::{BTreeSet, HashMap};
use std::process::{exit, Command, Stdio};

fn die(msg: &str, code: i32) -> ! {
    eprintln!("caffai: {msg}");
    exit(code)
}

const BOOL_FLAGS: [&str; 8] = ["lid", "json", "no-fallback", "quiet", "q", "help", "due", "hook"];

// The flags each command accepts: one table for parsing and for shell completions.
const COMMON: &[&str] = &["keep", "pause", "others", "display", "lid", "floor", "no-fallback"];
const ON_FLAGS: &[&str] = &["keep", "pause", "others", "display", "lid", "floor", "no-fallback", "profile"];
const FOCUS_FLAGS: &[&str] = &["keep", "pause", "others", "display", "lid", "floor", "no-fallback", "for"];
const SIGNAL_FLAGS: &[&str] = &["ttl", "hook", "quiet", "q", "no-fallback"];
const STATUS_FLAGS: &[&str] = &["json", "quiet", "q"];
const LOG_FLAGS: &[&str] = &["since", "json"];
const HOOKS_FLAGS: &[&str] = &["wait"];
const USAGE_FLAGS: &[&str] = &["json", "sleep", "pick", "due"];

fn flags_of(cmd: &str) -> &'static [&'static str] {
    match cmd {
        "on" => ON_FLAGS,
        "focus" => FOCUS_FLAGS,
        "run" | "watch" | "lid" | "profile" => COMMON,
        "signal" => SIGNAL_FLAGS,
        "status" | "st" => STATUS_FLAGS,
        "log" => LOG_FLAGS,
        "hooks" => HOOKS_FLAGS,
        "usage" => USAGE_FLAGS,
        _ => &[],
    }
}

/// Words and --flags. Boolean flags take no value; others take the next word or --key=value.
/// A flag the command doesn't have is an error (with a suggestion), never silently ignored.
/// `--` ends the flags: everything after it is a plain word, so `caffai on -- -5m` is a bad duration, not an endless session.
fn parse_args(args: &[String], allowed: &[&str]) -> (Vec<String>, HashMap<String, String>) {
    let (mut pos, mut f, mut i) = (vec![], HashMap::new(), 0);
    while i < args.len() {
        let a = &args[i];
        if a == "--" { pos.extend(args[i + 1..].iter().cloned()); break }
        if a.starts_with('-') && a.len() > 1 {
            let key = a.trim_start_matches('-');
            let (name, inline) = match key.split_once('=') { Some((k, v)) => (k, Some(v.to_string())), None => (key, None) };
            if name == "help" { cmd_help(); exit(0) }
            if !allowed.contains(&name) {
                let near = allowed.iter().min_by_key(|n| edit_distance(name, n)).filter(|n| edit_distance(name, n) <= 2);
                let mut msg = format!("unknown flag {a}");
                match near {
                    Some(n) => msg += &format!(". Did you mean --{n}?"),
                    None if allowed.is_empty() => msg += ". This command takes no flags",
                    None => msg += &format!(". Flags here: {}", allowed.iter().map(|n| format!("--{n}")).collect::<Vec<_>>().join(" ")),
                }
                if !a.starts_with("--") { msg += ". (A value that starts with - goes after --)" }
                die(&msg, 2)
            }
            if let Some(v) = inline { f.insert(name.to_string(), v); }
            else if BOOL_FLAGS.contains(&name) { f.insert(name.to_string(), "1".into()); }
            else if i + 1 < args.len() && !args[i + 1].starts_with("--") { f.insert(name.to_string(), args[i + 1].clone()); i += 1 }
            else { die(&format!("--{name} needs a value"), 2) }
        } else {
            pos.push(a.clone())
        }
        i += 1
    }
    (pos, f)
}

fn spawn_serve() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

/// Talks to the background engine, starting it if it isn't running.
fn call(r: &Req, no_fallback: bool) -> Resp {
    if let Some(resp) = server::send(r) { return resp }
    if no_fallback { die("caffai isn't running (--no-fallback)", 3) }
    spawn_serve();
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Some(resp) = server::send(r) { return resp }
    }
    die("couldn't start the caffai background process", 3)
}

fn current_status() -> Status {
    if let Some(s) = server::send(&Req::cmd("status")).and_then(|r| r.status) { return s }
    let n = restore_orphans();
    if n > 0 { println!("restored {n} process{} left over from an earlier run", if n == 1 { "" } else { "es" }) }
    Status { helper: sys::lid_ready(), ..Default::default() }
}

fn profiles() -> Profiles {
    let p = Profiles::load(&std::env::current_dir().unwrap_or_default());
    for w in &p.warnings { eprintln!("caffai: {w}") }
    p
}

fn list(s: &str) -> Vec<String> { s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect() }

fn apply_flags(s: &mut SessionSpec, f: &HashMap<String, String>) {
    if let Some(k) = f.get("keep") { s.keep = list(k) }
    if let Some(k) = f.get("pause") { s.pause = list(k) }
    if let Some(o) = f.get("others") {
        if !["leave", "slow", "freeze"].contains(&o.as_str()) { die("--others is leave, slow or freeze", 2) }
        s.others = o.clone();
    }
    if let Some(d) = f.get("display") {
        if !["sleep", "awake"].contains(&d.as_str()) { die("--display is sleep or awake", 2) }
        s.display_awake = d == "awake";
    }
    if f.contains_key("lid") { s.lid = true }
    if let Some(n) = f.get("floor") {
        match n.parse::<i64>() { Ok(v) if (0..=100).contains(&v) => s.floor = Some(v), _ => die("--floor is 0 to 100", 2) }
    }
}

fn duration(words: &[String]) -> UntilSpec {
    let text = words.join(" ");
    let Some((u, rolled)) = parse_duration(&text, now()) else {
        die(&format!("can't read '{text}' as a duration. Try 90m, 1h30, until 6pm, quiet 10m or signal agent"), 2)
    };
    if rolled { println!("that time has already passed today, so it means tomorrow") }
    u
}

fn start_session(mut spec: SessionSpec, f: &HashMap<String, String>) {
    let mut note = None;
    if !spec.keep.is_empty() {
        if let Some(host) = sys::hosting_app(std::process::id() as i32, &sys::list_procs()) {
            if !spec.keep.iter().any(|k| focus::matches(&host, k)) {
                note = Some(format!("also keeping {host}, which is running this command"));
                spec.keep.push(host); // never slow the terminal that runs this command
            }
        }
    }
    let r = call(&Req { spec: Some(spec), by: Some("terminal".into()), ..Req::cmd("start") }, f.contains_key("no-fallback"));
    if !r.ok { die(&r.msg, 1) }
    println!("{}", r.msg);
    if let Some(n) = note { println!("{n}") }
}

// MARK: commands

fn cmd_status(a: &[String]) {
    let (_, f) = parse_args(a, STATUS_FLAGS);
    let s = current_status();
    // `caffai status -q`: no output, exit 0 when something is keeping the machine awake and 1 when not, for scripts
    if f.contains_key("q") || f.contains_key("quiet") { exit(if s.on { 0 } else { 1 }) }
    if f.contains_key("json") { println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default()); return }
    for l in describe(&s) { println!("{l}") }
    if !s.signals.is_empty() { println!("signals: {}", s.signals.join(", ")) }
}

fn cmd_on(a: &[String]) {
    let (pos, f) = parse_args(a, ON_FLAGS);
    let mut spec = SessionSpec::default();
    if let Some(p) = f.get("profile") { spec = profiles().spec(p).unwrap_or_else(|e| die(&e, 2)) }
    if !pos.is_empty() { spec.until = duration(&pos) }
    apply_flags(&mut spec, &f);
    start_session(spec, &f)
}

fn cmd_off() {
    match server::send(&Req::cmd("stop")) {
        Some(r) => println!("{}", r.msg),
        None => {
            let n = restore_orphans();
            println!("{}", if n > 0 { format!("off · restored {n} process{}", if n == 1 { "" } else { "es" }) } else { "already off".into() })
        }
    }
}

fn cmd_focus(a: &[String]) {
    let (pos, f) = parse_args(a, FOCUS_FLAGS);
    if pos.is_empty() { die("usage: caffai focus <app>... [--others slow|freeze|leave] [--for 2h | --for \"quiet 10m\"] [--lid]", 2) }
    let mut spec = SessionSpec { until: UntilSpec { minutes: Some(10), ..UntilSpec::of("quiet") }, keep: pos, ..Default::default() };
    if let Some(d) = f.get("for") { spec.until = duration(&[d.clone()]) }
    apply_flags(&mut spec, &f);
    start_session(spec, &f)
}

fn cmd_run(a: &[String]) {
    let Some(dd) = a.iter().position(|x| x == "--").filter(|d| d + 1 < a.len()) else { die("usage: caffai run [--display awake] -- <command> [args...]", 2) };
    let (_, f) = parse_args(&a[..dd], COMMON);
    let cmd = &a[dd + 1..];
    let mut child = Command::new(&cmd[0]).args(&cmd[1..]).spawn().unwrap_or_else(|e| die(&format!("can't run {}: {e}", cmd[0]), 1));
    let pid = child.id() as i32;
    let mut spec = SessionSpec { until: UntilSpec { pid: Some(pid), ..UntilSpec::of("pid") }, profile: Some(format!("run {}", cmd[0])), ..Default::default() };
    apply_flags(&mut spec, &f);
    let r = call(&Req { spec: Some(spec), by: Some(format!("run {}", cmd[0])), ..Req::cmd("start") }, false);
    if r.ok { println!("awake while {} runs · pid {pid}", cmd[0]) } else { eprintln!("caffai: {}", r.msg) }
    unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) }; // Ctrl-C goes to the command; we just report how it ended
    let st = child.wait();
    if let Some(s) = server::send(&Req::cmd("status")).and_then(|r| r.status) {
        if s.spec.is_some_and(|sp| sp.until.pid == Some(pid)) { server::send(&Req::cmd("stop")); }
    }
    println!("done · back to normal sleep");
    use std::os::unix::process::ExitStatusExt;
    exit(match st { Ok(s) => s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)), Err(_) => 1 })
}

fn cmd_watch(a: &[String]) {
    let (pos, f) = parse_args(a, COMMON);
    if pos.len() < 2 { die("usage: caffai watch app <name> | file <path> | pid <number>", 2) }
    let target = pos[1..].join(" ");
    let until = match pos[0].as_str() {
        "app" => UntilSpec { name: Some(target), ..UntilSpec::of("app") },
        "file" => {
            let path = if let Some(r) = target.strip_prefix("~/") { home().join(r) } else { std::env::current_dir().unwrap_or_default().join(&target) };
            if !path.exists() { die(&format!("no file at {}", path.display()), 2) }
            UntilSpec { name: Some(path.display().to_string()), ..UntilSpec::of("file") }
        }
        "pid" => UntilSpec { pid: Some(target.parse().unwrap_or_else(|_| die("pid must be a number", 2))), ..UntilSpec::of("pid") },
        _ => die("watch what? app, file or pid", 2),
    };
    let mut spec = SessionSpec { until, ..Default::default() };
    apply_flags(&mut spec, &f);
    start_session(spec, &f)
}

fn cmd_lid(a: &[String]) {
    let (pos, f) = parse_args(a, COMMON);
    match pos.first().map(String::as_str) {
        Some("install") if cfg!(target_os = "macos") => {
            let Some((h, allowed)) = lid::helper_paths() else { die("can't find caffai-lid next to this program", 1) };
            let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok()).map(|p| p.display().to_string()).unwrap_or_default();
            if lid::is_temporary(&me, &home().display().to_string()) {
                die("this copy of caffai is in a temporary place (a disk image, Downloads or a temp folder), which goes away. Move caffai.app to Applications, open it from there, then run this again", 1)
            }
            println!("installing the lid helper. macOS will ask for your administrator password.");
            lid::install(&h, &allowed).unwrap_or_else(|e| die(&e, 1));
            println!("installed. Closed-lid mode is ready: caffai lid on")
        }
        Some("uninstall") if cfg!(target_os = "macos") => {
            lid::uninstall().unwrap_or_else(|e| die(&e, 1));
            println!("removed. Sleep behaves normally again.")
        }
        Some("install" | "uninstall") => println!("nothing to install on Linux: caffai uses logind's lid switch inhibitor"),
        Some(w @ ("on" | "off")) => {
            let s = current_status();
            let mut spec = s.spec.unwrap_or_default();
            spec.lid = w == "on";
            if !s.on && !spec.lid { println!("already off"); return }
            start_session(spec, &f)
        }
        Some("status") | None => {
            let s = current_status();
            if cfg!(target_os = "macos") {
                println!("helper: {}", lid::state().describe());
                match lid::helper_current() {
                    Some(true) => println!("helper version: matches this build"),
                    Some(false) => println!("helper version: differs from this build (caffai lid install updates it)"),
                    None => {}
                }
            } else {
                println!("helper: {}", if sys::lid_ready() { "logind (nothing to install)" } else { "systemd-inhibit not found" });
            }
            println!("lid mode: {}", if s.spec.is_some_and(|x| x.lid) { "on" } else { "off" })
        }
        _ => die("usage: caffai lid on | off | install | uninstall | status", 2),
    }
}

/// The session id in the JSON that Claude Code gives its hooks on stdin.
fn hook_session() -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Hook { session_id: String }
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) { return None } // typed by hand: nothing to wait for
    serde_json::from_reader::<_, Hook>(std::io::stdin().lock()).ok().map(|h| h.session_id)
}

fn cmd_signal(a: &[String]) {
    let (pos, f) = parse_args(a, SIGNAL_FLAGS);
    let Some(name) = pos.first().cloned() else { die("usage: caffai signal <name> [on|off] [--ttl 2m] [--hook]", 2) };
    let on = pos.get(1).is_none_or(|x| x != "off");
    let ttl = match f.get("ttl") { Some(t) => parse_seconds(t).filter(|s| *s > 0).unwrap_or_else(|| die("--ttl like 90s or 3m", 2)), None => 120 };
    // the caller's profile of that name (resolved here, in the caller's folder), used if this starts a session
    let p = Profiles::load(&std::env::current_dir().unwrap_or_default());
    let spec = p.tables.contains_key(&name).then(|| p.spec(&name).ok()).flatten();
    let from = f.contains_key("hook").then(hook_session).flatten();
    let r = call(&Req { spec, name: Some(name), on: Some(on), ttl: Some(ttl), from, ..Req::cmd("signal") }, false);
    if !r.ok { die(&r.msg, 1) }
    if !f.contains_key("quiet") && !f.contains_key("q") { println!("{}", r.msg) }
}

fn cmd_profile(a: &[String]) {
    let (pos, f) = parse_args(a, COMMON);
    let p = profiles();
    match pos.first().map(String::as_str) {
        Some("list") | None => {
            for n in p.names() { println!("{n:<10} {}", p.spec(&n).map(|s| until_text(&s.until)).unwrap_or_else(|_| "invalid".into())) }
            if let Some(pf) = &p.project_file { println!("project file: {}", pf.display()) }
        }
        Some("names") => { for n in p.names() { println!("{n}") } } // one per line, for shell completion
        Some("show") => {
            let name = pos.get(1).unwrap_or_else(|| die("usage: caffai profile show <name>", 2));
            let s = p.spec(name).unwrap_or_else(|e| die(&e, 1));
            println!("until: {}\ndisplay: {}\nlid: {}\nkeep: {}\nothers: {}\npause: {}\nbattery floor: {}",
                until_text(&s.until), if s.display_awake { "awake" } else { "may sleep" }, s.lid, s.keep.join(", "), s.others,
                s.pause.join(", "), s.floor.map(|x| x.to_string()).unwrap_or_else(|| "default".into()));
        }
        Some("edit") => {
            let u = profiles_path();
            if let Some(d) = u.parent() { let _ = std::fs::create_dir_all(d); }
            if !u.exists() { let _ = std::fs::write(&u, TEMPLATE); }
            match std::env::var("EDITOR").ok().filter(|e| !e.is_empty()) {
                Some(ed) => { let _ = Command::new("sh").args(["-c", &format!("{ed} \"$1\""), "sh", &u.display().to_string()]).status(); }
                None => { let _ = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).args(if cfg!(target_os = "macos") { vec!["-t"] } else { vec![] }).arg(&u).status(); }
            }
        }
        Some("use") => start_profile(pos.get(1).unwrap_or_else(|| die("usage: caffai profile use <name>", 2)), &f),
        _ => die("usage: caffai profile list | names | show <name> | edit | use <name>", 2),
    }
}

fn start_profile(name: &str, f: &HashMap<String, String>) {
    let mut spec = profiles().spec(name).unwrap_or_else(|e| die(&e, 2));
    apply_flags(&mut spec, f);
    start_session(spec, f)
}

fn cmd_why() {
    let lines = sys::why_lines();
    if lines.is_empty() { println!("nothing is keeping this {MACHINE} awake. It will sleep when idle."); return }
    println!("these are keeping the {MACHINE} awake:");
    for l in lines { println!("  {l}") }
}

fn cmd_doctor() {
    let c = Config::load();
    let s = current_status();
    let serving = server::running();
    println!("caffai {VERSION} · developer {NAME}");
    println!("background process: {}", if serving { "running" } else { "not running (starts when needed)" });
    println!("session: {}", describe(&s)[0]);
    let l = load_ledger();
    let names: BTreeSet<&str> = l.iter().map(|e| e.name.as_str()).collect();
    println!("ledger: {} process{} slowed or paused{}", l.len(), if l.len() == 1 { "" } else { "es" },
        if l.is_empty() { String::new() } else { format!(" → {}", names.into_iter().collect::<Vec<_>>().join(", ")) });
    println!("lid: {}", if cfg!(target_os = "macos") { lid::state().describe() } else if sys::lid_ready() { "ready" } else { "systemd-inhibit not found" });
    if cfg!(target_os = "macos") {
        match lid::helper_current() {
            Some(true) => println!("lid helper: matches this build"),
            Some(false) => println!("lid helper: differs from this build: run caffai lid install"),
            None => {}
        }
    }
    let bad = caffai::safety::Limits::parse(&std::fs::read_to_string(config_toml_path()).unwrap_or_default()).1;
    let limits = caffai::safety::Limits::load();
    println!("limits: closed lid ends above {:.0}°C battery temperature, after {}, below {}% battery or at thermal \"{}\"; signals {}",
        limits.max_temp, if limits.lid_max > 0 { fmt_left(limits.lid_max) } else { "no cap".into() }, limits.lid_floor,
        sys::thermal_name(limits.lid_heat), if limits.signals.is_empty() { "any name".to_string() } else { limits.signals.join(", ") });
    println!("lid open: ends above {:.0}°C battery temperature or at thermal \"{}\" (0°C = off)", limits.open_temp, sys::thermal_name(limits.open_heat));
    for w in bad { println!("  warning: {w}") }
    match sys::power() { Some((p, ac)) => println!("battery: {p}% {} · floor {}%", if ac { "on power" } else { "on battery" }, c.floor), None => println!("battery: none") }
    println!("thermal: {}", sys::thermal_name(sys::heat()));
    let p = Profiles::load(&std::env::current_dir().unwrap_or_default());
    println!("profiles: {}{}", p.names().join(", "), p.project_file.map(|f| format!(" · project {}", f.display())).unwrap_or_default());
    for w in p.warnings { println!("  warning: {w}") }
}

fn cmd_log(a: &[String]) {
    let (_, f) = parse_args(a, LOG_FLAGS);
    let since = match f.get("since") {
        Some(s) => parse_seconds(s).filter(|n| *n > 0).map(|s| now() - s).unwrap_or_else(|| die("--since like 90m or 1d", 2)),
        None => i64::MIN,
    };
    let Ok(text) = std::fs::read_to_string(log_path()) else { if !f.contains_key("json") { println!("no history yet") } return };
    for line in text.lines() {
        let Ok(d) = serde_json::from_str::<HashMap<String, String>>(line) else { continue };
        let Some(t) = d.get("t").and_then(|t| parse_iso(t)).filter(|t| *t >= since) else { continue };
        if f.contains_key("json") { println!("{line}"); continue }
        println!("{}  {:<6} {}", strftime(t, "%b %e %H:%M"), d.get("event").map(String::as_str).unwrap_or(""), d.get("detail").map(String::as_str).unwrap_or(""));
    }
}

fn cmd_usage(a: &[String]) {
    let (_, f) = parse_args(a, USAGE_FLAGS);
    if let Some(v) = f.get("sleep") {
        if !["on", "off"].contains(&v.as_str()) { die("--sleep is on or off", 2) }
        set_config("sleepOnLimit", (v == "on").into()).unwrap_or_else(|e| die(&e, 1));
        println!("sleep on limit: {v}");
        return;
    }
    if let Some(v) = f.get("pick") {
        let picked = if v == "auto" { vec![] } else { list(v) };
        let known = usage::ids();
        if let Some(x) = picked.iter().find(|x| !known.contains(x)) { die(&format!("no agent '{x}'. Pick from {} or auto", known.join(", ")), 2) }
        set_config("agents", picked.clone().into()).unwrap_or_else(|e| die(&e, 1));
        if picked.is_empty() { println!("working on: auto") }
        else { println!("working on: {}", picked.iter().map(|id| usage::name(id)).collect::<Vec<_>>().join(", ")) }
        return;
    }
    // an agent's CLI may exit before we finish writing to it: that must not kill us
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let s = if f.contains_key("due") { usage::refresh() } else { usage::snapshot() };
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    if f.contains_key("json") { println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default()); return }
    if s.agents.is_empty() { println!("no agents logged in"); return }
    let cell = |w: Option<&usage::Window>| w.map(|w| {
        let back = w.resets_at.map(|r| format!(" · resets {}", strftime(r, if r - now() < 86400 { "%H:%M" } else { "%a %H:%M" }))).unwrap_or_default();
        format!("{:.0}%{back}", w.left)
    }).unwrap_or_else(|| "-".into());
    let picked = Config::load().agents;
    println!("  {:<14} {:<24} {}", "agent", "5h left", "week left");
    for a in &s.agents {
        let of = |label: &str| a.windows.iter().find(|w| w.label == label);
        let mark = if picked.contains(&a.id) { "*" } else { " " };
        match &a.error {
            Some(e) => println!("{mark} {:<14} {e}", a.name),
            None => {
                let month = of("month").map(|w| format!("  month {}", cell(Some(w)))).unwrap_or_default();
                let note = a.note.as_ref().map(|n| format!("  ({n})")).unwrap_or_default();
                println!("{mark} {:<14} {:<24} {}{month}{note}", a.name, cell(of("5h")), cell(of("week")));
            }
        }
    }
    let working = if picked.is_empty() { String::new() } else { format!(" · working on {}", picked.iter().map(|id| usage::name(id)).collect::<Vec<_>>().join(", ")) };
    println!("sleep on limit: {}{working}", if Config::load().sleep_on_limit { "on" } else { "off" });
}

/// Claude Code's status line command: keeps the live limits it is handed, and shows them.
fn cmd_statusline() {
    let mut text = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut text);
    let Some(w) = usage::providers::record_statusline(&text) else { return };
    println!("{} left", w.iter().map(|w| format!("{} {:.0}%", w.label, w.left)).collect::<Vec<_>>().join(" · "));
}

/// The temperature limits in use and what the sensors read now, for Settings and scripts.
fn cmd_limits() {
    let l = caffai::safety::Limits::load();
    println!("{}", serde_json::json!({
        "maxTemp": l.max_temp, "openTemp": l.open_temp,
        "lidHeat": sys::thermal_name(l.lid_heat), "openHeat": sys::thermal_name(l.open_heat),
        "temp": sys::temp_c(), "heat": sys::thermal_name(sys::heat()),
    }));
}

fn cmd_apps() {
    let names: BTreeSet<String> = sys::list_procs().into_iter().filter_map(|p| p.app).filter(|a| !PROTECTED.contains(&norm(a).as_str())).collect();
    for n in names { println!("{n}") }
}

fn cmd_hooks(a: &[String]) {
    let (pos, f) = parse_args(a, HOOKS_FLAGS);
    match pos.first().map(String::as_str) {
        Some("claude-code") => {
            // While the agent waits for an approval nothing else signals, so the Notification hook decides what happens then:
            // keep the session for --wait (default 20m), or end it at once with --wait off.
            let wait = f.get("wait").map(String::as_str).unwrap_or("20m");
            let notify = if wait == "off" {
                "caffai signal agent off --hook -q".to_string()
            } else {
                let secs = parse_seconds(wait).filter(|s| (1..=caffai::safety::MAX_TTL).contains(s)).unwrap_or_else(|| die("--wait is a time up to 1h like 20m, or off", 2));
                format!("caffai signal agent --ttl {secs}s --hook -q")
            };
            eprintln!("{}", if wait == "off" { "caffai: when the agent waits for approval, the session ends at once (--wait 20m keeps it instead)".to_string() }
                      else { format!("caffai: when the agent waits for approval, the session stays for {wait} (--wait off ends it at once)") });
            eprintln!("caffai: statusLine gives caffai Claude's live limits; it replaces a status line you already have");
            println!(r#"{{
  "statusLine": {{ "type": "command", "command": "caffai statusline" }},
  "hooks": {{
    "UserPromptSubmit": [{{ "hooks": [{{ "type": "command", "command": "caffai signal agent --ttl 3m --hook -q" }}] }}],
    "PostToolUse":      [{{ "hooks": [{{ "type": "command", "command": "caffai signal agent --ttl 3m --hook -q" }}] }}],
    "Notification":     [{{ "matcher": "permission_prompt|elicitation_dialog|elicitation_url_dialog", "hooks": [{{ "type": "command", "command": "{notify}" }}] }}],
    "Stop":             [{{ "hooks": [{{ "type": "command", "command": "caffai signal agent off --hook -q" }}] }}]
  }}
}}"#);
        }
        Some("shell") => println!(r#"# caffai from any script or agent wrapper
caffai run -- your-command --args     # awake while one command runs, back to normal when it ends

caffai signal job --ttl 3m -q         # starts a session if none is running; call it at least every 3 minutes
caffai signal job off -q              # when the job is done (if the calls just stop, the session ends 3 minutes later)"#),
        _ => die("usage: caffai hooks claude-code [--wait 20m|off] | shell", 2),
    }
}

const COMMANDS: [&str; 20] = ["status", "usage", "statusline", "limits", "on", "off", "run", "watch", "lid", "focus", "profile", "signal", "why", "doctor", "log", "apps", "hooks", "completions", "about", "help"];

const SUBS: &[(&str, &[&str])] = &[
    ("lid", &["on", "off", "install", "uninstall", "status"]), ("profile", &["list", "names", "show", "edit", "use"]),
    ("watch", &["app", "file", "pid"]), ("hooks", &["claude-code", "shell"]), ("completions", &["zsh", "bash", "fish"]),
];
const VALUES: &[(&str, &[&str])] = &[("others", &["slow", "freeze", "leave"]), ("display", &["sleep", "awake"]), ("sleep", &["on", "off"])];
const PROFILE_NAMES: &str = "caffai profile names 2>/dev/null";

fn dashed(c: &str) -> String { flags_of(c).iter().map(|f| if f.len() == 1 { format!("-{f}") } else { format!("--{f}") }).collect::<Vec<_>>().join(" ") }

/// Completion scripts built from the same tables the parser uses, so a new flag is completed the day it exists.
fn completions(shell: &str) -> Option<String> {
    let cmds = COMMANDS.join(" ");
    let mut o = String::new();
    // the body shared by bash and zsh: what to offer for the word being typed
    let branch = |zsh: bool| -> String {
        let offer = |words: &str| if zsh { format!("compadd -- {words}") } else { format!("COMPREPLY=($(compgen -W \"{words}\" -- \"$cur\"))") };
        let second_word = if zsh { "(( CURRENT == 3 ))" } else { "[ \"$COMP_CWORD\" -eq 2 ]" };
        let mut s = String::from(if zsh { "  case $prev in\n" } else { "  case \"$prev\" in\n" });
        for (k, v) in VALUES { s += &format!("    --{k}) {}; return ;;\n", offer(&v.join(" "))) }
        s += "  esac\n";
        s += if zsh { "  case $cmd in\n" } else { "  case \"$cmd\" in\n" };
        for c in COMMANDS {
            let has_subs = SUBS.iter().find(|x| x.0 == c);
            if flags_of(c).is_empty() && has_subs.is_none() { continue }
            match has_subs {
                Some((_, subs)) => s += &format!("    {c}) if {second_word}; then {}; else {}; fi ;;\n", offer(&subs.join(" ")), offer(&dashed(c))),
                None => s += &format!("    {c}) {} ;;\n", offer(&dashed(c))),
            }
        }
        s += "  esac\n";
        s
    };
    match shell {
        "bash" => {
            o += &format!("_caffai() {{\n  local cur=${{COMP_WORDS[COMP_CWORD]}} prev=${{COMP_WORDS[COMP_CWORD-1]}} cmd=${{COMP_WORDS[1]}}\n");
            o += &format!("  if [ \"$COMP_CWORD\" -eq 1 ]; then\n    COMPREPLY=($(compgen -W \"{cmds} $({PROFILE_NAMES})\" -- \"$cur\")); return\n  fi\n");
            o += &branch(false);
            o += "}\ncomplete -F _caffai caffai\n";
        }
        "zsh" => {
            o += "#compdef caffai\n_caffai() {\n  local cmd=$words[2] prev=$words[CURRENT-1]\n";
            o += &format!("  if (( CURRENT == 2 )); then\n    compadd -- {cmds} ${{(f)\"$({PROFILE_NAMES})\"}}\n    return\n  fi\n");
            o += &branch(true);
            o += "}\n_caffai \"$@\"\n";
        }
        "fish" => {
            o += &format!("complete -c caffai -f\ncomplete -c caffai -n '__fish_use_subcommand' -a '{cmds}'\n");
            o += &format!("complete -c caffai -n '__fish_use_subcommand' -a '({PROFILE_NAMES})'\n");
            for c in COMMANDS {
                for f in flags_of(c) {
                    let vals = VALUES.iter().find(|v| v.0 == *f).map(|v| format!(" -xa '{}'", v.1.join(" "))).unwrap_or_default();
                    let flag = if f.len() == 1 { format!("-s {f}") } else { format!("-l {f}") };
                    o += &format!("complete -c caffai -n '__fish_seen_subcommand_from {c}' {flag}{vals}\n");
                }
                if let Some((_, subs)) = SUBS.iter().find(|x| x.0 == c) { o += &format!("complete -c caffai -n '__fish_seen_subcommand_from {c}' -a '{}'\n", subs.join(" ")) }
            }
        }
        _ => return None,
    }
    Some(o)
}

fn cmd_completions(a: &[String]) {
    match a.first().and_then(|s| completions(s)) {
        Some(s) => print!("{s}"),
        None => die("usage: caffai completions zsh|bash|fish", 2),
    }
}

fn cmd_help() {
    println!(r#"caffai {VERSION} · keep your {MACHINE} awake, from the menu bar or the terminal

caffai                          what is on, and until when
caffai on [90m | until 6pm]     stay awake (until you stop it, by default)
caffai off                      back to normal sleep
caffai run -- <cmd>             stay awake while a command runs
caffai watch app|file|pid <x>   stay awake while an app runs, a file grows, a process lives
caffai lid on|off|install       keep running with the lid closed (macOS needs a root helper)
caffai focus <apps...>          focus run: keep these apps working, slow the rest
caffai <profile>                start a profile: agent build download present overnight
caffai profile list|show|edit   manage profiles (~/.config/caffai/profiles.toml)
caffai signal <name> [on|off]   named signal for hooks; ends a "signal <name>" session when it lapses
caffai usage [--pick ids|auto]  agent limits left (--sleep on|off)
caffai statusline               live limits from Claude Code (see hooks claude-code)
caffai limits                   temperature limits and current reading
caffai why                      what is keeping the {MACHINE} awake right now
caffai doctor                   check the helper, ledger and config
caffai log [--since 1h]         session history
caffai hooks claude-code        hook snippet for coding agents

flags: --keep "A,B" --others slow|freeze|leave --pause "A" --display awake|sleep --lid --floor 20 --json

Developed by {NAME} · {WEBSITE}"#);
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = argv.first().filter(|c| !c.starts_with("--") || *c == "--help" || *c == "--version").cloned() else {
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
        return cmd_status(&argv); // `caffai`, `caffai --json`, `caffai -q`
    };
    let rest = &argv[1..];
    if cmd != "serve" {
        // like any Unix tool, end quietly when the reader goes away (`caffai | head -1`); serve keeps ignoring it
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    match cmd.as_str() {
        "status" | "st" => cmd_status(rest),
        "on" => cmd_on(rest),
        "off" => cmd_off(),
        "run" => cmd_run(rest),
        "watch" => cmd_watch(rest),
        "lid" => cmd_lid(rest),
        "focus" => cmd_focus(rest),
        "profile" => cmd_profile(rest),
        "signal" => cmd_signal(rest),
        "why" => cmd_why(),
        "doctor" => cmd_doctor(),
        "log" => cmd_log(rest),
        "apps" => cmd_apps(),
        "usage" => cmd_usage(rest),
        "statusline" => cmd_statusline(),
        "limits" => cmd_limits(),
        "hooks" => cmd_hooks(rest),
        "completions" => cmd_completions(rest),
        "about" | "version" | "--version" | "-v" => println!("caffai {VERSION}\nDeveloped by {NAME} · {WEBSITE}"),
        "help" | "--help" | "-h" => cmd_help(),
        "serve" => server::serve(),
        _ => {
            let names = Profiles::load(&std::env::current_dir().unwrap_or_default()).names();
            if names.contains(&cmd) { return start_profile(&cmd, &parse_args(rest, COMMON).1) }
            let mut msg = format!("no command or profile named '{cmd}'");
            if let Some(b) = COMMANDS.iter().map(|s| s.to_string()).chain(names).min_by_key(|n| edit_distance(&cmd, n)) {
                if edit_distance(&cmd, &b) <= 2.max(cmd.chars().count() / 3) { msg += &format!(". Did you mean 'caffai {b}'?") }
            }
            die(&msg, 2)
        }
    }
}
