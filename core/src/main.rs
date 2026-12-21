use caffai::duration::{parse_duration, parse_seconds, UntilSpec};
use caffai::focus::{self, load_ledger, restore_orphans, PROTECTED};
use caffai::lid;
use caffai::profiles::{Profiles, TEMPLATE};
use caffai::proto::{describe, until_text, Req, Resp, SessionSpec, Status};
use caffai::server;
use caffai::sys;
use caffai::util::*;
use std::collections::{BTreeSet, HashMap};
use std::process::{exit, Command, Stdio};

fn die(msg: &str, code: i32) -> ! {
    eprintln!("caffai: {msg}");
    exit(code)
}

const BOOL_FLAGS: [&str; 6] = ["lid", "json", "no-fallback", "quiet", "q", "help"];

/// Words and --flags. Boolean flags take no value; others take the next word or --key=value.
fn parse_args(args: &[String]) -> (Vec<String>, HashMap<String, String>) {
    let (mut pos, mut f, mut i) = (vec![], HashMap::new(), 0);
    while i < args.len() {
        let a = &args[i];
        if a.starts_with('-') && a.len() > 1 {
            let key = a.trim_start_matches('-');
            if let Some((k, v)) = key.split_once('=') { f.insert(k.to_string(), v.to_string()); }
            else if BOOL_FLAGS.contains(&key) { f.insert(key.to_string(), "1".into()); }
            else if i + 1 < args.len() { f.insert(key.to_string(), args[i + 1].clone()); i += 1 }
            else { die(&format!("--{key} needs a value"), 2) }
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
    let r = call(&Req { spec: Some(spec), ..Req::cmd("start") }, f.contains_key("no-fallback"));
    if !r.ok { die(&r.msg, 1) }
    println!("{}", r.msg);
    if let Some(n) = note { println!("{n}") }
}

// MARK: commands

fn cmd_status(a: &[String]) {
    let (_, f) = parse_args(a);
    let s = current_status();
    if f.contains_key("json") { println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default()); return }
    for l in describe(&s) { println!("{l}") }
    if !s.signals.is_empty() { println!("signals: {}", s.signals.join(", ")) }
}

fn cmd_on(a: &[String]) {
    let (pos, f) = parse_args(a);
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
    let (pos, f) = parse_args(a);
    if pos.is_empty() { die("usage: caffai focus <app>... [--others slow|freeze|leave] [--for 2h | --for \"quiet 10m\"] [--lid]", 2) }
    let mut spec = SessionSpec { until: UntilSpec { minutes: Some(10), ..UntilSpec::of("quiet") }, keep: pos, ..Default::default() };
    if let Some(d) = f.get("for") { spec.until = duration(&[d.clone()]) }
    apply_flags(&mut spec, &f);
    start_session(spec, &f)
}

fn cmd_run(a: &[String]) {
    let Some(dd) = a.iter().position(|x| x == "--").filter(|d| d + 1 < a.len()) else { die("usage: caffai run [--display awake] -- <command> [args...]", 2) };
    let (_, f) = parse_args(&a[..dd]);
    let cmd = &a[dd + 1..];
    let mut child = Command::new(&cmd[0]).args(&cmd[1..]).spawn().unwrap_or_else(|e| die(&format!("can't run {}: {e}", cmd[0]), 1));
    let pid = child.id() as i32;
    let mut spec = SessionSpec { until: UntilSpec { pid: Some(pid), ..UntilSpec::of("pid") }, profile: Some(format!("run {}", cmd[0])), ..Default::default() };
    apply_flags(&mut spec, &f);
    let r = call(&Req { spec: Some(spec), ..Req::cmd("start") }, false);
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
    let (pos, f) = parse_args(a);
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
    let (pos, f) = parse_args(a);
    match pos.first().map(String::as_str) {
        Some("install") if cfg!(target_os = "macos") => {
            let Some((h, allowed)) = lid::helper_paths() else { die("can't find caffai-lid next to this program", 1) };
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
            println!("helper: {}", if sys::lid_ready() { if cfg!(target_os = "macos") { "installed" } else { "logind (nothing to install)" } } else if cfg!(target_os = "macos") { "not installed (caffai lid install)" } else { "systemd-inhibit not found" });
            println!("lid mode: {}", if s.spec.is_some_and(|x| x.lid) { "on" } else { "off" })
        }
        _ => die("usage: caffai lid on | off | install | uninstall | status", 2),
    }
}

fn cmd_signal(a: &[String]) {
    let (pos, f) = parse_args(a);
    let Some(name) = pos.first().cloned() else { die("usage: caffai signal <name> [on|off] [--ttl 2m]", 2) };
    let on = pos.get(1).is_none_or(|x| x != "off");
    let ttl = match f.get("ttl") { Some(t) => parse_seconds(t).filter(|s| *s > 0).unwrap_or_else(|| die("--ttl like 90s or 3m", 2)), None => 120 };
    // the caller's profile of that name (resolved here, in the caller's folder), used if this starts a session
    let p = Profiles::load(&std::env::current_dir().unwrap_or_default());
    let spec = p.tables.contains_key(&name).then(|| p.spec(&name).ok()).flatten();
    let r = call(&Req { spec, name: Some(name), on: Some(on), ttl: Some(ttl), ..Req::cmd("signal") }, false);
    if !r.ok { die(&r.msg, 1) }
    if !f.contains_key("quiet") && !f.contains_key("q") { println!("{}", r.msg) }
}

fn cmd_profile(a: &[String]) {
    let (pos, f) = parse_args(a);
    let p = profiles();
    match pos.first().map(String::as_str) {
        Some("list") | None => {
            for n in p.names() { println!("{n:<10} {}", p.spec(&n).map(|s| until_text(&s.until)).unwrap_or_else(|_| "invalid".into())) }
            if let Some(pf) = &p.project_file { println!("project file: {}", pf.display()) }
        }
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
        _ => die("usage: caffai profile list | show <name> | edit | use <name>", 2),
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
    println!("lid: {}", if sys::lid_ready() { "ready" } else if cfg!(target_os = "macos") { "helper not installed" } else { "systemd-inhibit not found" });
    match sys::power() { Some((p, ac)) => println!("battery: {p}% {} · floor {}%", if ac { "on power" } else { "on battery" }, c.floor), None => println!("battery: none") }
    println!("thermal: {}", sys::thermal_name(sys::heat()));
    let p = Profiles::load(&std::env::current_dir().unwrap_or_default());
    println!("profiles: {}{}", p.names().join(", "), p.project_file.map(|f| format!(" · project {}", f.display())).unwrap_or_default());
    for w in p.warnings { println!("  warning: {w}") }
}

fn cmd_log(a: &[String]) {
    let (_, f) = parse_args(a);
    let since = f.get("since").and_then(|s| parse_seconds(s)).map(|s| now() - s).unwrap_or(i64::MIN);
    let Ok(text) = std::fs::read_to_string(log_path()) else { println!("no history yet"); return };
    for line in text.lines() {
        let Ok(d) = serde_json::from_str::<HashMap<String, String>>(line) else { continue };
        let Some(t) = d.get("t").and_then(|t| parse_iso(t)).filter(|t| *t >= since) else { continue };
        println!("{}  {:<6} {}", strftime(t, "%b %e %H:%M"), d.get("event").map(String::as_str).unwrap_or(""), d.get("detail").map(String::as_str).unwrap_or(""));
    }
}

fn cmd_apps() {
    let names: BTreeSet<String> = sys::list_procs().into_iter().filter_map(|p| p.app).filter(|a| !PROTECTED.contains(&norm(a).as_str())).collect();
    for n in names { println!("{n}") }
}

fn cmd_hooks(a: &[String]) {
    if a.first().map(String::as_str) != Some("claude-code") { die("usage: caffai hooks claude-code", 2) }
    println!(r#"{{
  "hooks": {{
    "UserPromptSubmit": [{{ "hooks": [{{ "type": "command", "command": "caffai signal agent --ttl 3m -q" }}] }}],
    "PostToolUse":      [{{ "hooks": [{{ "type": "command", "command": "caffai signal agent --ttl 3m -q" }}] }}],
    "Stop":             [{{ "hooks": [{{ "type": "command", "command": "caffai signal agent off -q" }}] }}]
  }}
}}"#);
}

const COMMANDS: [&str; 17] = ["status", "on", "off", "run", "watch", "lid", "focus", "profile", "signal", "why", "doctor", "log", "apps", "hooks", "completions", "about", "help"];

fn cmd_completions(a: &[String]) {
    let cmds = COMMANDS.join(" ");
    match a.first().map(String::as_str) {
        Some("zsh") => println!("#compdef caffai\n_arguments '1: :({cmds})'"),
        Some("bash") => println!("_caffai() {{ COMPREPLY=($(compgen -W \"{cmds}\" -- \"${{COMP_WORDS[1]}}\")); }}\ncomplete -F _caffai caffai"),
        Some("fish") => println!("complete -c caffai -f -a \"{cmds}\""),
        _ => die("usage: caffai completions zsh|bash|fish", 2),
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
        return cmd_status(&argv); // `caffai`, `caffai --json`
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
        "hooks" => cmd_hooks(rest),
        "completions" => cmd_completions(rest),
        "about" | "version" | "--version" | "-v" => println!("caffai {VERSION}\nDeveloped by {NAME} · {WEBSITE}"),
        "help" | "--help" | "-h" => cmd_help(),
        "serve" => server::serve(),
        _ => {
            let names = Profiles::load(&std::env::current_dir().unwrap_or_default()).names();
            if names.contains(&cmd) { return start_profile(&cmd, &parse_args(rest).1) }
            let mut msg = format!("no command or profile named '{cmd}'");
            if let Some(b) = COMMANDS.iter().map(|s| s.to_string()).chain(names).min_by_key(|n| edit_distance(&cmd, n)) {
                if edit_distance(&cmd, &b) <= 2.max(cmd.chars().count() / 3) { msg += &format!(". Did you mean 'caffai {b}'?") }
            }
            die(&msg, 2)
        }
    }
}
