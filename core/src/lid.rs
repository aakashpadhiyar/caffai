//! macOS: install and remove `caffai-lid`, the root helper that runs `pmset disablesleep` while a
//! "caffai lid" assertion is held. Both steps ask for an administrator password through the standard prompt.
//! Linux needs none of this: logind's handle-lid-switch inhibitor keeps it running with the lid shut.
use crate::util::{home, support, Res, LID_LABEL};
use std::path::{Path, PathBuf};

pub const INSTALL_DIR: &str = "/Library/Application Support/caffai";

pub fn plist_path() -> String { format!("/Library/LaunchDaemons/{LID_LABEL}.plist") }

pub fn xml_escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }

/// Quote for the root shell: a path with a ' in it must not end the quoting.
pub fn q(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }

/// The helper binary to install, and the executables whose "caffai lid" assertion it will honour:
/// this `caffai`, plus the one inside any caffai.app next to it, around it, or installed.
pub fn helper_paths() -> Option<(PathBuf, Vec<String>)> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let dir = exe.parent()?.to_path_buf();
    let mut bundles = vec![dir.join("caffai.app"), PathBuf::from("/Applications/caffai.app"), home().join("Applications/caffai.app")];
    if let Some(b) = dir.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app")) { bundles.insert(1, b.to_path_buf()) }
    bundles.retain(|b| b.join("Contents/Resources/bin/caffai").exists());
    let helper = std::iter::once(dir.join("caffai-lid")).chain(bundles.iter().map(|b| b.join("Contents/Resources/caffai-lid"))).find(|p| p.is_file())?;
    let mut allowed = vec![exe.display().to_string()];
    for b in &bundles {
        let x = b.join("Contents/Resources/bin/caffai").canonicalize().map(|p| p.display().to_string()).unwrap_or_default();
        if !x.is_empty() && !allowed.contains(&x) { allowed.push(x) }
    }
    Some((helper, allowed))
}

pub fn plist_text(dest: &str, allowed: &[String]) -> String {
    let args: String = std::iter::once(dest.to_string()).chain(allowed.iter().cloned()).map(|a| format!("    <string>{}</string>\n", xml_escape(&a))).collect();
    format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{LID_LABEL}</string>
  <key>ProgramArguments</key><array>
{args}  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
</dict></plist>
"#)
}

/// The helper's arguments: its own path first, then every executable whose "caffai lid" assertion it honours.
pub fn plist_args(xml: &str) -> Vec<String> {
    let Some(start) = xml.find("<key>ProgramArguments</key>") else { return vec![] };
    let body = &xml[start..];
    let body = &body[..body.find("</array>").unwrap_or(body.len())];
    body.split("<string>").skip(1).filter_map(|s| s.split("</string>").next())
        .map(|s| s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")).collect()
}

/// The helper at `xml` will act on assertions held by `exe`. Compares whole paths, so /a/caffai doesn't match /a/caffai2.
pub fn trusts(xml: &str, exe: &str) -> bool { plist_args(xml).iter().skip(1).any(|a| a == exe) }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum HelperState { Missing, Untrusted, Stopped, Ready }

impl HelperState {
    pub fn key(self) -> &'static str {
        match self { HelperState::Missing => "missing", HelperState::Untrusted => "untrusted", HelperState::Stopped => "stopped", HelperState::Ready => "ready" }
    }
    pub fn describe(self) -> &'static str {
        match self {
            HelperState::Missing => "helper not installed (caffai lid install)",
            HelperState::Untrusted => "helper installed, but it doesn't trust this copy of caffai: the lid would not stay awake. Run: caffai lid install",
            HelperState::Stopped => "helper installed but not running. Run: caffai lid install",
            HelperState::Ready => "ready",
        }
    }
}

/// Whether closed-lid mode will really work for this copy of caffai. CAFFAI_LID_PLIST points tests at a fake plist
/// (and counts the helper as running, so a test never depends on the real daemon).
pub fn state() -> HelperState {
    #[cfg(target_os = "macos")]
    {
        let fake = std::env::var_os("CAFFAI_LID_PLIST");
        let path = fake.clone().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(plist_path);
        let Ok(xml) = std::fs::read_to_string(&path) else { return HelperState::Missing };
        let exe = crate::sys::proc_path(std::process::id() as i32);
        if !trusts(&xml, &exe) { return HelperState::Untrusted }
        let running = fake.is_some() || std::process::Command::new("/usr/bin/pgrep").args(["-x", "caffai-lid"]).output().map(|o| o.status.success()).unwrap_or(false);
        if running { HelperState::Ready } else { HelperState::Stopped }
    }
    #[cfg(not(target_os = "macos"))]
    { if crate::sys::lid_ready() { HelperState::Ready } else { HelperState::Missing } }
}

/// The installed helper is byte for byte the one that ships with this build. None if either can't be read.
pub fn helper_current() -> Option<bool> {
    let installed = std::fs::read(format!("{INSTALL_DIR}/caffai-lid")).ok()?;
    let bundled = std::fs::read(helper_paths()?.0).ok()?;
    Some(installed == bundled)
}

/// Run from a disk image, Downloads or a translocated copy: the paths the helper would trust go away with it.
pub fn is_temporary(path: &str, home: &str) -> bool {
    ["/tmp/", "/private/tmp/", "/var/folders/", "/private/var/folders/"].iter().any(|p| path.starts_with(p))
        || path.contains("/AppTranslocation/") || path.starts_with("/Volumes/") || path.starts_with(&format!("{home}/Downloads/"))
}

/// The test overrides mean "don't touch the real machine": installing or removing the root helper is the one thing that would.
fn refuse_in_tests() -> Res<()> {
    if std::env::var_os("CAFFAI_SUPPORT").is_some() || std::env::var_os("CAFFAI_LID_PLIST").is_some() {
        return Err("the lid helper can't be installed or removed while CAFFAI_SUPPORT or CAFFAI_LID_PLIST is set".into())
    }
    Ok(())
}

pub fn install(helper: &Path, allowed: &[String]) -> Res<()> {
    refuse_in_tests()?;
    if !helper.is_file() { return Err(format!("helper binary not found at {}", helper.display())) }
    let dest = format!("{INSTALL_DIR}/caffai-lid");
    let plist = plist_text(&dest, allowed);
    let tmp = support().join("lid.plist");
    std::fs::write(&tmp, plist).map_err(|e| e.to_string())?;
    let (pl, tmps, h) = (plist_path(), tmp.display().to_string(), helper.display().to_string());
    let r = admin(&format!(
        "mkdir -p {d} && cp {h} {dest} && chown root:wheel {dest} && chmod 755 {dest} \
         && cp {tmp} {pl} && chown root:wheel {pl} && chmod 644 {pl} \
         && (launchctl bootout system/{LID_LABEL} 2>/dev/null; launchctl bootstrap system {pl})",
        d = q(INSTALL_DIR), h = q(&h), dest = q(&dest), tmp = q(&tmps), pl = q(&pl)
    ));
    let _ = std::fs::remove_file(tmp);
    r
}

pub fn uninstall() -> Res<()> {
    refuse_in_tests()?;
    admin(&format!("launchctl bootout system/{LID_LABEL} 2>/dev/null; pmset -a disablesleep 0; rm -f {}; rm -rf {}", q(&plist_path()), q(INSTALL_DIR)))
}

fn admin(shell: &str) -> Res<()> {
    let esc = shell.replace('\\', "\\\\").replace('"', "\\\"");
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &format!("do shell script \"{esc}\" with administrator privileges")])
        .output().map_err(|e| e.to_string())?;
    if out.status.success() { return Ok(()) }
    let msg = String::from_utf8_lossy(&out.stderr);
    Err(if msg.contains("-128") { "cancelled".into() } else { format!("administrator step failed: {}", msg.trim()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_quote() { assert_eq!(q("/a/it's"), "'/a/it'\\''s'"); }

    #[test]
    fn trust_round_trip() {
        let allowed = vec!["/Applications/caffai.app/Contents/Resources/bin/caffai".to_string(), "/Users/a b/it's & <x>/caffai".to_string()];
        let xml = plist_text("/Library/Application Support/caffai/caffai-lid", &allowed);
        assert_eq!(plist_args(&xml)[0], "/Library/Application Support/caffai/caffai-lid");
        assert!(trusts(&xml, &allowed[0]) && trusts(&xml, &allowed[1]), "paths with spaces, quotes and markup survive");
        assert!(!trusts(&xml, "/opt/homebrew/Cellar/caffai/0.2.0/bin/caffai"), "a new Cellar path is a different copy");
        assert!(!trusts(&xml, "/Applications/caffai.app/Contents/Resources/bin/caffai2"), "whole paths only");
        assert!(!trusts(&xml, "/Library/Application Support/caffai/caffai-lid"), "the helper itself is not a trusted caller");
        assert!(!trusts("", "/x") && plist_args("garbage").is_empty());
    }

    #[test]
    fn temporary_places() {
        let h = "/Users/a";
        for p in ["/Volumes/caffai/caffai.app/Contents/Resources/bin/caffai", "/Users/a/Downloads/caffai.app/x", "/private/var/folders/x/AppTranslocation/A/d/caffai.app/x", "/tmp/x/caffai", "/private/tmp/claude/cf3/caffai"] { assert!(is_temporary(p, h), "{p}") }
        for p in ["/Applications/caffai.app/x", "/Users/a/Applications/caffai.app/x", "/opt/homebrew/Caskroom/caffai/0.1.0/caffai.app/x", "/Users/a/Work/caffai/build/caffai"] { assert!(!is_temporary(p, h), "{p}") }
    }

    /// Against a fake plist, so the real daemon and /Library are never involved.
    #[test]
    #[cfg(target_os = "macos")]
    fn state_follows_the_plist() {
        let dir = std::env::temp_dir().join(format!("caffai-lidtest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("lid.plist");
        std::env::set_var("CAFFAI_LID_PLIST", &f);
        assert_eq!(state(), HelperState::Missing);
        std::fs::write(&f, plist_text("/x/caffai-lid", &["/somewhere/else/caffai".into()])).unwrap();
        assert_eq!(state(), HelperState::Untrusted);
        let me = crate::sys::proc_path(std::process::id() as i32);
        std::fs::write(&f, plist_text("/x/caffai-lid", &[me])).unwrap();
        assert_eq!(state(), HelperState::Ready);
        std::env::remove_var("CAFFAI_LID_PLIST");
        let _ = std::fs::remove_dir_all(dir);
    }
}
