# Atlas

A read-only progress map for a folder of markdown notes (an Obsidian vault, say).
You keep writing notes the way you already do. Atlas reads them, live, and shows:

- **Home**: today's checks, plan, log, the next few days, "you are here" on the road ahead, a small map.
- **Tree**: one big goal broken into areas, projects, topics and single records. Every node shows
  how full it is, what happened (matching log lines), what is next (matching plan rows), and its source note.
- **Road**: milestones on a time line that compresses the far future.
- **Progress**: one card per measured thing, with a small history where there is one.

No second record to keep, no account, no network. If something cannot be read it says
`no data`, never `0`. There are no streak counters.

## Run it

```sh
cd web && npm install && npm run build && cd ..
cargo build --release
# try it on the bundled example vault (dates are pinned so "today" has data):
ATLAS_NOW=2027-01-04T15:00 ./target/release/atlas serve --config example/atlas.toml
# open http://127.0.0.1:8791
```

Your own config lives at `~/.config/atlas/atlas.toml` (start from `example/atlas.toml`).
`atlas check` prints what Atlas understood from your notes and lists config problems.

The desktop window is `atlas-app` (Tauri). It reuses a running `atlas serve` or starts one itself.

## How it fits together

```
core/   Rust. Reads notes, builds one JSON snapshot, serves it.
  md.rs       markdown pieces: frontmatter, sections, tables, checklists
  dates.rs    finds dates in text ("4 Jan", "2027-01-04"), month names from the config
  model.rs    config -> metrics, the tree, today, the road
  server.rs   tiny HTTP server, file watcher, long-poll /api/data
  theme.rs    gruvbox / slate / nord
web/    TypeScript UI (no framework), bundled by esbuild and embedded into the binary.
app/    Tauri window around the same server.
example/  a made-up vault and its config.
```

The server rebuilds the snapshot when a note changes (and once a minute, for the date),
and the page waits on `/api/data?tag=…&wait=25` so updates show up within a second.
It only answers GET, only on the hosts in the config, and never reads folders listed under `private`.

### Metric kinds

| kind | reads | shows |
|---|---|---|
| `counter` | `value`/`target` groups in a note | `3/8 blocks` |
| `checklist` | `- [x]` items in a note or section | `12/40 steps` |
| `range` | dated values, a start and a target | `80.6 kg → 75 kg` |
| `table` | a column of a markdown table | last value against a target |
| `latest` | the newest matching daily-log line | the line itself |
| `countdown` | a date in a note | `in 9 days` |

Children of a node can come from a checklist, a list pattern, a table, or a glob of files.

## License

MIT
