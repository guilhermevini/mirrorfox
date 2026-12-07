# Mirrorfox 🦊

A macOS menu bar app, written in Rust, that **mirrors your Chrome bookmarks into Firefox**.

Chrome is the source of truth. Firefox only reflects it: changes flow one way, Chrome → Firefox.

> Status: early design. Nothing works yet.

## How it works

```
Chrome extension ──native messaging──▶ mirrorfox (Rust, menu bar) ──native messaging──▶ Firefox extension
   (bookmarks API)                       state + diff engine                              (bookmarks API)
```

- A small extension in each browser uses the official `bookmarks` WebExtension API, so Mirrorfox never touches `Bookmarks` (Chrome) or `places.sqlite` (Firefox) directly. No risk of corrupting data, and it works while both browsers are open.
- A Rust host talks to both extensions through native messaging, keeps a local mapping of Chrome IDs to Firefox IDs, and computes the diff.
- The menu bar icon shows sync status and offers "Sync now".

## Planned

- [ ] Rust workspace: `mirrorfox-core` (diff/mapping), `mirrorfox-host` (native messaging), `mirrorfox-app` (menu bar)
- [ ] Chrome extension (reads the bookmark tree and streams changes)
- [ ] Firefox extension (applies changes)
- [ ] Folder mapping (Bookmarks bar ↔ Bookmarks Toolbar, Other bookmarks ↔ Other Bookmarks)
- [ ] LaunchAgent to start at login

## License

[MIT](LICENSE). Free for anyone to use, modify and redistribute.
