#!/usr/bin/env bash
# Installs Mirrorfox for the current user (macOS).
#   scripts/install.sh [--no-build] [--launch-agent]
# Builds the binaries, installs them, and registers the native messaging hosts
# for Chrome and Firefox. The browser extensions are loaded separately (see README).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$HOME/Library/Application Support/Mirrorfox"
BIN_DIR="$APP_DIR/bin"
HOST_NAME="dev.mirrorfox.host"
CHROME_ID="$(tr -d '[:space:]' < "$ROOT/extensions/chrome/EXTENSION_ID")"
FIREFOX_ID="mirrorfox@mirrorfox.dev"

BUILD=1
LAUNCH_AGENT=0
for arg in "$@"; do
  case "$arg" in
    --no-build) BUILD=0 ;;
    --launch-agent) LAUNCH_AGENT=1 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

if [ "$BUILD" = 1 ]; then
  (cd "$ROOT" && cargo build --release -p mirrorfox-host -p mirrorfox-app)
fi

mkdir -p "$BIN_DIR"
install -m 755 "$ROOT/target/release/mirrorfox-host" "$BIN_DIR/mirrorfox-host"
install -m 755 "$ROOT/target/release/mirrorfox-app" "$BIN_DIR/mirrorfox-app"

CHROME_DIR="$HOME/Library/Application Support/Google/Chrome/NativeMessagingHosts"
FIREFOX_DIR="$HOME/Library/Application Support/Mozilla/NativeMessagingHosts"
mkdir -p "$CHROME_DIR" "$FIREFOX_DIR"

cat > "$CHROME_DIR/$HOST_NAME.json" <<JSON
{
  "name": "$HOST_NAME",
  "description": "Mirrorfox native messaging host",
  "path": "$BIN_DIR/mirrorfox-host",
  "type": "stdio",
  "allowed_origins": ["chrome-extension://$CHROME_ID/"]
}
JSON

cat > "$FIREFOX_DIR/$HOST_NAME.json" <<JSON
{
  "name": "$HOST_NAME",
  "description": "Mirrorfox native messaging host",
  "path": "$BIN_DIR/mirrorfox-host",
  "type": "stdio",
  "allowed_extensions": ["$FIREFOX_ID"]
}
JSON

if [ "$LAUNCH_AGENT" = 1 ]; then
  PLIST="$HOME/Library/LaunchAgents/dev.mirrorfox.app.plist"
  mkdir -p "$(dirname "$PLIST")"
  cat > "$PLIST" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>dev.mirrorfox.app</string>
  <key>ProgramArguments</key><array><string>$BIN_DIR/mirrorfox-app</string></array>
  <key>RunAtLoad</key><true/>
  <key>StandardOutPath</key><string>$HOME/Library/Logs/Mirrorfox.log</string>
  <key>StandardErrorPath</key><string>$HOME/Library/Logs/Mirrorfox.log</string>
  <!-- Restart after a crash, but not after "Quit Mirrorfox" (exit code 0). -->
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
</dict>
</plist>
PLIST
  SERVICE="gui/$(id -u)/dev.mirrorfox.app"
  launchctl bootout "$SERVICE" 2>/dev/null || true
  # bootout is asynchronous: wait for the old instance to go away before reloading.
  for _ in $(seq 1 50); do
    launchctl print "$SERVICE" >/dev/null 2>&1 || break
    sleep 0.1
  done
  launchctl bootstrap "gui/$(id -u)" "$PLIST"
  echo "Mirrorfox will now start at login."
fi

echo "Installed to $BIN_DIR"
echo "Native messaging hosts registered for Chrome and Firefox."
echo "Next: load the extensions from $ROOT/extensions (see README)."
