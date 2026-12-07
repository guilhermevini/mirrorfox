# Mirrorfox 🦊

A macOS menu bar app, written in Rust, that **mirrors your Chrome bookmarks into Firefox**.

Chrome is the source of truth. Firefox only reflects it: changes flow one way, Chrome → Firefox.

> Status: early. The pieces are built and tested individually (core, host relay, app, and the host-to-app path end to end), but the browser extensions have not been exercised in real browsers yet. Expect rough edges.

## How it works

```
Chrome ext ──native msg──▶ mirrorfox-host ─┐
                                           ├─ unix socket ─▶ mirrorfox-app (menu bar: state + diff)
Firefox ext ◀─native msg── mirrorfox-host ─┘
```

Each browser launches its own tiny `mirrorfox-host` relay (browsers start native hosts per extension, so they can't talk to each other directly). The long-lived menu bar app owns the state and runs the diff.

- A small extension in each browser uses the official `bookmarks` WebExtension API, so Mirrorfox never touches `Bookmarks` (Chrome) or `places.sqlite` (Firefox) directly. No risk of corrupting data, and it works while both browsers are open.
- The app keeps a local mapping of Chrome IDs to Firefox IDs and computes the diff.
- The menu bar icon shows sync status and offers "Sync now".

## Install

Requires macOS and a [Rust toolchain](https://rustup.rs).

```sh
git clone https://github.com/guilhermevini/mirrorfox
cd mirrorfox
scripts/install.sh --launch-agent   # builds, installs, registers native hosts, starts at login
```

Then load the two extensions (they only need to be loaded once):

- **Chrome**: open `chrome://extensions`, turn on *Developer mode*, *Load unpacked*, and pick `extensions/chrome`. Its ID is fixed (`extensions/chrome/EXTENSION_ID`), which is what the native host manifest allows.
- **Firefox**: for a quick try, open `about:debugging#/runtime/this-firefox`, *Load Temporary Add-on*, and pick `extensions/firefox/manifest.json`. Temporary add-ons are removed when Firefox quits; see [Permanent Firefox install](#permanent-firefox-install) to keep it.

The fox in the menu bar shows what's going on:

| Fox | Meaning |
| --- | --- |
| solid | Firefox is in sync with Chrome (the menu says when, and how many changes) |
| spinning | syncing |
| faded | waiting for Chrome and/or Firefox (is the extension loaded?) |
| with a dot | the first sync wants to delete Firefox-only bookmarks: confirm it from the menu |
| with a "!" | error (details in the menu) |

**The first sync asks before deleting** anything that exists in Firefox but not in Chrome.

To remove everything: `scripts/uninstall.sh`.

### Permanent Firefox install

Firefox only keeps add-ons signed by Mozilla. Signing as *unlisted* is free and doesn't publish anything on the add-ons store:

1. Create an account at [addons.mozilla.org](https://addons.mozilla.org) and generate API credentials at [addons.mozilla.org/developers/addon/api/key](https://addons.mozilla.org/developers/addon/api/key/).
2. Run:
   ```sh
   WEB_EXT_API_KEY=user:... WEB_EXT_API_SECRET=... scripts/sign-firefox.sh
   ```
3. Drag the `.xpi` from `dist/` onto a Firefox window and accept. Remove the temporary copy from `about:debugging` if it's still loaded.

Each new signature needs a higher `version` in `extensions/firefox/manifest.json`.

### Troubleshooting

- The menu's *Show log* opens `~/Library/Logs/Mirrorfox.log`: connections, every status change, and any bookmark Firefox refused to change.
- A faded fox means a browser isn't connected: check that its extension is loaded, and look at the extension's console (`chrome://extensions` > *service worker*; `about:debugging` > *Inspect*).

## How the sync works

- Chrome → Firefox only. If you edit bookmarks in Firefox, Mirrorfox notices and puts Chrome's version back.
- Top-level folders are paired by type: Bookmarks bar ↔ Bookmarks Toolbar, Other bookmarks ↔ Other Bookmarks, Mobile ↔ Mobile. If Chrome keeps both local and Google-account bookmarks, the two folders of each type are merged (account first). Admin-managed bookmarks and Firefox's *Bookmarks Menu* are left alone.
- Bookmarks that already exist in Firefox with the same URL (or folders with the same title) in the same place are reused, not recreated.
- Moving a bookmark in Chrome moves it in Firefox (one operation, not a delete and re-create).
- Firefox separators are removed (Chrome has none).

## Planned

- [ ] Verify against real Chrome and Firefox, fix whatever turns up
- [ ] Prebuilt releases (`.app` bundle, signed Firefox add-on attached to GitHub releases)
- [ ] Other Chromium browsers (Brave, Edge) as the source
