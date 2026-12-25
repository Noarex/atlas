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
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub const DEFAULT_ENTRY: &str =
    r"^\s*[-*]\s+\((?P<time>\d{1,2}:\d{2})\)\s*(?:\(\d{1,2}:\d{2}[^)]*\)\s*)?(?P<text>.+)$";

type Obj = Map<String, Value>;

// ------------------------------------------------------------------ vault
/// Read-only access to the notes folder, with a small per-build cache.
pub struct Vault {
    pub root: PathBuf,
    private: Vec<String>,
    cache: RefCell<HashMap<String, Option<Rc<String>>>>,
}

impl Vault {
    pub fn new(root: &Path, private: &[String]) -> Vault {
        Vault {
            root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
            private: private.iter().map(|p| format!("{}/", p.trim_matches('/'))).collect(),
            cache: RefCell::new(HashMap::new()),
        }
    }

    /// Hidden folders and the configured private prefixes are never served.
    pub fn allowed(&self, rel: &str) -> bool {
        let rel = rel.replace('\\', "/");
        let rel = rel.trim_start_matches('/');
        if rel.split('/').any(|p| p.starts_with('.')) {
            return false;
        }
        let with = format!("{rel}/");
        !self.private.iter().any(|p| with.starts_with(p.as_str()))
    }

    pub fn path(&self, rel: &str) -> Option<PathBuf> {
        let p = self.root.join(rel).canonicalize().ok()?;
        let r = p.strip_prefix(&self.root).ok()?;
        self.allowed(&r.to_string_lossy()).then_some(p)
    }

    pub fn read(&self, rel: &str) -> Option<Rc<String>> {
        if let Some(hit) = self.cache.borrow().get(rel) {
            return hit.clone();
        }
        let text = self
            .path(rel)
            .filter(|p| p.is_file())
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| Rc::new(String::from_utf8_lossy(&b).into_owned()));
        self.cache.borrow_mut().insert(rel.to_string(), text.clone());
        text
    }

    pub fn glob(&self, pattern: &str) -> Vec<String> {
        let full = format!("{}/{}", glob::Pattern::escape(&self.root.to_string_lossy()), pattern);
        let mut out: Vec<String> = glob::glob(&full)
            .map(|paths| {
                paths
                    .flatten()
                    .filter_map(|p| {
                        let rel = p.strip_prefix(&self.root).ok()?.to_string_lossy().into_owned();
                        let hidden = rel.split(['/', '\\']).any(|c| c.starts_with('.'));
                        (rel.ends_with(".md") && !hidden && self.allowed(&rel)).then_some(rel.replace('\\', "/"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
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
}

pub struct Ctx<'a> {
    pub cfg: &'a Value,
    pub vault: Vault,
    pub locale: Locale,
    pub today: NaiveDate,
    pub entries: Vec<Entry>,
    pub plan: Vec<PlanItem>,
    regexes: RefCell<HashMap<String, Rc<Regex>>>,
}

impl Ctx<'_> {
    /// Compiled user pattern (cached for the build).
    pub fn re(&self, pattern: &str) -> Result<Rc<Regex>, String> {
        if let Some(r) = self.regexes.borrow().get(pattern) {
            return Ok(r.clone());
        }
        let r = Rc::new(Regex::new(pattern).map_err(|e| format!("bad pattern {pattern:?}: {e}"))?);
        self.regexes.borrow_mut().insert(pattern.to_string(), r.clone());
        Ok(r)
    }

    fn body(&self, spec: &Value) -> Option<String> {
        let text = self.vault.read(s(spec, "file")?)?;
        md::section(&text, s(spec, "section"))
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
    Ok((hits, rx))
}

// ------------------------------------------------------------------ readers
pub fn read_entries(ctx: &Ctx) -> Vec<Entry> {
    let daily = &ctx.cfg["daily"];
    let Some(path) = s(daily, "path") else { return vec![] };
    let Ok(rx) = ctx.re(s(daily, "entry").unwrap_or(DEFAULT_ENTRY)) else { return vec![] };
    let fmt = s(daily, "date_format").filter(|f| valid_strftime(f)).unwrap_or("%Y-%m-%d");
    let mut out = vec![];
    for back in (0..=u(daily, "lookback_days", 21) as i64).rev() {
        let d = ctx.today - Duration::days(back);
        let rel = path.replace("{date}", &d.format(fmt).to_string());
        let Some(text) = ctx.vault.read(&rel) else { continue };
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
    out
}

/// chrono panics while formatting a bad pattern, so check it first.
pub fn valid_strftime(fmt: &str) -> bool {
    !fmt.is_empty() && !chrono::format::StrftimeItems::new(fmt).any(|i| matches!(i, chrono::format::Item::Error))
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
                let Some(d) = ctx.locale.first(&md::plain(&row[dcol]), ctx.today) else { continue };
                for raw in split_items(&row[vcol], s(src, "split").unwrap_or(" · ")) {
                    let (done, dropped) = classify(&raw);
                    out.push(PlanItem {
                        date: d,
                        text: md::plain(&raw).replace("~~", ""),
                        raw,
                        done,
                        dropped,
                        source: s(src, "file").unwrap_or("").to_string(),
                    });
                }
            }
        }
    }
    out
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
    let m = if !order.is_empty() {
        // Week numbers wrap at new year (W53 → W01): rank them by how many weeks ago they were.
        let cur = ctx.today.iso_week().week() as i64;
        let key = |k: &str, v: f64| if k == "week" { -((cur - v as i64).rem_euclid(53) as f64) } else { v };
        max_by(&hits, |h| order.iter().map(|k| key(k, h.num(k).unwrap_or(0.0))).collect())
    } else {
        match s(spec, "pick").unwrap_or("last") {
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
    let items: Vec<md::CheckItem> = match s(spec, "glob") {
        Some(g) => ctx.vault.glob(g).iter().filter_map(|rel| ctx.vault.read(rel)).flat_map(|t| md::checklist(&t)).collect(),
        None => {
            let Some(body) = ctx.body(spec) else { return Ok(None) };
            md::checklist(&body)
        }
    };
    if items.is_empty() {
        return Ok(None);
    }
    let done = items.iter().filter(|i| i.done).count();
    let total = items.len();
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
    let text = format!("{} {unit} → {} {unit}", fmt(value), fmt(target)).replace("  ", " ");
    let mut context = left.map(|l| format!("{} {unit} to go", fmt(Some(l)))).unwrap_or_default();
    if let Some(w) = when {
        context += &format!(" · measured {}", w.format("%Y-%m-%d"));
    }
    Ok(Some(json!({
        "value": value, "target": target, "start": start, "pct": pct(value, target, start),
        "text": text.trim(), "label": s(spec, "label").unwrap_or(""), "context": context,
    })))
}

fn m_table(ctx: &Ctx, spec: &Value) -> MetricOut {
    let Some(body) = ctx.body(spec) else { return Ok(None) };
    let tabs = md::tables(&body);
    let Some(table) = tabs.get(u(spec, "table", 0)) else { return Ok(None) };
    let (col, dcol) = (u(spec, "value_col", 2), u(spec, "date_col", 0));
    let rx = s(spec, "pattern").map(|p| ctx.re(p)).transpose()?;
    let mut series = vec![];
    for row in table.iter().skip(1) {
        if row.len() <= col {
            continue;
        }
        let v = rx.as_ref().and_then(|rx| search(rx, &row[col])).and_then(|h| h.num("value"));
        let Some(v) = v else { continue };
        let d = row.get(dcol).and_then(|c| ctx.locale.first(&md::plain(c), ctx.today));
        series.push(json!({
            "x": d.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            "y": v,
            "label": row.get(1).map(|c| md::plain(c)).unwrap_or_default(),
        }));
    }
    let Some(last) = series.last().and_then(|p| p["y"].as_f64()) else { return Ok(None) };
    let target = n(spec, "target");
    let unit = s(spec, "unit").unwrap_or("");
    let keep = u(spec, "keep", 30);
    let mut text = format!("{}{unit}", fmt(Some(last)));
    if let Some(t) = target.filter(|t| *t != 0.0) {
        text += &format!(" (target {}{unit})", fmt(Some(t)));
    }
    let from = series.len().saturating_sub(keep);
    Ok(Some(json!({
        "value": last, "target": target, "pct": pct(Some(last), target, None), "text": text,
        "series": series[from..], "label": s(spec, "label").unwrap_or(""),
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
                let done = items.iter().filter(|i| i.done).count();
                let total = items.len();
                let g = if flat { parent.to_string() } else { tree.add(Some(parent), obj(json!({
                    "title": PAREN.replace(&heading, "").to_string(), "note": file, "anchor": heading,
                    "metric": { "value": done, "target": total, "pct": done as f64 / total as f64,
                                "text": format!("{done}/{total}") },
                }))) };
                for item in items {
                    let title = short_title(&item.text, n(spec, "title_max").map(|v| v as usize));
                    tree.add(Some(&g), obj(json!({
                        "title": title, "leaf": true, "done": item.done, "note": file,
                        "line": item.line, "keywords": [leaf_keyword(&title)],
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
            let exclude = s(spec, "exclude").map(|p| ctx.re(p)).transpose()?;
            static DATED: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(r"^(\d{4}-\d{2}-\d{2})\s*(.*)").unwrap());
            for rel in ctx.vault.glob(s(spec, "glob").ok_or("missing glob")?) {
                if exclude.as_ref().is_some_and(|e| e.is_match(&rel).unwrap_or(false)) {
                    continue;
                }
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
            let tabs = md::tables(&body);
            let Some(table) = tabs.get(u(spec, "table", 0)) else { return Ok(()) };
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

fn attach_log(ctx: &Ctx, node: &mut Obj) {
    let keys: Vec<String> = node
        .get("keywords")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).filter(|k| k.chars().count() >= 3).map(regex::escape).collect())
        .unwrap_or_default();
    if keys.is_empty() {
        return;
    }
    let Ok(rx) = regex::RegexBuilder::new(&keys.join("|")).case_insensitive(true).build() else { return };
    let leaf = node.get("leaf") == Some(&Value::Bool(true));
    let limit = if leaf { 12 } else { 40 };
    let hap: Vec<&Entry> = ctx.entries.iter().filter(|e| rx.is_match(&e.text)).collect();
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
    for p in ctx.plan.iter().filter(|p| p.date >= ctx.today && !p.done && !p.dropped && rx.is_match(&p.text)) {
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
    for spec in list(ctx.cfg, "node") {
        let Some(title) = s(spec, "title") else {
            problems.push("a [[node]] without a title was skipped".into());
            continue;
        };
        let parent = s(spec, "parent").and_then(|p| by_cfg.get(p)).cloned();
        if s(spec, "parent").is_some() && parent.is_none() {
            problems.push(format!("node {title:?}: parent {:?} not found (define parents first)", s(spec, "parent").unwrap()));
        }
        let id = tree.add(parent.as_deref(), obj(json!({
            "id": s(spec, "id"), "title": title, "note": s(spec, "note"), "summary": s(spec, "summary"),
            "keywords": spec.get("keywords").cloned().unwrap_or(json!([])), "icon": s(spec, "icon"),
            "calm": spec.get("calm").and_then(Value::as_bool).unwrap_or(false),
        })));
        let m = metric(ctx, spec.get("metric"));
        if let Some(e) = m.get("error").and_then(Value::as_str) {
            problems.push(format!("node {title:?}: {e}"));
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
    for id in &ids {
        let node = tree.nodes[id].as_object_mut().unwrap();
        let leaf = node.get("leaf") == Some(&Value::Bool(true));
        let has_summary = node.get("summary").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        if !has_summary && !leaf
            && let Some(text) = node.get("note").and_then(Value::as_str).and_then(|n| ctx.vault.read(n)) {
                let (_, body) = md::frontmatter(&text);
                node.insert("summary".into(), json!(md::first_paragraph(body, 400)));
            }
        attach_log(ctx, node);
    }
    if let Some(r) = &root {
        rollup(&mut tree.nodes, r, false);
    }
    (tree.nodes, root, problems)
}

// ------------------------------------------------------------------ today / road
pub fn build_today(ctx: &Ctx, nodes: &Obj) -> Value {
    let tcfg = &ctx.cfg["today"];
    let iso = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    let todays: Vec<&Entry> = ctx.entries.iter().filter(|e| e.date == ctx.today).collect();
    let mut checks = vec![];
    for c in list(tcfg, "checks") {
        let hit = s(c, "pattern")
            .and_then(|p| ctx.re(p).ok())
            .and_then(|rx| todays.iter().rev().find(|e| rx.is_match(&e.text).unwrap_or(false)).copied());
        checks.push(json!({ "name": s(c, "name").unwrap_or("?"), "done": hit.is_some(),
                            "time": hit.map(|e| e.time.clone()), "text": hit.map(|e| e.text.clone()) }));
    }
    let mut counters = vec![];
    for nid in list(tcfg, "counters").into_iter().filter_map(Value::as_str) {
        if let Some((id, n)) = nodes.iter().find(|(id, _)| id.ends_with(nid)) {
            counters.push(json!({ "id": id, "title": n["title"], "metric": n["metric"], "pct": n["pct"] }));
        }
    }
    let yesterday = ctx.today - Duration::days(1);
    let open = |p: &&PlanItem| !p.done && !p.dropped;
    json!({
        "date": iso(ctx.today), "label": ctx.locale.label(ctx.today),
        "plan": ctx.plan.iter().filter(|p| p.date == ctx.today)
            .map(|p| json!({ "text": p.text, "raw": p.raw, "done": p.done, "dropped": p.dropped, "source": p.source }))
            .collect::<Vec<_>>(),
        "log": todays.iter().map(|e| json!({ "time": e.time, "text": e.text, "source": e.source })).collect::<Vec<_>>(),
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
                let Some(d) = ctx.locale.first(&date_text, ctx.today) else { continue };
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
pub fn build(cfg: &Value, now: NaiveDateTime) -> Value {
    let loc = &cfg["locale"];
    let strings = |k: &str| -> Option<Vec<String>> {
        loc.get(k)?.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
    };
    let locale = Locale::new(strings("months"), strings("weekdays"));
    let private: Vec<String> = list(cfg, "private").into_iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let vault = Vault::new(Path::new(s(cfg, "vault").unwrap_or(".")), &private);
    let today = logical_today(now, n(loc, "day_starts_at").unwrap_or(5.0) as i64);
    let vault_name = vault.root.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut ctx = Ctx { cfg, vault, locale, today, entries: vec![], plan: vec![], regexes: RefCell::new(HashMap::new()) };
    ctx.entries = read_entries(&ctx);
    ctx.plan = read_plan(&ctx);
    let (nodes, root, problems) = build_tree(&ctx);
    json!({
        "title": s(cfg, "title").unwrap_or("Atlas"),
        "generated": now.format("%Y-%m-%dT%H:%M:%S").to_string(),
        "today": build_today(&ctx, &nodes),
        "road": build_road(&ctx),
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
