# Atlas

A live progress map for a folder of markdown notes (an Obsidian vault, say), **that Claude can keep up to date for you**.
You keep writing notes the way you already do. Atlas reads them, live, and shows
where you stand: your notes stay the only record of your data, and there is no account and no cloud.
What you do keep is one config file that says where each number lives in your notes; when a note or
heading it names is renamed, Atlas says so. With [Claude mode](#works-with-claude) on, Claude Code can look after that file too.

![Home](docs/screenshots/home.png)

- **Home**: today's checks, plan and log (step to any other day with ← →), the next few days, "you are here" on the road ahead, a small map.
- **Tree**: one big goal, or several side by side, broken into areas, projects, topics and single records. Every node shows
  how full it is, what happened (matching log lines), what is next (matching plan rows) and its source note.
- **Road**: milestones on a time line that compresses the far future.
- **Progress**: one card per measured thing. Open one to see how the number is calculated and how it
  moved over a day, week, month, year or all time.

If something cannot be read it says `no data`, never `0`. A percent that leaves something out says so.

## Works with Claude

If you use [Claude Code](https://claude.com/claude-code) in your notes folder, you don't have to maintain the map by hand.
Turn on "Claude keeps this map up to date" in the settings (`c`):

- **The map moves into your notes** as `atlas.toml`, where Claude can edit it: a new course, goal, habit or exam date
  can go on the map in the same session that writes it into your notes.
- **Atlas says what it needs.** Broken references, and goals you keep writing about that nothing measures, are listed in
  `.atlas/requests.md` for Claude to fix.
- **Tell Claude from the map.** Press `a` and type "add my IELTS exam on 12 March". The line waits in `.atlas/asks.md`
  until Claude has done it.
- **A mistake in the map does not take Atlas down.** It names the mistake, also to Claude.

![A line for Claude](docs/screenshots/ask.png)

Then add this to the `CLAUDE.md` in your notes folder:

> Atlas shows my goals from `atlas.toml`. When a course, habit, goal or fixed date is added, changes or ends, edit it in
> the same change; then look at `.atlas/requests.md` and `.atlas/asks.md`.

Atlas never starts Claude and sends nothing anywhere: Claude reads these files when you run it in the folder, or
on a schedule you set up (`claude -p`). It is off by default, and Atlas works fully without it.
More in [docs/config.md](docs/config.md#claude-kept-up-to-date-by-claude).

![Settings](docs/screenshots/settings.png)

## Ticking

Atlas does not change your notes, until you switch on "tick tasks" in the settings (`c`). Then the boxes on
Home and in open notes can be clicked, also from your phone. It writes the mark into your note and nothing else:
`[ ]` ↔ `[x]` on a task line, or a `✓` in front of an item in your plan table. If the note has changed
since you saw it, Atlas refuses and shows you the new version.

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

The Linux files are signed; the Windows and macOS ones are not yet, so the system asks the first time. On Windows:
"More info" → "Run anyway". On macOS: right-click Atlas → Open (or
`xattr -dr com.apple.quarantine /Applications/Atlas.app`).

### Check a download

Every file for every system can be checked with the [GitHub command line tool](https://cli.github.com). It proves that
the file was built from this repository by its public release workflow, and not changed since:

```sh
gh attestation verify <file> --repo Noarex/atlas
```

On Linux you can also use the release key, [`packaging/atlas-release-key.asc`](packaging/atlas-release-key.asc)
(fingerprint `1B07 D8B7 2F95 1DFB 90A8 BBCF 9702 15B4 214F 1A93`):

```sh
gpg --import atlas-release-key.asc
gpg --verify SHA256SUMS.asc SHA256SUMS && sha256sum --ignore-missing -c SHA256SUMS
sudo rpm --import atlas-release-key.asc && rpm -K Atlas-<version>-1.x86_64.rpm   # the .rpm carries its own signature
```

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

**On your phone:** open the settings (`c`) on the computer. They list its VPN (Tailscale works well) and home
network addresses: set a phone password, switch an address on, and open it on the phone, which asks for the
password once. No restart is needed. Without a password only a VPN address can be switched on, and nothing can be ticked from
the phone. Settings can only be changed on the computer itself. The connection is plain HTTP, so use a VPN outside your home.
To keep Atlas reachable without the window, run `atlas serve` as a [user service](packaging/atlas.service). Folders listed
under `private` are never served; with `only`, nothing but the folders you list is.

## Keys

`1`–`4` views · `/` search goals and notes · `?` all keys · `a` a line for Claude (Claude mode) · `j` `k` move · `h` `l` fold · `⏎` open · `esc` back · `o` open in Obsidian · `c` settings: ticking, phone access and password, any problems, the config's path; in the desktop app also `e` open it in your editor, `f` show it in the file manager, `n` pick another notes folder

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
  model.rs    config -> today, plan, log, the road; model/ has the notes folder, metrics and tree
  server.rs   tiny HTTP server, file watcher, long-poll /api/data
  tick.rs     the only code that writes into a note
  claude.rs   Claude mode: the map in the notes folder, requests.md and asks.md
  settings.rs what the settings panel can change in the config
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
tick changes its mark and nothing else. Known limits:

- It reads the common part of markdown, not all of it: no HTML tables, no Dataview queries.
- A changed note rebuilds the whole picture; what did not change comes from a cache. With 4,000
  notes (19 MB) and 20 of them changing every second, that took about a tenth of one CPU core.
- The connection is plain HTTP.
- The Windows and macOS installers are not signed yet.

## Code signing policy

- **Linux:** the `.rpm`, the `.AppImage` and the checksum list of each release are signed with the release key above.
- **Windows:** Atlas is applying to the free programme for open source projects. Once accepted: free code signing provided by
  [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).
- **Roles:** author, reviewer and approver of every release: [Noarex](https://github.com/Noarex).
- **What gets signed:** only files built from this repository by [its release workflow](.github/workflows/release.yml).
- **Privacy:** this program will not transfer any information to other networked systems unless specifically requested by
  the user or the person installing or operating it.
- **Uninstall:** Windows: Settings → Apps → Atlas. macOS: move Atlas to the bin. Linux: your package manager, or delete the AppImage.
  Your config stays in the folder shown under `c`; delete it if you no longer want it.

## License

MIT
