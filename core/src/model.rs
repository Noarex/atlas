//! Build the whole picture (today, tree, road) from a notes folder and a
//! config. Every reader is defensive: a missing file, section or pattern
//! gives `null`, which the interface shows as "no data" (never 0).

use crate::dates::Locale;
use crate::md;
use crate::spec::{list, n, number, s, u};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use fancy_regex::Regex;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::time::SystemTime;

pub const DEFAULT_ENTRY: &str =
    r"^\s*[-*]\s+\((?P<time>\d{1,2}:\d{2})\)\s*(?:\(\d{1,2}:\d{2}[^)]*\)\s*)?(?P<text>.+)$";

type Obj = Map<String, Value>;

type TaskCount = (SystemTime, u64, (usize, usize));

thread_local! {
    /// Compiled patterns survive between rebuilds (the server rebuilds on one thread).
    static USER_RX: RefCell<HashMap<String, Rc<Regex>>> = RefCell::new(HashMap::new());
    /// Task counts per note, with the file time and size they belong to.
    static TASKS: RefCell<HashMap<PathBuf, TaskCount>> = RefCell::new(HashMap::new());
    static KEY_SET: RefCell<Option<(Vec<String>, Rc<regex::RegexSet>)>> = const { RefCell::new(None) };
}

// ------------------------------------------------------------------ vault
/// Read-only access to the notes folder, with a small per-build cache.
pub struct Vault {
    pub root: PathBuf,
    private: Vec<String>,
    /// `!path` entries of `private`: the exceptions inside a private folder.
    public: Vec<String>,
    /// `only`: when not empty, nothing outside these folders and notes is read.
    only: Vec<String>,
    cache: RefCell<HashMap<String, Option<Rc<String>>>>,
    /// Set when the notes are read as they were at a past git commit (`atlas backfill`).
    git: Option<GitRev>,
}

/// The notes folder at one commit: file list from `git ls-tree`, contents through one
/// long-lived `git cat-file --batch` (one process per day instead of one per file).
pub struct GitRev {
    rev: String,
    prefix: String,
    files: Vec<String>,
    cat: RefCell<(Child, BufReader<ChildStdout>)>,
}

impl Drop for GitRev {
    fn drop(&mut self) {
        let mut c = self.cat.borrow_mut();
        let _ = c.0.kill();
        let _ = c.0.wait();
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// When the first commit of the notes repository was made (None: not a repository).
pub fn first_commit(root: &Path) -> Option<NaiveDateTime> {
    let out = git(root, &["log", "--reverse", "--format=%ct", "HEAD"]).ok()?;
    let ts: i64 = out.lines().next()?.trim().parse().ok()?;
    Some(chrono::DateTime::from_timestamp(ts, 0)?.with_timezone(&chrono::Local).naive_local())
}

/// Last commit made before `when` (local time), if the notes folder is in a git repository.
pub fn commit_before(root: &Path, when: NaiveDateTime) -> Option<String> {
    let at = when.format("%Y-%m-%d %H:%M:%S").to_string();
    let r = git(root, &["rev-list", "-1", &format!("--before={at}"), "HEAD"]).ok()?;
    Some(r.trim().to_string()).filter(|r| !r.is_empty())
}

impl Vault {
    pub fn new(root: &Path, private: &[String]) -> Vault {
        Vault {
            root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
            private: private.iter().filter(|p| !p.starts_with('!')).map(|p| format!("{}/", p.trim_matches('/'))).collect(),
            public: private.iter().filter_map(|p| p.strip_prefix('!')).map(|p| format!("{}/", p.trim_matches('/'))).collect(),
            only: vec![],
            cache: RefCell::new(HashMap::new()),
            git: None,
        }
    }

    /// Read nothing but these folders and notes (an empty list: no limit).
    pub fn only(mut self, only: &[String]) -> Vault {
        self.only = only.iter().map(|p| format!("{}/", p.trim_matches('/'))).collect();
        self
    }

    /// The notes as they were at commit `rev`.
    pub fn at_commit(root: &Path, private: &[String], rev: &str) -> Result<Vault, String> {
        let mut v = Vault::new(root, private);
        let prefix = git(&v.root, &["rev-parse", "--show-prefix"])?.trim().to_string();
        let mut files: Vec<String> = git(&v.root, &["-c", "core.quotepath=off", "ls-tree", "-r", "--name-only", "--full-tree", rev])?
            .lines()
            .filter_map(|l| l.strip_prefix(prefix.as_str()).map(String::from))
            .collect();
        files.sort();
        let mut child = Command::new("git")
            .arg("-C").arg(&v.root).args(["cat-file", "--batch"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("git cat-file: {e}"))?;
        let out = BufReader::new(child.stdout.take().ok_or("git cat-file: no stdout")?);
        v.git = Some(GitRev { rev: rev.to_string(), prefix, files, cat: RefCell::new((child, out)) });
        Ok(v)
    }

    fn read_at(g: &GitRev, rel: &str) -> Option<String> {
        // Only ask for files that exist: git answers a missing name with free text, not a header.
        g.files.binary_search_by(|f| f.as_str().cmp(rel)).ok()?;
        let mut c = g.cat.borrow_mut();
        let (child, out) = &mut *c;
        writeln!(child.stdin.as_mut()?, "{}:{}{}", g.rev, g.prefix, rel).ok()?;
        child.stdin.as_mut()?.flush().ok()?;
        let mut head = String::new();
        out.read_line(&mut head).ok()?;
        let mut parts = head.split_whitespace();
        let (_, kind, size) = (parts.next()?, parts.next()?, parts.next()?);
        let size: usize = size.parse().ok()?;
        let mut buf = vec![0u8; size + 1];
        out.read_exact(&mut buf).ok()?;
        buf.pop();
        (kind == "blob").then(|| String::from_utf8_lossy(&buf).into_owned())
    }

    /// Hidden folders and the configured private prefixes are never served.
    pub fn allowed(&self, rel: &str) -> bool {
        let rel = rel.replace('\\', "/");
        let rel = rel.trim_start_matches('/');
        if rel.split('/').any(|p| p.starts_with('.')) {
            return false;
        }
        let with = format!("{rel}/");
        if !self.only.is_empty() && !self.only.iter().any(|p| with.starts_with(p.as_str())) {
            return false;
        }
        !self.private.iter().any(|p| with.starts_with(p.as_str())) || self.public.iter().any(|p| with.starts_with(p.as_str()))
    }

    pub fn path(&self, rel: &str) -> Option<PathBuf> {
        let p = self.root.join(rel).canonicalize().ok()?;
        let r = p.strip_prefix(&self.root).ok()?;
        self.allowed(&r.to_string_lossy()).then_some(p)
    }

    /// Full path, change time and size of a note on disk (None at a past commit).
    fn stamp(&self, rel: &str) -> Option<(PathBuf, SystemTime, u64)> {
        if self.git.is_some() {
            return None;
        }
        let p = self.path(rel)?;
        let m = p.metadata().ok()?;
        Some((p, m.modified().ok()?, m.len()))
    }

    pub fn read(&self, rel: &str) -> Option<Rc<String>> {
        if let Some(hit) = self.cache.borrow().get(rel) {
            return hit.clone();
        }
        let text = match &self.git {
            Some(g) => (self.allowed(rel) && !rel.contains("..")).then(|| Vault::read_at(g, rel)).flatten().map(Rc::new),
            None => self
                .path(rel)
                .filter(|p| p.is_file())
                .and_then(|p| std::fs::read(p).ok())
                .map(|b| Rc::new(String::from_utf8_lossy(&b).into_owned())),
        };
        // Windows line ends and a leading BOM would break `^…$` patterns and the first heading.
        let text = text.map(|t| if t.starts_with('\u{feff}') || t.contains("\r\n") {
            Rc::new(t.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
        } else { t });
        self.cache.borrow_mut().insert(rel.to_string(), text.clone());
        text
    }

    pub fn glob(&self, pattern: &str) -> Vec<String> {
        let Ok(p) = glob::Pattern::new(pattern) else { return vec![] };
        let opts = glob::MatchOptions { require_literal_separator: true, ..Default::default() };
        if let Some(g) = &self.git {
            return g.files.iter()
                .filter(|rel| rel.ends_with(".md") && !rel.split('/').any(|c| c.starts_with('.')) && self.allowed(rel) && p.matches_with(rel, opts))
                .cloned()
                .collect();
        }
        // Only walk below the fixed part of the pattern, and only as deep as it can match.
        let parts: Vec<&str> = pattern.split('/').collect();
        let fixed = parts[..parts.len() - 1].iter().take_while(|p| !p.contains(['*', '?', '['])).count();
        let depth = if pattern.contains("**") { usize::MAX } else { parts.len() - fixed };
        let mut out = self.notes(&parts[..fixed].join("/"), depth);
        out.retain(|rel| p.matches_with(rel, opts));
        out
    }

    /// Every note that may be served in `start` (a folder, "" for all), `depth` levels deep, sorted.
    /// Linked folders are followed, except out of the notes folder or back into a folder being walked.
    pub fn notes(&self, start: &str, depth: usize) -> Vec<String> {
        let mut out = vec![];
        if let Ok(real) = self.root.join(start).canonicalize() && real.starts_with(&self.root) {
            self.walk(start.trim_matches('/'), depth, &mut vec![real], &mut out);
        }
        out.sort();
        out
    }

    fn walk(&self, rel: &str, depth: usize, open: &mut Vec<PathBuf>, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(self.root.join(rel)).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let sub = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(kind) = entry.file_type() else { continue };
            let is_dir = kind.is_dir() || kind.is_symlink() && entry.path().is_dir();
            if !is_dir {
                if sub.ends_with(".md") && self.allowed(&sub) {
                    out.push(sub);
                }
                continue;
            }
            let inside = format!("{sub}/");
            if depth <= 1 || !(self.allowed(&sub) || !name.starts_with('.') && self.public.iter().chain(&self.only).any(|p| p.starts_with(&inside))) {
                continue;
            }
            let real = if kind.is_symlink() {
                let Ok(real) = entry.path().canonicalize() else { continue };
                if !real.starts_with(&self.root) || open.iter().any(|o| o.starts_with(&real)) {
                    continue;
                }
                real
            } else {
                open[open.len() - 1].join(&name)
            };
            open.push(real);
            self.walk(&sub, depth - 1, open, out);
            open.pop();
        }
    }
}

// ------------------------------------------------------------------ context
#[derive(Debug, Clone)]
pub struct Entry {
    pub date: NaiveDate,
    pub time: String,
    pub text: String,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct PlanItem {
    pub date: NaiveDate,
    pub text: String,
    pub raw: String,
    pub done: bool,
    pub dropped: bool,
    pub source: String,
    /// for a task line in the day's note: its line (from 0) and the line as written
    pub task: Option<(usize, String)>,
}

pub struct Ctx<'a> {
    pub cfg: &'a Value,
    pub vault: Vault,
    pub locale: Locale,
    pub today: NaiveDate,
    pub entries: Vec<Entry>,
    pub plan: Vec<PlanItem>,
    /// Where the config and the notes no longer fit together, shown in the interface.
    pub drift: RefCell<Vec<String>>,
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
            self.warn(text);
        }
    }

    fn body(&self, spec: &Value) -> Option<String> {
        let file = s(spec, "file")?;
        let Some(text) = self.vault.read(file) else {
            self.miss(spec, format!("{file}: no such note (moved, renamed, or private)"));
            return None;
        };
        let body = md::section(&text, s(spec, "section"));
        if body.is_none() {
            self.miss(spec, format!("{file}: no heading that starts with {:?}", s(spec, "section").unwrap_or("")));
        }
        body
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
            && let Some(hit) = TASKS.with(|c| c.borrow().get(&st.0).filter(|(t, l, _)| (*t, *l) == (st.1, st.2)).map(|h| h.2))
        {
            return hit;
        }
        let n = self.vault.read(rel).map_or((0, 0), |t| count_tasks(&t));
        if let Some((path, time, len)) = stamp {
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

/// The daily notes of the log window that exist: date, path, text; oldest first.
fn daily_notes(ctx: &Ctx) -> Vec<(NaiveDate, String, Rc<String>)> {
    let daily = &ctx.cfg["daily"];
    let Some(path) = s(daily, "path") else { return vec![] };
    let fmt = s(daily, "date_format").filter(|f| valid_strftime(f)).unwrap_or("%Y-%m-%d");
    (0..=lookback(ctx.cfg)).rev().filter_map(|back| {
        let d = ctx.today - Duration::days(back);
        let rel = path.replace("{date}", &d.format(fmt).to_string());
        let text = ctx.vault.read(&rel)?;
        Some((d, rel, text))
    }).collect()
}

pub fn read_entries(ctx: &Ctx) -> Vec<Entry> {
    let daily = &ctx.cfg["daily"];
    let Some(path) = s(daily, "path") else { return vec![] };
    let Ok(rx) = ctx.re(s(daily, "entry").unwrap_or(DEFAULT_ENTRY)) else { return vec![] };
    let mut out = vec![];
    let mut read = 0;
    for (d, rel, text) in daily_notes(ctx) {
        read += 1;
        for line in text.lines() {
            if let Some(h) = match_start(&rx, line) {
                let time = h.get("time").unwrap_or("");
                out.push(Entry {
                    date: d,
                    time: format!("{time:0>5}"),
                    text: md::plain(h.get("text").unwrap_or("")),
                    source: rel.clone(),
                });
            }
        }
    }
    if read == 0 {
        ctx.warn(format!("[daily]: no note found at {path:?} for the last {} days", lookback(ctx.cfg)));
    } else if out.is_empty() && s(daily, "entry").is_some() {
        ctx.warn(format!("[daily]: no line of {read} daily notes matches the `entry` pattern"));
    }
    out
}

/// chrono panics while formatting a bad pattern, so check it first.
pub fn valid_strftime(fmt: &str) -> bool {
    use std::fmt::Write;
    // Written for real: a time field such as %H is a valid pattern but fails on a plain date.
    !fmt.is_empty() && write!(String::new(), "{}", NaiveDate::default().format(fmt)).is_ok()
}

fn split_items(cell: &str, sep: &str) -> Vec<String> {
    let parts: Vec<String> = if sep.is_empty() {
        vec![cell.trim().to_string()]
    } else {
        cell.split(sep).map(|p| p.trim().to_string()).collect()
    };
    parts.into_iter().filter(|p| !md::plain(p).is_empty()).collect()
}

/// (done, dropped) for a plan item written as free text.
pub fn classify(raw: &str) -> (bool, bool) {
    let t = raw.trim().trim_start_matches('*').trim();
    let dropped = md::struck(raw.trim().trim_matches('*').trim());
    let lower = t.to_lowercase();
    // A tick after the task counts too ("call the doctor ✓ (report taken)"); items are
    // already split on the separator, so the tick belongs to this item.
    let done = !dropped && (t.contains('✓') || t.contains('✅') || lower.starts_with("[x]"));
    (done, dropped)
}

pub fn read_plan(ctx: &Ctx) -> Vec<PlanItem> {
    let mut out = vec![];
    for src in list(ctx.cfg, "plan") {
        let Some(body) = ctx.body(src) else { continue };
        let (dcol, vcol) = (u(src, "date_col", 0), u(src, "value_col", 1));
        for table in md::tables(&body) {
            for row in table.iter().skip(1) {
                if row.len() <= dcol.max(vcol) {
                    continue;
                }
                let Some(d) = ctx.cell_date(src, &row[dcol]) else { continue };
                for raw in split_items(&row[vcol], s(src, "split").unwrap_or(" · ")) {
                    let (done, dropped) = classify(&raw);
                    out.push(PlanItem {
                        date: d,
                        text: md::plain(&raw).replace("~~", ""),
                        raw,
                        done,
                        dropped,
                        source: s(src, "file").unwrap_or("").to_string(),
                        task: None,
                    });
                }
            }
        }
    }
    if ctx.cfg["daily"].get("tasks") != Some(&Value::Bool(false)) {
        for (date, source, text) in daily_notes(ctx) {
            if !text.contains('[') {
                continue;
            }
            let lines: Vec<&str> = text.lines().collect();
            for t in md::checklist(&text) {
                let plain = md::plain(&t.text).replace("~~", "");
                if !plain.is_empty() {
                    out.push(PlanItem { date, text: plain, raw: t.text, done: t.done && !t.dropped, dropped: t.dropped,
                                        source: source.clone(), task: Some((t.line, lines[t.line].to_string())) });
                }
            }
        }
    }
    out
}

/// A plan item as the page gets it; with editing on, task lines say where they can be ticked.
fn plan_json(ctx: &Ctx, p: &PlanItem) -> Value {
    let mut v = json!({ "text": p.text, "raw": p.raw, "done": p.done, "dropped": p.dropped, "source": p.source });
    if let Some((line, seen)) = p.task.as_ref().filter(|_| editable(ctx.cfg)) {
        v["line"] = json!(line);
        v["seen"] = json!(seen);
    }
    v
}

pub fn editable(cfg: &Value) -> bool {
    cfg["server"].get("edit") == Some(&Value::Bool(true))
}

// ------------------------------------------------------------------ metrics
pub fn fmt(v: Option<f64>) -> String {
    match v {
        None => "?".into(),
        Some(v) if v.fract() == 0.0 && v.abs() < 1e15 => format!("{}", v as i64),
        Some(v) => {
            let s = format!("{v:.6}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    }
}

fn pct(value: Option<f64>, target: Option<f64>, start: Option<f64>) -> Option<f64> {
    let (v, t) = (value?, target?);
    if t == 0.0 {
        return None;
    }
    let p = match start {
        Some(s0) if s0 != t => (s0 - v) / (s0 - t),
        _ => v / t,
    };
    Some(p.clamp(0.0, 1.0))
}

type MetricOut = Result<Option<Value>, String>;

pub fn metric(ctx: &Ctx, spec: Option<&Value>) -> Value {
    let Some(spec) = spec.filter(|v| v.is_object()) else { return Value::Null };
    let kind = s(spec, "kind").unwrap_or("");
    let out = match kind {
        "counter" => m_counter(ctx, spec),
        "checklist" => m_checklist(ctx, spec),
        "range" => m_range(ctx, spec),
        "table" => m_table(ctx, spec),
        "latest" => m_latest(ctx, spec),
        "countdown" => m_countdown(ctx, spec),
        "activity" => m_activity(ctx, spec),
        "marks" => m_marks(ctx, spec),
        "logged" => m_logged(ctx, spec),
        "composite" => m_composite(ctx, spec),
        _ => return json!({ "error": format!("unknown metric kind: {kind}") }),
    };
    match out {
        Ok(Some(mut v)) => {
            if spec.get("show_pct") == Some(&Value::Bool(false)) {
                v["pct"] = Value::Null;
            }
            // `[node.metric.context]`: a second metric shown as the small line under the value.
            if let Some(c) = spec.get("context").filter(|c| c.is_object()) {
                let cm = metric(ctx, Some(c));
                if let Some(t) = cm["text"].as_str().filter(|t| !t.is_empty()) {
                    let label = cm["label"].as_str().unwrap_or("");
                    v["context"] = json!(if label.is_empty() { t.to_string() } else { format!("{label} {t}") });
                }
            }
            v
        }
        Ok(None) => Value::Null,
        Err(e) => json!({ "error": format!("{kind}: {e}") }),
    }
}

/// First hit with the largest key (ties keep the earliest, like Python's max).
fn max_by<F: Fn(&Hit) -> Vec<f64>>(hits: &[Hit], key: F) -> &Hit {
    let mut best = &hits[0];
    let mut best_key = key(best);
    for h in &hits[1..] {
        let k = key(h);
        if k.partial_cmp(&best_key) == Some(std::cmp::Ordering::Greater) {
            best = h;
            best_key = k;
        }
    }
    best
}

fn m_counter(ctx: &Ctx, spec: &Value) -> MetricOut {
    let (hits, rx) = matches(ctx, spec)?;
    if hits.is_empty() {
        return Ok(None);
    }
    let order: Vec<&str> = list(spec, "order").into_iter().filter_map(|v| v.as_str()).collect();
    let pick = s(spec, "pick").unwrap_or("last");
    if order.is_empty() && (pick == "count" || pick == "mean") {
        return Ok(Some(counter_summary(ctx, spec, &hits, pick)?));
    }
    let m = if !order.is_empty() {
        // Week numbers wrap at new year (W53 → W01): rank them by how many weeks ago they were.
        let cur = ctx.today.iso_week().week() as i64;
        let key = |k: &str, v: f64| if k == "week" { -((cur - v as i64).rem_euclid(53) as f64) } else { v };
        max_by(&hits, |h| order.iter().map(|k| key(k, h.num(k).unwrap_or(0.0))).collect())
    } else {
        match pick {
            "max" => max_by(&hits, |h| vec![h.num("value").unwrap_or(0.0)]),
            "first" => &hits[0],
            _ => hits.last().unwrap(),
        }
    };
    let value = m.num("value");
    let target = m.num("target").filter(|t| *t != 0.0).or(target_from(ctx, spec)?).or(n(spec, "target"));
    let unit = s(spec, "unit").unwrap_or("");
    let mut text = fmt(value);
    if let Some(t) = target.filter(|t| *t != 0.0) {
        text += &format!("/{}", fmt(Some(t)));
    }
    if !unit.is_empty() {
        text += &format!(" {unit}");
    }
    let mut out = json!({ "value": value, "target": target, "pct": pct(value, target, None),
                          "text": text.trim(), "label": s(spec, "label").unwrap_or("") });
    if !order.is_empty() && has_group(&rx, "week") {
        let mut series: Vec<(i64, f64)> = vec![];
        for h in &hits {
            if let (Some(w), Some(v)) = (h.num("week"), h.num("value")) {
                match series.iter_mut().find(|(k, _)| *k == w as i64) {
                    Some(e) => e.1 = e.1.max(v),
                    None => series.push((w as i64, v)),
                }
            }
        }
        let cur = ctx.today.iso_week().week() as i64;
        series.sort_by_key(|(w, _)| -(cur - w).rem_euclid(53));
        out["series"] = series.iter().map(|(w, v)| json!({ "x": format!("W{w}"), "y": v })).collect();
        out["context"] = json!(format!("week {}", m.num("week").unwrap_or(0.0) as i64));
    }
    Ok(Some(out))
}

/// `pick = "count"` (how many matches: topics started, sessions held) or `pick = "mean"`
/// (average of the `value` groups: review stage of all topics, say).
fn counter_summary(ctx: &Ctx, spec: &Value, hits: &[Hit], pick: &str) -> Result<Value, String> {
    let vals: Vec<f64> = hits.iter().filter_map(|h| h.num("value")).collect();
    let value = if pick == "count" {
        Some(hits.len() as f64)
    } else {
        (!vals.is_empty()).then(|| (vals.iter().sum::<f64>() / vals.len() as f64 * 100.0).round() / 100.0)
    };
    let target = target_from(ctx, spec)?.or(n(spec, "target")).filter(|t| *t != 0.0);
    let unit = s(spec, "unit").unwrap_or("");
    let mut text = fmt(value.map(|v| (v * 10.0).round() / 10.0));
    if let Some(t) = target {
        text += &format!("/{}", fmt(Some(t)));
    }
    if !unit.is_empty() {
        text += &format!(" {unit}");
    }
    let context = if pick == "mean" { format!("average of {}", vals.len()) } else { String::new() };
    Ok(json!({ "value": value, "target": target, "pct": pct(value, target, None), "text": text.trim(),
               "label": s(spec, "label").unwrap_or(""), "context": context }))
}

/// `target_pattern`: the target is read from the same note (first `value` group), so a
/// total that the note keeps up to date ("chapters written: 10") moves with it.
fn target_from(ctx: &Ctx, spec: &Value) -> Result<Option<f64>, String> {
    let Some(p) = s(spec, "target_pattern") else { return Ok(None) };
    let rx = ctx.re(&format!("(?m){p}"))?;
    let Some(body) = ctx.body(spec) else { return Ok(None) };
    Ok(search(&rx, &body).and_then(|h| h.num("value")).filter(|t| *t != 0.0))
}

fn m_checklist(ctx: &Ctx, spec: &Value) -> MetricOut {
    // `glob` counts the tasks of many notes at once; `file` (+ `section`) reads one.
    // Tasks that were given up count neither as done nor as open.
    let (done, total) = match s(spec, "glob") {
        Some(g) => ctx.glob(spec, g)?.iter().map(|rel| ctx.tasks(rel)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        None => {
            let Some(body) = ctx.body(spec) else { return Ok(None) };
            count_tasks(&body)
        }
    };
    if total == 0 {
        return Ok(None);
    }
    Ok(Some(json!({
        "value": done, "target": total, "pct": done as f64 / total as f64,
        "text": format!("{done}/{total} {}", s(spec, "unit").unwrap_or("done")).trim(),
        "label": s(spec, "label").unwrap_or(""),
    })))
}

fn m_range(ctx: &Ctx, spec: &Value) -> MetricOut {
    let (hits, _) = matches(ctx, spec)?;
    if hits.is_empty() {
        return Ok(None);
    }
    let m = if s(spec, "pick").unwrap_or("last") == "last" { hits.last().unwrap() } else { &hits[0] };
    let value = m.num("value");
    let (start, target) = (n(spec, "start"), n(spec, "target"));
    let unit = s(spec, "unit").unwrap_or("");
    let when = ctx.locale.first(m.get("date").unwrap_or(""), ctx.today);
    let left = value.zip(target).map(|(v, t)| (v - t).abs());
    let series: Vec<Value> = hits.iter()
        .filter_map(|h| Some((ctx.locale.first(h.get("date")?, ctx.today)?, h.num("value")?)))
        .map(|(d, v)| json!({ "x": d.format("%Y-%m-%d").to_string(), "y": v }))
        .collect();
    let text = format!("{} {unit} → {} {unit}", fmt(value), fmt(target)).replace("  ", " ");
    let mut context = left.map(|l| format!("{} {unit} to go", fmt(Some(l)))).unwrap_or_default();
    if let Some(w) = when {
        context += &format!(" · measured {}", w.format("%Y-%m-%d"));
    }
    Ok(Some(json!({
        "value": value, "target": target, "start": start, "pct": pct(value, target, start),
        "text": text.trim(), "label": s(spec, "label").unwrap_or(""), "context": context,
        "series": if series.is_empty() { Value::Null } else { json!(series) },
    })))
}

fn m_table(ctx: &Ctx, spec: &Value) -> MetricOut {
    let Some(body) = ctx.body(spec) else { return Ok(None) };
    let Some(table) = ctx.table(spec, &body) else { return Ok(None) };
    let (col, dcol) = (u(spec, "value_col", 2), u(spec, "date_col", 0));
    // without a pattern: the first number in the cell
    let rx = ctx.re(s(spec, "pattern").unwrap_or(r"(?P<value>-?\d+(?:[.,]\d+)?)"))?;
    let mut series = vec![];
    if table.len() > 1 && table.iter().all(|r| r.len() <= col) {
        ctx.warn(format!("{}: the table has no column {col} (counted from 0)", place(spec)));
    }
    for row in table.iter().skip(1) {
        if row.len() <= col {
            continue;
        }
        let v = search(&rx, &row[col]).and_then(|h| h.num("value"));
        let Some(v) = v else { continue };
        let d = row.get(dcol).and_then(|c| ctx.cell_date(spec, c));
        series.push(json!({
            "x": d.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            "y": v,
            "label": row.get(1).map(|c| md::plain(c)).unwrap_or_default(),
        }));
    }
    let Some(mut last) = series.last().and_then(|p| p["y"].as_f64()) else { return Ok(None) };
    let target = n(spec, "target");
    let unit = s(spec, "unit").unwrap_or("");
    let keep = u(spec, "keep", 30);
    // `aggregate = "mean"`: the average of the last `last` rows (one bad day doesn't decide),
    // and whether it is rising compared with the rows before them.
    let mut trend = String::new();
    let mut shown = last;
    if s(spec, "aggregate") == Some("mean") {
        let ys: Vec<f64> = series.iter().filter_map(|p| p["y"].as_f64()).collect();
        let k = u(spec, "last", 5).max(1);
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let cut = ys.len().saturating_sub(k);
        last = (mean(&ys[cut..]) * 10.0).round() / 10.0;
        shown = last.round();
        let prev = &ys[cut.saturating_sub(k)..cut];
        if !prev.is_empty() {
            let p = mean(prev);
            let arrow = if last > p + 2.0 { "↑" } else if last < p - 2.0 { "↓" } else { "→" };
            trend = format!("{arrow} {}{unit} vs {}{unit} before", fmt(Some(last.round())), fmt(Some(p.round())));
        }
    }
    let mut text = format!("{}{unit}", fmt(Some(shown)));
    if let Some(t) = target.filter(|t| *t != 0.0) {
        text += &format!(" (target {}{unit})", fmt(Some(t)));
    }
    let from = series.len().saturating_sub(keep);
    Ok(Some(json!({
        "value": last, "target": target, "pct": pct(Some(last), target, None), "text": text,
        "series": series[from..], "label": s(spec, "label").unwrap_or(""), "context": trend,
    })))
}

fn m_latest(ctx: &Ctx, spec: &Value) -> MetricOut {
    let rx = ctx.re(s(spec, "pattern").ok_or("missing pattern")?)?;
    let strip = s(spec, "strip").map(|p| ctx.re(p)).transpose()?;
    for e in ctx.entries.iter().rev() {
        if let Some(h) = search(&rx, &e.text) {
            let mut value = h.get("value").map(String::from).unwrap_or(h.whole.clone());
            if let Some(st) = &strip {
                value = st.replace_all(&value, "").into_owned();
            }
            return Ok(Some(json!({
                "value": null, "pct": null,
                "text": value.trim_matches(|c| c == ' ' || c == '.' || c == '·'),
                "label": s(spec, "label").unwrap_or(""),
                "context": format!("{} {}", e.date.format("%Y-%m-%d"), e.time),
            })));
        }
    }
    Ok(None)
}

fn iso(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// On how many of the last `days` days something happened: a log entry matching `pattern`,
/// or (with `file`) a dated table row. It measures the habit, not a streak: a missed day
/// lowers it a little, it never resets to zero.
fn m_activity(ctx: &Ctx, spec: &Value) -> MetricOut {
    let days = u(spec, "days", 14).clamp(1, MAX_DAYS) as i64;
    let from = ctx.today - Duration::days(days - 1);
    let rx = s(spec, "pattern").map(|p| ctx.re(p)).transpose()?;
    let mut seen: BTreeSet<NaiveDate> = BTreeSet::new();
    if s(spec, "file").is_some() {
        let Some(body) = ctx.body(spec) else { return Ok(None) };
        let Some(table) = ctx.table(spec, &body) else { return Ok(None) };
        let dcol = u(spec, "date_col", 0);
        for row in table.iter().skip(1) {
            if rx.as_ref().is_some_and(|r| !r.is_match(&row.join(" | ")).unwrap_or(false)) {
                continue;
            }
            if let Some(d) = row.get(dcol).and_then(|c| ctx.cell_date(spec, c)) {
                seen.insert(d);
            }
        }
    } else {
        let rx = rx.ok_or("missing pattern (or file)")?;
        seen.extend(ctx.entries.iter().filter(|e| rx.is_match(&e.text).unwrap_or(false)).map(|e| e.date));
    }
    seen.retain(|d| *d <= ctx.today);
    let active: Vec<NaiveDate> = seen.iter().copied().filter(|d| *d >= from).collect();
    // A habit started a few days ago is measured over those days, not over the whole window.
    // Daily notes are only read `lookback_days` back: with a longer window the first entry
    // seen is not the start, so the days that were read are the window.
    let short = s(spec, "file").is_none() && lookback(ctx.cfg) < days;
    let since = seen.iter().next().copied().filter(|f| *f > from && !short);
    let whole = if short { lookback(ctx.cfg) + 1 } else { days };
    let span = since.map_or(whole, |f| (ctx.today - f).num_days() + 1);
    let target = n(spec, "target").filter(|t| *t > 0.0).unwrap_or(days as f64).min(span as f64);
    let count = active.len() as f64;
    let context = match seen.last() {
        Some(d) if *d == ctx.today => "today too".to_string(),
        Some(d) => format!("last {}", iso(*d)),
        None => "none yet".into(),
    } + &since.map(|f| format!(" · started {}", iso(f))).unwrap_or_default();
    let aim = if target < span as f64 { format!(" (aim {})", fmt(Some(target))) } else { String::new() };
    Ok(Some(json!({
        "value": count, "target": target, "pct": (count / target).min(1.0),
        "text": format!("{}/{span} days{aim}", fmt(Some(count))), "label": s(spec, "label").unwrap_or(""),
        "context": context, "series": active.iter().map(|d| json!({ "x": iso(*d), "y": 1 })).collect::<Vec<_>>(),
    })))
}

/// How well it went: ✓ against ✗ (or any `good` / `bad` patterns) in the lines matching
/// `pattern` (all lines without one).
fn m_marks(ctx: &Ctx, spec: &Value) -> MetricOut {
    let Some(body) = ctx.body(spec) else { return Ok(None) };
    let filt = s(spec, "pattern").map(|p| ctx.re(p)).transpose()?;
    let good = ctx.re(s(spec, "good").unwrap_or("✓|✅"))?;
    let bad = ctx.re(s(spec, "bad").unwrap_or("✗|❌"))?;
    let (mut g, mut b, mut lines) = (0usize, 0usize, 0usize);
    for line in body.lines() {
        if filt.as_ref().is_some_and(|f| !f.is_match(line).unwrap_or(false)) {
            continue;
        }
        lines += 1;
        g += good.find_iter(line).count();
        b += bad.find_iter(line).count();
    }
    if g + b == 0 {
        return Ok(None);
    }
    let ratio = g as f64 / (g + b) as f64;
    Ok(Some(json!({
        "value": (ratio * 100.0).round(), "target": 100, "pct": ratio,
        "text": format!("{g} right / {b} wrong"), "label": s(spec, "label").unwrap_or(""),
        "context": format!("{}% right over {lines} lines", (ratio * 100.0).round()),
    })))
}

/// A number written in the daily log over time ("Kindle ✓ The Stranger p. 18 → 21"): the
/// latest value, a dated series, and with a `name` group one series per name plus the
/// total gained per day (`from` group: the value before, for "18 → 21").
fn m_logged(ctx: &Ctx, spec: &Value) -> MetricOut {
    let rx = ctx.re(s(spec, "pattern").ok_or("missing pattern")?)?;
    let mut per: BTreeMap<String, BTreeMap<NaiveDate, (f64, Option<f64>)>> = BTreeMap::new();
    for e in &ctx.entries {
        let Some(h) = search(&rx, &e.text) else { continue };
        let Some(v) = h.num("value") else { continue };
        let name = h.get("name").map(|x| x.trim().to_string()).unwrap_or_default();
        if rx.capture_names().any(|c| c == Some("name")) && name.is_empty() {
            continue; // "minimum (p. 16)" without the book: can't tell which series it belongs to
        }
        let slot = per.entry(name).or_default().entry(e.date).or_insert((v, h.num("from")));
        if v > slot.0 {
            slot.0 = v;
        }
        if let Some(f) = h.num("from") {
            slot.1 = Some(slot.1.map_or(f, |x: f64| x.min(f)));
        }
    }
    let Some((name, last)) = per.iter()
        .filter_map(|(k, m)| m.iter().next_back().map(|(d, v)| (k.clone(), (*d, v.0))))
        .max_by_key(|(_, (d, _))| *d) else { return Ok(None) };
    let mut series = vec![];
    let mut gained: BTreeMap<NaiveDate, f64> = BTreeMap::new();
    for (k, m) in &per {
        let mut prev: Option<f64> = None;
        for (d, (v, from)) in m {
            series.push(json!({ "x": iso(*d), "y": v, "label": k }));
            if let Some(base) = prev.or(*from) {
                *gained.entry(*d).or_default() += (v - base).max(0.0);
            }
            prev = Some(*v);
        }
    }
    series.sort_by(|a, b| a["x"].as_str().cmp(&b["x"].as_str()));
    let window = u(spec, "days", 14) as i64;
    let recent: f64 = gained.range(ctx.today - Duration::days(window - 1)..).map(|(_, g)| g).sum();
    let unit = s(spec, "unit").unwrap_or("");
    let text = format!("{name} {unit} {}", fmt(Some(last.1))).replace("  ", " ");
    Ok(Some(json!({
        "value": last.1, "pct": null, "text": text.trim(), "label": s(spec, "label").unwrap_or(""),
        "context": format!("+{} in {window} days · {}", fmt(Some(recent)), iso(last.0)),
        "series": series,
        "totals": gained.iter().map(|(d, g)| json!({ "x": iso(*d), "y": g })).collect::<Vec<_>>(),
        "names": per.keys().filter(|k| !k.is_empty()).collect::<Vec<_>>(),
    })))
}

/// Several measures of one goal weighted together: what is required and done (chapters,
/// topics), how well (scores), and how (practice days). A part with no data is left out
/// of the average instead of counting as 0.
fn m_composite(ctx: &Ctx, spec: &Value) -> MetricOut {
    let mut parts = vec![];
    let (mut sum, mut wsum) = (0.0, 0.0);
    for p in list(spec, "part") {
        let m = metric(ctx, Some(p));
        let w = n(p, "weight").filter(|w| *w >= 0.0).unwrap_or(1.0);
        let name = s(p, "name").or(m["label"].as_str()).unwrap_or("").to_string();
        if let Some(v) = m["pct"].as_f64() {
            sum += w * v;
            wsum += w;
        }
        parts.push(json!({
            "name": name, "weight": w, "pct": m["pct"], "text": m["text"], "context": m["context"],
            "series": m["series"], "totals": m["totals"], "target": m["target"], "error": m["error"],
        }));
    }
    if parts.is_empty() {
        return Err("no [[...part]] given".into());
    }
    // Measured parts must carry at least `min_coverage` (default half) of the weight, or
    // one lucky part would speak for the whole goal.
    let all: f64 = list(spec, "part").iter().map(|p| n(p, "weight").filter(|w| *w >= 0.0).unwrap_or(1.0)).sum();
    let enough = all > 0.0 && wsum / all >= n(spec, "min_coverage").unwrap_or(0.5) - 1e-9;
    let total = (wsum > 0.0 && enough).then_some(sum / wsum);
    let short = |p: &Value| match p["text"].as_str() {
        Some(t) => format!("{} {t}", p["name"].as_str().unwrap_or("")).trim().to_string(),
        None => format!("{} no data", p["name"].as_str().unwrap_or("")).trim().to_string(),
    };
    let head = parts.iter().find(|p| p["text"].is_string()).and_then(|p| p["text"].as_str()).unwrap_or("").to_string();
    Ok(Some(json!({
        "value": total.map(|t| (t * 1000.0).round() / 10.0), "target": 100, "pct": total,
        "text": if head.is_empty() { total.map(|t| format!("{}%", (t * 100.0).round())).unwrap_or_default() } else { head },
        "label": s(spec, "label").unwrap_or(""),
        "context": parts.iter().skip(1).map(short).collect::<Vec<_>>().join(" · "),
        "parts": parts,
    })))
}

/// Days until a date given in the config, or found in a note (`file` +
/// `pattern` with a `date` group).
fn m_countdown(ctx: &Ctx, spec: &Value) -> MetricOut {
    let raw = if s(spec, "pattern").is_some() {
        let (hits, _) = matches(ctx, spec)?;
        hits.first().and_then(|h| h.get("date")).map(md::plain).unwrap_or_default()
    } else {
        match spec.get("date") {
            Some(Value::String(d)) => d.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        }
    };
    let Some(d) = ctx.locale.first(&raw, ctx.today) else { return Ok(None) };
    let days = (d - ctx.today).num_days();
    let text = match days {
        0 => "today".to_string(),
        d if d > 0 => format!("in {d} days"),
        d => format!("{} days ago", -d),
    };
    Ok(Some(json!({ "value": days, "pct": null, "label": s(spec, "label").unwrap_or(""),
                    "text": text, "context": d.format("%Y-%m-%d").to_string() })))
}

// ------------------------------------------------------------------ tree
pub fn slug(text: &str) -> String {
    static RX: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[^\w.]+").unwrap());
    let s = RX.replace_all(&text.to_lowercase(), "-").trim_matches('-').to_string();
    let s: String = s.chars().take(48).collect();
    if s.is_empty() { "x".into() } else { s }
}

pub fn leaf_keyword(title: &str) -> String {
    static NUM: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*(\d+(?:\.\d+)+)").unwrap());
    static SEP: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[\s:(),·]+").unwrap());
    if let Some(c) = NUM.captures(title) {
        return c[1].to_string();
    }
    SEP.split(title.trim()).take(2).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

struct Tree {
    nodes: Obj,
}

impl Tree {
    fn add(&mut self, parent: Option<&str>, node: Obj) -> String {
        let key = node
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| node.get("title").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        let base = match parent {
            Some(p) => format!("{p}/{}", slug(&key)),
            None => slug(&key),
        };
        let (mut nid, mut k) = (base.clone(), 2);
        while self.nodes.contains_key(&nid) {
            nid = format!("{base}-{k}");
            k += 1;
        }
        let mut full = Obj::new();
        for key in ["children", "keywords", "happened", "next"] {
            full.insert(key.into(), json!([]));
        }
        full.extend(node);
        full.insert("id".into(), json!(nid));
        full.insert("parent".into(), json!(parent));
        self.nodes.insert(nid.clone(), Value::Object(full));
        if let Some(p) = parent
            && let Some(ch) = self.nodes[p]["children"].as_array_mut() {
                ch.push(json!(nid));
            }
        nid
    }

    fn get(&self, id: &str) -> &Value {
        &self.nodes[id]
    }
}

fn obj(v: Value) -> Obj {
    match v {
        Value::Object(m) => m,
        _ => Obj::new(),
    }
}

/// A checklist item's title. With `title_max` set (long log-style items), a leading
/// `**bold**` part is the title, and the result is cut to that many characters.
fn short_title(text: &str, max: Option<usize>) -> String {
    let Some(max) = max.filter(|m| *m > 1) else { return md::plain(text) };
    let t = text.trim_start();
    let lead = t.strip_prefix("**").and_then(|r| r.find("**").map(|e| &r[..e]));
    let title = md::plain(lead.unwrap_or(t)).trim_end_matches([':', ' ', '.']).to_string();
    if title.chars().count() <= max {
        title
    } else {
        let cut: String = title.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

fn build_children(ctx: &Ctx, spec: &Value, parent: &str, tree: &mut Tree) -> Result<(), String> {
    let file = s(spec, "file");
    match s(spec, "kind").unwrap_or("") {
        "checklist" => {
            let Some(body) = ctx.body(spec) else { return Ok(()) };
            let parent_title = tree.get(parent)["title"].as_str().unwrap_or("").to_string();
            let mut groups: Vec<(String, Vec<md::CheckItem>)> = vec![];
            for item in md::checklist(&body) {
                let key = item.path.last().cloned().unwrap_or(parent_title.clone());
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some(g) => g.1.push(item),
                    None => groups.push((key, vec![item])),
                }
            }
            static PAREN: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(r"\s*\(.*?\)\s*$").unwrap());
            // One group with no heading of its own: leaves hang straight off the parent.
            let flat = groups.len() == 1 && groups[0].0 == parent_title;
            for (heading, items) in groups {
                let done = items.iter().filter(|i| i.done && !i.dropped).count();
                let total = items.iter().filter(|i| !i.dropped).count();
                let g = if flat { parent.to_string() } else { tree.add(Some(parent), obj(json!({
                    "title": PAREN.replace(&heading, "").to_string(), "note": file, "anchor": heading,
                    "metric": { "value": done, "target": total, "pct": (total > 0).then(|| done as f64 / total as f64),
                                "text": format!("{done}/{total}") },
                }))) };
                for item in items {
                    let title = short_title(&item.text, n(spec, "title_max").map(|v| v as usize));
                    tree.add(Some(&g), obj(json!({
                        "title": title, "leaf": true, "done": (!item.dropped).then_some(item.done), "note": file,
                        "keywords": [leaf_keyword(&title)],
                    })));
                }
            }
        }
        "list" => {
            let Some(body) = ctx.body(spec) else { return Ok(()) };
            let rx = ctx.re(s(spec, "pattern").ok_or("missing pattern")?)?;
            let smax = n(spec, "stage_max").filter(|v| *v != 0.0).unwrap_or(1.0);
            let done_rx = s(spec, "done").map(|p| ctx.re(p)).transpose()?;
            for line in body.lines() {
                let Some(h) = match_start(&rx, line) else { continue };
                let title = md::plain(h.get("title").unwrap_or(line));
                let title = title.trim_matches(|c| c == ' ' || c == '·').to_string();
                let stage = h.num("stage");
                let finished = done_rx.as_ref().is_some_and(|d| d.is_match(line).unwrap_or(false));
                let p = if finished { Some(1.0) } else { stage.map(|st| st / smax) };
                let parts: Vec<String> =
                    line.trim_start_matches(['-', ' ']).split(" · ").map(md::plain).collect();
                let next = match h.get("next") {
                    Some(d) if !d.is_empty() => json!([{ "date": d, "text": format!("review {title}"), "source": file }]),
                    _ => json!([]),
                };
                let text = if finished {
                    "done".to_string()
                } else if stage.is_some() {
                    format!("stage {}/{}", fmt(stage), fmt(Some(smax)))
                } else {
                    String::new()
                };
                tree.add(Some(parent), obj(json!({
                    "title": title, "leaf": true, "note": file, "anchor": s(spec, "section"),
                    "metric": { "value": stage, "target": smax, "pct": p, "text": text },
                    "details": parts[1..], "next": next, "keywords": [leaf_keyword(&title)],
                })));
            }
        }
        "files" => {
            static DATED: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(r"^(\d{4}-\d{2}-\d{2})\s*(.*)").unwrap());
            for rel in ctx.glob(spec, s(spec, "glob").ok_or("missing glob")?)? {
                let stem = Path::new(&rel).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let (date, title) = match DATED.captures(&stem) {
                    Some(c) => (Some(c[1].to_string()), c[2].to_string()),
                    None => (None, stem.clone()),
                };
                let kw = if spec.get("match_log").and_then(Value::as_bool).unwrap_or(false) {
                    json!([leaf_keyword(&title)])
                } else {
                    json!([])
                };
                tree.add(Some(parent), obj(json!({ "title": title, "leaf": true, "note": rel, "date": date, "keywords": kw })));
            }
        }
        "table" => {
            let Some(body) = ctx.body(spec) else { return Ok(()) };
            let Some(table) = ctx.table(spec, &body) else { return Ok(()) };
            let (tcol, dcol) = (u(spec, "title_col", 1), u(spec, "detail_col", 2));
            for row in table.iter().skip(1) {
                if row.len() <= tcol {
                    continue;
                }
                let details: Vec<String> = row.get(dcol).map(|c| vec![md::plain(c)]).unwrap_or_default();
                tree.add(Some(parent), obj(json!({
                    "title": md::plain(&row[tcol]), "leaf": true, "note": file,
                    "anchor": s(spec, "section"), "date": md::plain(&row[0]), "details": details,
                })));
            }
        }
        other => return Err(format!("unknown children kind: {other}")),
    }
    Ok(())
}

/// Percent and size bottom-up. A `calm` node (a hobby, say) and everything under it is
/// shown in a neutral colour and does not pull its parent's percent down.
fn rollup(nodes: &mut Obj, id: &str, calm_in: bool) -> (Option<f64>, u64) {
    let calm = calm_in || nodes[id].get("calm").and_then(Value::as_bool).unwrap_or(false);
    let kids: Vec<String> = nodes[id]["children"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let (mut known, mut size) = (vec![], 1u64);
    for k in kids {
        let own_calm = nodes[&k].get("calm").and_then(Value::as_bool).unwrap_or(false);
        let (p, sz) = rollup(nodes, &k, calm);
        if calm || !own_calm {
            known.extend(p);
        }
        size += sz;
    }
    let node = nodes[id].as_object_mut().unwrap();
    node.insert("calm".into(), json!(calm));
    let mut own = node.get("metric").and_then(|m| m.get("pct")).and_then(Value::as_f64);
    if own.is_none() && node.get("leaf") == Some(&Value::Bool(true)) {
        own = node.get("done").and_then(Value::as_bool).map(|d| if d { 1.0 } else { 0.0 });
    }
    let p = own.or_else(|| (!known.is_empty()).then(|| known.iter().sum::<f64>() / known.len() as f64));
    node.insert("pct".into(), json!(p));
    node.insert("size".into(), json!(size));
    (p, size)
}

/// The node's keywords as one case-insensitive alternation (None: nothing long enough).
fn key_pattern(node: &Value) -> Option<String> {
    let keys: Vec<String> = node["keywords"].as_array()?.iter()
        .filter_map(Value::as_str).filter(|k| k.chars().count() >= 3).map(regex::escape).collect();
    (!keys.is_empty()).then(|| keys.join("|"))
}

/// Which nodes' keywords appear in each log line and plan item: one pass over the text
/// for all nodes together, with the compiled set kept until a keyword changes.
struct KeyHits { index: HashMap<String, usize>, entries: Vec<regex::SetMatches>, plan: Vec<regex::SetMatches> }

fn key_hits(ctx: &Ctx, nodes: &Obj) -> KeyHits {
    let pats: Vec<String> = nodes.values().filter_map(key_pattern).collect::<BTreeSet<_>>().into_iter().collect();
    let set = KEY_SET.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref().is_none_or(|(p, _)| *p != pats) {
            let set = regex::RegexSetBuilder::new(&pats).case_insensitive(true).size_limit(1 << 28).dfa_size_limit(1 << 25).build().expect("escaped keywords");
            *c = Some((pats.clone(), Rc::new(set)));
        }
        c.as_ref().unwrap().1.clone()
    });
    KeyHits {
        index: pats.into_iter().enumerate().map(|(i, p)| (p, i)).collect(),
        entries: ctx.entries.iter().map(|e| set.matches(&e.text)).collect(),
        plan: ctx.plan.iter().map(|p| set.matches(&p.text)).collect(),
    }
}

fn attach_log(ctx: &Ctx, hits: &KeyHits, node: &mut Obj) {
    let Some(&k) = key_pattern(&Value::Object(node.clone())).and_then(|p| hits.index.get(&p)) else { return };
    let leaf = node.get("leaf") == Some(&Value::Bool(true));
    let limit = if leaf { 12 } else { 40 };
    let hap: Vec<&Entry> = ctx.entries.iter().zip(&hits.entries).filter(|(_, m)| m.matched(k)).map(|(e, _)| e).collect();
    let from = hap.len().saturating_sub(limit);
    node.insert(
        "happened".into(),
        hap[from..]
            .iter()
            .rev()
            .map(|e| json!({ "date": e.date.format("%Y-%m-%d").to_string(), "time": e.time, "text": e.text, "source": e.source }))
            .collect(),
    );
    let mut seen = HashSet::new();
    let mut next: Vec<Value> = node.get("next").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut extra = 0;
    for (p, _) in ctx.plan.iter().zip(&hits.plan).filter(|(p, m)| p.date >= ctx.today && !p.done && !p.dropped && m.matched(k)) {
        if extra >= 8 || !seen.insert((p.date, p.text.clone())) {
            continue;
        }
        extra += 1;
        next.push(json!({ "date": p.date.format("%Y-%m-%d").to_string(), "text": p.text, "source": p.source }));
    }
    next.sort_by(|a, b| a["date"].as_str().unwrap_or("").cmp(b["date"].as_str().unwrap_or("")));
    node.insert("next".into(), Value::Array(next));
}

pub fn build_tree(ctx: &Ctx) -> (Obj, Option<String>, Vec<String>) {
    let mut tree = Tree { nodes: Obj::new() };
    let mut root: Option<String> = None;
    let mut by_cfg: HashMap<String, String> = HashMap::new();
    let mut problems = vec![];
    // Several goals side by side: the notes folder itself is the top, without a percent of
    // its own (an average over unrelated goals says nothing).
    let tops = list(ctx.cfg, "node").into_iter().filter(|n| s(n, "title").is_some() && s(n, "parent").is_none()).count();
    let shared = (tops > 1).then(|| {
        let folder = ctx.vault.root.file_name().map(|f| f.to_string_lossy().into_owned());
        let title = s(ctx.cfg, "title").map(String::from).or(folder).unwrap_or("Atlas".into());
        tree.add(None, obj(json!({ "id": "all", "title": title })))
    });
    root.clone_from(&shared);
    for spec in list(ctx.cfg, "node") {
        let Some(title) = s(spec, "title") else {
            problems.push("a [[node]] without a title was skipped".into());
            continue;
        };
        let parent = match s(spec, "parent") {
            Some(p) => by_cfg.get(p).cloned(),
            None => shared.clone(),
        };
        if s(spec, "parent").is_some() && parent.is_none() {
            problems.push(format!("node {title:?}: parent {:?} not found (define parents first)", s(spec, "parent").unwrap()));
        }
        let id = tree.add(parent.as_deref(), obj(json!({
            "id": s(spec, "id"), "title": title, "note": s(spec, "note"), "summary": s(spec, "summary"),
            "keywords": spec.get("keywords").cloned().unwrap_or(json!([])), "icon": s(spec, "icon"),
            "calm": spec.get("calm").and_then(Value::as_bool).unwrap_or(false),
        })));
        if let Some(note) = s(spec, "note").filter(|n| ctx.vault.read(n).is_none()) {
            ctx.warn(format!("{note}: no such note (moved, renamed, or private)"));
        }
        let m = metric(ctx, spec.get("metric"));
        if let Some(e) = m.get("error").and_then(Value::as_str) {
            problems.push(format!("node {title:?}: {e}"));
        }
        for p in m.get("parts").and_then(Value::as_array).into_iter().flatten() {
            if let Some(e) = p["error"].as_str() {
                problems.push(format!("node {title:?} part {:?}: {e}", p["name"].as_str().unwrap_or("")));
            }
        }
        tree.nodes[&id]["metric"] = m;
        by_cfg.insert(s(spec, "id").unwrap_or(title).to_string(), id.clone());
        root.get_or_insert(id.clone());
        for ch in list(spec, "children") {
            if let Err(e) = build_children(ctx, ch, &id, &mut tree) {
                problems.push(format!("node {title:?} children: {e}"));
            }
        }
    }
    let ids: Vec<String> = tree.nodes.keys().cloned().collect();
    let hits = key_hits(ctx, &tree.nodes);
    for id in &ids {
        let node = tree.nodes[id].as_object_mut().unwrap();
        let leaf = node.get("leaf") == Some(&Value::Bool(true));
        let has_summary = node.get("summary").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        if !has_summary && !leaf
            && let Some(text) = node.get("note").and_then(Value::as_str).and_then(|n| ctx.vault.read(n)) {
                let (_, body) = md::frontmatter(&text);
                node.insert("summary".into(), json!(md::first_paragraph(body, 400)));
            }
        attach_log(ctx, &hits, node);
    }
    if let Some(r) = &root {
        rollup(&mut tree.nodes, r, false);
        if shared.is_some() {
            tree.nodes[r]["pct"] = Value::Null;
        }
    }
    (tree.nodes, root, problems)
}

// ------------------------------------------------------------------ today / road
/// Plan, log and daily checks of one day (the home view can step through days).
fn day_view(ctx: &Ctx, day: NaiveDate) -> Value {
    let entries: Vec<&Entry> = ctx.entries.iter().filter(|e| e.date == day).collect();
    let mut checks = vec![];
    for c in list(&ctx.cfg["today"], "checks") {
        let hit = s(c, "pattern")
            .and_then(|p| ctx.re(p).ok())
            .and_then(|rx| entries.iter().rev().find(|e| rx.is_match(&e.text).unwrap_or(false)).copied());
        checks.push(json!({ "name": s(c, "name").unwrap_or("?"), "done": hit.is_some(),
                            "time": hit.map(|e| e.time.clone()), "text": hit.map(|e| e.text.clone()) }));
    }
    json!({
        "date": iso(day), "label": ctx.locale.label(day),
        "plan": ctx.plan.iter().filter(|p| p.date == day)
            .map(|p| plan_json(ctx, p))
            .collect::<Vec<_>>(),
        "log": entries.iter().map(|e| json!({ "time": e.time, "text": e.text, "source": e.source })).collect::<Vec<_>>(),
        "checks": checks,
    })
}

/// Every day with something on it, from the start of the log window to `days_ahead`
/// (default 21) days ahead, today always included.
pub fn build_days(ctx: &Ctx) -> Vec<Value> {
    let back = lookback(ctx.cfg);
    let ahead = u(&ctx.cfg["today"], "days_ahead", 21).min(MAX_DAYS) as i64;
    let (lo, hi) = (ctx.today - Duration::days(back), ctx.today + Duration::days(ahead));
    let mut set: BTreeSet<NaiveDate> = BTreeSet::from([ctx.today]);
    set.extend(ctx.entries.iter().map(|e| e.date));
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
    let open = |p: &&PlanItem| !p.done && !p.dropped;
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

pub fn build_road(ctx: &Ctx) -> Vec<Value> {
    let rcfg = &ctx.cfg["road"];
    let mut out: Vec<(String, NaiveDate, Value)> = vec![];
    let mut put = |key: String, d: NaiveDate, v: Value| match out.iter_mut().find(|(k, _, _)| *k == key) {
        Some(e) => e.2 = v,
        None => out.push((key, d, v)),
    };
    for src in list(rcfg, "source") {
        let Some(body) = ctx.body(src) else { continue };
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
                put(format!("{d}|{}", label.to_lowercase()), d,
                    json!({ "label": label, "note": s(src, "file"), "group": s(src, "group").unwrap_or("") }));
            }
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
            v["date"] = json!(d.format("%Y-%m-%d").to_string());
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
        ("", &["title", "vault", "obsidian_vault", "private", "only", "server", "locale", "theme", "daily", "plan", "today", "road", "node"]),
        ("server", &["port", "hosts", "key", "edit"]),
        ("locale", &["months", "weekdays", "day_starts_at", "date_order"]),
        ("theme", &["name", "follow"]),
        ("daily", &["path", "date_format", "entry", "lookback_days", "tasks"]),
    ];
    for (table, keys) in KNOWN {
        let at = if table.is_empty() { cfg } else { &cfg[*table] };
        for k in at.as_object().into_iter().flatten().map(|(k, _)| k).filter(|k| !keys.contains(&k.as_str())) {
            out.push(if table.is_empty() { format!("unknown setting {k:?}") } else { format!("unknown setting {k:?} in [{table}]") });
        }
    }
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

/// The logical day `now` belongs to under this config.
pub fn today_of(cfg: &Value, now: NaiveDateTime) -> NaiveDate {
    logical_today(now, n(&cfg["locale"], "day_starts_at").unwrap_or(5.0) as i64)
}

pub fn build_in(cfg: &Value, now: NaiveDateTime, vault: Vault) -> Value {
    let loc = &cfg["locale"];
    let strings = |k: &str| -> Option<Vec<String>> {
        loc.get(k)?.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
    };
    let locale = Locale::new(strings("months"), strings("weekdays")).with_order(s(loc, "date_order"));
    let today = logical_today(now, n(loc, "day_starts_at").unwrap_or(5.0) as i64);
    let vault_name = vault.root.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut problems = settings_problems(cfg, &vault);
    let mut ctx = Ctx { cfg, vault, locale, today, entries: vec![], plan: vec![], drift: RefCell::default() };
    ctx.entries = read_entries(&ctx);
    ctx.plan = read_plan(&ctx);
    let (nodes, root, bad_nodes) = build_tree(&ctx);
    let days = build_days(&ctx);
    let road = build_road(&ctx);
    problems.extend(bad_nodes);
    problems.extend(ctx.drift.take());
    json!({
        "title": s(cfg, "title").unwrap_or("Atlas"), "edit": editable(cfg),
        "generated": now.format("%Y-%m-%dT%H:%M:%S").to_string(),
        "today": build_today(&ctx, &nodes),
        "days": days,
        "road": road,
        "nodes": nodes, "root": root,
        "vault_name": s(cfg, "obsidian_vault").map(String::from).unwrap_or(vault_name),
        "problems": problems,
    })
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
    }
}
