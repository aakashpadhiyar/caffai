#!/bin/sh
# Focus Run end to end, against fake apps: tiny busy loops in a temp folder named Zz*.app.
#   tests/focus.sh [path/to/caffai]        default: build/caffai
#
# CAFFAI_APP_ROOTS points at that folder only, so the engine can't see (or touch) any real app.
set -u
SRC=${1:-"$(dirname "$0")/../build/caffai"}
[ -x "$SRC" ] || { echo "no binary at $SRC (run ./build.sh first)"; exit 2; }
command -v cc >/dev/null || { echo "needs a C compiler (xcode-select --install)"; exit 2; }

T=$(mktemp -d "${TMPDIR:-/tmp}/caffai-focus.XXXXXX"); T=$(cd "$T" && pwd -P)   # resolved: process paths come back without symlinks
cp "$SRC" "$T/caffai"; C="$T/caffai"
ROOT="$T/apps"; mkdir -p "$ROOT" "$T/support" "$T/cfg"
export CAFFAI_SUPPORT="$T/support" CAFFAI_APP_ROOTS="$ROOT/" XDG_CONFIG_HOME="$T/cfg" CAFFAI_NO_NOTIFY=1 CAFFAI_CHECK_EVERY=1
# fixed readings: a low battery or a hot Mac must not fail the suite
export CAFFAI_FAKE_BATTERY=80 CAFFAI_FAKE_HEAT=0 CAFFAI_FAKE_TEMP=30; unset CAFFAI_FAKE_LID CAFFAI_FAKE_SLEEPDISABLED

printf 'int main(void){for(;;){}}\n' > "$T/busy.c"
for n in ZzKeep ZzOne ZzTwo; do
  mkdir -p "$ROOT/$n.app/Contents/MacOS"; cc -o "$ROOT/$n.app/Contents/MacOS/$n" "$T/busy.c" || { echo "cc failed"; exit 2; }
done

PIDS=""
launch() { "$ROOT/$1.app/Contents/MacOS/$1" & eval "P_$1=$!"; PIDS="$PIDS $!"; }
cleanup() { "$C" off >/dev/null 2>&1; pkill -f "$T/caffai serve" 2>/dev/null; for p in $PIDS; do kill -CONT $p 2>/dev/null; kill $p 2>/dev/null; done; wait 2>/dev/null; rm -rf "$T"; }
trap cleanup EXIT

PASS=0; FAIL=0
ok()  { PASS=$((PASS+1)); }
bad() { FAIL=$((FAIL+1)); echo "FAIL: $1"; [ -n "${2:-}" ] && echo "      $2"; }
pri_of()  { ps -o pri= -p "$1" | tr -d ' '; }   # scheduler priority: 31 for a normal busy app, 4 once the engine has put it in the background
stopped() { ps -o stat= -p "$1" 2>/dev/null | grep -q T; }
is_slow() { [ "$(pri_of "$1")" -lt 20 ]; }
alive()   { kill -0 "$1" 2>/dev/null; }
settle()  { sleep "${1:-3}"; }

launch ZzKeep; launch ZzOne; launch ZzTwo
sleep 0.5
for p in $P_ZzKeep $P_ZzOne $P_ZzTwo; do is_slow $p && bad "fake app $p starts in the background"; done

echo "== slow"
OUT=$("$C" focus ZzKeep --others slow --for 5m 2>&1) || bad "focus starts" "$OUT"
settle
is_slow $P_ZzOne && is_slow $P_ZzTwo && ok || bad "other apps are slowed"
is_slow $P_ZzKeep && bad "the kept app is slowed" || ok
OUT=$("$C" status); case "$OUT" in *"keeping ZzKeep"*) ok;; *) bad "status mentions the kept apps" "$OUT";; esac
"$C" off >/dev/null; settle 1
is_slow $P_ZzOne || is_slow $P_ZzTwo && bad "off gives the apps back" || ok

echo "== freeze"
"$C" focus ZzKeep --others freeze --for 5m >/dev/null; settle
stopped $P_ZzOne && stopped $P_ZzTwo && ok || bad "other apps are paused"
stopped $P_ZzKeep && bad "the kept app is paused" || ok
kill -9 $P_ZzTwo; settle 2
alive $P_ZzOne && ok || bad "a paused app is still there"
"$C" status -q && ok || bad "an app that disappears doesn't end the session"
"$C" off >/dev/null; settle 1
stopped $P_ZzOne && bad "off resumes paused apps" || ok
launch ZzTwo   # P_ZzTwo is a new process now

echo "== an engine that dies (kill -9) leaves apps paused: the next start resumes them"
"$C" focus ZzKeep --others freeze --for 5m >/dev/null; settle
stopped $P_ZzOne && ok || bad "paused again"
pkill -9 -f "$T/caffai serve"; sleep 0.5
stopped $P_ZzOne && ok || bad "still paused after the engine died (that's the situation being recovered from)"
"$C" status >/dev/null; settle 2          # any command starts a new engine, which undoes the old ledger first
stopped $P_ZzOne && bad "the new engine resumes what the old one paused" || ok
"$C" status -q && bad "the dead session isn't resurrected" || ok

echo "== sessions that end by themselves"
"$C" off >/dev/null 2>&1
"$C" watch app ZzOne >/dev/null; settle; "$C" status -q && ok || bad "watch app is on while the app runs"
kill $P_ZzOne; settle 8; "$C" status -q && bad "watch app ends when the app quits" || ok
launch ZzOne
OUT=$("$C" on quiet 1m 2>&1); case "$OUT" in *"needs kept apps"*) ok;; *) bad "quiet without kept apps is refused" "$OUT";; esac
"$C" on quiet 1m --keep ZzKeep --others leave >/dev/null 2>&1; settle 70; "$C" status -q && ok || bad "quiet waits while a kept app is busy"
kill -STOP $P_ZzKeep; settle 75; "$C" status -q && bad "quiet ends once the kept app is idle" || ok
kill -CONT $P_ZzKeep

echo "== pause list without keep"
mkdir -p "$T/cfg/caffai"; printf '[profile.nap]\npause = ["ZzOne"]\nuntil = "5m"\n' > "$T/cfg/caffai/profiles.toml"
"$C" nap >/dev/null 2>&1; settle
stopped $P_ZzOne && ok || bad "a profile's pause list pauses that app"
stopped $P_ZzKeep || stopped $P_ZzTwo && bad "and only that app" || ok
"$C" off >/dev/null; settle 1
stopped $P_ZzOne && bad "off resumes it" || ok

echo "== refusals"
OUT=$("$C" focus 2>&1); [ $? -eq 2 ] && ok || bad "focus without an app is a usage error" "$OUT"
OUT=$("$C" focus ZzKeep --others sideways 2>&1); [ $? -ne 0 ] && ok || bad "a bad --others value is refused" "$OUT"
"$C" status -q && bad "refusals start nothing"

echo
if [ "$FAIL" -eq 0 ]; then echo "focus: all $PASS checks passed"; else echo "focus: $FAIL failed, $PASS passed"; exit 1; fi
