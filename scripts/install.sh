#!/usr/bin/env bash
# Install the latest devblob release:
#   curl -fsSL https://raw.githubusercontent.com/hasirciogluhq/devblob/main/scripts/install.sh | bash
set -euo pipefail
REPO=hasirciogluhq/devblob
APPS="${APPS_DIR:-/Applications}"
[[ -w "$APPS" ]] || APPS="$HOME/Applications"
BIN="${BIN_DIR:-$HOME/.local/bin}"

url=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" | grep -o '"browser_download_url": *"[^"]*macos.zip"' | cut -d'"' -f4)
[[ -n "$url" ]] || { echo "no release found" >&2; exit 1; }
tmp=$(mktemp -d)
echo "downloading $url"
curl -fsSL "$url" -o "$tmp/devblob.zip"
ditto -x -k "$tmp/devblob.zip" "$tmp"
mkdir -p "$APPS" "$BIN"
rm -rf "$APPS/DevBlob.app"
mv "$tmp/DevBlob.app" "$APPS/DevBlob.app"
xattr -dr com.apple.quarantine "$APPS/DevBlob.app" 2>/dev/null || true
ln -sf "$APPS/DevBlob.app/Contents/MacOS/devblob" "$BIN/devblob"
echo "installed $APPS/DevBlob.app and $BIN/devblob"
echo "start it:            open \"$APPS/DevBlob.app\""
echo "start at every login: devblob service install"
