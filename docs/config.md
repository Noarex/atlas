# Config reference

Atlas reads one TOML file: `$ATLAS_CONFIG`, else `~/.config/atlas/atlas.toml`
(`%APPDATA%\atlas\atlas.toml` on Windows). The desktop app writes a starter one on
first start, `atlas init /path/to/notes` does the same from a terminal, and
[`example/atlas.toml`](../example/atlas.toml) uses every feature against a made-up vault.
Atlas reloads the file when you save it. If an edit does not parse, the last good
config stays in use and the error is listed in the status line and under `c` (config).
`atlas check` prints what it understood and lists problems.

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
| `private` | folders Atlas never reads or serves, e.g. `["Journal", "Finance/Taxes"]` |

## `[server]`

| key | default | meaning |
|---|---|---|
| `port` | `8790` | |
| `hosts` | `["127.0.0.1"]` | addresses to listen on. Add a LAN or VPN address (Tailscale, say) to open Atlas on your phone. Requests for any other host name are refused. If an address is not up yet, Atlas retries every 30 s. |

The server only answers GET, never writes to the notes folder, and has no login: only
list addresses you trust.

## `[locale]`

| key | default | meaning |
|---|---|---|
| `day_starts_at` | `5` | hours after midnight that still belong to the previous day ("the day ends when you sleep") |
| `months` | English | month names your notes use, January first, e.g. `["Oca", "Şub", ...]`; used to read dates like `4 Jan` |
| `weekdays` | English | weekday names, Monday first |

Dates are found in text as `2027-01-04`, `4 Jan`, `4 Jan 2027` or `Jan 4`. A date without a year is taken as the nearest one.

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
| `entry` | see below | pattern for one log line, with `time` and `text` groups |

The default `entry` reads list items that start with a time in parentheses:

```markdown
- (08:15) Woke up, walk 20 min
- (10:35) Physics block closed (65 min)
```

Log lines feed Home's log, `[[today.checks]]`, `latest` metrics, and the "what
happened" list of every tree node whose `keywords` appear in the line.

## `[[plan]]`: what is planned

A markdown table whose first column is a date and second column the items of that day.

| key | default | meaning |
|---|---|---|
| `file`, `section` | | the note and (optional) heading the table is under |
| `date_col`, `value_col` | `0`, `1` | columns |
| `split` | `" · "` | separator between items in one cell |

An item starting with `✓`, `✅` or `[x]` is done; a ~~struck~~ item is dropped.
Today's items go to Home, the next three days below them, and items matching a node's
`keywords` appear under that node as "next".

## `[today]`

```toml
[today]
counters = ["study-blocks"]       # node ids whose metric is shown big on Home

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

Nodes are listed parents first. The first node is the root.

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

| kind | reads | example |
|---|---|---|
| `counter` | `value` (and `target`) groups; with several matches `pick = "last"` (default), `"first"` or `"max"`, or `order = ["week", "value"]` to take the highest by those groups. `target_pattern` reads the target from the same note (its `value` group), so a total kept in the note moves with it. A `week` group also draws a weekly history. | `pattern = 'W(?P<week>\d+): (?P<value>\d+)/(?P<target>\d+)'` → `3/8 blocks` |
| `checklist` | `- [ ]` / `- [x]` items in `file` (+ `section`), or in every note matching `glob` | `glob = "Projects/**/*.md"` → `12/40 tasks` |
| `range` | a `value` (and `date`) group; `start` and `target` in the config give the percent | `80.6 kg → 75 kg`, `5.6 kg to go` |
| `table` | numbers in column `value_col` (default 2) of table `table` (default 0), dates in `date_col`; `pattern` with a `value` group picks the number out of the cell; `target`, `keep` (history length, 30) | `74% (target 90%)` with a sparkline |
| `latest` | the newest log line matching `pattern` (its `value` group, or the whole match); `strip` removes a pattern from it | `Spanish review round 13 ✓` |
| `countdown` | a `date` group in a note, or `date = "2027-01-08"` in the config | `in 4 days` |

### `[node.children]`

| kind | makes one leaf per | keys |
|---|---|---|
| `checklist` | checklist item (grouped under the headings above them; done items count as 100%) | `file`, `section`, `title_max` (cut long items to this many characters) |
| `list` | list line matching `pattern` (`title`, optional `stage`, `next` groups) | `stage_max`, `done` (pattern for finished lines) |
| `files` | note matching `glob`; a leading `YYYY-MM-DD` in the file name becomes the leaf's date | `exclude` (pattern), `match_log = true` (tie log lines by title) |
| `table` | table row | `table`, `title_col` (1), `detail_col` (2); column 0 is the date |
