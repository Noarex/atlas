//! Results are kept between builds. A build with kept results has to give what a first build
//! gives: after every kind of change to the notes, the config or the day, both are compared.

use atlas_core::model;
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct Notes(PathBuf);

impl Notes {
    fn new(name: &str) -> Notes {
        let dir = std::env::temp_dir().join(format!("atlas-kept-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Notes(dir.canonicalize().unwrap())
    }
    fn put(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn change(&self, rel: &str, from: &str, to: &str) {
        let old = std::fs::read_to_string(self.0.join(rel)).unwrap();
        assert!(old.contains(from), "{from:?} is not in {rel}");
        self.put(rel, &old.replace(from, to));
    }
}

impl Drop for Notes {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn day(d: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2027, 1, d).unwrap().and_hms_opt(15, 0, 0).unwrap()
}

/// The map built here, with everything the builds before it left, and by a thread that has
/// never built one. They have to be the same text.
fn same(cfg: &Value, now: NaiveDateTime, step: &str) -> Value {
    let warm = model::build(cfg, now);
    let (c, copy) = (cfg.clone(), step.to_string());
    let first = std::thread::spawn(move || model::build(&c, now)).join().unwrap();
    assert_eq!(warm.to_string(), first.to_string(), "after: {copy}");
    let again = model::build(cfg, now);
    assert_eq!(again.to_string(), first.to_string(), "a second time after: {copy}");
    warm
}

fn vault(name: &str) -> (Notes, Value) {
    let n = Notes::new(name);
    n.put("Course.md", "# Course\nAll about it.\n\n## Topics\n- [x] Chain rule\n- [ ] Polar area\n  - [ ] Cardioid\n\n## Scores\n| Exam | Points | Date |\n|---|---|---|\n| One | 12 | 2027-01-02 |\n| Two | 18 | 2027-01-08 |\n\n## Count\nblocks: 3\n");
    n.put("Plan.md", "## Week\n| Day | Plan |\n|---|---|\n| 10 Jan 2027 | ✓ Polar area · read |\n| 12 Jan 2027 | Chain rule · swim |\n\n## Finals\n| Date | What |\n|---|---|\n| 20 Jan 2027 | Calculus |\n");
    n.put("Topics/A.md", "# A\nFirst topic.\n- [x] one\n- [ ] two\n");
    n.put("Topics/B.md", "# B\nSecond topic.\n- [ ] three\n");
    n.put("Daily/2027-01-08.md", "- (09:00) Run 5 km\n- (10:00) Polar area, first page\n");
    n.put("Daily/2027-01-09.md", "- (09:30) Run 6 km\n- [ ] call the library\n");
    n.put("Daily/2027-01-10.md", "- (11:00) Chain rule again\n- [ ] Polar area exercises\n");
    let cfg = json!({
        "vault": n.0.to_str().unwrap(),
        "daily": { "path": "Daily/{date}.md", "lookback_days": 20 },
        "plan": [{ "file": "Plan.md", "section": "Week" }],
        "today": { "checks": [{ "name": "Run", "pattern": "(?i)run" }] },
        "road": { "source": [{ "file": "Plan.md", "section": "Finals", "date_col": 0, "label_col": 1 }] },
        "node": [
            { "id": "course", "title": "Course", "note": "Course.md",
              "metric": { "kind": "checklist", "file": "Course.md", "section": "Topics" },
              "children": { "kind": "checklist", "file": "Course.md", "section": "Topics" } },
            { "id": "scores", "title": "Scores", "metric": { "kind": "table", "file": "Course.md", "section": "Scores", "value_col": 1, "date_col": 2, "target": 30 } },
            { "id": "count", "title": "Count", "metric": { "kind": "counter", "file": "Course.md", "section": "Count", "pattern": r"^blocks: (?P<value>\d+)$", "target": 6 } },
            { "id": "run", "title": "Run", "keywords": ["run"], "metric": { "kind": "activity", "pattern": "Run", "days": 10 } },
            { "id": "km", "title": "Km", "metric": { "kind": "latest", "pattern": r"Run (?P<value>\d+) km", "target": 10 } },
            { "id": "exam", "title": "Exam", "metric": { "kind": "countdown", "file": "Plan.md", "section": "Finals", "pattern": r"(?P<date>\d+ Jan \d+) \| Calculus" } },
            { "id": "topics", "title": "Topics", "children": { "kind": "files", "glob": "Topics/*.md" } },
            { "id": "lost", "title": "Lost", "metric": { "kind": "checklist", "file": "Lost.md" } },
        ],
    });
    (n, cfg)
}

#[test]
fn a_changed_note_changes_the_map() {
    let (n, cfg) = vault("notes");
    let d = same(&cfg, day(10), "nothing");
    let value = |d: &Value, id: &str| d["nodes"][format!("all/{id}")]["metric"]["value"].as_f64();
    let km = |d: &Value| d["nodes"]["all/km"]["metric"]["text"].as_str().map(String::from);
    let problems = |d: &Value| d["problems"].to_string();
    assert_eq!((value(&d, "count"), km(&d).as_deref()), (Some(3.0), Some("6")));

    n.change("Course.md", "blocks: 3", "blocks: 5");
    // The same length: only the time of the change tells.
    assert_eq!(value(&same(&cfg, day(10), "a number of the same length"), "count"), Some(5.0));
    n.change("Course.md", "- [ ] Polar area", "- [x] Polar area");
    same(&cfg, day(10), "a tick");
    n.change("Course.md", "## Topics", "## Subjects");
    let gone = same(&cfg, day(10), "a heading renamed");
    assert_ne!(problems(&gone), problems(&d));
    n.change("Course.md", "## Subjects", "## Topics");
    assert_eq!(problems(&same(&cfg, day(10), "the heading is back")), problems(&d));

    n.change("Daily/2027-01-09.md", "6 km", "12 km");
    assert_eq!(km(&same(&cfg, day(10), "a log line")).as_deref(), Some("12"));
    n.put("Daily/2027-01-07.md", "- (08:00) Run 7 km, polar area on the way\n");
    same(&cfg, day(10), "an older day added");
    std::fs::rename(n.0.join("Daily/2027-01-09.md"), n.0.join("Daily/2027-01-06.md")).unwrap();
    assert_eq!(km(&same(&cfg, day(10), "a day under another name")).as_deref(), Some("5"));
    // Two days with the same words are still two days.
    std::fs::copy(n.0.join("Daily/2027-01-08.md"), n.0.join("Daily/2027-01-09.md")).unwrap();
    same(&cfg, day(10), "a copy of a day");

    n.change("Plan.md", "swim", "swim · Cardioid");
    same(&cfg, day(10), "a plan item");
    n.change("Plan.md", "20 Jan 2027", "9 Feb 2027");
    same(&cfg, day(10), "an exam moved");
    n.put("Topics/C.md", "# C\nThird topic.\n");
    same(&cfg, day(10), "a new file");
    std::fs::rename(n.0.join("Topics/A.md"), n.0.join("Topics/Z.md")).unwrap();
    same(&cfg, day(10), "a file renamed");
    std::fs::remove_file(n.0.join("Topics/B.md")).unwrap();
    same(&cfg, day(10), "a file deleted");
    std::fs::remove_file(n.0.join("Course.md")).unwrap();
    assert!(problems(&same(&cfg, day(10), "the course deleted")).contains("Course.md"));
    n.put("Lost.md", "- [x] found\n");
    assert!(!problems(&same(&cfg, day(10), "the lost note is there")).contains("Lost.md"));
}

#[test]
fn another_day_or_setting_changes_the_map() {
    let (_n, cfg) = vault("settings");
    let d = same(&cfg, day(10), "nothing");
    let left = |d: &Value| d["nodes"]["all/exam"]["metric"]["value"].as_f64();
    assert_eq!((left(&d), left(&same(&cfg, day(13), "three days"))), (Some(10.0), Some(7.0)));
    same(&cfg, day(9), "a day back");

    let with = |path: &str, v: Value| {
        let mut c = cfg.clone();
        let (at, key) = path.rsplit_once('/').unwrap();
        c.pointer_mut(at).unwrap()[key] = v;
        c
    };
    for (path, v) in [
        ("/server", json!({ "edit": true })), // plan items say where they are only if they can be ticked
        ("/plan/0/tick", json!(false)),
        ("/plan/0/split", json!(" - ")),
        ("/locale", json!({ "months": ["Gen", "Fev", "Mar", "Avr", "Mai", "Jun", "Jul", "Aou", "Sep", "Oct", "Nov", "Dec"] })),
        ("/daily/lookback_days", json!(1)),
        ("/daily/tasks", json!(false)),
        ("/daily/entry", json!(r"^- \((?P<time>\d\d:\d\d)\) Run (?P<text>.*)$")),
        ("/today/checks/0/pattern", json!("(?i)chain")),
        ("/node/0/title", json!("Another course")),
        ("/node/0/children/section", json!("Scores")),
        ("/node/1/metric/target", json!(60)),
        ("/node/2/metric/section", json!("Topics")),
        ("/node/3/keywords", json!(["polar area"])),
        ("/node/4/metric/pattern", json!(r"Run (?P<value>\d) km")),
        ("/node/7/metric/optional", json!(true)),
        ("/private", json!(["Course.md"])),
    ] {
        let mut c = with(path, v.clone());
        same(&c, day(10), &format!("{path} = {v}"));
        c["server"] = json!({ "edit": true });
        same(&c, day(10), &format!("{path} = {v}, with ticking"));
        assert_eq!(same(&cfg, day(10), "the old setting").to_string(), d.to_string());
    }
}

#[test]
fn ticking_is_seen_in_the_plan() {
    let (_n, mut cfg) = vault("tick");
    let lines = |d: &Value| d["today"]["plan"].as_array().unwrap().iter().filter(|p| p["line"].is_u64()).count();
    assert_eq!(lines(&same(&cfg, day(10), "off")), 0);
    cfg["server"] = json!({ "edit": true });
    assert!(lines(&same(&cfg, day(10), "on")) >= 2);
    cfg["server"] = json!({ "edit": false });
    assert_eq!(lines(&same(&cfg, day(10), "off again")), 0);
}

#[test]
fn patterns_with_look_around_and_bad_ones() {
    let (_n, mut cfg) = vault("patterns");
    for p in [r"Run (?P<value>\d+)(?= km)", r"(?<!x)Run (?P<value>\d+) km", r"Run (?P<value>\d+", r"^(?=(a|b|R)*)(R|Ru|u|n)*(?P<value>\d+)$"] {
        for i in [3, 4] {
            cfg["node"][i]["metric"]["pattern"] = json!(p);
        }
        cfg["today"]["checks"][0]["pattern"] = json!(p);
        let d = same(&cfg, day(10), p);
        if p.contains("(?=") && p.contains("km") {
            assert_eq!(d["nodes"]["all/km"]["metric"]["text"], "6");
        }
        if p.ends_with("+") {
            assert!(d["nodes"]["all/km"]["metric"]["error"].is_string());
        }
    }
}

#[test]
fn the_example_twice() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let cfg = atlas_core::config::load(&root.join("example/atlas.toml")).unwrap();
    same(&cfg, day(4), "the example");
}
