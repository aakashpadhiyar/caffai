#!/bin/sh
# The menu bar app's Model and popover against a real throw-away engine.
#   tests/app.sh [path/to/caffai]        default: build/caffai
#   CAFFAI_SNAP_DIR=/some/folder tests/app.sh ...   also writes the popover states as PNGs
# Builds app/Shared.swift, Model.swift and Views.swift with tests/app/main.swift inside a fake bundle, with the
# binary copied to a temp folder (the root lid helper doesn't trust that path) and a private CAFFAI_SUPPORT.
set -u
cd "$(dirname "$0")/.."
SRC=${1:-build/caffai}
[ -x "$SRC" ] || { echo "no binary at $SRC (run ./build.sh first)"; exit 2; }
T=$(mktemp -d "${TMPDIR:-/tmp}/caffai-app.XXXXXX" | sed 's|//|/|g')   # TMPDIR ends in a slash; the engine's command line has just one. Not resolved with pwd -P either: it carries this spelling
H="$T/h.app/Contents"
mkdir -p "$H/MacOS" "$H/Resources/bin" "$T/support" "$T/cfg" "$T/home"
cp "$SRC" "$H/Resources/bin/caffai"
# the engine is matched by its full path inside this temp folder, so only this test's engine is ever signalled
cleanup() { pkill -f "$H/Resources/bin/caffai serve" 2>/dev/null; sleep 0.5; rm -rf "$T"; }
trap cleanup EXIT
if swiftc -O -swift-version 5 -target arm64-apple-macos13.0 app/Shared.swift app/Model.swift app/Views.swift app/Settings.swift tests/app/main.swift \
     -o "$H/MacOS/harness" 2>"$T/build.log"; then :; else cat "$T/build.log"; echo "app harness failed to build"; exit 2; fi
CAFFAI_SNAP_DIR="${CAFFAI_SNAP_DIR:-}" CAFFAI_SUPPORT="$T/support" CAFFAI_APP_ROOTS=/nonexistent/ XDG_CONFIG_HOME="$T/cfg" CAFFAI_NO_NOTIFY=1 CAFFAI_LID_PLIST="$T/none.plist" \
  CAFFAI_FAKE_BATTERY=80 CAFFAI_FAKE_HEAT=0 CAFFAI_FAKE_TEMP=30 \
  CAFFAI_AGENT_PATH=/nonexistent CAFFAI_FAKE_USAGE=@"$T/fake-usage.json" HOME="$T/home" \
  "$H/MacOS/harness"
