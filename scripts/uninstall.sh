#!/usr/bin/env bash
# Removes everything scripts/install.sh installed. Your bookmarks are not touched.
set -euo pipefail
HOST_NAME="dev.mirrorfox.host"
launchctl bootout "gui/$(id -u)/dev.mirrorfox.app" 2>/dev/null || true
rm -f "$HOME/Library/LaunchAgents/dev.mirrorfox.app.plist"
rm -f "$HOME/Library/Application Support/Google/Chrome/NativeMessagingHosts/$HOST_NAME.json"
rm -f "$HOME/Library/Application Support/Mozilla/NativeMessagingHosts/$HOST_NAME.json"
rm -rf "$HOME/Library/Application Support/Mirrorfox"
rm -f "$HOME/Library/Logs/Mirrorfox.log"
echo "Mirrorfox removed. Remove the two extensions from your browsers manually."
