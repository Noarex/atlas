//! Progress over time: the measured kinds, stepping through days, and the dated history,
//! each against a small made-up notes folder.

use atlas_core::{history, model};
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Notes(PathBuf);

impl Notes {
    fn new(name: &str) -> Notes {
        let dir = std::env::temp_dir().join(format!("atlas-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Notes(dir)
    }
    fn put(&self, rel: &str, text: &str) -> &Notes {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }
    fn cfg(&self, nodes: Value) -> Value {
        json!({ "vault": self.0.to_str().unwrap(), "daily": { "path": "Daily/{date}.md", "lookback_days": 30 },
                "plan": [{ "file": "Plan.md" }], "node": nodes })
    }
}

impl Drop for Notes {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn at(day: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2027, 1, day).unwrap().and_hms_opt(15, 0, 0).unwrap()
}

/// The metric of a one-node tree.
fn metric(notes: &Notes, spec: Value) -> Value {
    let data = model::build(&notes.cfg(json!([{ "id": "x", "title": "X", "metric": spec }])), at(10));
    data["nodes"].as_object().unwrap().values().next().unwrap()["metric"].clone()
}

fn close(v: &Value, want: f64) {
    let got = v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"));
    assert!((got - want).abs() < 0.006, "{got} is not {want}");
}

#[test]
fn activity_counts_days_not_entries_and_has_no_streak() {
    let n = Notes::new("activity");
    n.put("Daily/2026-12-20.md", "- (09:00) Spanish ✓\n");
    n.put("Daily/2027-01-05.md", "- (09:00) Spanish ✓\n- (10:00) Spanish ✓\n");
    n.put("Daily/2027-01-09.md", "- (09:00) Spanish ✓\n- (11:00) Lunch\n");
    let m = metric(&n, json!({ "kind": "activity", "pattern": "Spanish", "days": 10, "target": 4 }));
    close(&m["value"], 2.0);
    close(&m["pct"], 0.5);
    assert_eq!(m["series"].as_array().unwrap().len(), 2);
}

#[test]
fn activity_started_recently_is_measured_since_then() {
    let n = Notes::new("activity-new");
    n.put("Daily/2027-01-09.md", "- (09:00) Stretch ✓\n").put("Daily/2027-01-10.md", "- (09:00) Stretch ✓\n");
    let m = metric(&n, json!({ "kind": "activity", "pattern": "Stretch", "days": 14 }));
    close(&m["pct"], 1.0);
}

#[test]
fn marks_and_counter_summaries() {
    let n = Notes::new("marks");
    n.put("Q.md", "- limits: ✓ ✓ ✗\n- series: ✓\n- Topic A stage 1\n- Topic B stage 4\n");
    close(&metric(&n, json!({ "kind": "marks", "file": "Q.md" }))["pct"], 0.75);
    let c = |pick: &str| metric(&n, json!({ "kind": "counter", "file": "Q.md", "pattern": "stage (?P<value>\\d)", "pick": pick, "target": 4 }));
    close(&c("mean")["value"], 2.5);
    close(&c("count")["pct"], 0.5);
    assert!(metric(&n, json!({ "kind": "marks", "file": "Q.md", "pattern": "nothing" }))["pct"].is_null());
}

#[test]
fn table_mean_is_opt_in_and_keeps_decimals_otherwise() {
    let n = Notes::new("table");
    n.put("T.md", "| Date | R | Score |\n|---|---|---|\n| 1 Jan 2027 | a | 50 |\n| 2 Jan 2027 | b | 70 |\n| 3 Jan 2027 | c | 80.5 |\n");
    let one = metric(&n, json!({ "kind": "table", "file": "T.md", "unit": "%" }));
    assert_eq!(one["text"], "80.5%");
    let mean = metric(&n, json!({ "kind": "table", "file": "T.md", "aggregate": "mean", "last": 2, "target": 100 }));
    close(&mean["pct"], 0.753);
    assert!(mean["context"].as_str().unwrap().starts_with('↑'));
}

#[test]
fn logged_series_per_name() {
    let n = Notes::new("logged");
    n.put("Daily/2027-01-08.md", "- (22:00) Read Dune p. 10 → 30\n");
    n.put("Daily/2027-01-09.md", "- (22:00) Read Dune p. 45\n- (23:00) Read Emma p. 1 → 6\n");
    let m = metric(&n, json!({ "kind": "logged", "pattern": "Read (?P<name>\\w+) p\\. (?:(?P<from>\\d+) → )?(?P<value>\\d+)" }));
    assert_eq!(m["names"], json!(["Dune", "Emma"]));
    assert_eq!(m["totals"], json!([{ "x": "2027-01-08", "y": 20.0 }, { "x": "2027-01-09", "y": 20.0 }]));
}

#[test]
fn composite_leaves_out_parts_without_data() {
    let n = Notes::new("composite");
    n.put("G.md", "Chapters: 2/10\nWords: 80/100\n");
    let part = |name: &str, w: f64, pat: &str| json!({ "name": name, "weight": w, "kind": "counter", "file": "G.md",
        "pattern": format!("{pat}: (?P<value>\\d+)/(?P<target>\\d+)") });
    let m = metric(&n, json!({ "kind": "composite", "part": [part("chapters", 1.0, "Chapters"), part("words", 1.0, "Words"), part("exam", 1.0, "Exam")] }));
    close(&m["pct"], 0.5);
    assert_eq!(m["parts"].as_array().unwrap().len(), 3);
    // one small measured part does not speak for the whole goal
    let m = metric(&n, json!({ "kind": "composite", "part": [part("words", 1.0, "Words"), part("exam", 3.0, "Exam")] }));
    assert!(m["pct"].is_null());
}

#[test]
fn days_hold_plan_and_log() {
    let n = Notes::new("days");
    n.put("Plan.md", "| Day | Plan |\n|---|---|\n| 9 Jan 2027 | call ✓ · shop |\n| 12 Jan 2027 | exam |\n");
    n.put("Daily/2027-01-09.md", "- (09:00) Woke up\n");
    let data = model::build(&n.cfg(json!([{ "id": "x", "title": "X" }])), at(10));
    let days = data["days"].as_array().unwrap();
    let dates: Vec<&str> = days.iter().map(|d| d["date"].as_str().unwrap()).collect();
    assert_eq!(dates, ["2027-01-09", "2027-01-10", "2027-01-12"]);
    assert_eq!(days[0]["plan"].as_array().unwrap().iter().filter(|p| p["done"] == true).count(), 1);
    assert_eq!(days[0]["log"].as_array().unwrap().len(), 1);
}

#[test]
fn private_folder_with_an_exception() {
    let v = model::Vault::new(Path::new("."), &["Journal".into(), "!Journal/Plans.md".into()]);
    assert!(!v.allowed("Journal/Secret.md"));
    assert!(!v.allowed("Journal/Plans.md.bak"));
    assert!(v.allowed("Journal/Plans.md"));
    assert!(v.allowed("Other.md"));
}

#[test]
fn history_round_trip_and_unreadable_file() {
    let n = Notes::new("history");
    let file = n.0.join("h.json");
    let data = json!({ "nodes": { "a": { "pct": 0.5, "metric": { "value": 5, "parts": [{ "name": "x", "pct": 0.25 }, { "name": "none", "pct": null }] } },
                                  "step": { "leaf": true, "pct": 1.0 }, "empty": { "pct": null, "metric": null } } });
    let mut h = history::load(&file);
    let put = |h: &mut history::History, d: &str, data: &serde_json::Value| { let day = history::record(data, h, d); history::put(h, d, day) };
    assert!(put(&mut h, "2027-01-02", &data));
    assert!(!put(&mut h, "2027-01-02", &data), "same day, same values: nothing to write");
    assert!(put(&mut h, "2027-01-01", &data));
    history::save(&file, &h).unwrap();
    let back = history::load(&file);
    assert_eq!(back.keys().collect::<Vec<_>>(), ["2027-01-01", "2027-01-02"]);
    assert_eq!(back["2027-01-01"], json!({ "a": [0.5, 5.0, { "x": 0.25 }] }));
    std::fs::write(&file, "{ half").unwrap();
    assert!(history::load(&file).is_empty());
    assert_eq!(std::fs::read_to_string(n.0.join("h.json.broken")).unwrap(), "{ half");
}

#[test]
fn notes_as_they_were_at_a_commit() {
    let n = Notes::new("git");
    let git = |args: &[&str], date: &str| {
        let ok = Command::new("git").arg("-C").arg(&n.0)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]).args(args)
            .env("GIT_AUTHOR_DATE", date).env("GIT_COMMITTER_DATE", date).output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    };
    git(&["init", "-q"], "");
    for (date, done) in [("2027-01-02T12:00:00", 2), ("2027-01-04T12:00:00", 7)] {
        n.put("Goals (é).md", &format!("Books: {done}/10\n"));
        git(&["add", "."], date);
        git(&["commit", "-qm", "x"], date);
    }
    let cfg = n.cfg(json!([{ "id": "b", "title": "B", "metric": { "kind": "counter", "file": "Goals (é).md", "pattern": "(?P<value>\\d+)/(?P<target>\\d+)" } }]));
    let pct_on = |day: u32| {
        let rev = model::commit_before(&n.0, at(day))?;
        let v = model::Vault::at_commit(&n.0, &[], &rev).unwrap();
        assert_eq!(v.read("Missing.md"), None);
        assert_eq!(v.glob("*.md"), ["Goals (é).md"]);
        let d = model::build_in(&cfg, at(day), v);
        d["nodes"].as_object().unwrap().values().next().unwrap()["pct"].as_f64()
    };
    assert_eq!((pct_on(1), pct_on(3), pct_on(5)), (None, Some(0.2), Some(0.7)));
}
