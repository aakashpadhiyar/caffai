#!/bin/sh
# caffai-lid, the root helper, in --dry mode: it prints the pmset calls it would make and runs none.
#   tests/lid.sh [path/to/caffai]     default: build/caffai (caffai-lid is taken from beside it)
# Nothing runs as root. The installed helper ignores these sessions: the test's copy isn't on its list.
set -u
SRC=${1:-"$(dirname "$0")/../build/caffai"}
[ -x "$SRC" ] && [ -x "$(dirname "$SRC")/caffai-lid" ] || { echo "no caffai and caffai-lid at $SRC (run ./build.sh first)"; exit 2; }

T=$(mktemp -d "${TMPDIR:-/tmp}/caffai-lid.XXXXXX"); T=$(cd "$T" && pwd -P)
cp "$SRC" "$T/caffai"; cp "$SRC" "$T/other"
cp "$(dirname "$SRC")/caffai-lid" "$T/dry-helper"   # its own name, so `pgrep -x caffai-lid` still means the real one
C="$T/caffai"
mkdir -p "$T/support" "$T/support2" "$T/cfg"
export CAFFAI_SUPPORT="$T/support" CAFFAI_APP_ROOTS=/nonexistent/ XDG_CONFIG_HOME="$T/cfg" CAFFAI_NO_NOTIFY=1 CAFFAI_CHECK_EVERY=1
export CAFFAI_LID_PLIST="$T/none.plist" CAFFAI_FAKE_SLEEPDISABLED=1
export CAFFAI_FAKE_BATTERY=80 CAFFAI_FAKE_HEAT=0 CAFFAI_FAKE_TEMP=30   # a low battery must not end these sessions

HELPER=""
cleanup() {
  [ -n "$HELPER" ] && kill "$HELPER" 2>/dev/null
  "$C" off >/dev/null 2>&1; CAFFAI_SUPPORT="$T/support2" "$T/other" off >/dev/null 2>&1
  pkill -f "$T/caffai serve" 2>/dev/null; pkill -f "$T/other serve" 2>/dev/null
  sleep 0.5; rm -rf "$T"
}
trap cleanup EXIT

PASS=0; FAIL=0
ok()  { PASS=$((PASS+1)); }
bad() { FAIL=$((FAIL+1)); echo "FAIL: $1"; [ -n "${2:-}" ] && echo "      $2"; }
last() { tail -1 "$T/dry.log" 2>/dev/null; }
# wait up to 3 s for the helper's latest call to be "disablesleep $1"
says() { i=0; while [ $i -lt 30 ]; do [ "$(last)" = "[dry] /usr/bin/pmset -a disablesleep $1" ] && { ok; return; }; sleep 0.1; i=$((i+1)); done; bad "$2" "last call: $(last)"; }
on()  { "$C" on 5m --lid --floor 0 >/dev/null 2>&1; }

"$T/dry-helper" --dry "$C" > "$T/dry.log" 2>&1 & HELPER=$!
says 0 "starting turns sleep back on"
on;              says 1 "a lid session from the allowed copy disables sleep"
"$C" off >/dev/null; says 0 "off turns sleep back on"
on;              says 1 "on again"
kill -9 "$(pgrep -f "$T/caffai serve")"; says 0 "an engine that is killed leaves sleep on"

: > "$T/dry.log"
CAFFAI_SUPPORT="$T/support2" "$T/other" on 5m --lid --floor 0 >/dev/null 2>&1; sleep 2.5
if grep -q "disablesleep 1" "$T/dry.log"; then bad "a copy that isn't on the list is ignored"; else ok; fi
CAFFAI_SUPPORT="$T/support2" "$T/other" off >/dev/null 2>&1

on;              says 1 "on, before the helper stops"
kill "$HELPER"; wait "$HELPER" 2>/dev/null; HELPER=""
says 0 "a helper that is stopped turns sleep back on"

if [ $FAIL -eq 0 ]; then echo "lid: all $PASS checks passed"; else echo "lid: $FAIL failed, $PASS passed"; exit 1; fi
