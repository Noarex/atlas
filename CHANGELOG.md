# Changelog

## 0.1.0 (2026-12-26)

First public release.

- Rust core: reads markdown notes (frontmatter, sections, tables, checklists, daily logs) into one snapshot; tiny read-only HTTP server with a file watcher and long-poll updates.
- TypeScript UI with four views: home, tree, road, progress. Keyboard first, three themes, works on a phone.
- Desktop app (Tauri): reuses a running server or starts one; first start picks a notes folder (Obsidian vaults are listed) and writes a starter config; a second launch focuses the open window.
- `atlas init` writes a starter config: daily notes from Obsidian's settings, one tree node per top folder with its task count.
- `checklist` metrics can count tasks across many notes (`glob`); daily note names can use any date format (`date_format`).
- Installers for Linux (.deb, .rpm, .AppImage), macOS (.dmg) and Windows (.msi, .exe); a PKGBUILD for Arch.
