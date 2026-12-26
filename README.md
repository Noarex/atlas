# Atlas

An entirely vibe-coded read-only progress map for a folder of markdown notes (an Obsidian vault, say).
You keep writing notes the way you already do. Atlas reads them, live, and shows
where you stand: your notes stay the only record of your data, and there is no account and no cloud.
What you do keep is one config file that says where each number lives in your notes; when a note or
heading it names is renamed, Atlas says so.

![Home](docs/screenshots/home.png)

- **Home**: today's checks, plan and log (step to any other day with ← →), the next few days, "you are here" on the road ahead, a small map.
- **Tree**: one big goal, or several side by side, broken into areas, projects, topics and single records. Every node shows
  how full it is, what happened (matching log lines), what is next (matching plan rows) and its source note.
- **Road**: milestones on a time line that compresses the far future.
- **Progress**: one card per measured thing. Open one to see how the number is calculated and how it
  moved over a day, week, month, year or all time.

If something cannot be read it says `no data`, never `0`. A percent that leaves something out says so. There are no streak counters.
Atlas never writes to your notes, unless you let it tick tasks (`edit = true`, off by default):
then it changes the one character between the brackets of that `- [ ]` line.

| Tree | Road | Progress |
|---|---|---|
| ![Tree](docs/screenshots/tree.png) | ![Road](docs/screenshots/road.png) | ![Progress](docs/screenshots/progress.png) |

## Install

Download the file for your system from the [latest release](https://github.com/Noarex/atlas/releases/latest):

| system | file |
|---|---|
| Debian, Ubuntu | `Atlas_<version>_amd64.deb` |
| Fedora, openSUSE | `Atlas-<version>-1.x86_64.rpm` |
| any Linux | `Atlas_<version>_amd64.AppImage` (make it executable, run it) |
| Arch | `makepkg -si` in [`packaging/arch`](packaging/arch/PKGBUILD) |
| macOS | `Atlas_<version>_aarch64.dmg` (Apple Silicon) or `_x64.dmg` (Intel) |
| Windows | `Atlas_<version>_x64-setup.exe` or `_x64_en-US.msi` |

The builds are not signed. On macOS, the first time: right-click Atlas → Open (or
`xattr -dr com.apple.quarantine /Applications/Atlas.app`). On Windows: "More info" → "Run anyway".

## First start

Open Atlas and pick your notes folder (Obsidian vaults on the computer are listed).
Atlas writes a starter config and shows the map right away:

- your daily notes (found from Obsidian's settings, or the folder full of `YYYY-MM-DD.md` files) become the log;
- tasks (`- [ ]`) in the day's note appear on Home as that day's plan;
- every top folder becomes a node that counts its ticked tasks. It is a count and not a percent,
  because "buy milk" and "ship v1.0" are not the same amount of progress.

That is all Atlas can know by itself. The rest you point out in the config, a few lines each: the
table that holds your plan, the dates on the road, and the number in your notes that really
measures a goal (pages, kilos, scores, or several of them weighted together).

Then grow it: open the config (its path is shown on the first-start page; usually
`~/.config/atlas/atlas.toml`, `%APPDATA%\atlas\atlas.toml` on Windows), add goals,
counters, a plan table, dates for the road. Atlas reloads on save.
**[docs/config.md](docs/config.md)** explains every key, and
[`example/atlas.toml`](example/atlas.toml) uses all of them against a made-up vault.

## Command line

The app doubles as the command line tool (`atlas-app <command>`; built from source it is also `atlas`):

```
atlas init [FOLDER]   write a starter config (default: your last opened Obsidian vault)
atlas check           print what Atlas reads from your notes, and any config problems
atlas serve           run only the server, for a browser or a phone
atlas dump            print the full JSON snapshot
```

**In a browser instead of a window:** `atlas serve` is the whole of Atlas; the desktop app is only a
window around it. If you do not want to run an unsigned app, build the `atlas` command from source
(below) and open `http://127.0.0.1:8790`.

**On your phone:** add the computer's LAN or VPN address (Tailscale works well) to
`[server] hosts`, run `atlas serve` (or the [user service](packaging/atlas.service)),
open `http://<address>:8790`. Anyone who can reach that address can read the notes, so on
a network you share with others also set `[server] key`: each device then opens
`http://<address>:8790/?key=<your key>` once. The connection itself is plain HTTP; use a VPN
outside your home. The server only answers GET and only for the listed addresses. It never
serves folders listed under `private`; with `only` it serves nothing but the folders you list.

## Keys

`1`–`4` views · `/` search · `j` `k` move · `h` `l` fold · `⏎` open · `esc` back · `o` open in Obsidian · `c` config: the file's path and any problems; in the desktop app also `e` open it in your editor, `f` show it in the file manager, `n` pick another notes folder

## Build from source

Needs Rust (stable) and Node.js; on Linux also the WebKitGTK development files
(`webkit2gtk-4.1` on Arch, `libwebkit2gtk-4.1-dev` on Debian/Ubuntu).

```sh
npm --prefix web ci && npm --prefix web run build
cargo build --release            # target/release/atlas and target/release/atlas-app
# try it on the bundled example vault (dates are pinned so "today" has data):
ATLAS_NOW=2027-01-04T15:00 ./target/release/atlas serve --config example/atlas.toml
# open http://127.0.0.1:8791
# installers for your system:
npm ci && npx tauri build
```

## How it fits together

```
core/   Rust. Reads notes, builds one JSON snapshot, serves it.
  md.rs       markdown pieces: frontmatter, sections, tables, checklists
  dates.rs    finds dates in text ("4 Jan", "2027-01-04"), month names from the config
  model.rs    config -> metrics, the tree, today, the road
  server.rs   tiny HTTP server, file watcher, long-poll /api/data
  init.rs     starter config for a notes folder
  theme.rs    gruvbox / slate / nord
web/    TypeScript UI (no framework), bundled by esbuild and embedded into the binary.
app/    Tauri window around the same server, plus the first-start page.
example/  a made-up vault and its config.
```

The server rebuilds the snapshot when a note changes (and once a minute, for the date);
the page waits on `/api/data?tag=…&wait=25`, so changes show up within a second.
Idle, it uses no CPU to speak of; the server takes about 20 MB of memory.

## How far to trust it

The code was written by an AI, so judge it by what is checked. Every push runs the tests on Linux,
macOS and Windows. They cover the note reader (tables, tasks, code blocks, comments, Windows line ends, dates in words
and numbers), broken and misspelt configs, private folders, access from other devices, and that a
tick changes one byte and nothing else. Known limits:

- It reads the common part of markdown, not all of it: no HTML tables, no Dataview queries.
- A changed note rebuilds the whole picture; what did not change comes from a cache. With 4,000
  notes (19 MB) and 20 of them changing every second, that took about a tenth of one CPU core.
- The connection is plain HTTP, and the installers are not signed.

## License

MIT
