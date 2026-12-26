//! A dated record of every node's progress, so the interface can draw how things
//! went over time. One small JSON file per config next to the user's data:
//! `{ "2026-12-26": { "node": [pct, value, {"part name": pct}] } }`. Parts are
//! kept by name, so reordering them in the config keeps their past. A day without a
//! record is a gap in the chart, never a 0. `atlas backfill` fills past days by
//! building the snapshot from the notes as they were at the end of that day
//! (when the notes folder is a git repository).

use crate::{config, model, spec::s};
use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub type History = Map<String, Value>;

pub fn path(cfg_path: &Path) -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| config::home().join("AppData").join("Local"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| config::home().join(".local").join("share"))
    };
    base.join("atlas").join(format!("history-{}.json", config::config_id(cfg_path)))
}

/// An unreadable file is set aside (`.broken`) instead of being overwritten by the next save.
pub fn load(p: &Path) -> History {
    let Ok(bytes) = std::fs::read(p) else { return History::new() };
    match serde_json::from_slice(&bytes) {
        Ok(h) => h,
        Err(e) => {
            let aside = p.with_extension("json.broken");
            eprintln!("atlas: progress history is not readable ({e}); moved to {}", aside.display());
            let _ = std::fs::rename(p, aside);
            History::new()
        }
    }
}

pub fn save(p: &Path, h: &History) -> Result<(), String> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(h).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, p).map_err(|e| e.to_string())
}

fn round(v: f64, k: f64) -> Value {
    json!((v * k).round() / k)
}

/// Nodes whose number cannot be trusted now: they were measured before, but their source is
/// gone (renamed note, changed heading), and every node above that averages over them. Without
/// the lost part a goal would seem to jump up.
fn unsure(nodes: &Map<String, Value>, past: &History, date: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let measured = |id: &str| past.iter().any(|(d, day)| d.as_str() <= date && day.get(id).is_some_and(|r| r[0].is_number()));
    for (id, _) in nodes.iter().filter(|(id, n)| n["lost"] == true && measured(id)) {
        let mut at = id.as_str();
        out.insert(id.clone());
        while let Some(up) = nodes[at]["parent"].as_str() {
            let p = &nodes[up];
            if p["metric"]["pct"].is_number() || nodes[at]["calm"] == true && p["calm"] != true {
                break; // the parent's number does not depend on this one
            }
            out.insert(up.to_string());
            at = up;
        }
    }
    out
}

/// What one snapshot contributes to the history of `date`: each measured node's progress.
/// A node that just lost its source keeps what that day already had, or stays a gap.
pub fn record(data: &Value, past: &History, date: &str) -> Map<String, Value> {
    let mut day = Map::new();
    let unsure = data["nodes"].as_object().map(|n| unsure(n, past, date)).unwrap_or_default();
    for (id, n) in data["nodes"].as_object().into_iter().flatten() {
        if n["leaf"] == true {
            continue; // single steps are done or not: their parent carries the trend
        }
        if unsure.contains(id) {
            if let Some(row) = past.get(date).and_then(|d| d.get(id)) {
                day.insert(id.clone(), row.clone());
            }
            continue;
        }
        let m = &n["metric"];
        let pct = n["pct"].as_f64();
        let value = m["value"].as_f64();
        if pct.is_none() && value.is_none() {
            continue;
        }
        let mut row = vec![pct.map_or(Value::Null, |p| round(p, 1000.0)), value.map_or(Value::Null, |v| round(v, 100.0))];
        if let Some(parts) = m["parts"].as_array() {
            let named = parts.iter().filter_map(|p| Some((p["name"].as_str()?.to_string(), round(p["pct"].as_f64()?, 1000.0))));
            row.push(Value::Object(named.collect()));
        }
        day.insert(id.clone(), Value::Array(row));
    }
    day
}

/// Put today's record in, keeping the history sorted by date. True when it changed.
pub fn put(h: &mut History, date: &str, day: Map<String, Value>) -> bool {
    if day.is_empty() || h.get(date) == Some(&Value::Object(day.clone())) {
        return false;
    }
    h.insert(date.to_string(), Value::Object(day));
    h.sort_keys();
    true
}

/// Rebuild past days from the notes' git history. Returns (filled, skipped) days.
pub fn backfill(cfg: &Value, cfg_path: &Path, days: Option<i64>, force: bool) -> Result<(usize, usize), String> {
    let root = PathBuf::from(s(cfg, "vault").unwrap_or("."));
    let now = crate::now();
    let today = model::today_of(cfg, now);
    let start_h = crate::spec::n(&cfg["locale"], "day_starts_at").unwrap_or(5.0) as u32;
    let first = model::first_commit(&root).ok_or("the notes folder is not a git repository (nothing to backfill from)")?;
    let first = model::today_of(cfg, first);
    let from = match days {
        Some(d) => (today - Duration::days(d)).max(first),
        None => first,
    };
    let file = path(cfg_path);
    let mut h = load(&file);
    let private = model::private(cfg);
    let (mut filled, mut skipped) = (0, 0);
    let mut d: NaiveDate = from;
    while d < today {
        let key = d.format("%Y-%m-%d").to_string();
        if h.contains_key(&key) && !force {
            skipped += 1;
            d += Duration::days(1);
            continue;
        }
        // the end of logical day d = the start of day d+1
        let end = NaiveDateTime::new(d + Duration::days(1), NaiveTime::from_hms_opt(start_h.min(23), 0, 0).unwrap());
        let at = end - Duration::minutes(1);
        if let Some(rev) = model::commit_before(&root, end) {
            let vault = model::Vault::at_commit(&root, &private, &rev)?.only(&model::only(cfg));
            let day = record(&model::build_in(cfg, at, vault), &h, &key);
            if put(&mut h, &key, day) {
                filled += 1;
            }
            eprint!("\rbackfill {key}");
        }
        d += Duration::days(1);
    }
    eprintln!();
    // A running server may have written today's record in the meantime: keep it.
    for (date, day) in load(&file) {
        if !h.contains_key(&date) || date == today.format("%Y-%m-%d").to_string() {
            h.insert(date, day);
        }
    }
    h.sort_keys();
    save(&file, &h)?;
    Ok((filled, skipped))
}
