#!/usr/bin/env bash
# Build DevBlob.app: the Rust binary (menu bar + daemon + CLI) plus the WidgetKit extension.
#
#   scripts/bundle.sh                 # native arch, ad-hoc signed
#   UNIVERSAL=1 scripts/bundle.sh     # arm64 + x86_64
#   CODESIGN_IDENTITY="Developer ID Application: …" scripts/bundle.sh
#
# Output: dist/DevBlob.app and dist/DevBlob-<version>-macos.zip
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
IDENTITY="${CODESIGN_IDENTITY:--}"
DIST=dist
APP="$DIST/DevBlob.app"
MIN_MACOS=14.0

echo "==> devblob $VERSION"
rm -rf "$APP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/PlugIns"

if [[ "${UNIVERSAL:-0}" == 1 ]]; then
  rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
  cargo build --release --target aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
  lipo -create -output "$APP/Contents/MacOS/devblob" \
    target/aarch64-apple-darwin/release/devblob target/x86_64-apple-darwin/release/devblob
  SWIFT_TARGETS=(arm64-apple-macos$MIN_MACOS x86_64-apple-macos$MIN_MACOS)
else
  cargo build --release
  cp target/release/devblob "$APP/Contents/MacOS/devblob"
  SWIFT_TARGETS=("$(uname -m | sed 's/arm64/arm64/;s/x86_64/x86_64/')-apple-macos$MIN_MACOS")
fi

echo "==> icon"
ICONSET=$(mktemp -d)/AppIcon.iconset
mkdir -p "$ICONSET"
"$APP/Contents/MacOS/devblob" __icon "$ICONSET/icon_512x512.png"
for s in 16 32 128 256; do
  sips -z $s $s "$ICONSET/icon_512x512.png" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2)); sips -z $d $d "$ICONSET/icon_512x512.png" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
cp "$ICONSET/icon_512x512.png" "$ICONSET/icon_512x512@2x.png"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleDisplayName</key><string>devblob</string>
    <key>CFBundleExecutable</key><string>devblob</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundleIdentifier</key><string>com.hasirciogluhq.devblob</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>devblob</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
    <key>LSMinimumSystemVersion</key><string>$MIN_MACOS</string>
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSHumanReadableCopyright</key><string>Apache-2.0</string>
</dict>
</plist>
PLIST

echo "==> widget"
APPEX="$APP/Contents/PlugIns/DevBlobWidget.appex"
mkdir -p "$APPEX/Contents/MacOS"
sed "s/__VERSION__/$VERSION/g" widget/Info.plist > "$APPEX/Contents/Info.plist"
OBJS=()
for t in "${SWIFT_TARGETS[@]}"; do
  out=$(mktemp -d)/DevBlobWidget
  xcrun swiftc -parse-as-library -application-extension -O -target "$t" \
    -framework WidgetKit -framework SwiftUI widget/DevBlobWidget.swift -o "$out"
  OBJS+=("$out")
done
lipo -create -output "$APPEX/Contents/MacOS/DevBlobWidget" "${OBJS[@]}"

echo "==> sign ($IDENTITY)"
OPTS=(--force --timestamp=none)
[[ "$IDENTITY" != "-" ]] && OPTS=(--force --timestamp --options runtime)
codesign "${OPTS[@]}" --sign "$IDENTITY" --entitlements widget/DevBlobWidget.entitlements "$APPEX"
codesign "${OPTS[@]}" --sign "$IDENTITY" "$APP"
codesign --verify --deep --strict "$APP"

echo "==> zip"
ZIP="$DIST/DevBlob-$VERSION-macos.zip"
rm -f "$ZIP"
ditto -c -k --keepParent "$APP" "$ZIP"
cp "$APP/Contents/MacOS/devblob" "$DIST/devblob"
tar -C "$DIST" -czf "$DIST/devblob-$VERSION-macos.tar.gz" devblob
echo "done: $APP"
ls -lh "$DIST"
