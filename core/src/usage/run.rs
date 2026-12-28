//! Running another agent's CLI without letting it hang us, and one authenticated GET through curl.
use crate::util::{home, support, Res};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Where agent CLIs live. The menu bar app starts with a bare PATH, so the usual install folders are added.
/// CAFFAI_AGENT_PATH replaces the whole list, so tests can't reach a real CLI.
fn dirs() -> Vec<PathBuf> {
    if let Some(p) = std::env::var_os("CAFFAI_AGENT_PATH") { return std::env::split_paths(&p).collect() }
    let h = home();
    let mut v: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    v.extend([".local/bin", ".opencode/bin", ".grok/bin", ".kimi-code/bin", ".bun/bin", ".npm-global/bin", ".cargo/bin"].iter().map(|d| h.join(d)));
    v.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].iter().map(PathBuf::from));
    if let Ok(nodes) = std::fs::read_dir(h.join(".nvm/versions/node")) { v.extend(nodes.flatten().map(|e| e.path().join("bin"))) }
    v
}

pub fn find(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = super::expand(name);
        return p.is_file().then_some(p);
    }
    dirs().into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

fn timeout() -> u64 { std::env::var("CAFFAI_AGENT_TIMEOUT").ok().and_then(|v| v.parse().ok()).unwrap_or(30) }

/// Runs `exe`, writes `input`, and returns stdout. With `until`, stdin stays open and we stop at the first line
/// containing it (a server that never exits on its own). The whole process group is killed afterwards.
pub fn run(exe: &Path, args: &[&str], input: &str, until: Option<&str>) -> Res<String> {
    let path = std::env::join_paths(dirs()).unwrap_or_default();
    let mut child = Command::new(exe).args(args).env("PATH", path).env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .current_dir(support()) // never a project folder, whose settings the CLI might load
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .process_group(0).spawn().map_err(|e| format!("couldn't run {}: {e}", exe.display()))?;
    let mut stdin = child.stdin.take();
    if let Some(s) = stdin.as_mut() { let _ = s.write_all(input.as_bytes()); }
    if until.is_none() { stdin = None }
    let out = child.stdout.take().ok_or("no output pipe")?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out.take(1 << 20)).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() { break }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(timeout());
    let (mut text, mut late) = (String::new(), false);
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                text.push_str(&line);
                text.push('\n');
                if until.is_some_and(|u| line.contains(u)) { break }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => { late = true; break }
        }
    }
    drop(stdin);
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let _ = child.wait();
    let name = exe.file_name().and_then(|n| n.to_str()).unwrap_or("command");
    if late { return Err(format!("{name} took longer than {}s", timeout())) }
    if text.trim().is_empty() { return Err(format!("{name} gave no answer")) }
    Ok(text)
}

/// GET with a bearer key. The key goes to curl on stdin, so it never shows in the process list, and
/// redirects are not followed, so it only reaches the address given.
pub fn get(url: &str, key: &str) -> Res<(u16, String)> {
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\') { return Err("invalid key".into()) }
    let curl = find("curl").ok_or("curl is needed to read this agent's usage")?;
    let cfg = format!("url = \"{url}\"\nheader = \"Authorization: Bearer {key}\"\nheader = \"Accept: application/json\"\n");
    let text = run(&curl, &["-q", "-sS", "-m", "15", "-w", "\n%{http_code}", "-K", "-"], &cfg, None)?;
    let (body, code) = text.trim_end().rsplit_once('\n').unwrap_or(("", text.trim_end()));
    match code.trim().parse::<u16>() {
        Ok(c) if c > 0 => Ok((c, body.to_string())),
        _ => Err("couldn't reach the usage server".into()),
    }
}
