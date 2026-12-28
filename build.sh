#!/bin/sh
# Builds build/caffai.app: Swift menu bar app + the Rust core (CLI, engine and lid helper), ad-hoc signed.
#   ./build.sh            test and build
#   ./build.sh test       only the tests (never touches build/)
#   ./build.sh install    also install to ~/Applications and link the CLI into ~/.local/bin
# Linux (CLI only): cd core && cargo build --release
set -e
cd "$(dirname "$0")"
APP="build/caffai.app"

# the core: unit tests, then release binaries
(cd core && cargo test --offline --quiet && cargo build --release --offline --quiet)

# end-to-end suites against the release binary, each in its own temp folder with its own engine
for t in cli focus usage app lid; do tests/$t.sh core/target/release/caffai || { echo "tests/$t.sh failed"; exit 1; }; done
[ "$1" = test ] && { echo "all tests passed"; exit 0; }

rm -rf "$APP"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/bin" build/icon.iconset
cp Info.plist "$APP/Contents/"
for s in 16 32 128 256 512; do
  swift assets/svg2png.swift assets/icon.svg build/icon.iconset/icon_${s}x${s}.png $s
  swift assets/svg2png.swift assets/icon.svg build/icon.iconset/icon_${s}x${s}@2x.png $((s*2))
done
iconutil -c icns build/icon.iconset -o "$APP/Contents/Resources/AppIcon.icns"

# the app: UI only, a client of the core
swiftc -O -swift-version 5 -target arm64-apple-macos13.0 app/*.swift -o "$APP/Contents/MacOS/caffai-app"
cp core/target/release/caffai "$APP/Contents/Resources/bin/caffai"
cp core/target/release/caffai-lid "$APP/Contents/Resources/caffai-lid"
codesign --force --sign - "$APP/Contents/Resources/bin/caffai" "$APP/Contents/Resources/caffai-lid"
codesign --force --sign - -r '=designated => identifier "io.github.aakashpadhiyar.caffai"' "$APP"
# rm first: overwriting a signed binary in place leaves macOS with a stale signature, and it kills the new one
rm -f build/caffai build/caffai-lid
cp "$APP/Contents/Resources/bin/caffai" build/caffai
cp "$APP/Contents/Resources/caffai-lid" build/caffai-lid
echo "Built $APP and build/caffai"

if [ "$1" = install ]; then
  pkill -x caffai-app || true
  rm -rf "$HOME/Applications/caffai.app" && mkdir -p "$HOME/Applications" && cp -R "$APP" "$HOME/Applications/" \
    && echo "Installed $HOME/Applications/caffai.app"
  mkdir -p "$HOME/.local/bin" && ln -sf "$HOME/Applications/caffai.app/Contents/Resources/bin/caffai" "$HOME/.local/bin/caffai" \
    && echo "Linked ~/.local/bin/caffai (add ~/.local/bin to your PATH if needed)"
fi
