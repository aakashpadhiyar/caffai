#!/bin/sh
# End-to-end checks of the caffai command line against a throw-away engine.
#   tests/cli.sh [path/to/caffai]        default: build/caffai
#
# Safe to run next to your own caffai: the binary is copied to a fresh temp folder, which the root lid helper
# does not trust, and the engine, config, profiles and history all live in that folder. It never installs the
# lid helper, never turns on `pmset disablesleep`, and ignores your real apps (CAFFAI_APP_ROOTS points nowhere).
set -u
SRC=${1:-"$(dirname "$0")/../build/caffai"}
[ -x "$SRC" ] || { echo "no binary at $SRC (run ./build.sh first)"; exit 2; }

# Only run binaries that refuse to install or remove the lid helper under the test overrides. An older build doesn't,
# and one stray `caffai lid install` from a test run rewrites the real root helper's allow-list.
strings "$SRC" 2>/dev/null | grep -q 'while CAFFAI_SUPPORT or CAFFAI_LID_PLIST is set' || { echo "$SRC predates the lid-install guard: refusing to run the suite with it"; exit 2; }

T=$(mktemp -d "${TMPDIR:-/tmp}/caffai-cli.XXXXXX"); T=$(cd "$T" && pwd -P)   # resolved: the engine's command line has the real path, and cleanup finds it by that
cp "$SRC" "$T/caffai"
C="$T/caffai"
mkdir -p "$T/support" "$T/cfg/caffai" "$T/work"
export CAFFAI_SUPPORT="$T/support" CAFFAI_APP_ROOTS=/nonexistent/ XDG_CONFIG_HOME="$T/cfg"
export CAFFAI_NO_NOTIFY=1 CAFFAI_CHECK_EVERY=1 CAFFAI_LID_PLIST="$T/no-such.plist"
# fixed readings: a low battery or a hot Mac must not fail the suite
export CAFFAI_FAKE_BATTERY=80 CAFFAI_FAKE_HEAT=0 CAFFAI_FAKE_TEMP=30; unset CAFFAI_FAKE_LID CAFFAI_FAKE_SLEEPDISABLED
cd "$T/work" || exit 2

assertions() { pmset -g assertions 2>/dev/null | grep -c 'caffai' ; }
sleepflag()  { pmset -g 2>/dev/null | awk '/SleepDisabled/ {print $2}'; }
BEFORE_ASSERT=$(assertions); BEFORE_SLEEP=$(sleepflag)

PASS=0; FAIL=0
ok()   { PASS=$((PASS+1)); }
bad()  { FAIL=$((FAIL+1)); echo "FAIL: $1"; [ -n "${2:-}" ] && echo "      $2"; }
# check "name" expected-exit cmd...   (output goes to $OUT)
OUT=""
run()  { OUT=$("$@" 2>&1); RC=$?; }
check(){ n=$1; want=$2; shift 2; run "$@"; if [ "$RC" -eq "$want" ]; then ok; else bad "$n" "exit $RC, wanted $want: $OUT"; fi; }
has()  { case "$OUT" in *"$2"*) ok;; *) bad "$1" "no '$2' in: $OUT";; esac; }
hasnt(){ case "$OUT" in *"$2"*) bad "$1" "unexpected '$2' in: $OUT";; *) ok;; esac; }
# wait up to $1 seconds for `caffai status -q` to exit with $2 (0 on, 1 off)
waitfor() { i=0; while [ $i -lt $(($1*10)) ]; do "$C" status -q; [ $? -eq $2 ] && return 0; sleep 0.1; i=$((i+1)); done; return 1; }
reset() { "$C" off >/dev/null 2>&1; waitfor 3 1; : >"$T/support/log.jsonl"; rm -f "$T/support/log.jsonl.1" "$T"/fake-*; export CAFFAI_FAKE_BATTERY=80 CAFFAI_FAKE_HEAT=0 CAFFAI_FAKE_TEMP=30; unset CAFFAI_FAKE_LID; rm -f "$T/cfg/caffai/config.toml"; }
# the engine reads CAFFAI_FAKE_* once, when it starts: restart it whenever a test changes them
engine_restart() { reset; pkill -f "$T/caffai serve" 2>/dev/null; i=0; while pgrep -f "$T/caffai serve" >/dev/null && [ $i -lt 30 ]; do sleep 0.1; i=$((i+1)); done; }
lastlog() { "$C" log --json 2>/dev/null | tail -${1:-1}; }

cleanup() {
  "$C" off >/dev/null 2>&1
  pkill -f "$T/caffai serve" 2>/dev/null
  sleep 0.5
  rm -rf "$T"
}
trap cleanup EXIT

echo "== basics"
check "version" 0 "$C" --version;                 has "version text" "caffai 0."
check "help" 0 "$C" help;                         has "help lists on" "caffai on"
check "about" 0 "$C" about;                       has "about credit" "Aakash Padhiyar"
check "unknown command" 2 "$C" onn;               has "did you mean" "Did you mean"
check "status when off" 0 "$C" status;            has "sleeps normally" "sleeps normally"
check "status -q off" 1 "$C" status -q
check "bare caffai is status" 0 "$C"
check "head doesn't panic" 0 sh -c "\"$C\" help | head -1"; hasnt "no panic" "panicked"

echo "== durations and the CLI contract"
check "on 10m" 0 "$C" on 10m;                     has "until" "awake"
check "status -q on" 0 "$C" status -q
check "json is valid" 0 sh -c "\"$C\" status --json | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d[\"on\"]'"
check "off" 0 "$C" off;                           waitfor 3 1 && ok || bad "off ends the session"
check "on 1d" 0 "$C" on 1d;                       has "a day" "tomorrow"
reset
check "on until tomorrow 9am" 0 "$C" on "until tomorrow 9am"; has "tomorrow" "09:00 tomorrow"
reset
check "on 40d refused" 2 "$C" on 40d
check "on 0m refused" 2 "$C" on 0m
check "on -- -5m refused" 2 "$C" on -- -5m;       has "bad duration" "can't read"
check "on nonsense refused" 2 "$C" on banana
check "typo flag refused" 2 "$C" on 10m --flor 50;  has "suggests" "Did you mean --floor"
check "flag without value" 2 "$C" on 10m --floor --lid
check "flag on a command without it" 2 "$C" status --floor 5
check "--help anywhere" 0 "$C" on --help
"$C" status -q && bad "a refused command must not start anything"
reset

echo "== signals"
check "ttl too long" 1 "$C" signal agent --ttl 9999h;   has "bounded" "between 1 second and 1h"
check "ttl zero" 2 "$C" signal agent --ttl 0s
check "ttl negative" 2 "$C" signal agent --ttl -- -5s
"$C" status -q && bad "refused signals start nothing"
check "signal on" 0 "$C" signal agent --ttl 2s -q;       waitfor 2 0 && ok || bad "signal starts a session"
check "status names the signal" 0 "$C" status;           has "by signal" "agent"
waitfor 6 1 && ok || bad "a lapsed signal ends the session"
lastlog 5 > "$T/l"; OUT=$(cat "$T/l"); has "lapse is logged as a safety stop" '"event":"safety"'
reset
"$C" signal agent --ttl 60s -q; "$C" signal agent off -q
waitfor 3 1 && ok || bad "explicit off ends the session"
lastlog 5 > "$T/l"; OUT=$(cat "$T/l"); hasnt "explicit off isn't a safety stop" '"event":"safety"'; has "explicit off is logged as ended" "ended"
reset
printf 'signals = ["agent"]\n' > "$T/cfg/caffai/config.toml"
check "allow-listed signal ok" 0 "$C" signal agent --ttl 30s -q
check "other signal refused" 1 "$C" signal build --ttl 30s -q; has "names the allow-list" "allow-list"
reset

echo "== stops: battery, heat, temperature, lid cap"
engine_restart
echo 80 > "$T/fake-battery"; export CAFFAI_FAKE_BATTERY=@"$T/fake-battery"
check "starts with a good battery" 0 "$C" on 10m --floor 20
echo 12 > "$T/fake-battery"; waitfor 5 1 && ok || bad "battery floor ends the session"
check "won't start under the floor" 1 "$C" on 10m --floor 20;   has "says why" "below the 20% floor"
lastlog 3 > "$T/l"; OUT=$(cat "$T/l"); has "floor logged" "battery"
engine_restart
echo 80 > "$T/fake-battery"; export CAFFAI_FAKE_BATTERY=@"$T/fake-battery"
echo 0 > "$T/fake-heat"; export CAFFAI_FAKE_HEAT=@"$T/fake-heat"
"$C" on 10m --floor 20 >/dev/null; waitfor 2 0 && ok || bad "starts when fine"
echo 3 > "$T/fake-heat"; waitfor 5 1 && ok || bad "heat ends the session"
lastlog 3 > "$T/l"; OUT=$(cat "$T/l"); has "heat logged" "thermal"
engine_restart
echo 80 > "$T/fake-battery"; export CAFFAI_FAKE_BATTERY=@"$T/fake-battery"
echo 0 > "$T/fake-heat"; export CAFFAI_FAKE_HEAT=@"$T/fake-heat"
echo 1 > "$T/fake-lid"; export CAFFAI_FAKE_LID=@"$T/fake-lid"
echo 30.0 > "$T/fake-temp"; export CAFFAI_FAKE_TEMP=@"$T/fake-temp"
check "lid session starts (helper may be missing: it warns, it doesn't refuse)" 0 "$C" on 10m --lid
waitfor 2 0 && ok || bad "lid session is on"
echo 48.5 > "$T/fake-temp"; waitfor 5 1 && ok || bad "a hot battery ends a closed-lid session"
lastlog 3 > "$T/l"; OUT=$(cat "$T/l"); has "temperature logged" "°C"
engine_restart
echo 80 > "$T/fake-battery"; export CAFFAI_FAKE_BATTERY=@"$T/fake-battery"; echo 1 > "$T/fake-lid"; export CAFFAI_FAKE_LID=@"$T/fake-lid"
printf 'lid_max = "2s"\n' > "$T/cfg/caffai/config.toml"
"$C" on 10m --lid >/dev/null; waitfor 1 0 && ok || bad "lid session starts for the cap test"
waitfor 8 1 && ok || bad "the lid cap ends the session even with time left"
lastlog 3 > "$T/l"; OUT=$(cat "$T/l"); has "cap logged" "closed"
engine_restart
printf 'max_temp = "hot"\nbogus = 1\n' > "$T/cfg/caffai/config.toml"
check "doctor reports bad config" 0 "$C" doctor;   has "bad value" "max_temp";  has "unknown key" "bogus"
reset

echo "== temperature with the lid open, and limits from Settings"
engine_restart
echo 30.0 > "$T/fake-temp"; export CAFFAI_FAKE_TEMP=@"$T/fake-temp"
"$C" on 10m --floor 0 >/dev/null; waitfor 2 0 && ok || bad "starts cool"
echo 48.0 > "$T/fake-temp"; sleep 2; "$C" status -q && ok || bad "48 is fine with the lid open"
echo 51.0 > "$T/fake-temp"; waitfor 5 1 && ok || bad "a hot battery ends a lid-open session too"
echo '{"openTemp":55,"maxTemp":42}' > "$T/support/config.json"
"$C" on 10m --floor 0 >/dev/null; sleep 2; "$C" status -q && ok || bad "a higher limit from Settings is used"
check "limits" 0 "$C" limits; has "open limit" '"openTemp":55'; has "closed limit" '"maxTemp":42'; has "reads the sensor" '"temp":51'
run "$C" doctor; has "doctor shows the limits in use" "above 42°C"
rm -f "$T/support/config.json"; export CAFFAI_FAKE_TEMP=30

echo "== lid warning clears once the helper is fixed"
engine_restart
export CAFFAI_LID_PLIST="$T/later.plist" CAFFAI_FAKE_SLEEPDISABLED=1
"$C" on 5m --lid --floor 0 >/dev/null 2>&1; run "$C" status; has "warns while the helper is missing" "warning:"
printf '<plist><dict><key>ProgramArguments</key><array><string>x</string><string>%s</string></array></dict></plist>\n' "$C" > "$T/later.plist"
sleep 3; run "$C" status; has "sees the new helper" "helper ready"; hasnt "drops the old warning" "warning:"
engine_restart; rm -f "$T/later.plist"; export CAFFAI_LID_PLIST="$T/no-such.plist"; unset CAFFAI_FAKE_SLEEPDISABLED

echo "== log-only heat, heat levels, lid floor, a helper that does nothing"
# $1 heat, $2 battery %, $3 battery °C, $4 lid (1 shut); then `caffai on` with the rest
rig() {
  engine_restart
  echo "$1" > "$T/fake-heat"; echo "$2" > "$T/fake-battery"; echo "$3" > "$T/fake-temp"; echo "$4" > "$T/fake-lid"
  export CAFFAI_FAKE_HEAT=@"$T/fake-heat" CAFFAI_FAKE_BATTERY=@"$T/fake-battery" CAFFAI_FAKE_TEMP=@"$T/fake-temp" CAFFAI_FAKE_LID=@"$T/fake-lid"
}
stays() { sleep 2; "$C" status -q && ok || bad "$1"; }
ends()  { waitfor 5 1 && ok || bad "$1"; }
printf '[profile.warm]\nhot = "warn"\nuntil = "10m"\n' > "$T/cfg/caffai/profiles.toml"
rig 0 80 30 0; "$C" warm >/dev/null 2>&1; echo 3 > "$T/fake-heat"; stays "log-only: the heat level doesn't end it"
run "$C" log; has "log-only: the heat is logged" "thermal state serious"
rig 0 80 30 1; "$C" warm --lid >/dev/null 2>&1; echo 48 > "$T/fake-temp"; ends "log-only never covers the temperature limit"
rm -f "$T/cfg/caffai/profiles.toml"

rig 0 80 30 0; echo 'open_heat = "critical"' > "$T/cfg/caffai/config.toml"
"$C" on 10m >/dev/null; echo 2 > "$T/fake-heat"; stays "open_heat critical lets serious pass"
echo 3 > "$T/fake-heat"; ends "open_heat critical still ends at critical"
rig 0 80 30 1; echo 'lid_heat = "serious"' > "$T/cfg/caffai/config.toml"
"$C" on 10m --lid >/dev/null 2>&1; echo 1 > "$T/fake-heat"; stays "lid_heat serious lets fair pass"
echo 2 > "$T/fake-heat"; ends "lid_heat serious ends at serious"
rig 0 80 30 1; "$C" on 10m --lid --floor 20 >/dev/null 2>&1; stays "lid session on at 80%"; echo 29 > "$T/fake-battery"; ends "a closed lid on battery stops below 30%"

rig 0 80 30 0; echo '{"openTemp":0}' > "$T/support/config.json"
"$C" on 10m >/dev/null; echo 60 > "$T/fake-temp"; stays "0 turns the temperature limit off"
rm -f "$T/support/config.json"

engine_restart
export CAFFAI_LID_PLIST="$T/later.plist" CAFFAI_FAKE_SLEEPDISABLED=0
printf '<plist><dict><key>ProgramArguments</key><array><string>x</string><string>%s</string></array></dict></plist>\n' "$C" > "$T/later.plist"
"$C" on 10m --lid --floor 0 >/dev/null 2>&1; sleep 8; run "$C" status; has "a helper that leaves sleep on is reported" "didn't respond"
engine_restart; rm -f "$T/later.plist"; export CAFFAI_LID_PLIST="$T/no-such.plist"; unset CAFFAI_FAKE_SLEEPDISABLED

echo "== update keeps the end time"
"$C" on 30m >/dev/null
python3 - "$C" "$T" <<'PY' || bad "update over the socket"
import json, os, socket, subprocess, sys
c, t = sys.argv[1], sys.argv[2]
def call(req):
    s = socket.socket(socket.AF_UNIX); s.connect(os.path.join(t, "support", "ctl.sock"))
    s.sendall((json.dumps(req) + "\n").encode()); data = s.makefile().readline(); s.close(); return json.loads(data)
st = call({"cmd": "status"})["status"]
until = st["untilText"]; spec = st["spec"]
spec["displayAwake"] = True
r = call({"cmd": "update", "spec": spec})
assert r["ok"], r
st2 = call({"cmd": "status"})["status"]
assert st2["spec"]["displayAwake"] is True, "display change not applied"
assert st2["on"], "update must not stop the session"
assert st2["untilText"].split("(")[0] == until.split("(")[0], (until, st2["untilText"])
r = call({"cmd": "stop"}); assert r["ok"]
r = call({"cmd": "update", "spec": spec}); assert not r["ok"] and "nothing is running" in r["msg"], r
PY
[ $? -eq 0 ] && ok
reset

echo "== update refuses a lid session the safety rules wouldn't start"
engine_restart
echo 80 > "$T/fake-battery"; export CAFFAI_FAKE_BATTERY=@"$T/fake-battery"
echo 1 > "$T/fake-lid"; export CAFFAI_FAKE_LID=@"$T/fake-lid"     # the closed-lid floor applies once the lid is closed
"$C" on 30m --floor 20 >/dev/null
echo 25 > "$T/fake-battery"     # above this session's floor (20), below the closed-lid floor (30)
sleep 1.5
"$C" status -q && ok || bad "a 25% battery doesn't end a session whose floor is 20"
python3 - "$T" <<'PY' || bad "update with the lid on under the closed-lid floor"
import json, os, socket, sys
def call(req):
    s = socket.socket(socket.AF_UNIX); s.connect(os.path.join(sys.argv[1], "support", "ctl.sock"))
    s.sendall((json.dumps(req) + "\n").encode()); data = s.makefile().readline(); s.close(); return json.loads(data)
spec = call({"cmd": "status"})["status"]["spec"]; spec["lid"] = True
r = call({"cmd": "update", "spec": spec})
assert not r["ok"] and "not turning on the lid" in r["msg"], r
assert call({"cmd": "status"})["status"]["on"], "a refused update must leave the session running"
PY
[ $? -eq 0 ] && ok
check "starting a lid session there is refused too" 1 "$C" on 30m --lid --floor 20;  has "same rule" "below"
reset

echo "== a silent client can't stall the others"
python3 - "$T" <<'PY' &
import os, socket, sys, time
s = socket.socket(socket.AF_UNIX); s.connect(os.path.join(sys.argv[1], "support", "ctl.sock")); time.sleep(4)
PY
SILENT=$!
sleep 0.4
START=$(python3 -c 'import time; print(time.time())')
"$C" status >/dev/null
END=$(python3 -c 'import time; print(time.time())')
python3 -c "import sys; sys.exit(0 if $END - $START < 1.0 else 1)" && ok || bad "status stalled behind a silent client"
wait $SILENT 2>/dev/null

echo "== run, watch"
check "run passes the exit code" 7 "$C" run -- sh -c 'exit 7'
check "run without a command" 2 "$C" run
check "run with a flag after --" 0 "$C" run -- sh -c 'exit 0' --nothing
"$C" status -q && bad "run leaves nothing behind"
sleep 30 & SP=$!
check "watch pid" 0 "$C" watch pid $SP;           waitfor 2 0 && ok || bad "watch pid starts"
kill $SP; wait $SP 2>/dev/null; waitfor 5 1 && ok || bad "watch pid ends when the process exits"
check "watch pid that doesn't exist" 1 "$C" watch pid 999999
# a watched download: on while it grows, over once it has stopped for 30 s
: > big.dmg; "$C" watch file big.dmg >/dev/null; n=0; while [ $n -lt 40 ]; do sleep 1; echo . >> big.dmg; n=$((n+1)); done
"$C" status -q && ok || bad "watch file stays on while it grows"
waitfor 55 1 && ok || bad "watch file ends once it stops growing"
run "$C" log; has "watch file says why" "stopped growing"; rm -f big.dmg
check "watch file that doesn't exist" 2 "$C" watch file nothing-here
check "watch needs a target" 2 "$C" watch
reset

echo "== profiles"
check "built-in profiles are listed" 0 "$C" profile names;  has "agent" "agent"
cat > "$T/cfg/caffai/profiles.toml" <<'TOML'
[profile.sprint]
until = "15m"
display = "awake"
[profile.build]
until = "7m"
TOML
check "profile names" 0 "$C" profile names;        has "your own profile" "sprint"
check "profile list" 0 "$C" profile list;          has "listed" "sprint"
check "profile name starts it" 0 "$C" sprint;      has "its duration" "15m"
check "status knows the profile" 0 "$C" status --json;  has "profile in status" '"profile": "sprint"'
reset
check "your file overrides a built-in" 0 "$C" build;    has "7 minutes, not the built-in signal" "7m"
reset
cat > "$T/work/.caffai.toml" <<'TOML'
[profile.sprint]
until = "20m"
[profile.local]
until = "9m"
TOML
check "project file adds a profile" 0 "$C" profile names;   has "local" "local"
check "project file overrides yours" 0 "$C" sprint;          has "20 minutes" "20m"
reset
printf '[profile.broken]\nuntil = 5\n' > "$T/work/.caffai.toml"
check "a bad profile is reported, not fatal" 2 "$C" broken;   has "says which key" "until should be text"
check "unknown profile" 1 "$C" profile show nonesuch
rm -f "$T/work/.caffai.toml"
reset

echo "== log"
"$C" on 5m >/dev/null; "$C" off >/dev/null; waitfor 3 1
check "log" 0 "$C" log;                            has "start and stop" "start"
check "log --json lines parse" 0 sh -c "\"$C\" log --json | python3 -c 'import json,sys; [json.loads(l) for l in sys.stdin if l.strip()]'"
check "log --since" 0 "$C" log --since 1h
check "log --since garbage" 2 "$C" log --since banana
python3 -c "open('$T/support/log.jsonl','w').write(('x'*99+'\n')*12000)"
"$C" on 5m >/dev/null; "$C" off >/dev/null; waitfor 3 1
[ -f "$T/support/log.jsonl.1" ] && ok || bad "a log over 1 MB is rotated"
[ "$(wc -c < "$T/support/log.jsonl")" -lt 100000 ] && ok || bad "the new log starts small"
reset

echo "== hooks and completions"
check "hooks claude-code" 0 "$C" hooks claude-code;     OUT=$("$C" hooks claude-code 2>/dev/null)
echo "$OUT" | python3 -c 'import json,sys; h=json.load(sys.stdin)["hooks"]; assert {"UserPromptSubmit","PostToolUse","Notification","Stop"} <= set(h)' && ok || bad "hook snippet is valid JSON with all four events"
OUT=$("$C" hooks claude-code --wait off 2>/dev/null); has "wait off" "signal agent off"
OUT=$("$C" hooks claude-code --wait 5m 2>/dev/null); has "wait 5m" "--ttl 300s"
check "hooks --wait too long" 2 "$C" hooks claude-code --wait 3h
# Claude Code also notifies when it has been idle for a minute: that must not wake the session it just ended
"$C" hooks claude-code 2>/dev/null | python3 -c 'import json,re,sys
n = json.load(sys.stdin)["hooks"]["Notification"]
runs = lambda kind: any(re.fullmatch(g.get("matcher", ".*"), kind) for g in n)
assert runs("permission_prompt") and runs("elicitation_dialog") and runs("elicitation_url_dialog") and not runs("idle_prompt")' 2>/dev/null && ok || bad "only a question holds the session, not an idle notice"
# two agent sessions, running the commands the snippet prints, with the input Claude Code gives its hooks
hook() { printf '{"session_id":"%s","hook_event_name":"%s","tool_response":"é"}' "$2" "$1" | PATH="$T:$PATH" sh -c "$("$C" hooks claude-code 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["hooks"][sys.argv[1]][0]["hooks"][0]["command"])' "$1")"; }
reset; "$C" signal agent off -q   # drop what the signal checks above left live
hook UserPromptSubmit one; hook UserPromptSubmit two; hook Stop one
sleep 2.5; "$C" status -q && ok || bad "one agent session stopping leaves the other one awake"
hook Stop two
waitfor 3 1 && ok || bad "the last agent session stopping ends the session"
hook UserPromptSubmit one; hook UserPromptSubmit two; "$C" signal agent off -q
waitfor 3 1 && ok || bad "a plain off ends the signal for every agent session"
reset
check "hooks shell" 0 "$C" hooks shell
check "hooks unknown" 2 "$C" hooks nonesuch
"$C" completions bash > "$T/c.bash" && bash -n "$T/c.bash" && ok || bad "bash completions parse"
if command -v zsh >/dev/null; then "$C" completions zsh > "$T/_caffai" && zsh -n "$T/_caffai" && ok || bad "zsh completions parse"; fi
OUT=$(bash -c "source $T/c.bash; COMP_WORDS=(caffai on --f); COMP_CWORD=2; _caffai; echo \${COMPREPLY[*]}"); has "bash completes flags" "--floor"
OUT=$(bash -c "source $T/c.bash; COMP_WORDS=(caffai focus --others ''); COMP_CWORD=3; _caffai; echo \${COMPREPLY[*]}"); has "bash completes values" "freeze"
OUT=$(bash -c "source $T/c.bash; COMP_WORDS=(caffai lid ''); COMP_CWORD=2; _caffai; echo \${COMPREPLY[*]}"); has "bash completes subcommands" "install"
check "completions need a shell" 2 "$C" completions

echo "== lid and doctor (read-only: nothing is installed)"
check "lid status without a helper" 0 "$C" lid status;  has "not installed" "not installed"
# (deliberately no `lid install` / `lid uninstall` here: they change a root daemon, and nothing in a test may do that)
# a plist that lists some other copy of caffai: installed, but not trusting this one
cat > "$T/other.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Label</key><string>x</string><key>ProgramArguments</key><array>
<string>/Library/Application Support/caffai/caffai-lid</string><string>/Applications/caffai.app/Contents/Resources/bin/caffai</string></array></dict></plist>
PL
CAFFAI_LID_PLIST="$T/other.plist" run "$C" lid status; has "untrusted copy is reported" "doesn't trust"
CAFFAI_LID_PLIST="$T/other.plist" run "$C" doctor;     has "doctor says so too" "doesn't trust"
check "doctor" 0 "$C" doctor;                           has "doctor prints limits" "limits:"
check "why" 0 "$C" why
check "apps" 0 "$C" apps
reset

echo "== nothing left behind"
"$C" off >/dev/null 2>&1; pkill -f "$T/caffai serve" 2>/dev/null; sleep 1.2
[ "$(assertions)" = "$BEFORE_ASSERT" ] && ok || bad "power assertions are back to $BEFORE_ASSERT" "now $(assertions)"
[ "$(sleepflag)" = "$BEFORE_SLEEP" ] && ok || bad "pmset SleepDisabled unchanged" "was $BEFORE_SLEEP, now $(sleepflag)"

echo
if [ "$FAIL" -eq 0 ]; then echo "cli: all $PASS checks passed"; else echo "cli: $FAIL failed, $PASS passed"; exit 1; fi
