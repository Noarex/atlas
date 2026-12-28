# Changelog

## 0.7.0

- **Claude mode**, one switch in the settings, off by default. The map of your goals moves from the config into your notes, where
  Claude Code can keep it up to date. Atlas lists what it needs in `.atlas/requests.md`: broken references, and goals that have
  notes but no measure. Press `a` to leave Claude a line ("add my exam on 12 March"). See `docs/config.md`.
- **Search reads the notes.** `/` also finds lines inside your notes and opens the note there. Private folders stay out.
- **This week:** how many points each goal moved in 7 days, on Home and on the goal.
- **Pace:** a goal named in a coming milestone shows how much a day is left, next to last week's speed.
- **Daily checks over 14 days,** with the run of days, and a mark on the one you missed yesterday.
- `?` lists the keys.
- **Smaller updates:** the page fetches the other days only when they change, not with every update.
- **A mistake in a map no longer stops the start:** the page opens and names it.
- The map can be a file of its own with `map = "..."`, also without Claude mode.

## 0.6.2

- **A tick on a detail no longer finishes the whole item.** "Night bus (ticket ✓)" stays open until you tick the trip itself.
  A tick before or after the item, or at the start of a bracket ("quiz (✓ Monday)"), counts as before.
- **Crossed out with a reason counts as given up.** "~~Test on Sunday~~ (back on Monday)" was still shown as open.

## 0.6.1

- **Eight times less work per change.** Atlas now keeps what it worked out from each note and redoes only the notes that
  changed: on a real vault, one update takes 3 ms instead of 25. The page it makes is the same, byte for byte.
- A slow pattern in the config costs its time once, not on every change.
- The first change after a start is as quick as the later ones.

## 0.6.0

- **Settings panel** (`c`, or "settings" in the bottom bar): switch ticking on, open Atlas for your phone and set the
  phone password there. No config editing, no restart. It only works on the computer Atlas runs on.
- **Ticking covers the whole plan.** Items in a `[[plan]]` table can be ticked too: Atlas puts a `✓` in front of the item and
  takes it away again. Before, only `- [ ]` tasks had a box to click. `tick = false` leaves a table alone.
- **Sign-in page.** The phone asks for the password once. Before, you had to open a link with the password in it. (Old links
  still work.) A new password signs all other devices out.
- A home network address can only be opened with a password.
- **Signed Linux files:** the `.rpm`, the `.AppImage` and the list of checksums are signed, and every installer for every system
  can be checked with `gh attestation verify`. See "Check a download" in the README.
- Atlas is no longer described as read-only: it still writes nothing until you switch ticking on.
- The release pages of 0.3.0 to 0.5.1 had lost their patch notes. They are back.

## 0.5.1

- A percent says what it leaves out: "1 of 2 parts have data", or "source missing" when a note
  or heading is gone. The progress history no longer records the jump that a lost source causes.
- Ordinary daily notes fill the log: every plain list item counts, with or without a time.
  Before, only lines like `- (08:15) text` did. To keep it that way, set `[daily] entry` (see
  `docs/config.md`). `[daily] optional = true` silences the warning about an empty log.
- Log lines land on the right step: keywords match whole words and numbers, and steps whose
  titles begin alike are told apart.
- Dates and tables inside code blocks are no longer read as plans, and month names are only
  read when they stand on their own ("2 temel" is not 2 July).
- A misspelt setting inside a node, metric, plan or road entry is reported, and so is a metric
  without a `file`.
- 99.9% is shown as 99%, never as 100%.
- Less work in the background: with 4,000 notes and four of them changing every second, Atlas
  uses about 7% of one core (0.5.0: 9%, 0.4.0: 25%).
- The web code has tests too, and `model.rs` is split into reading, metrics and tree.

## 0.5.0

- Atlas tells you when the config and the notes no longer match: a renamed or missing note,
  heading, table or column, a pattern or `glob` that matches nothing, a misspelt setting.
  Before, that only showed as "no data". `atlas check` exits with 1 when there are problems.
  `optional = true` keeps it quiet where something may be missing.
- `[server] key`: a password for other devices. Atlas warns when an address is open to a
  network without one.
- `only`: list the folders Atlas may read, everything else stays out. A `private` entry that
  does not exist is reported.
- Tick tasks from the page, also on a phone: `[server] edit = true` (off by default). It changes one
  character of that line, and refuses if the note changed since you saw it. From another device
  it needs `key`.
- Tasks in the day's note appear in that day's plan on Home (`[daily] tasks = false`: not).
- Several goals can stand side by side: more than one node may have no `parent`.
- Notes are read more carefully. Fixed: tables and headings in code blocks, and tasks in `~~~`
  blocks and comments, were counted; tables without outer pipes or inside quotes, and
  numbered or quoted tasks, were missed; `section = "Week"` could pick "Week 10"; "2 marathons"
  was read as 2 March; "Jan 4" was documented but not read.
- Given-up tasks (`- [-]`, `~~struck~~`) no longer count as open.
- `[locale] date_order` reads dates like `04/05/2027`; without it they are reported, not guessed.
- The starter config leaves archives, templates and similar folders out of the task counts and
  shows plain counts instead of percentages. `checklist` has `exclude`.
- Saving a note in a large folder takes about half the work (4,000 notes: 126 → 56 ms), and the
  progress history is written at most every 30 seconds.

## 0.4.0

- Home steps through days: `←` `→` (or `h` `l`), the buttons, or a swipe. Past days show
  what was planned, done and logged; coming days show the plan; `t` returns to today.
- Progress details have dated charts with ranges of a day, week, month, year or everything.
- Atlas keeps a dated record of progress from now on, and `atlas backfill` fills earlier
  days from the git history of the notes. Days without data stay a gap.
- New metric kinds: `composite` (several weighted parts: what is done, how well, how
  regularly), `activity`, `marks` and `logged`. `counter` can count or average its matches,
  `table` can average the last rows and tell whether they are rising.
- `private` accepts exceptions: `"!Folder/Note.md"`.
- Rebuilds take about a quarter less time from a cold start, and less again while running.
  Phones get the data compressed (about a third of the size on a large map).
- Fixed: a bad `date_format` or day count in the config could stop live updates until a
  restart; frequent writes in ignored folders could delay the minute check (new day, theme);
  folders linked in a circle hung the server; notes with Windows line ends or a BOM were
  misread; tasks inside code blocks were counted.
- Fixed: a live update no longer scrolls the open note back or folds lines you opened;
  a plan item after midnight belongs to the coming night; a frozen connection no longer
  says "live"; `[[links]]` with `&` or `'` open; web links open from the desktop app.
- `today.counters` matches a node's whole id or its last part, no longer any ending.
- The page is served with a strict content security policy.

## 0.3.0

- The tree starts folded: only the top areas show until you open them.
- Progress: clicking a card opens its details beside the cards (metric, next dates,
  parts, log) instead of jumping to the tree; "show in tree" is one click away.
- Today's plan follows the clock: an open item with a leading time ("08:30 …") or a
  deadline ("until 10:59") is marked "time passed" / "deadline passed", or "in 25 min"
  when it is close. If the day's log mentions the item's code (GEO101 …) near that time
  it says "in log 08:28". The view redraws every minute.
- A tick after the task text ("call the doctor ✓ (report taken)") now counts as done.
- Counter metrics: `target_pattern` reads the target from the note.
- Any metric: `[node.metric.context]` shows a second metric under the value.

## 0.2.0 (2026-12-26)

- Config panel (`c`): where the config file is, the Atlas version, and every problem. A config edit that does not parse is now shown there and in the status line (the last good config stays in use); before, it was only printed to the terminal.
- In the desktop app the panel can open the config in your editor (`e`), show it in the file manager (`f`) and go back to the folder picker (`n`; `esc` returns without changing anything).
- The map page gets only these three window commands; everything else stays limited to the bundled first-start page.
- A plain `cargo build` now gives the same production app as `tauri build` (the PKGBUILD relies on it).

## 0.1.0 (2026-12-26)

First public release.

- Rust core: reads markdown notes (frontmatter, sections, tables, checklists, daily logs) into one snapshot; tiny read-only HTTP server with a file watcher and long-poll updates.
- TypeScript UI with four views: home, tree, road, progress. Keyboard first, three themes, works on a phone.
- Desktop app (Tauri): reuses a running server or starts one; first start picks a notes folder (Obsidian vaults are listed) and writes a starter config; a second launch focuses the open window.
- `atlas init` writes a starter config: daily notes from Obsidian's settings, one tree node per top folder with its task count.
- `checklist` metrics can count tasks across many notes (`glob`); daily note names can use any date format (`date_format`).
- Installers for Linux (.deb, .rpm, .AppImage), macOS (.dmg) and Windows (.msi, .exe); a PKGBUILD for Arch.
