#!/bin/sh
# `caffai usage` and the "agent ran out" sleep rule, against fake agent CLIs in a throw-away HOME.
#   tests/usage.sh [path/to/caffai]        default: build/caffai
# No real agent, login, key or network is touched: CAFFAI_AGENT_PATH holds the only programs it may run.
set -u
SRC=${1:-"$(dirname "$0")/../build/caffai"}
[ -x "$SRC" ] || { echo "no binary at $SRC (run ./build.sh first)"; exit 2; }
T=$(mktemp -d "${TMPDIR:-/tmp}/caffai-usage.XXXXXX"); T=$(cd "$T" && pwd -P)
cp "$SRC" "$T/caffai"; C="$T/caffai"; B="$T/bin"; H="$T/home"
mkdir -p "$B" "$H" "$T/support" "$T/cfg/caffai"
export HOME="$H" CAFFAI_SUPPORT="$T/support" XDG_CONFIG_HOME="$T/cfg" CAFFAI_AGENT_PATH="$B" CAFFAI_APP_ROOTS=/nonexistent/
export CAFFAI_NO_NOTIFY=1 CAFFAI_CHECK_EVERY=1 CAFFAI_LID_PLIST="$T/no-such.plist"
# fixed readings: a low battery or a hot Mac must not fail the suite
export CAFFAI_FAKE_BATTERY=80 CAFFAI_FAKE_HEAT=0 CAFFAI_FAKE_TEMP=30
unset CODEX_HOME CLAUDE_CONFIG_DIR XDG_DATA_HOME KIMI_CODE_HOME KIMI_CODE_API_KEY OPENCODE_API_KEY CAFFAI_FAKE_USAGE
cleanup() { pkill -f "$T/caffai serve" 2>/dev/null; pkill -f "$T/bin/" 2>/dev/null; sleep 0.3; rm -rf "$T"; }
trap cleanup EXIT

PASS=0; FAIL=0; OUT=""; RC=0
ok()   { PASS=$((PASS+1)); }
bad()  { FAIL=$((FAIL+1)); echo "FAIL: $1"; [ -n "${2:-}" ] && echo "      $2"; }
run()  { OUT=$("$@" 2>&1); RC=$?; }
has()  { case "$OUT" in *"$2"*) ok;; *) bad "$1" "no '$2' in: $OUT";; esac; }
hasnt(){ case "$OUT" in *"$2"*) bad "$1" "unexpected '$2' in: $OUT";; *) ok;; esac; }
fake() { { echo '#!/bin/sh'; cat; } > "$B/$1"; chmod +x "$B/$1"; }

echo "== nothing installed"
run "$C" usage;        [ $RC -eq 0 ] && ok || bad "usage exits 0" "$OUT"; has "says so" "no agents"
run "$C" usage --json; has "empty list" '"agents": []'

echo "== logged-in agents"
fake claude <<'S'
if [ "$1" = auth ]; then echo '{"loggedIn": true, "authMethod": "claude.ai"}'; exit; fi
echo "$*" > "$HOME/claude.args"
echo 'Current session: 7% used · resets Dec 28 at 4:10pm (X/Y)'
echo 'Current week (all models): 44% used · resets Jan 1, 2027 at 12:30am (X/Y)'
S
fake codex <<'S'
while read -r l; do case "$l" in *rateLimits*) echo '{"id":1,"result":{"rateLimits":{"primary":{"usedPercent":2,"windowDurationMins":300},"secondary":{"usedPercent":10,"windowDurationMins":10080}}}}';; esac; done
S
fake agy <<'S'
echo '{"status":"SUCCESS","command":{"data":{"groups":[{"name":"Gemini Models","buckets":[{"window":"weekly","remaining_fraction":1},{"window":"5h","remaining_fraction":0.5}]}]}}}'
S
fake grok <<'S'
echo '{"status":"ok","usedPercent":5,"period":"weekly","partialFailure":null}'
S
mkdir -p "$H/.codex" "$H/.gemini/antigravity-cli"
echo '{"tokens":{"access_token":"x"}}' > "$H/.codex/auth.json"
echo x > "$H/.gemini/antigravity-cli/antigravity-oauth-token"
run "$C" usage
has "claude" "Claude Code"; has "claude 5h" "93%"; has "claude week" "56%"
has "codex" "Codex";        has "codex 5h" "98%";  has "antigravity" "Antigravity"
hasnt "grok has no login here, so it isn't listed" "Grok"
OUT=$(cat "$H/claude.args"); has "claude check saves no session" "--no-session-persistence"; has "claude check loads no hooks" "--setting-sources"
run cat "$T/support/usage.json"; has "cached for the menu" '"fetchedAt"'
echo '{"tokens":null,"OPENAI_API_KEY":"sk-x"}' > "$H/.codex/auth.json"
run "$C" usage; hasnt "an API-key codex has no limits" "Codex"
echo '{"tokens":{}}' > "$H/.codex/auth.json"
fake claude <<'S'
echo '{"loggedIn": false}'
S
run "$C" usage; hasnt "logged out: not listed" "Claude"

echo "== a CLI that hangs or talks nonsense"
fake codex <<'S'
/bin/sleep 60
S
fake agy <<'S'
echo 'segmentation oops'
S
start=$(date +%s); CAFFAI_AGENT_TIMEOUT=2 run "$C" usage; took=$(( $(date +%s) - start ))
has "hung CLI is reported" "took longer"; has "junk is reported" "unrecognised reply"
[ $took -lt 10 ] && ok || bad "a hung CLI doesn't hang caffai" "${took}s"
sleep 0.3; pgrep -f "$B/codex" >/dev/null && bad "the hung CLI is killed" || ok
fake claude <<'S'
/bin/sleep 60
S
CAFFAI_AGENT_TIMEOUT=1 run "$C" usage; has "a hung login check still lists Claude, with the reason" "Claude Code"
rm -f "$B/codex" "$B/agy" "$B/claude"

echo "== agents read over HTTP"
fake curl <<'S'
printf '%s\n' "$*" >> "$HOME/curl.args"
cfg=$(/bin/cat); printf '%s\n' "$cfg" >> "$HOME/curl.cfg"
case "$cfg" in
  *kimi.com*) echo '{"usage":{"limit":"100","used":"20"},"limits":[{"window":{"duration":300},"detail":{"limit":"10","used":"9"}}]}'; echo 200;;
  *) /bin/cat "$HOME/opencode.reply";;
esac
S
printf '%s\n%s\n' '{"usage":{"rolling":{"percent":30},"weekly":{"percent":40}}}' 200 > "$H/opencode.reply"
mkdir -p "$H/.kimi-code/credentials" "$H/.local/share/opencode"
echo '{"access_token":"kimi-secret-token"}' > "$H/.kimi-code/credentials/kimi-code.json"
echo '{"opencode":{"type":"api","key":"oc-secret-key"}}' > "$H/.local/share/opencode/auth.json"
run "$C" usage
has "kimi" "Kimi"; has "kimi 5h" "10%"; has "opencode" "OpenCode Go"; has "opencode 5h" "70%"
OUT=$(cat "$H/curl.args"); hasnt "no key in the process list" "secret"; has "config comes on stdin" "-K -"; hasnt "redirects aren't followed" "-L"
OUT=$(cat "$H/curl.cfg"); has "key sent as bearer" "Bearer oc-secret-key"
OUT=$(cat "$T/support/usage.json"); hasnt "no key in the cache" "secret"
printf '%s\n%s\n' '{"type":"error"}' 403 > "$H/opencode.reply"
run "$C" usage; hasnt "no Go plan: not listed" "OpenCode"
printf '%s\n%s\n' 'nope' 401 > "$H/opencode.reply"
run "$C" usage; hasnt "a refused key is not listed" "OpenCode"
printf '%s\n%s\n' 'nope' 500 > "$H/opencode.reply"
run "$C" usage; has "a server error is reported" "answered 500"
printf '%s\n' '{"opencode":{"type":"api","key":"bad\"\nurl = http://evil"}}' > "$H/.local/share/opencode/auth.json"
: > "$H/curl.cfg"; run "$C" usage; has "a key that could rewrite curl's config is refused" "invalid key"
OUT=$(cat "$H/curl.cfg"); hasnt "and never reaches curl" "evil"
rm -rf "$H/.kimi-code" "$H/.local/share/opencode"

echo "== your own agent"
fake mine <<'S'
echo '{"windows":[{"label":"week","left":12}]}'
S
printf '[mine]\nname = "My Agent"\ncommand = ["mine"]\n' > "$T/cfg/caffai/agents.toml"
run "$C" usage; has "custom agent" "My Agent"; has "custom week" "12%"
echo '[broken' > "$T/cfg/caffai/agents.toml"
run "$C" usage; has "a broken agents.toml is reported" "agents.toml"
rm -f "$T/cfg/caffai/agents.toml"

echo "== background checks ask only who is due"
fake claude <<'S'
if [ "$1" = auth ]; then echo '{"loggedIn": true, "authMethod": "claude.ai"}'; exit; fi
echo claude >> "$HOME/calls"; echo 'Current session: 50% used'
S
fake codex <<'S'
echo codex >> "$HOME/calls"
while read -r l; do case "$l" in *rateLimits*) echo '{"id":1,"result":{"rateLimits":{"primary":{"usedPercent":2,"windowDurationMins":300}}}}';; esac; done
S
rm -rf "$H/.claude" "$H/.codex/sessions" "$H/.gemini" "$T/support/usage.json"
# pretend every reading is $1 seconds old
age()   { python3 -I -c 'import json,sys,time; p=sys.argv[1]; s=json.load(open(p)); [a.update(checkedAt=int(time.time())-int(sys.argv[2])) for a in s["agents"]]; json.dump(s,open(p,"w"))' "$T/support/usage.json" "$1"; }
calls() { OUT=$(sort "$H/calls" 2>/dev/null | tr '\n' ' '); : > "$H/calls"; }
: > "$H/calls"; run "$C" usage --due --json; has "the first background check asks everyone" "Claude Code"; calls; has "both asked" "claude codex"
run "$C" usage --due; calls; [ -z "$OUT" ] && ok || bad "fresh readings: nobody is asked" "$OUT"
age 200; mkdir -p "$H/.claude/projects/p"; echo . > "$H/.claude/projects/p/s.jsonl"
run "$C" usage --due; has "the idle agent keeps its row" "Codex"; calls; [ "$OUT" = "claude " ] && ok || bad "only the working agent is asked" "$OUT"
rm -rf "$H/.claude"; age 1000; run "$C" usage --due; calls; has "idle agents are still asked every 15 minutes" "claude codex"
python3 -I -c 'import json,sys; p=sys.argv[1]; s=json.load(open(p)); s["sweptAt"]=0; json.dump(s,open(p,"w"))' "$T/support/usage.json"
echo '{"tokens":null}' > "$H/.codex/auth.json"
run "$C" usage --due; hasnt "a logout is noticed" "Codex"
echo '{"tokens":{}}' > "$H/.codex/auth.json"; rm -f "$B/claude" "$B/codex"

echo "== live feeds: nothing is started while they are fresh"
fake claude <<'S'
echo asked-claude >> "$HOME/calls"
if [ "$1" = auth ]; then echo '{"loggedIn": true, "authMethod": "claude.ai"}'; exit; fi
echo 'Current session: 50% used'
S
fake codex <<'S'
echo asked-codex >> "$HOME/calls"
while read -r l; do case "$l" in *rateLimits*) echo '{"id":1,"result":{"rateLimits":{"primary":{"usedPercent":50,"windowDurationMins":300}}}}';; esac; done
S
feed() { echo "{\"rate_limits\":{\"five_hour\":{\"used_percentage\":$1,\"resets_at\":4000000000},\"seven_day\":{\"used_percentage\":10,\"resets_at\":4000000000}}}" | "$C" statusline; }
OUT=$(feed 23); has "status line prints what is left" "5h 77%"
mkdir -p "$H/.codex/sessions/2026"
printf '{"timestamp":"%s","payload":{"rate_limits":{"limit_id":"codex","primary":{"used_percent":82,"window_minutes":300}}}}\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$H/.codex/sessions/2026/r.jsonl"
: > "$H/calls"; run "$C" usage; has "claude from the status line" "77%"; has "codex from its log" "18%"
calls; [ -z "$OUT" ] && ok || bad "neither CLI was started" "$OUT"
python3 -I -c 'import json,sys; p=sys.argv[1]; s=json.load(open(p)); s["at"]-=600; json.dump(s,open(p,"w"))' "$T/support/claude-limits.json"
printf '{"timestamp":"2020-01-01T00:00:00Z","payload":{"rate_limits":{"primary":{"used_percent":82,"window_minutes":300}}}}\n' > "$H/.codex/sessions/2026/r.jsonl"
run "$C" usage; has "stale feeds: ask again" "50%"; calls; has "claude asked" "asked-claude"; has "codex asked" "asked-codex"
OUT=$(echo '{"model":{}}' | "$C" statusline); [ -z "$OUT" ] && ok || bad "nothing to say without limits" "$OUT"
run "$C" hooks claude-code; has "hooks show the status line" "caffai statusline"
rm -rf "$H/.codex/sessions" "$T/support/claude-limits.json" "$B/claude" "$B/codex"

echo "== the switch"
echo '{"floor":35,"draft":{"dur":"1h"}}' > "$T/support/config.json"
run "$C" usage --sleep off; has "off" "off"
OUT=$(cat "$T/support/config.json"); has "other settings survive" '"floor"'; has "saved" '"sleepOnLimit":false'
run "$C" usage --sleep on;  has "on" "on"
run "$C" usage --sleep maybe; [ $RC -eq 2 ] && ok || bad "--sleep takes on or off" "exit $RC"
run "$C" completions bash;  has "completes usage" "usage"

echo "== sleep when an agent runs out, lid closed"
export CAFFAI_QUIET_SECS=3 CAFFAI_FAKE_USAGE=@"$T/usage.fake" CAFFAI_FAKE_LID=@"$T/lid" CAFFAI_FAKE_BATTERY=80 CAFFAI_FAKE_HEAT=0
out_of()  { printf '{"agents":[{"id":"claude","name":"Claude Code","windows":[{"label":"5h","left":%s}]}]}' "$1" > "$T/usage.fake"; }
work()    { mkdir -p "$H/.claude/projects/p" "$H/.codex/sessions"; echo . >> "$1"; }
claude()  { work "$H/.claude/projects/p/s.jsonl"; }
codex()   { work "$H/.codex/sessions/r.jsonl"; }
is_on()   { "$C" status -q; }
# start a session fresh: stop, age any old log, start
begin()   { "$C" off >/dev/null; rm -rf "$H/.claude" "$H/.codex"; sleep 1.1; "$C" on 10m "$@" >/dev/null; }

echo 1 > "$T/lid"; out_of 0; begin --lid; claude
sleep 1; is_on && ok || bad "stays awake while the agent was just working"
sleep 5; is_on && bad "sleeps once the agent is out and quiet" || ok
run "$C" log --json; has "says why" "Claude Code is out of its 5h limit"

begin --lid; claude; n=0; while [ $n -lt 6 ]; do sleep 1; codex; n=$((n+1)); done
is_on && ok || bad "another agent still working keeps it awake"

out_of 40; begin --lid; claude; sleep 6; is_on && ok || bad "something left: stays awake"

out_of 0; begin --lid; sleep 6; is_on && ok || bad "an agent not used in this session doesn't count"

echo 0 > "$T/lid"; begin --lid; claude; sleep 6; is_on && ok || bad "lid open: never"

echo 1 > "$T/lid"; begin; claude; sleep 6; is_on && ok || bad "not a lid session: never"

"$C" usage --sleep off >/dev/null; begin --lid; claude; sleep 6; is_on && ok || bad "switched off: stays awake"
"$C" usage --sleep on >/dev/null

echo '{"agents":[{"id":"claude","name":"Claude Code","error":"x","windows":[{"label":"5h","left":0}]}]}' > "$T/usage.fake"
begin --lid; claude; sleep 6; is_on && ok || bad "a failed reading never sleeps"

out_of 0; "$C" off >/dev/null; rm -rf "$H/.claude"; sleep 1.1; "$C" watch pid $$ --lid >/dev/null; claude; sleep 6; is_on && ok || bad "a session tied to a process is left alone"

begin --lid; run "$C" status; has "status shows the rule" "runs out"

echo "== other agents' logs keep it awake"
keeps() { rm -rf "$H/.claude" "$H/$1"; out_of 0; begin --lid; claude; n=0; mkdir -p "$(dirname "$H/$1")"; while [ $n -lt 6 ]; do sleep 1; echo . >> "$H/$1"; n=$((n+1)); done; is_on && ok || bad "a working agent keeps it awake: $1"; rm -rf "$H/$1"; }
keeps .copilot/session-state/s/events.jsonl
keeps .local/share/goose/sessions/sessions.db
printf '[hermes]\nactivity = ["~/.hermes/state.db"]\n' > "$T/cfg/caffai/agents.toml"
keeps .hermes/state.db
run "$C" usage; hasnt "a logs-only entry isn't a row" "hermes"
rm -f "$T/cfg/caffai/agents.toml"

echo "== picking the agents you work on"
two_of() { printf '{"agents":[{"id":"claude","name":"Claude Code","windows":[{"label":"5h","left":%s}]},{"id":"codex","name":"Codex","windows":[{"label":"5h","left":%s}]}]}' "$1" "$2" > "$T/usage.fake"; }
two_of 0 50
run "$C" usage --pick codex; has "picked by name" "Codex"
OUT=$(cat "$T/support/config.json"); has "pick saved" '"agents":["codex"]'
begin --lid; claude; sleep 6; is_on && ok || bad "an unpicked agent running out changes nothing"
run "$C" status; has "status names the pick" "Codex runs out"
"$C" usage --pick claude >/dev/null; begin --lid; sleep 6; is_on && bad "the picked agent is out and nothing is working" || ok
"$C" usage --pick claude,codex >/dev/null; begin --lid; claude; sleep 6; is_on && ok || bad "a second picked agent can still carry on"
run "$C" usage; has "picked rows are marked" "* Claude Code"
run "$C" usage --pick nonesuch; [ $RC -eq 2 ] && ok || bad "unknown agent is refused" "exit $RC"; has "lists the choices" "antigravity"
run "$C" usage --pick auto; has "back to automatic" "auto"
"$C" off >/dev/null

echo
if [ "$FAIL" -eq 0 ]; then echo "usage: all $PASS checks passed"; else echo "usage: $FAIL failed, $PASS passed"; exit 1; fi
