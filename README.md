# Mirrorfox 🦊

A macOS menu bar app, written in Rust, that **mirrors your Chrome bookmarks into Firefox**.

Chrome is the source of truth. Firefox only reflects it: changes flow one way, Chrome → Firefox.

> Status: early design. Nothing works yet.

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

## Planned

- [x] `mirrorfox-core`: tree model, one-way diff, wire protocol
- [x] `mirrorfox-host`: native messaging relay
- [x] `mirrorfox-app`: menu bar app, socket server, ID mapping, sync state machine (first sync asks before deleting Firefox-only bookmarks)
- [ ] Chrome extension (reads the bookmark tree and streams changes)
- [ ] Firefox extension (applies changes)
- [ ] Folder mapping (Bookmarks bar ↔ Bookmarks Toolbar, Other bookmarks ↔ Other Bookmarks)
- [ ] LaunchAgent to start at login

## License

[MIT](LICENSE). Free for anyone to use, modify and redistribute.
