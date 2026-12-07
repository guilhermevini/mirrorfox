#!/usr/bin/env bash
# Signs the Firefox extension with Mozilla as "unlisted" (free, not published
# on the add-ons store) so it can be installed permanently.
#
# One-time setup: create an account at https://addons.mozilla.org and generate
# API credentials at https://addons.mozilla.org/developers/addon/api/key/
#
#   WEB_EXT_API_KEY=user:123:456 WEB_EXT_API_SECRET=... scripts/sign-firefox.sh
#
# The signed .xpi lands in dist/. Install it by dragging it onto a Firefox
# window (or about:addons > gear > Install Add-on From File).
# Each signature needs a new version number in extensions/firefox/manifest.json.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
: "${WEB_EXT_API_KEY:?set WEB_EXT_API_KEY (see the comment at the top of this script)}"
: "${WEB_EXT_API_SECRET:?set WEB_EXT_API_SECRET (see the comment at the top of this script)}"

npx --yes web-ext@10.8.0 sign \
  --source-dir "$ROOT/extensions/firefox" \
  --artifacts-dir "$ROOT/dist" \
  --channel unlisted

echo "Signed add-on:"
ls -1 "$ROOT/dist"/*.xpi
