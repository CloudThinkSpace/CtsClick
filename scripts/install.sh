#!/usr/bin/env bash
# Install CtsClick.app into /Applications and register the Finder extension.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="$ROOT/build/CtsClick.app"
DEST="/Applications/CtsClick.app"
LSCR="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
APPEX="$DEST/Contents/PlugIns/CtsClickFinder.appex"

if [ ! -d "$SRC" ]; then
    echo "error: $SRC not found — run scripts/build.sh first" >&2
    exit 1
fi

echo "==> Installing to $DEST"
rm -rf "$DEST"
cp -R "$SRC" "$DEST"

echo "==> Registering the app with LaunchServices"
"$LSCR" -f "$DEST" || true

echo "==> Registering the Finder extension with pluginkit"
# `pluginkit -a` tells the system about the appex so pkd discovers it.
# `lsregister` alone does not register nested app extensions on modern macOS.
pluginkit -a "$APPEX" || true

echo "==> Forcing the extension to be used"
pluginkit -e use -i dev.ctsclick.finder-extension || true

echo "==> Verifying the extension was discovered"
if pluginkit -m -p com.apple.FinderSync -A 2>/dev/null | grep -qi "dev.ctsclick"; then
    echo "    OK: extension discovered"
else
    echo "    WARNING: extension not discovered by pluginkit yet."
    echo "    Check System Settings → General → Login Items & Extensions → Finder Extensions."
fi

echo "==> Restarting Finder"
killall Finder 2>/dev/null || true

cat <<'EOF'

Installed. Next steps:
  1. Open /Applications/CtsClick.app once to write the default config.
  2. Enable the extension in
       System Settings → General → Login Items & Extensions → Finder Extensions.
  3. Right-click in Finder — the CtsClick menu should appear.

Config file: ~/Library/Application Support/CtsClick/config.json
EOF
