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

pub fn install(helper: &Path, allowed: &[String]) -> Res<()> {
    if !helper.is_file() { return Err(format!("helper binary not found at {}", helper.display())) }
    let dest = format!("{INSTALL_DIR}/caffai-lid");
    let args: String = std::iter::once(dest.clone()).chain(allowed.iter().cloned()).map(|a| format!("    <string>{}</string>\n", xml_escape(&a))).collect();
    let plist = format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{LID_LABEL}</string>
  <key>ProgramArguments</key><array>
{args}  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
</dict></plist>
"#);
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
    #[test]
    fn shell_quote() { assert_eq!(super::q("/a/it's"), "'/a/it'\\''s'"); }
}
