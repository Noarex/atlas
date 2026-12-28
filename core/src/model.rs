//! Build the whole picture (today, tree, road) from a notes folder and a
//! config. Every reader is defensive: a missing file, section or pattern
//! gives `null`, which the interface shows as "no data" (never 0).

mod kept;
mod metrics;
mod search;
mod tree;
mod vault;

pub use kept::{Line, Log, Text};
use metrics::iso;
pub use metrics::{fmt, metric};
pub use search::search_notes;
pub use tree::{build_tree, leaf_keyword, slug};
pub use vault::{GitRev, Vault, commit_before, first_commit};

use crate::dates::Locale;
use crate::md;
use crate::spec::{list, n, number, s, u};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use fancy_regex::Regex;
use serde_json::{Map, Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::time::SystemTime;

/// A log line is any list item of a daily note, with or without a time: "- went for a run",
/// "- 09:30 went for a run", "- (09:30) went for a run". Tasks belong to the plan instead.
pub const DEFAULT_ENTRY: &str =
    r"^\s*[-*+]\s+(?:\**\(?(?P<time>\d{1,2}:\d{2})(?:\s*[-–]\s*\d{1,2}:\d{2})?\)?\**:?\s*(?:[-–]\s+)?)?(?:\(\d{1,2}:\d{2}[^)]*\)\s*)?(?P<text>\S.*)$";

type Obj = Map<String, Value>;

type TaskCount = (SystemTime, u64, (usize, usize));

/// Modified time, length and text of a note that was read.
type KeptText = (SystemTime, u64, Rc<Text>);

thread_local! {
    /// Compiled patterns survive between rebuilds (the server rebuilds on one thread).
    static USER_RX: RefCell<HashMap<String, Rc<Regex>>> = RefCell::new(HashMap::new());
    /// Notes read by name (the config's sources, daily notes), read again only when they change.
    static TEXTS: RefCell<HashMap<PathBuf, KeptText>> = RefCell::new(HashMap::new());
    /// Task counts per note, with the file time and size they belong to.
    static TASKS: RefCell<HashMap<PathBuf, TaskCount>> = RefCell::new(HashMap::new());
    /// The date patterns take longer to compile than most vaults take to read.
    static LOCALE: RefCell<Option<(Value, Rc<Locale>)>> = const { RefCell::new(None) };
}

// ------------------------------------------------------------------ context
/// A daily note of the log window that exists.
pub struct Daily {
    pub date: NaiveDate,
    pub source: String,
    pub text: Rc<Text>,
}

/// The log of one day.
pub struct Day {
    pub date: NaiveDate,
    pub source: String,
    pub log: Rc<Log>,
}

#[derive(Debug, Clone)]
pub struct PlanItem {
    pub date: NaiveDate,
    pub text: String,
    pub raw: String,
    pub done: bool,
    pub dropped: bool,
    pub source: String,
    /// where it can be ticked: its line (from 0) and that line as written
    pub task: Option<(usize, String)>,
    /// one of several items in a table row, not a task line of its own
    pub in_row: bool,
}

pub struct Ctx<'a> {
    pub cfg: &'a Value,
    pub vault: Vault,
    pub locale: Rc<Locale>,
    pub today: NaiveDate,
    /// oldest first
    pub days: Vec<Day>,
    pub plan: Vec<Rc<PlanItem>>,
    /// Where the config and the notes no longer fit together, shown in the interface.
    pub drift: RefCell<Vec<String>>,
    /// How often a source was missing so far. A node that raises it has lost its source.
    lost: Cell<usize>,
}

impl Ctx<'_> {
    /// Compiled user pattern (kept between builds).
    pub fn re(&self, pattern: &str) -> Result<Rc<Regex>, String> {
        if let Some(r) = USER_RX.with(|c| c.borrow().get(pattern).cloned()) {
            return Ok(r);
        }
        let r = Rc::new(Regex::new(pattern).map_err(|e| format!("bad pattern {pattern:?}: {e}"))?);
        USER_RX.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() > 1000 {
                c.clear(); // many config edits: start over
            }
            c.insert(pattern.to_string(), r.clone());
        });
        Ok(r)
    }

    fn warn(&self, text: String) {
        let mut d = self.drift.borrow_mut();
        if !d.contains(&text) {
            d.push(text);
        }
    }

    /// Like `warn`, unless the config says that this may be missing (`optional = true`).
    fn miss(&self, spec: &Value, text: String) {
        if spec.get("optional") != Some(&Value::Bool(true)) {
            self.lost.set(self.lost.get() + 1);
            self.warn(text);
        }
    }

    /// Every log line, oldest first.
    fn entries(&self) -> impl Iterator<Item = (&Day, &Line)> {
        self.days.iter().flat_map(|d| d.log.lines.iter().map(move |l| (d, l)))
    }

    fn body(&self, spec: &Value) -> Option<Rc<Text>> {
        let Some(file) = s(spec, "file") else {
            self.miss(spec, format!("{} has no `file`: nothing to read", s(spec, "kind").unwrap_or("an entry")));
            return None;
        };
        let Some(text) = self.vault.text(file) else {
            self.miss(spec, format!("{file}: no such note (moved, renamed, or private)"));
            return None;
        };
        let Some(title) = s(spec, "section").filter(|t| !t.is_empty()) else { return Some(text) };
        let body = self.kept(&text, "section", title, || md::section(&text, Some(title)).map(|t| Text::new(Rc::new(t))));
        if body.is_none() {
            self.miss(spec, format!("{file}: no heading that starts with {:?}", s(spec, "section").unwrap_or("")));
        }
        body.as_ref().clone()
    }

    /// The table a spec points at, out of `body`.
    fn table(&self, spec: &Value, body: &str) -> Option<md::Table> {
        let at = u(spec, "table", 0);
        let mut tabs = md::tables(body);
        if at >= tabs.len() {
            self.miss(spec, format!("{}: {} table(s), but the config asks for table {at} (counted from 0)", place(spec), tabs.len()));
            return None;
        }
        Some(tabs.swap_remove(at))
    }

    /// The date in a table cell. A date that is there but cannot be read is reported.
    fn cell_date(&self, spec: &Value, cell: &str) -> Option<NaiveDate> {
        let text = md::plain(cell);
        let d = self.locale.first(&text, self.today);
        if d.is_none() && self.locale.has_numeric(&text) {
            self.warn(format!("{}: dates like {text:?} are not read; set date_order = \"dmy\" or \"mdy\" under [locale]", place(spec)));
        }
        d
    }

    /// (done, all) tasks of one note. The counts are kept between builds and read again
    /// only when the file's time or size changes.
    fn tasks(&self, rel: &str) -> (usize, usize) {
        let stamp = self.vault.stamp(rel);
        if let Some(st) = &stamp
            && let Some(hit) = TASKS.with(|c| c.borrow().get(&st.0).filter(|(t, l, _)| (Some(*t), *l) == (st.1, st.2)).map(|h| h.2))
        {
            return hit;
        }
        let n = self.vault.read_fresh(rel).map_or((0, 0), |t| count_tasks(&t));
        if let Some((path, Some(time), len)) = stamp {
            TASKS.with(|c| c.borrow_mut().insert(path, (time, len, n)));
        }
        n
    }

    fn glob(&self, spec: &Value, pattern: &str) -> Result<Vec<String>, String> {
        let mut found = self.vault.glob(pattern);
        if found.is_empty() {
            self.miss(spec, format!("no note matches {pattern:?}"));
        }
        if let Some(rx) = s(spec, "exclude").map(|p| self.re(p)).transpose()? {
            found.retain(|rel| !rx.is_match(rel).unwrap_or(false));
        }
        Ok(found)
    }
}

fn count_tasks(text: &str) -> (usize, usize) {
    let items = md::checklist(text);
    let live = items.iter().filter(|i| !i.dropped);
    (live.clone().filter(|i| i.done).count(), live.count())
}

/// "File.md › Section", for messages.
fn place(spec: &Value) -> String {
    match s(spec, "section").filter(|x| !x.is_empty()) {
        Some(sec) => format!("{} › {sec}", s(spec, "file").unwrap_or("?")),
        None => s(spec, "file").unwrap_or("?").to_string(),
    }
}

/// A day ends when you go to sleep, not at midnight: anything before
/// `starts_at` o'clock still belongs to the previous day.
pub fn logical_today(now: NaiveDateTime, starts_at: i64) -> NaiveDate {
    (now - Duration::hours(starts_at)).date()
}

/// One regex match with its named groups (owned, so it outlives the text).
#[derive(Debug, Default)]
pub struct Hit {
    groups: HashMap<String, String>,
    pub whole: String,
}

impl Hit {
    fn get(&self, name: &str) -> Option<&str> {
        self.groups.get(name).map(|s| s.as_str())
    }
    fn num(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(number)
    }
}

fn to_hit(rx: &Regex, c: &fancy_regex::Captures) -> Hit {
    let mut groups = HashMap::new();
    for name in rx.capture_names().flatten() {
        if let Some(m) = c.name(name) {
            groups.insert(name.to_string(), m.as_str().to_string());
        }
    }
    Hit { groups, whole: c.get(0).map(|m| m.as_str().to_string()).unwrap_or_default() }
}

fn search(rx: &Regex, text: &str) -> Option<Hit> {
    rx.captures(text).ok().flatten().map(|c| to_hit(rx, &c))
}

/// Like Python's `re.match`: the match has to start at the beginning.
fn match_start(rx: &Regex, text: &str) -> Option<Hit> {
    let c = rx.captures(text).ok().flatten()?;
    (c.get(0)?.start() == 0).then(|| to_hit(rx, &c))
}

fn has_group(rx: &Regex, name: &str) -> bool {
    rx.capture_names().flatten().any(|n| n == name)
}

/// All matches of `spec.pattern` in `spec.file` / `spec.section` (multi-line mode).
fn matches(ctx: &Ctx, spec: &Value) -> Result<(Vec<Hit>, Rc<Regex>), String> {
    let pattern = s(spec, "pattern").ok_or("missing pattern")?;
    let rx = ctx.re(&format!("(?m){pattern}"))?;
    let Some(body) = ctx.body(spec) else { return Ok((vec![], rx)) };
    let mut hits = vec![];
    for c in rx.captures_iter(&body) {
        let c = c.map_err(|e| e.to_string())?;
        hits.push(to_hit(&rx, &c));
    }
    if hits.is_empty() {
        ctx.miss(spec, format!("{}: nothing matches the pattern {pattern:?}", place(spec)));
    }
    Ok((hits, rx))
}

// ------------------------------------------------------------------ readers
/// Upper limit for day counts in the config (ten years), so date sums cannot overflow.
const MAX_DAYS: usize = 3660;

fn lookback(cfg: &Value) -> i64 {
    u(&cfg["daily"], "lookback_days", 21).min(MAX_DAYS) as i64
}

/// The daily notes of the log window that exist, oldest first.
fn daily_notes(ctx: &Ctx) -> Vec<Daily> {
    let daily = &ctx.cfg["daily"];
    let Some(path) = s(daily, "path") else { return vec![] };
    let fmt = s(daily, "date_format").filter(|f| valid_strftime(f)).unwrap_or("%Y-%m-%d");
    (0..=lookback(ctx.cfg)).rev().filter_map(|back| {
        let date = ctx.today - Duration::days(back);
        let source = path.replace("{date}", &date.format(fmt).to_string());
        let text = ctx.vault.text(&source)?;
        Some(Daily { date, source, text })
    }).collect()
}

fn bare_link(line: &str) -> bool {
    let item = line.trim_start().trim_start_matches(['-', '*', '+']).trim();
    item.strip_prefix("[[").and_then(|r| r.strip_suffix("]]")).is_some_and(|r| !r.contains("]]"))
}

/// The log lines of one daily note. `own`: the `entry` pattern is from the config.
fn log_of(text: &str, rx: &Regex, own: bool) -> Log {
    let mut lines = vec![];
    for line in md::visible(md::frontmatter(text).1) {
        // A task is part of the plan, and a bare link is a list of notes, not a log.
        if !own && (md::mark_of(&line).is_some() || bare_link(&line)) {
            continue;
        }
        if let Some(h) = match_start(rx, &line) {
            let time = h.get("time").unwrap_or("");
            lines.push(Line {
                time: if time.is_empty() { String::new() } else { format!("{time:0>5}") },
                text: md::plain(h.get("text").unwrap_or("")),
            });
        }
    }
    Log::new(lines)
}

fn read_log(ctx: &Ctx, notes: &[Daily]) -> Vec<Day> {
    let daily = &ctx.cfg["daily"];
    let Some(path) = s(daily, "path") else { return vec![] };
    let own = s(daily, "entry");
    let Ok(rx) = ctx.re(own.unwrap_or(DEFAULT_ENTRY)) else { return vec![] };
    let days: Vec<Day> = notes.iter().map(|n| Day {
        date: n.date,
        source: n.source.clone(),
        log: ctx.kept(&n.text, "log", &format!("{own:?}"), || log_of(&n.text, &rx, own.is_some())),
    }).collect();
    if days.is_empty() {
        ctx.miss(daily, format!("[daily]: no note found at {path:?} for the last {} days", lookback(ctx.cfg)));
    } else if days.iter().all(|d| d.log.lines.is_empty()) {
        let why = if own.is_some() { "no line matches the `entry` pattern" } else { "none has a list item (\"- went for a run\")" };
        ctx.miss(daily, format!("[daily]: {} daily notes found, but {why}: the log stays empty", days.len()));
    }
    days
}

/// chrono panics while formatting a bad pattern, so check it first.
pub fn valid_strftime(fmt: &str) -> bool {
    use std::fmt::Write;
    // Written for real: a time field such as %H is a valid pattern but fails on a plain date.
    !fmt.is_empty() && write!(String::new(), "{}", NaiveDate::default().format(fmt)).is_ok()
}

pub const DEFAULT_SPLIT: &str = " · ";

fn split_items(cell: &str, sep: &str) -> Vec<String> {
    let parts: Vec<String> = if sep.is_empty() {
        vec![cell.trim().to_string()]
    } else {
        // A separator inside a bracket or a bold run is part of one item: "2 blocks (14.4 · 14.5)".
        let (mut out, mut from, mut depth, mut bold, mut i) = (Vec::new(), 0, 0usize, false, 0);
        while i < cell.len() {
            let rest = &cell[i..];
            if depth == 0 && !bold && rest.starts_with(sep) {
                out.push(cell[from..i].trim().to_string());
                i += sep.len();
                from = i;
                continue;
            }
            if rest.starts_with("**") {
                bold = !bold;
                i += 2;
                continue;
            }
            match rest.as_bytes()[0] {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
        out.push(cell[from..].trim().to_string());
        out
    };
    parts.into_iter().filter(|p| !md::plain(p).is_empty()).collect()
}

/// A tick that is about the item. One inside a bracket is about a detail ("night bus (ticket ✓)"),
/// unless the bracket starts with it ("quiz (✓ Monday)").
fn ticked(t: &str) -> bool {
    let (mut depth, mut before) = (0usize, ' ');
    for c in t.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '✓' | '✅' if depth == 0 || before == '(' => return true,
            _ => {}
        }
        if !c.is_whitespace() {
            before = c;
        }
    }
    false
}

/// Crossed out as a whole, with at most a reason in brackets after it: "~~gym~~ (closed)".
fn given_up(t: &str) -> bool {
    match t.rfind("~~").map(|i| t.split_at(i + 2)) {
        Some((head, why)) => md::struck(head) && (why.trim().is_empty() || why.trim().starts_with('(') && why.trim().ends_with(')')),
        None => false,
    }
}

/// (done, dropped) for a plan item written as free text.
pub fn classify(raw: &str) -> (bool, bool) {
    let t = raw.trim().trim_start_matches('*').trim();
    let whole = raw.trim().trim_matches('*').trim();
    let lower = t.to_lowercase();
    // A tick after the task counts too ("call the doctor ✓ (report taken)"); items are
    // already split on the separator, so the tick belongs to this item.
    let done = !md::struck(whole) && (ticked(t) || lower.starts_with("[x]"));
    (done, !done && given_up(whole))
}

/// The plan items in the tables of one `[[plan]]` entry; `tick`: with their place in the note.
fn plan_table(ctx: &Ctx, src: &Value, tick: bool) -> Vec<Rc<PlanItem>> {
    let mut out = vec![];
    let Some(body) = ctx.body(src) else { return out };
    let (dcol, vcol) = (u(src, "date_col", 0), u(src, "value_col", 1));
    let sep = s(src, "split").unwrap_or(DEFAULT_SPLIT);
    // where the rows are in the note, for the page to tick their items
    let note = s(src, "file").filter(|_| tick).and_then(|f| ctx.vault.read(f));
    let start = note.as_ref().and_then(|t| md::section_at(t, s(src, "section"))).map_or(0, |(_, at)| at);
    let lines: Vec<&str> = note.as_ref().map(|t| t.lines().collect()).unwrap_or_default();
    for table in md::tables_at(&body) {
        for (at, row) in table.iter().skip(1) {
            if row.len() <= dcol.max(vcol) {
                continue;
            }
            let Some(date) = ctx.cell_date(src, &row[dcol]) else { continue };
            for raw in split_items(&row[vcol], sep) {
                let (done, dropped) = classify(&raw);
                let line = lines.get(start + at).filter(|l| crate::tick::spot(l, &raw, sep).is_some() && crate::tick::flip(&raw, !done).is_some());
                let task = line.map(|l| (start + at, l.to_string()));
                let source = s(src, "file").unwrap_or("").to_string();
                out.push(Rc::new(PlanItem { date, text: md::plain(&raw).replace("~~", ""), raw, done, dropped, source, task, in_row: true }));
            }
        }
    }
    out
}

/// The tasks in the note of one day.
fn plan_tasks(n: &Daily) -> Vec<Rc<PlanItem>> {
    if !n.text.contains('[') {
        return vec![];
    }
    let lines: Vec<&str> = n.text.lines().collect();
    md::checklist(&n.text).into_iter().filter_map(|t| {
        let text = md::plain(&t.text).replace("~~", "");
        (!text.is_empty()).then(|| Rc::new(PlanItem {
            date: n.date, text, raw: t.text, done: t.done && !t.dropped, dropped: t.dropped,
            source: n.source.clone(), task: Some((t.line, lines[t.line].to_string())), in_row: false,
        }))
    }).collect()
}

fn read_plan(ctx: &Ctx, notes: &[Daily]) -> Vec<Rc<PlanItem>> {
    let mut out = vec![];
    for src in list(ctx.cfg, "plan") {
        let tick = editable(ctx.cfg) && src.get("tick") != Some(&Value::Bool(false));
        out.extend(ctx.kept_for("plan", src, if tick { "tick" } else { "" }, || plan_table(ctx, src, tick)).iter().cloned());
    }
    if ctx.cfg["daily"].get("tasks") != Some(&Value::Bool(false)) {
        for n in notes {
            out.extend(ctx.kept(&n.text, "tasks", &format!("{} {}", n.date, n.source), || plan_tasks(n)).iter().cloned());
        }
    }
    out
}

/// A plan item as the page gets it; with editing on, task lines say where they can be ticked.
fn plan_json(ctx: &Ctx, p: &PlanItem) -> Value {
    let mut v = json!({ "text": p.text, "raw": p.raw, "done": p.done, "dropped": p.dropped, "source": p.source });
    if let Some((line, seen)) = p.task.as_ref().filter(|_| editable(ctx.cfg)) {
        v["line"] = json!(line);
        if p.in_row {
            v["in_row"] = json!(true); // its text (`raw`) is enough to find it again
        } else {
            v["seen"] = json!(seen);
        }
    }
    v
}

pub fn editable(cfg: &Value) -> bool {
    cfg["server"].get("edit") == Some(&Value::Bool(true))
}

// ------------------------------------------------------------------ today / road
/// Plan, log and daily checks of one day (the home view can step through days).
fn day_view(ctx: &Ctx, date: NaiveDate) -> Value {
    let day = ctx.days.iter().find(|d| d.date == date);
    let mut checks = vec![];
    for c in list(&ctx.cfg["today"], "checks") {
        let hit = day.zip(s(c, "pattern"))
            .and_then(|(day, p)| Some(&day.log.lines[day.log.find(p, &*ctx.re(p).ok()?).last()?.0]));
        checks.push(json!({ "name": s(c, "name").unwrap_or("?"), "done": hit.is_some(),
                            "time": hit.map(|l| &l.time), "text": hit.map(|l| &l.text) }));
    }
    // The lists are put in as they are: `json!` would copy them.
    let mut v = json!({ "date": iso(date), "label": ctx.locale.label(date), "plan": null, "log": null, "checks": null });
    v["plan"] = ctx.plan.iter().filter(|p| p.date == date).map(|p| plan_json(ctx, p)).collect();
    v["log"] = day.into_iter().flat_map(|d| d.log.lines.iter().map(|l| json!({ "time": l.time, "text": l.text, "source": d.source }))).collect();
    v["checks"] = Value::Array(checks);
    v
}

/// Every day with something on it, from the start of the log window to `days_ahead`
/// (default 21) days ahead, today always included.
pub fn build_days(ctx: &Ctx) -> Vec<Value> {
    let back = lookback(ctx.cfg);
    let ahead = u(&ctx.cfg["today"], "days_ahead", 21).min(MAX_DAYS) as i64;
    let (lo, hi) = (ctx.today - Duration::days(back), ctx.today + Duration::days(ahead));
    let mut set: BTreeSet<NaiveDate> = BTreeSet::from([ctx.today]);
    set.extend(ctx.days.iter().filter(|d| !d.log.lines.is_empty()).map(|d| d.date));
    set.extend(ctx.plan.iter().map(|p| p.date));
    set.into_iter().filter(|d| *d >= lo && *d <= hi).map(|d| day_view(ctx, d)).collect()
}

pub fn build_today(ctx: &Ctx, nodes: &Obj) -> Value {
    let tcfg = &ctx.cfg["today"];
    let day = day_view(ctx, ctx.today);
    let (todays_plan, todays_log, checks) = (day["plan"].clone(), day["log"].clone(), day["checks"].clone());
    let mut counters = vec![];
    for nid in list(tcfg, "counters").into_iter().filter_map(Value::as_str) {
        if let Some((id, n)) = nodes.iter().find(|(id, _)| id.as_str() == nid || id.rsplit('/').next() == Some(slug(nid).as_str())) {
            counters.push(json!({ "id": id, "title": n["title"], "metric": n["metric"], "pct": n["pct"] }));
        }
    }
    let yesterday = ctx.today - Duration::days(1);
    let open = |p: &&Rc<PlanItem>| !p.done && !p.dropped;
    json!({
        "date": iso(ctx.today), "label": ctx.locale.label(ctx.today),
        "day_starts_at": n(&ctx.cfg["locale"], "day_starts_at").unwrap_or(5.0) as i64,
        "plan": todays_plan, "log": todays_log,
        "checks": checks, "counters": counters,
        "yesterday_open": ctx.plan.iter().filter(|p| p.date == yesterday).filter(open).count(),
        "upcoming": ctx.plan.iter()
            .filter(|p| p.date > ctx.today && p.date <= ctx.today + Duration::days(3)).filter(open).take(12)
            .map(|p| json!({ "date": iso(p.date), "text": p.text, "source": p.source }))
            .collect::<Vec<_>>(),
    })
}

/// The dated rows of one `[[road.source]]`, each with the key that finds doubles.
fn road_table(ctx: &Ctx, src: &Value) -> Vec<(String, NaiveDate, Value)> {
    let mut out = vec![];
    let Some(body) = ctx.body(src) else { return out };
    let (dcol, lcol) = (u(src, "date_col", 0), u(src, "label_col", 1));
    let filt = s(src, "filter").and_then(|f| ctx.re(&format!("(?i){f}")).ok());
    let cut = ctx.re(s(src, "label_split").unwrap_or(r"\s+\(|\s+—\s+")).ok();
    for table in md::tables(&body) {
        for row in table.iter().skip(1) {
            if row.len() <= dcol.max(lcol) {
                continue;
            }
            let label = md::plain(&row[lcol]);
            let date_text = md::plain(&row[dcol]);
            if let Some(f) = &filt
                && !f.is_match(&format!("{label} {date_text}")).unwrap_or(false) {
                    continue;
                }
            let Some(d) = ctx.cell_date(src, &row[dcol]) else { continue };
            let head = match cut.as_ref().and_then(|c| c.find(&label).ok().flatten()) {
                Some(m) => &label[..m.start()],
                None => &label[..],
            };
            let head: String = head.trim().chars().take(80).collect();
            let label = format!("{}{head}", s(src, "prefix").unwrap_or(""));
            out.push((format!("{d}|{}", label.to_lowercase()), d,
                      json!({ "label": label, "note": s(src, "file"), "group": s(src, "group").unwrap_or("") })));
        }
    }
    out
}

pub fn build_road(ctx: &Ctx) -> Vec<Value> {
    let rcfg = &ctx.cfg["road"];
    let mut out: Vec<(String, NaiveDate, Value)> = vec![];
    let mut put = |key: String, d: NaiveDate, v: Value| match out.iter_mut().find(|(k, _, _)| *k == key) {
        Some(e) => e.2 = v,
        None => out.push((key, d, v)),
    };
    for src in list(rcfg, "source") {
        for (key, d, v) in ctx.kept_for("road", src, "", || road_table(ctx, src)).iter() {
            put(key.clone(), *d, v.clone());
        }
    }
    for m in list(rcfg, "milestone") {
        let raw = match m.get("date") {
            Some(Value::String(d)) => d.clone(),
            Some(v) => v.to_string(),
            None => continue,
        };
        let (Some(d), Some(label)) = (ctx.locale.first(&raw, ctx.today), s(m, "label")) else { continue };
        put(format!("{d}|{}", label.to_lowercase()), d,
            json!({ "label": label, "note": s(m, "note"), "group": s(m, "group").unwrap_or("") }));
    }
    out.sort_by_key(|(_, d, _)| *d);
    out.into_iter()
        .map(|(_, d, mut v)| {
            v["date"] = json!(iso(d));
            v["days"] = json!((d - ctx.today).num_days());
            v
        })
        .collect()
}

// ------------------------------------------------------------------ entry
pub fn private(cfg: &Value) -> Vec<String> {
    list(cfg, "private").into_iter().filter_map(|v| v.as_str().map(String::from)).collect()
}

/// `only`: the folders and notes Atlas may read (empty: all but the private ones).
pub fn only(cfg: &Value) -> Vec<String> {
    list(cfg, "only").into_iter().filter_map(|v| v.as_str().map(String::from)).collect()
}

/// The notes folder with the config's limits applied.
pub fn vault_of(cfg: &Value) -> Vault {
    Vault::new(Path::new(s(cfg, "vault").unwrap_or(".")), &private(cfg)).only(&only(cfg))
}

pub fn build(cfg: &Value, now: NaiveDateTime) -> Value {
    build_in(cfg, now, vault_of(cfg))
}

/// Mistakes in the settings that decide what is read and who may see it. A misspelt
/// `private` folder would otherwise be served without a word.
fn settings_problems(cfg: &Value, vault: &Vault) -> Vec<String> {
    let mut out = vec![];
    const KNOWN: &[(&str, &[&str])] = &[
        ("", &["title", "vault", "map", "map_ignored", "map_error", "claude", "obsidian_vault", "private", "only", "server", "locale", "theme", "daily", "plan", "today", "road", "node"]),
        ("server", &["port", "hosts", "key", "edit"]),
        ("claude", &["enabled"]),
        ("locale", &["months", "weekdays", "day_starts_at", "date_order"]),
        ("theme", &["name", "follow"]),
        ("daily", &["path", "date_format", "entry", "lookback_days", "tasks", "optional"]),
    ];
    for (table, keys) in KNOWN {
        let at = if table.is_empty() { cfg } else { &cfg[*table] };
        for k in at.as_object().into_iter().flatten().map(|(k, _)| k).filter(|k| !keys.contains(&k.as_str())) {
            out.push(if table.is_empty() { format!("unknown setting {k:?}") } else { format!("unknown setting {k:?} in [{table}]") });
        }
    }
    if let Some(e) = s(cfg, "map_error") {
        out.push(format!("the map is not in use: {e}"));
    }
    for k in list(cfg, "map_ignored") {
        out.push(format!("the map cannot set {k}: that belongs in the config on this computer"));
    }
    unknown_keys(cfg, &mut out);
    if !vault.root.is_dir() {
        out.push(format!("the notes folder {} does not exist", vault.root.display()));
        return out;
    }
    for (key, paths) in [("private", private(cfg)), ("only", only(cfg))] {
        if cfg.get(key).is_some_and(|v| !v.is_string() && !v.as_array().is_some_and(|a| a.iter().all(Value::is_string))) {
            out.push(format!("{key} must be a list of folder names in quotes: it is not applied"));
        }
        for p in paths {
            let rel = p.trim_start_matches('!').trim_matches('/');
            if rel.is_empty() || !vault.root.join(rel).exists() {
                let effect = if key == "private" { "so this entry hides nothing" } else { "so this entry adds nothing" };
                out.push(format!("{key}: {p:?} is not in the notes folder, {effect}"));
            }
        }
    }
    if let Some(o) = cfg["locale"].get("date_order").filter(|o| !matches!(o.as_str(), Some("dmy" | "mdy"))) {
        out.push(format!("[locale] date_order must be \"dmy\" or \"mdy\", not {o}"));
    }
    out
}

/// Misspelt settings inside the lists: nodes with their metrics and children, plan, road, today.
/// One list of words for every metric kind: what matters is that a typo does not go unseen.
fn unknown_keys(cfg: &Value, out: &mut Vec<String>) {
    const NODE: &[&str] = &["id", "title", "parent", "note", "summary", "keywords", "icon", "calm", "metric", "children", "measure"];
    const METRIC: &[&str] = &["kind", "file", "section", "glob", "exclude", "pattern", "label", "unit", "target", "target_pattern",
        "start", "order", "pick", "strip", "show_pct", "optional", "context", "table", "value_col", "date_col", "last", "keep",
        "aggregate", "days", "date", "good", "bad", "min_coverage", "part", "name", "weight"];
    const CHILDREN: &[&str] = &["kind", "file", "section", "glob", "exclude", "pattern", "optional", "table", "title_col", "detail_col",
        "title_max", "done", "stage_max", "match_log"];
    const ROWS: &[&str] = &["file", "section", "table", "optional", "filter", "group", "prefix", "label_split", "split", "date_col", "label_col", "value_col", "tick"];
    let mut check = |at: &str, v: &Value, keys: &[&str]| {
        for k in v.as_object().into_iter().flatten().map(|(k, _)| k).filter(|k| !keys.contains(&k.as_str())) {
            out.push(format!("unknown setting {k:?} in {at}"));
        }
    };
    for node in list(cfg, "node") {
        let at = format!("node {:?}", s(node, "title").or(s(node, "id")).unwrap_or("?"));
        check(&at, node, NODE);
        let m = &node["metric"];
        check(&format!("{at} metric"), m, METRIC);
        check(&format!("{at} metric context"), &m["context"], METRIC);
        for p in list(m, "part") {
            check(&format!("{at} part {:?}", s(p, "name").unwrap_or("?")), p, METRIC);
        }
        let children = &node["children"];
        for c in children.as_array().map_or(std::slice::from_ref(children), Vec::as_slice) {
            check(&format!("{at} children"), c, CHILDREN);
        }
    }
    let plan = &cfg["plan"];
    for p in plan.as_array().map_or(std::slice::from_ref(plan), Vec::as_slice) {
        check("[[plan]]", p, ROWS);
    }
    check("[today]", &cfg["today"], &["counters", "checks", "days_ahead"]);
    for c in list(&cfg["today"], "checks") {
        check("[[today.checks]]", c, &["name", "pattern"]);
    }
    check("[road]", &cfg["road"], &["source", "milestone"]);
    for r in list(&cfg["road"], "source") {
        check("[[road.source]]", r, ROWS);
    }
    for m in list(&cfg["road"], "milestone") {
        check("[[road.milestone]]", m, &["date", "label", "note", "group"]);
    }
}

/// The logical day `now` belongs to under this config.
pub fn today_of(cfg: &Value, now: NaiveDateTime) -> NaiveDate {
    logical_today(now, n(&cfg["locale"], "day_starts_at").unwrap_or(5.0) as i64)
}

/// The month names and date order of the config, compiled once and kept until they change.
fn locale_of(loc: &Value) -> Rc<Locale> {
    let strings = |k: &str| -> Option<Vec<String>> {
        loc.get(k)?.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
    };
    LOCALE.with(|c| {
        let mut c = c.borrow_mut();
        match &*c {
            Some((had, l)) if had == loc => l.clone(),
            _ => {
                let l = Rc::new(Locale::new(strings("months"), strings("weekdays")).with_order(s(loc, "date_order")));
                *c = Some((loc.clone(), l.clone()));
                l
            }
        }
    })
}

pub fn build_in(cfg: &Value, now: NaiveDateTime, vault: Vault) -> Value {
    let loc = &cfg["locale"];
    let locale = locale_of(loc);
    let today = logical_today(now, n(loc, "day_starts_at").unwrap_or(5.0) as i64);
    let vault_name = vault.root.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut problems = settings_problems(cfg, &vault);
    let mut ctx = Ctx { cfg, vault, locale, today, days: vec![], plan: vec![], drift: RefCell::default(), lost: Cell::new(0) };
    let notes = daily_notes(&ctx);
    ctx.days = read_log(&ctx, &notes);
    ctx.plan = read_plan(&ctx, &notes);
    let (nodes, root, bad_nodes) = build_tree(&ctx);
    let days = build_days(&ctx);
    let road = build_road(&ctx);
    problems.extend(bad_nodes);
    problems.extend(ctx.drift.take());
    let mut v = json!({
        "title": s(cfg, "title").unwrap_or("Atlas"), "edit": editable(cfg),
        "generated": now.format("%Y-%m-%dT%H:%M:%S").to_string(),
        "today": build_today(&ctx, &nodes),
        "days": null, "road": null, "nodes": null, "root": root,
        "vault_name": s(cfg, "obsidian_vault").map(String::from).unwrap_or(vault_name),
        "problems": problems,
    });
    // The large parts are put in as they are: `json!` would copy them.
    v["days"] = Value::Array(days);
    v["road"] = Value::Array(road);
    v["nodes"] = Value::Object(nodes);
    v
}

#[cfg(test)]
mod tests {
    use super::classify;

    #[test]
    fn tick_anywhere_in_the_item_means_done() {
        assert_eq!(classify("✓ call the doctor"), (true, false));
        assert_eq!(classify("call the doctor ✓ (report taken)"), (true, false));
        assert_eq!(classify("[x] pack"), (true, false));
        assert_eq!(classify("call the doctor"), (false, false));
        assert_eq!(classify("~~call the doctor ✓~~"), (false, true));
        assert_eq!(classify("**night bus (ticket ✓, seat 27); then the metro**"), (false, false), "a detail is ticked, not the trip");
        assert_eq!(classify("~~quiz~~ (✓ Monday)"), (true, false));
        assert_eq!(classify("~~test on Sunday~~ (back on Monday)"), (false, true), "crossed out, with the reason");
        assert_eq!(classify("~~3 blocks~~ 2 blocks (tired)"), (false, false), "changed, not given up");
    }
}

#[cfg(test)]
mod split_tests {
    #[test]
    fn a_separator_inside_a_bracket_or_bold_stays_in_its_item() {
        let got = super::split_items("2 blocks (14.4 · 14.5) · **MAT: 13.8 · 14.1** (x) · read", " · ");
        assert_eq!(got, ["2 blocks (14.4 · 14.5)", "**MAT: 13.8 · 14.1** (x)", "read"]);
        assert_eq!(super::split_items("a · b", " · "), ["a", "b"]);
        assert_eq!(super::split_items("çay (şeker · süt", " · "), ["çay (şeker · süt"]);
    }
}
