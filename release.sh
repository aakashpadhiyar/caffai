#!/bin/sh
# Packages a release from the current build. Nothing is uploaded.
#   build/release/caffai.dmg              drag-to-install disk image (app + Applications shortcut)
#   build/release/caffai-<ver>.tar.gz     source, for the Homebrew formula and Linux builds
#   packaging/homebrew-caffai/            the tap, with version and checksums filled in
# Run ./build.sh first; this packages build/caffai.app as it is.
set -e
cd "$(dirname "$0")"
[ -d build/caffai.app ] || { echo "no build/caffai.app: run ./build.sh first" >&2; exit 1; }
VER=$(plutil -extract CFBundleShortVersionString raw Info.plist)
CORE=$(sed -n 's/^version = "\(.*\)"/\1/p' core/Cargo.toml | head -1)
[ "$VER" = "$CORE" ] || { echo "version mismatch: Info.plist $VER, core/Cargo.toml $CORE" >&2; exit 1; }
[ "$(build/caffai.app/Contents/Resources/bin/caffai --version | awk 'NR==1{print $2}')" = "$VER" ] || { echo "build/ is stale: run ./build.sh" >&2; exit 1; }

OUT=build/release DMG=build/release/caffai.dmg RW=build/release/rw.dmg STAGE=build/release/dmg VOL="caffai"
rm -rf $OUT && mkdir -p $STAGE/.background
cp -R build/caffai.app $STAGE/
ln -s /Applications $STAGE/Applications
# Background at 1x and 2x in one TIFF, so it stays sharp on Retina displays.
sed "s/CAFFAI VERSION/CAFFAI $VER/" assets/dmg-background.svg > $OUT/dmg-background.svg
swift assets/svg2png.swift $OUT/dmg-background.svg $OUT/bg.png 640 400
swift assets/svg2png.swift $OUT/dmg-background.svg $OUT/bg@2x.png 1280 800
tiffutil -cathidpicheck $OUT/bg.png $OUT/bg@2x.png -out $STAGE/.background/background.tiff 2>/dev/null
rm -f $OUT/bg.png $OUT/bg@2x.png $OUT/dmg-background.svg

hdiutil create -quiet -volname "$VOL" -srcfolder $STAGE -fs HFS+ -format UDRW -ov $RW
DEV=$(hdiutil attach -readwrite -noverify -noautoopen $RW | awk '/Apple_HFS/ {print $1}')
# Finder window layout. Needs Automation access for Finder; without it the DMG still works, just unstyled.
osascript <<OSA || echo "note: Finder layout skipped (no Automation permission for Finder)"
tell application "Finder"
  tell disk "$VOL"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set bounds of container window to {200, 120, 840, 548}
    set opts to icon view options of container window
    set arrangement of opts to not arranged
    set icon size of opts to 112
    set text size of opts to 13
    set background picture of opts to file ".background:background.tiff"
    set position of item "caffai.app" of container window to {170, 210}
    set position of item "Applications" of container window to {470, 210}
    update without registering applications
    delay 1
    close
  end tell
end tell
OSA
chflags hidden "/Volumes/$VOL/.background" 2>/dev/null || true
sync
hdiutil detach -quiet "$DEV"
hdiutil convert -quiet $RW -format UDZO -imagekey zlib-level=9 -o $DMG
rm -rf $RW $STAGE

# source tarball: what the formula builds, and what Linux users build from
SRC=$OUT/caffai-$VER.tar.gz
COPYFILE_DISABLE=1 tar -czf $SRC --exclude target --exclude .DS_Store -s ",^,caffai-$VER/," \
  core app assets tests Info.plist build.sh release.sh LICENSE README.md

# the tap: set version and checksums in place
DSHA=$(shasum -a 256 $DMG | cut -d' ' -f1) SSHA=$(shasum -a 256 $SRC | cut -d' ' -f1)
T=packaging/homebrew-caffai
sed -i '' -e "s/^  version \".*\"/  version \"$VER\"/" -e "s/^  sha256 \".*\"/  sha256 \"$DSHA\"/" $T/Casks/caffai.rb
sed -i '' -e "s|/download/v[^/]*/caffai-[^/]*\.tar\.gz|/download/v$VER/caffai-$VER.tar.gz|" -e "s/^  sha256 \".*\"/  sha256 \"$SSHA\"/" $T/Formula/caffai.rb

echo "Built $DMG ($(du -h $DMG | cut -f1)), $SRC, and updated $T for $VER"
echo "To publish: tag v$VER, attach both files to the GitHub release, push $T as the repo homebrew-caffai."
