use crate::duration::parse_duration;
use crate::proto::SessionSpec;
use crate::util::{home, now, profiles_path, Res};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use toml::Value;

pub const BUILTIN: &str = r#"
[profile.agent]
display = "sleep"
until = "4h"
battery_floor = 20

[profile.build]
display = "sleep"
until = "signal build"

[profile.download]
display = "sleep"
until = "2h"

[profile.present]
display = "awake"
until = "2h"

[profile.overnight]
display = "sleep"
until = "08:00"
battery_floor = 30
"#;

pub const TEMPLATE: &str = r#"# caffai profiles. Keys you set here override the built-ins of the same name.
# A .caffai.toml in a project folder overrides this file for that project.
#
# [profile.agent]
# keep     = ["Visual Studio Code", "ChatGPT", "Terminal"]   # Focus Run
# others   = "slow"            # leave | slow | freeze
# pause    = ["Dropbox"]       # frozen while Focus Run is on
# display  = "sleep"           # sleep | awake
# lid      = true              # macOS needs: caffai lid install
# until    = "quiet 10m"       # 2h | 18:30 | quiet 10m | signal agent
# battery_floor = 20           # end below this percent on battery
# hot      = "end"             # end | warn when running hot
"#;

const KNOWN: [&str; 8] = ["until", "display", "lid", "others", "hot", "keep", "pause", "battery_floor"];

#[derive(Default)]
pub struct Profiles {
    /// profile name → its keys, later files overriding earlier ones key by key
    pub tables: BTreeMap<String, toml::value::Table>,
    pub warnings: Vec<String>,
    pub project_file: Option<PathBuf>,
}

impl Profiles {
    /// Built-ins, then ~/.config/caffai/profiles.toml, then the nearest .caffai.toml above `cwd` (up to home).
    pub fn load(cwd: &Path) -> Profiles {
        let mut p = Profiles::default();
        p.merge(BUILTIN, "built-in");
        let user = profiles_path();
        if let Ok(t) = std::fs::read_to_string(&user) { p.merge(&t, &user.display().to_string()) }
        let home = home();
        for dir in cwd.ancestors() {
            let f = dir.join(".caffai.toml");
            if let Ok(t) = std::fs::read_to_string(&f) {
                p.merge(&t, &f.display().to_string());
                p.project_file = Some(f);
                break;
            }
            if dir == home { break }
        }
        p
    }

    pub fn merge(&mut self, text: &str, label: &str) {
        let v: Value = match text.parse() { Ok(v) => v, Err(e) => return self.warnings.push(format!("{label}: {e}")) };
        let Some(profiles) = v.get("profile").and_then(Value::as_table) else { return };
        for (name, t) in profiles {
            match t.as_table() {
                Some(t) => self.tables.entry(name.clone()).or_default().extend(t.clone()),
                None => self.warnings.push(format!("{label}: profile.{name} should be a [profile.{name}] table")),
            }
        }
    }

    pub fn names(&self) -> Vec<String> { self.tables.keys().cloned().collect() }

    pub fn spec(&self, name: &str) -> Res<SessionSpec> {
        let t = self.tables.get(name).ok_or_else(|| format!("no profile named '{name}'"))?;
        let mut s = SessionSpec { profile: Some(name.into()), ..Default::default() };
        let bad = |what: &str| format!("profile {name}: {what}");
        let str_of = |k: &str| -> Res<Option<String>> {
            t.get(k).map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(&format!("{k} should be text in quotes")))).transpose()
        };
        let list_of = |k: &str| -> Res<Option<Vec<String>>> {
            t.get(k).map(|v| {
                v.as_array().and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
                    .ok_or_else(|| bad(&format!("{k} should be a list like [\"App\"]")))
            }).transpose()
        };
        if let Some(k) = t.keys().find(|k| !KNOWN.contains(&k.as_str())) {
            // mouse nudge and Drive Alive aren't built yet: say so instead of ignoring the key
            return Err(bad(&format!("'{k}' is not supported yet")));
        }
        if let Some(u) = str_of("until")? {
            s.until = parse_duration(&u, now()).ok_or_else(|| bad(&format!("bad until '{u}'")))?.0;
        }
        if let Some(d) = str_of("display")? {
            if !["sleep", "awake"].contains(&d.as_str()) { return Err(bad("display is sleep or awake")) }
            s.display_awake = d == "awake";
        }
        if let Some(v) = t.get("lid") { s.lid = v.as_bool().ok_or_else(|| bad("lid is true or false"))? }
        if let Some(o) = str_of("others")? {
            if !["leave", "slow", "freeze"].contains(&o.as_str()) { return Err(bad("others is leave, slow or freeze")) }
            s.others = o;
        }
        if let Some(h) = str_of("hot")? {
            if !["end", "warn"].contains(&h.as_str()) { return Err(bad("hot is end or warn")) }
            s.hot = h;
        }
        if let Some(k) = list_of("keep")? { s.keep = k }
        if let Some(p) = list_of("pause")? { s.pause = p }
        if let Some(v) = t.get("battery_floor") { s.floor = Some(v.as_integer().ok_or_else(|| bad("battery_floor is a number"))?) }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_keys() {
        let mut p = Profiles::default();
        p.merge("[profile.x]\nkeep = [\"A b\", \"C\"]   # trailing comment\nlid = true\nbattery_floor = 25\nuntil = \"quiet 5m\"\ndisplay = \"awake\"\n", "test");
        let s = p.spec("x").unwrap();
        assert!(s.keep == ["A b", "C"] && s.lid && s.floor == Some(25) && s.display_awake && s.until.minutes == Some(5));
        p.merge("[profile.bad]\nmouse = \"nudge\"\n", "test");
        assert!(p.spec("bad").unwrap_err().contains("not supported"));
        p.merge("oops", "test");
        assert_eq!(p.warnings.len(), 1, "broken file is reported, not fatal");
    }

    #[test]
    fn later_files_override_key_by_key() {
        let mut p = Profiles::default();
        p.merge(BUILTIN, "built-in");
        p.merge("[profile.agent]\ndisplay = \"awake\"\n", "user");
        let s = p.spec("agent").unwrap();
        assert!(s.display_awake && s.floor == Some(20), "display overridden, floor kept");
        assert!(p.names().contains(&"overnight".to_string()));
    }
}
