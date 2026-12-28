# Config reference

Atlas reads one TOML file: `$ATLAS_CONFIG`, else `~/.config/atlas/atlas.toml`
(`%APPDATA%\atlas\atlas.toml` on Windows). The desktop app writes a starter one on
first start, `atlas init /path/to/notes` does the same from a terminal, and
[`example/atlas.toml`](../example/atlas.toml) uses every feature against a made-up vault.
Atlas reloads the file when you save it. If an edit does not parse, the last good
config stays in use and the error is listed in the status line and under `c` (settings).
`atlas check` prints what it understood, lists problems and exits with 1 if there are any.

The config points into your notes, so renaming a note, a heading or a table column can break a
reference. Atlas reports each one (a missing note or heading, a pattern or `glob` that matches
nothing, a column that is not there, a misspelt setting, a `private` folder that does not exist)
in the status line, under `c` and in `atlas check`. If something is allowed to be missing, such as a
folder you have not filled yet, put `optional = true` next to its `file` or `glob`.

Paths inside the notes folder use `/` on every system. Patterns are regular
expressions (Rust `regex` syntax plus look-around); write them in single quotes
(`'...'`) so backslashes stay as they are. Anything Atlas cannot read shows as
`no data`, never as `0`.

## Top level

| key | meaning |
|---|---|
| `title` | window and page title |
| `vault` | the notes folder; `~` and paths relative to the config file work |
| `obsidian_vault` | vault name for "open in Obsidian" links (default: the folder name) |
| `private` | folders Atlas never reads or serves, e.g. `["Journal", "Finance/Taxes"]`. `"!Journal/Plans.md"` makes an exception for one note or folder inside them. An entry that does not exist is reported, because it hides nothing |
| `map` | a second TOML file, usually inside the notes folder (a path relative to it), that holds the parts about your life: `title`, `[locale]`, `[daily]`, `[[plan]]`, `[today]`, `[road]`, `[[node]]`. Anything else in it is ignored and reported, so a synced map can never open a private folder or change who may connect |
| `only` | the other way round: the only folders and notes Atlas may read, e.g. `["Projects", "Plan.md"]`. New folders stay out until you list them. `private` still applies inside them |

## `[server]`

| key | default | meaning |
|---|---|---|
| `port` | `8790` | |
| `hosts` | `["127.0.0.1"]` | addresses to listen on. Add a LAN or VPN address (Tailscale, say) to open Atlas on your phone. Requests for any other host name are refused. If an address is not up yet, Atlas retries every 30 s. Changes apply at once. |
| `edit` | `false` | `true` lets the page tick tasks: `- [ ]` ↔ `- [x]` in the day's note on Home and in any open note, and `✓` in front of an item of a `[[plan]]` table. Atlas changes only that mark, and refuses if the line is no longer the one you saw. From another device it also needs `key` |
| `key` | | a password for other devices, at least 6 characters. Each one is asked for it once and remembered by a cookie; a new password signs them all out. This computer itself needs none |

All three (`hosts`, `edit`, `key`) can be set in the settings panel (`c`), on this computer only. The panel changes just those
lines of the file; your comments and order stay.

Without `edit = true` and `[claude]` Atlas never writes to the notes folder. Without a `key`, anyone who can
reach a listed address can read the notes; Atlas reports that for every address that is not this
computer or a Tailscale one. It speaks plain HTTP, so the key can be seen on the network it travels
over: use a VPN outside your home.

## `[claude]`: kept up to date by Claude

`enabled = true`, or the switch under `c`. Atlas itself never calls Claude and sends nothing anywhere: it only leaves two
files in the notes folder, for a Claude Code session or a scheduled `claude -p` of yours to read.

- The first time you switch it on in the settings, the map keys move into `atlas.toml` in the notes folder and `map` points to it.
  A copy of the old config stays next to it as `atlas.before-claude.toml`.
- `.atlas/requests.md`: what Atlas needs, rewritten when it changes. Broken references, and goals that have notes but no measure.
  `measure = false` on a node says that it needs none.
- `.atlas/asks.md`: lines typed on the page (`a`). Whoever did one ticks it: `- [x]`. From another device this needs `key`.

A line for your `CLAUDE.md`: "Atlas shows my goals from `atlas.toml`. When a course, habit, goal or fixed date is added, changes or
ends, edit it in the same change; then look at `.atlas/requests.md` and `.atlas/asks.md`."

## `[locale]`

| key | default | meaning |
|---|---|---|
| `day_starts_at` | `5` | hours after midnight that still belong to the previous day ("the day ends when you sleep") |
| `months` | English | month names your notes use, January first, e.g. `["Oca", "Şub", ...]`; used to read dates like `4 Jan` |
| `weekdays` | English | weekday names, Monday first |
| `date_order` | | `"dmy"` or `"mdy"`: how to read dates written only in numbers, like `04/05/2027`. Without it Atlas does not guess; it reports them |

Dates are found in text as `2027-01-04`, `4 Jan`, `4 Jan 2027`, `Jan 4` or `January 4th, 2027` (month first: English names only). A date without a year is taken as the nearest one.

## `[theme]`

| key | meaning |
|---|---|
| `name` | `gruvbox`, `slate` or `nord` |
| `follow` | optional file whose first word is a theme name; Atlas switches when it changes (for a system-wide light/dark switch) |

## `[daily]`: the log

| key | default | meaning |
|---|---|---|
| `path` | | daily note path with `{date}`, e.g. `"Daily/{date}.md"` |
| `date_format` | `%Y-%m-%d` | how `{date}` is written ([strftime](https://docs.rs/chrono/latest/chrono/format/strftime/index.html)); `atlas init` converts Obsidian's format |
| `lookback_days` | `21` | how many days of log to read |
| `tasks` | `true` | show the tasks (`- [ ]`) of the day's note in that day's plan on Home; `false` leaves them out |
| `optional` | `false` | `true`: no warning when there are no daily notes, or no log lines in them |
| `entry` | see below | pattern for one log line, with `text` and optionally `time` groups |

By default every plain list item of a daily note is a log line, with or without a time:

```markdown
- Read chapter 3
- 08:15 Woke up, walk 20 min
- (10:35) Physics block closed (65 min)
```

Tasks (they belong to the plan), items that are only a link, code blocks and frontmatter are
skipped. If your daily notes hold lists that are not a log, keep to lines with a time:

```toml
[daily]
entry = '^\s*[-*+]\s+\((?P<time>\d{1,2}:\d{2})\)\s*(?P<text>.+)$'
```

Log lines feed Home's log, `[[today.checks]]`, `latest` metrics, and the "what
happened" list of every tree node whose `keywords` appear in the line. A keyword has to begin
where a word begins (`art` is not in "started"), and `13.2` is not in "13.25". Steps found in a
note look for their own title: its section number, or its first telling words. Two steps that
would look for the same words use their full titles.

## `[[plan]]`: what is planned

A markdown table whose first column is a date and second column the items of that day.

| key | default | meaning |
|---|---|---|
| `file`, `section` | | the note and (optional) heading the table is under |
| `date_col`, `value_col` | `0`, `1` | columns |
| `split` | `" · "` | separator between items in one cell |
| `tick` | `true` | with `[server] edit`, items can be ticked on the page: Atlas puts `✓ ` in front of the item, and takes it away again. `false` for a table that another program writes |

An item with a `✓` or `✅`, or starting with `[x]`, is done; a ~~struck~~ item is dropped, also with its reason in brackets after it. A tick
inside a bracket is about a detail (`night bus (ticket ✓)`) and leaves the item open, unless the bracket starts with it.
Today's items go to Home, the next three days below them, and items matching a node's
`keywords` appear under that node as "next". If you move old rows to an archive note, add
that note as a second `[[plan]]` so past days on Home still show what was planned.

## `[today]`

```toml
[today]
counters = ["study-blocks"]       # node ids whose metric is shown big on Home
days_ahead = 21                   # how far ahead Home can step through planned days

[[today.checks]]                  # ticked when today's log has a matching line
name = "Reading"
pattern = '(?i)read.*pages'
```

## `[road]`: dates ahead

```toml
[[road.source]]          # rows of a table: one milestone per row with a date
file = "Courses/Exams.md"
section = "Finals"
date_col = 0
label_col = 1
prefix = "Final "        # put before each label
label_split = '\s+·'     # cut the label at the first match (default: " (" or " — ")
filter = 'exam'          # optional: keep rows matching this (case-insensitive)
group = "final"          # colour group

[[road.milestone]]       # or one date written here
date = "2027-07-01"
label = "Weight ≤ 75 kg"
note = "Health/Weight.md"
group = "goal"
```

## `[[node]]`: the tree

Nodes are listed parents first. One node without a `parent` is the root. With several, they stand side by
side under the map's title, which then has no percent of its own.

| key | meaning |
|---|---|
| `id` | name other nodes use as `parent` (default: the title) |
| `parent` | id of the parent node |
| `title` | |
| `note` | the node's own note: its first paragraph becomes the summary, and the tree links to it |
| `summary` | text instead of the note's first paragraph |
| `keywords` | words that tie log lines ("what happened") and plan items ("next") to this node |
| `calm` | `true` for things without pressure (hobbies): neutral colour, and the node does not pull its parent's percent down |
| `metric` | how full the node is (below) |
| `children` | leaves read from notes (below); one table or a list of them |

A node's percent is its own metric's percent, else the average of its children.

### `[node.metric]`

Common keys: `kind`, `label` (small text before the value), `unit`, `show_pct = false`
(show the value without a bar). A `[node.metric.context]` table holds a second metric of
any kind whose text is shown as the small line under the value (for example the last quiz
score under a chapters-passed counter). Most kinds read `file` (+ optional `section`) and a
`pattern` with named groups.

`section` finds the heading with exactly that text, else the first one that starts with it. Tables,
tasks and headings inside code blocks and comments (`<!-- -->`, `%% %%`) are not read; a `pattern`
sees the note as it is written.

| kind | reads | example |
|---|---|---|
| `counter` | `value` (and `target`) groups; with several matches `pick = "last"` (default), `"first"`, `"max"`, `"mean"` (average of all) or `"count"` (how many matches), or `order = ["week", "value"]` to take the highest by those groups. `target_pattern` reads the target from the same note (its `value` group), so a total kept in the note moves with it. A `week` group also draws a weekly history. | `pattern = 'W(?P<week>\d+): (?P<value>\d+)/(?P<target>\d+)'` → `3/8 blocks` |
| `checklist` | `- [ ]` / `- [x]` items in `file` (+ `section`), or in every note matching `glob` (`exclude`: a pattern for paths to leave out). Numbered and quoted tasks count too; a given-up task (`- [-]` or `~~struck~~`) is left out of the total | `glob = "Projects/**/*.md"` → `12/40 tasks` |
| `range` | a `value` (and `date`) group; `start` and `target` in the config give the percent | `80.6 kg → 75 kg`, `5.6 kg to go`; with dates also a chart |
| `table` | numbers in column `value_col` (default 2) of table `table` (default 0), dates in `date_col`; `pattern` with a `value` group picks the number out of the cell; `target`, `keep` (history length, 30). `aggregate = "mean"` with `last = 5` uses the average of the last rows and says whether it is rising | `74% (target 90%)` with a sparkline |
| `latest` | the newest log line matching `pattern` (its `value` group, or the whole match); `strip` removes a pattern from it | `Spanish review round 13 ✓` |
| `countdown` | a `date` group in a note, or `date = "2027-01-08"` in the config | `in 4 days` |
| `activity` | on how many of the last `days` (14) something happened: log lines matching `pattern`, or the dates in a table (`file`, `table`, `date_col`). `target` = days you aim for. A missed day lowers it a little; there is no streak to lose. | `9/14 days (aim 10)` |
| `marks` | right against wrong in a note's lines matching `pattern`: counts `good` (`✓`, `✅`) and `bad` (`✗`, `❌`) | `17 right / 5 wrong` |
| `logged` | a number you write in the daily log: `value`, optional `from` (for "p. 18 → 21") and `name` (one line per book in the chart, plus the total per day) | `Dune p. 212` |
| `composite` | several of the above weighted together (below) | |

#### `composite`: more than one number

One number rarely says how a goal is going. A composite puts together what was asked, what
is done, how well, and how regularly:

```toml
[node.metric]
kind = "composite"
min_coverage = 0.5            # below this share of measured weight there is no percent

[[node.metric.part]]
name = "chapters"             # done, out of what is required
weight = 0.35
kind = "counter"
file = "Languages/Spanish.md"
pattern = 'Chapters: (?P<value>\d+)/(?P<target>\d+)'

[[node.metric.part]]
name = "scores"               # how well
weight = 0.35
kind = "table"
file = "Languages/Spanish.md"
pattern = '\(%(?P<value>\d+)\)'
aggregate = "mean"
last = 5
target = 90

[[node.metric.part]]
name = "practice"             # how regularly
weight = 0.3
kind = "activity"
pattern = '(?i)spanish.*✓'
target = 10
```

A part is any metric with a `name` and a `weight` (default 1; `0` shows it without counting
it). A part without data is left out of the average instead of counting as 0. Progress shows
every part with its own bar and chart.

The same goes for a node that averages the nodes below it, and the page says so: "2 of 3 parts
have data". When a source that had data disappears (a renamed note or heading), the node is
marked "source missing" and the progress history keeps its last value for that day or leaves a
gap, so a lost low number never shows up as progress.

### Progress over time

While the server runs, Atlas writes each day's percent, value and parts of every node to
`~/.local/share/atlas/history-<id>.json` (`%LOCALAPPDATA%\atlas` on Windows; one file per
config, never inside the notes folder). The charts in Progress read it, together with the
dates already in your notes. If the notes folder is a git repository, `atlas backfill` fills
the days before that from the commits. A day without data is a gap in the chart, not a 0.

### `[node.children]`

| kind | makes one leaf per | keys |
|---|---|---|
| `checklist` | checklist item (grouped under the headings above them; done items count as 100%) | `file`, `section`, `title_max` (cut long items to this many characters) |
| `list` | list line matching `pattern` (`title`, optional `stage`, `next` groups) | `stage_max`, `done` (pattern for finished lines) |
| `files` | note matching `glob`; a leading `YYYY-MM-DD` in the file name becomes the leaf's date | `exclude` (pattern), `match_log = true` (tie log lines by title) |
| `table` | table row | `table`, `title_col` (1), `detail_col` (2); column 0 is the date |
