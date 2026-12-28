//! Notes and configs that are unusual but real: Windows files, linked folders, odd values.

use atlas_core::model;
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Notes(PathBuf);

impl Notes {
    fn new(name: &str) -> Notes {
        let dir = std::env::temp_dir().join(format!("atlas-robust-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Notes(dir.canonicalize().unwrap())
    }
    fn put(&self, rel: &str, text: &str) -> &Notes {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }
    fn build(&self, mut cfg: Value) -> Value {
        cfg["vault"] = json!(self.0.to_str().unwrap());
        model::build(&cfg, now())
    }
    fn metric(&self, spec: Value) -> Value {
        let d = self.build(json!({ "node": [{ "id": "x", "title": "X", "metric": spec }] }));
        d["nodes"].as_object().unwrap().values().next().unwrap()["metric"].clone()
    }
    fn vault(&self, private: &[&str]) -> model::Vault {
        model::Vault::new(&self.0, &private.iter().map(|p| p.to_string()).collect::<Vec<_>>())
    }
}

impl Drop for Notes {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2027, 1, 10).unwrap().and_hms_opt(15, 0, 0).unwrap()
}

#[test]
fn windows_line_ends_and_bom() {
    let n = Notes::new("crlf");
    n.put("S.md", "\u{feff}# Goals\r\n\r\nblocks: 3\r\n");
    let m = n.metric(json!({ "kind": "counter", "file": "S.md", "section": "Goals", "pattern": r"^blocks: (?P<value>\d+)$", "target": 6 }));
    assert_eq!((m["value"].as_f64(), m["pct"].as_f64()), (Some(3.0), Some(0.5)));
}

#[test]
fn tasks_in_a_code_block_are_not_tasks() {
    let n = Notes::new("fence");
    n.put("S.md", "- [x] real\n```\n- [ ] example\n```\n- [ ] real too\n");
    assert_eq!(n.metric(json!({ "kind": "checklist", "file": "S.md" }))["pct"], json!(0.5));
}

#[test]
fn odd_values_do_not_panic() {
    let n = Notes::new("odd");
    n.put("D/2027-01-10.md", "- (09:00) Run\n");
    for cfg in [
        json!({ "daily": { "path": "D/{date}.md", "date_format": "%Y-%m-%d %H" } }),
        json!({ "daily": { "path": "D/{date}.md", "date_format": "%Q" } }),
        json!({ "today": { "days_ahead": 100_000_000u64 } }),
        json!({ "daily": { "path": "D/{date}.md", "lookback_days": 5_000_000_000u64 } }),
    ] {
        let mut cfg = cfg;
        cfg["node"] = json!([{ "title": "R", "metric": { "kind": "activity", "pattern": "Run", "days": 9_000_000_000u64 } }]);
        assert_eq!(n.build(cfg)["today"]["date"], "2027-01-10");
    }
}

#[test]
fn activity_window_longer_than_the_days_read() {
    let n = Notes::new("window");
    for back in (0..60).step_by(2) {
        let d = now().date() - chrono::Duration::days(back);
        n.put(&format!("D/{d}.md"), "- (09:00) Run\n");
    }
    let spec = json!([{ "title": "R", "metric": { "kind": "activity", "pattern": "Run", "days": 30 } }]);
    let d = n.build(json!({ "daily": { "path": "D/{date}.md", "lookback_days": 21 }, "node": spec }));
    let m = &d["nodes"].as_object().unwrap().values().next().unwrap()["metric"];
    assert_eq!((m["value"].as_f64(), m["target"].as_f64()), (Some(11.0), Some(22.0)));
}

#[test]
fn counters_match_whole_names_and_a_lost_parent_is_reported() {
    let n = Notes::new("counters");
    let d = n.build(json!({ "today": { "counters": ["math", "Study Blocks"] }, "node": [
        { "id": "r", "title": "Root" },
        { "id": "applied-math", "title": "Applied", "parent": "r" },
        { "id": "math", "title": "Math", "parent": "r" },
        { "id": "Study Blocks", "title": "Blocks", "parent": "r" },
        { "title": "Lost", "parent": "nowhere" },
    ] }));
    let titles: Vec<&str> = d["today"]["counters"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Math", "Blocks"]);
    assert!(d["problems"].as_array().unwrap().iter().any(|p| p.as_str().unwrap().contains("Lost")), "{}", d["problems"]);
}

#[test]
fn patterns_match_like_paths() {
    let n = Notes::new("glob");
    for f in ["A.md", "a/B.md", "a/b/C.md", "a/b/c/D.md", "a/x.txt", ".trash/E.md", "p/F.md", "p/open/G.md"] {
        n.put(f, "x");
    }
    let v = n.vault(&["p", "!p/open"]);
    assert_eq!(v.glob("*.md"), ["A.md"]);
    assert_eq!(v.glob("a/*.md"), ["a/B.md"]);
    assert_eq!(v.glob("a/*/*.md"), ["a/b/C.md"]);
    assert_eq!(v.glob("a/**/*.md"), ["a/B.md", "a/b/C.md", "a/b/c/D.md"]);
    assert_eq!(v.glob("a/B.md"), ["a/B.md"]);
    assert_eq!(v.glob("missing/*.md"), Vec::<String>::new());
    assert_eq!(v.glob("**/*.md"), ["A.md", "a/B.md", "a/b/C.md", "a/b/c/D.md", "p/open/G.md"]);
}

#[cfg(unix)]
#[test]
fn linked_folders_are_followed_but_never_in_circles_or_outside() {
    use std::os::unix::fs::symlink;
    let (n, out) = (Notes::new("links"), Notes::new("outside"));
    out.put("Secret.md", "x");
    n.put("a/A.md", "x").put("b/B.md", "x");
    symlink(".", n.0.join("loop1")).unwrap();
    symlink(".", n.0.join("a/loop2")).unwrap();
    symlink("../b", n.0.join("a/to-b")).unwrap();
    symlink("../a", n.0.join("b/to-a")).unwrap();
    symlink(&out.0, n.0.join("away")).unwrap();
    assert_eq!(n.vault(&[]).glob("**/*.md"), ["a/A.md", "a/to-b/B.md", "b/B.md", "b/to-a/A.md"]);
}

fn problems(d: &Value) -> String {
    d["problems"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_renamed_heading_file_or_table_is_reported() {
    let n = Notes::new("drift");
    n.put("S.md", "# Scores\n| date | n |\n|---|---|\n| 04/05/2027 | 5 |\n");
    let one = |metric: Value| problems(&n.build(json!({ "node": [{ "title": "X", "metric": metric }] })));
    for (metric, want) in [
        (json!({ "kind": "checklist", "file": "Gone.md" }), "Gone.md: no such note"),
        (json!({ "kind": "checklist", "file": "S.md", "section": "Points" }), "S.md: no heading that starts with \"Points\""),
        (json!({ "kind": "table", "file": "S.md", "table": 1 }), "S.md: 1 table(s), but the config asks for table 1"),
        (json!({ "kind": "table", "file": "S.md", "value_col": 5 }), "no column 5"),
        (json!({ "kind": "table", "file": "S.md", "value_col": 1 }), "dates like \"04/05/2027\" are not read"),
        (json!({ "kind": "counter", "file": "S.md", "pattern": r"left: (?P<value>\d+)" }), "nothing matches the pattern"),
        (json!({ "kind": "checklist", "glob": "Work/**/*.md" }), "no note matches"),
    ] {
        let got = one(metric.clone());
        assert!(got.contains(want), "wanted {want:?}, got {got:?}");
        let mut quiet = metric;
        quiet["optional"] = json!(true);
        assert!(want.starts_with("no column") || want.starts_with("dates") || one(quiet).is_empty(), "optional: {want}");
    }
    assert_eq!(one(json!({ "kind": "table", "file": "S.md", "section": "Scores", "date_col": 1, "value_col": 1 })), "");
    let d = n.build(json!({ "daily": { "path": "Log/{date}.md" }, "locale": { "date_order": "ymd" }, "privat": ["S.md"], "node": [{ "title": "X", "note": "N.md" }] }));
    for want in ["[daily]: no note found", "date_order must be", "unknown setting \"privat\"", "N.md: no such note"] {
        assert!(problems(&d).contains(want), "{want}: {}", problems(&d));
    }
}

#[test]
fn a_misspelt_private_folder_is_reported() {
    let n = Notes::new("private");
    n.put("Journal/a.md", "x").put("Work/b.md", "x");
    assert_eq!(problems(&n.build(json!({ "private": ["Journal/", "!Journal/a.md"] }))), "");
    let p = problems(&n.build(json!({ "private": ["Jornal"], "only": ["Wrok"] })));
    assert!(p.contains("\"Jornal\" is not in the notes folder") && p.contains("\"Wrok\" is not"), "{p}");
}

#[test]
fn only_reads_nothing_else() {
    let n = Notes::new("only");
    n.put("a/b/In.md", "x").put("a/Out.md", "x").put("New/Diary.md", "x").put("Plan.md", "x").put("a/b/secret/S.md", "x");
    let v = n.vault(&["a/b/secret"]).only(&["a/b".into(), "Plan.md".into()]);
    assert_eq!(v.glob("**/*.md"), ["Plan.md", "a/b/In.md"]);
    assert!(v.read("New/Diary.md").is_none() && v.read("a/Out.md").is_none() && v.read("a/b/secret/S.md").is_none());
    assert!(v.read("a/b/In.md").is_some());
}

#[test]
fn counts_follow_the_file_and_skip_given_up_tasks() {
    let n = Notes::new("counts");
    n.put("W/a.md", "- [x] a\n- [-] b\n- [ ] ~~c~~\n- [ ] d\n").put("W/Archive/z.md", "- [ ] old\n");
    let spec = json!({ "kind": "checklist", "glob": "W/**/*.md", "exclude": "(?i)archive/", "unit": "" });
    assert_eq!(n.metric(spec.clone())["text"], "1/2");
    n.put("W/a.md", "- [x] a\n- [-] b\n- [ ] ~~c~~\n- [x] d\n"); // same size, newer time
    assert_eq!(n.metric(spec)["text"], "2/2");
    let d = n.build(json!({ "node": [{ "title": "X", "children": { "kind": "checklist", "file": "W/a.md" } }] }));
    let x = d["nodes"].as_object().unwrap();
    assert_eq!((x["x"]["pct"].clone(), x["x/b"]["done"].clone()), (json!(1.0), Value::Null));
}

#[test]
fn a_tick_changes_one_byte_and_nothing_else() {
    use atlas_core::tick::set;
    let n = Notes::new("tick");
    let text = "\u{feff}---\r\na: 1\r\n---\r\n# Ş\r\n> 1. [ ] çöp\r\n```\r\n- [ ] code\r\n```\r\n- [-] no\r\n- [x] yes\r\nend";
    n.put("a.md", text).put("Secret/s.md", "- [ ] s\n");
    let v = || n.vault(&["Secret"]);
    let code = |r: Result<(), (u16, String)>| r.err().map_or(200, |e| e.0);
    let read = || std::fs::read_to_string(n.0.join("a.md")).unwrap();
    assert_eq!(code(set(&v(), "a.md", 4, "> 1. [ ] çöp", true)), 200);
    assert_eq!(read(), text.replace("[ ] çöp", "[x] çöp"));
    assert_eq!(code(set(&v(), "a.md", 4, "> 1. [ ] çöp", false)), 409, "the page showed an older line");
    assert_eq!(code(set(&v(), "a.md", 4, "> 1. [x] çöp", false)), 200);
    assert_eq!(read(), text);
    assert_eq!(code(set(&v(), "a.md", 6, "- [ ] code", true)), 400);
    assert_eq!(code(set(&v(), "a.md", 8, "- [-] no", true)), 409);
    assert_eq!(code(set(&v(), "a.md", 3, "# Ş", true)), 400);
    assert_eq!(code(set(&v(), "a.md", 99, "", true)), 409);
    assert_eq!(code(set(&v(), "Secret/s.md", 0, "- [ ] s", true)), 404);
    assert_eq!(code(set(&v(), "../a.md", 0, "", true)), 404);
    assert_eq!(read(), text);
}

#[test]
fn tasks_in_the_days_note_are_on_home() {
    let n = Notes::new("daytasks");
    n.put("D/2027-01-10.md", "# Day\n- [ ] Pay rent\n- [x] Call\n- [ ] \n- [-] Gym\n");
    let mut cfg = json!({ "daily": { "path": "D/{date}.md" } });
    let plan = n.build(cfg.clone())["today"]["plan"].clone();
    assert_eq!(plan.as_array().unwrap().iter().map(|p| (p["text"].as_str().unwrap(), p["done"] == true)).collect::<Vec<_>>(),
               [("Pay rent", false), ("Call", true), ("Gym", false)]);
    assert_eq!(plan[0].get("line"), None, "read-only unless the config says otherwise");
    cfg["server"] = json!({ "edit": true });
    let p = n.build(cfg.clone())["today"]["plan"][0].clone();
    assert_eq!((p["line"].clone(), p["seen"].clone()), (json!(1), json!("- [ ] Pay rent")));
    cfg["daily"]["tasks"] = json!(false);
    assert_eq!(n.build(cfg)["today"]["plan"], json!([]));
}

#[test]
fn several_goals_stand_side_by_side() {
    let n = Notes::new("roots");
    n.put("a.md", "- [x] a\n- [ ] b\n");
    let m = json!({ "kind": "checklist", "file": "a.md" });
    let d = n.build(json!({ "title": "Mine", "node": [
        { "title": "Work", "metric": m }, { "title": "Home" }, { "title": "Garden", "parent": "Home", "metric": m }] }));
    assert_eq!(d["root"], "all");
    let all = &d["nodes"]["all"];
    assert_eq!((all["title"].clone(), all["children"].clone(), all["pct"].clone()), (json!("Mine"), json!(["all/work", "all/home"]), Value::Null));
    assert_eq!(d["nodes"]["all/home"]["pct"], json!(0.5));
    assert_eq!(problems(&d), "");
}

/// 2/2 and 0/4 are 50%, and losing the second note must not make that 100%.
#[test]
fn a_lost_note_does_not_raise_the_goal_unseen() {
    use atlas_core::history::{History, put, record};
    let n = Notes::new("lost");
    n.put("Good.md", "- [x] a\n- [x] b\n").put("Bad.md", "- [ ] a\n- [ ] b\n- [ ] c\n- [ ] d\n");
    let node = |id: &str, file: &str| json!({ "id": id, "parent": "g", "title": id, "metric": { "kind": "checklist", "file": file } });
    let cfg = json!({ "node": [{ "id": "g", "title": "Goal" }, node("good", "Good.md"), node("bad", "Bad.md")] });
    let mut h = History::new();
    let mut day = |date: &str, d: &Value| { let r = record(d, &h, date); put(&mut h, date, r); h[date].clone() };
    let d = n.build(cfg.clone());
    assert_eq!((d["nodes"]["g"]["pct"].as_f64(), &d["nodes"]["g"]["measured"]), (Some(0.5), &Value::Null));
    assert_eq!(day("2027-01-09", &d)["g"][0], 0.5);
    assert_eq!(day("2027-01-10", &d)["g"][0], 0.5);

    std::fs::rename(n.0.join("Bad.md"), n.0.join("Moved.md")).unwrap();
    let d = n.build(cfg.clone());
    assert_eq!(d["nodes"]["g"]["measured"], json!([1, 2]), "the percent says what it leaves out");
    assert_eq!(d["nodes"]["g/bad"]["lost"], true);
    assert!(d["problems"][0].as_str().unwrap().contains("Bad.md"), "{}", d["problems"]);
    let same = day("2027-01-10", &d);
    assert_eq!((&same["g"][0], &same["g/bad"][0], &same["g/good"][0]), (&json!(0.5), &json!(0.0), &json!(1.0)), "today keeps what it had");
    let next = day("2027-01-11", &d);
    assert_eq!((next.get("g"), next.get("g/bad"), &next["g/good"][0]), (None, None, &json!(1.0)), "later days are a gap");

    // Found again: recording goes on. And a node that never had a number holds nothing up.
    std::fs::rename(n.0.join("Moved.md"), n.0.join("Bad.md")).unwrap();
    assert_eq!(day("2027-01-12", &n.build(cfg.clone()))["g"][0], 0.5);
    let mut more = cfg.clone();
    more["node"].as_array_mut().unwrap().push(node("never", "Never.md"));
    assert_eq!(day("2027-01-13", &n.build(more))["g"][0], 0.5);
}

/// The lines each step of `todo` (a checklist) gets from today's daily note `log`.
fn lines_of(name: &str, todo: &str, log: &str) -> Vec<(String, Vec<String>)> {
    let n = Notes::new(name);
    n.put("T.md", todo).put("D/2027-01-10.md", log);
    let d = n.build(json!({ "daily": { "path": "D/{date}.md" },
        "node": [{ "id": "g", "title": "G", "children": { "kind": "checklist", "file": "T.md" } }] }));
    d["nodes"].as_object().unwrap().values().filter(|n| n["leaf"] == true)
        .map(|n| (n["title"].as_str().unwrap().to_string(),
                  n["happened"].as_array().unwrap().iter().map(|h| h["text"].as_str().unwrap().to_string()).collect()))
        .collect()
}

#[test]
fn log_lines_go_to_the_step_they_are_about() {
    let got = lines_of("keys",
        "- [ ] Read the paper\n- [ ] Read the contract\n- [ ] Art\n- [ ] Final report: first draft\n- [ ] Final report: layout\n- [ ] 3.2 Limits\n- [ ] The Hobbit\n- [ ] Submit report\n",
        "- (09:00) Read the contract\n- (10:00) Started running again\n- (11:00) 13.2 and 3.25 done\n- (12:00) finished The hobbit, ch. 3\n- (13:00) final report, layout\n- (14:00) submit reports\n- (15:00) art class; limits (3.2)\n");
    let want: [(&str, &[&str]); 8] = [
        ("Read the paper", &[]), ("Read the contract", &["Read the contract"]), ("Art", &["art class; limits (3.2)"]),
        ("Final report: first draft", &[]), ("Final report: layout", &["final report, layout"]),
        ("3.2 Limits", &["art class; limits (3.2)"]), ("The Hobbit", &["finished The hobbit, ch. 3"]), ("Submit report", &["submit reports"]),
    ];
    assert_eq!(got, want.map(|(t, l)| (t.to_string(), l.iter().map(|s| s.to_string()).collect::<Vec<_>>())));
}

#[test]
fn ordinary_daily_notes_fill_the_log() {
    let n = Notes::new("plainlog");
    n.put("D/2027-01-10.md", "---\ntags:\n  - daily\n---\n# Sunday\nSome prose.\n- went to the gym\n- 09:30 started running\n* **10:15** - tea\n- 11:00-12:30 lecture\n- (13:05) lunch\n- [ ] a task\n- [[Another note]]\n- [[Running]] 5 km\n```\n- code\n```\n");
    let cfg = json!({ "daily": { "path": "D/{date}.md" } });
    let log = |d: &Value| d["today"]["log"].as_array().unwrap().iter()
        .map(|l| format!("{}|{}", l["time"].as_str().unwrap(), l["text"].as_str().unwrap())).collect::<Vec<_>>();
    let d = n.build(cfg.clone());
    assert_eq!(log(&d), ["|went to the gym", "09:30|started running", "10:15|tea", "11:00|lecture", "13:05|lunch", "|Running 5 km"]);
    assert_eq!(d["problems"], json!([]));
    // Notes without a single list item: said once, and quiet when that is on purpose.
    n.put("D/2027-01-10.md", "Only prose today.\n");
    let d = n.build(cfg);
    assert!(d["problems"][0].as_str().unwrap().contains("the log stays empty"), "{}", d["problems"]);
    assert_eq!(n.build(json!({ "daily": { "path": "D/{date}.md", "optional": true } }))["problems"], json!([]));
}

#[test]
fn plan_and_milestones_skip_code_blocks_and_words_like_months() {
    let n = Notes::new("codeplan");
    let table = |x: &str| format!("| Date | What |\n|---|---|\n| {x} | item |\n");
    n.put("P.md", &format!("```\n{}```\n\n{}\n~~~\n{}~~~\n", table("5 Jan"), table("7th Jan"), table("Jan 6")));
    n.put("Q.md", &format!("{}\n{}", table("Jan 6"), table("3 separate days")));
    let d = n.build(json!({ "plan": [{ "file": "P.md" }], "road": { "source": [{ "file": "P.md" }, { "file": "Q.md" }] } }));
    let days: Vec<&str> = d["days"].as_array().unwrap().iter().filter(|x| x["plan"][0].is_object()).map(|x| x["date"].as_str().unwrap()).collect();
    assert_eq!(days, ["2027-01-07"]);
    assert_eq!(d["road"].as_array().unwrap().iter().map(|r| r["date"].as_str().unwrap()).collect::<Vec<_>>(), ["2027-01-06", "2027-01-07"]);
}

#[test]
fn misspelt_settings_inside_nodes_are_reported() {
    let n = Notes::new("typos");
    n.put("A.md", "- [x] a\n");
    let d = n.build(json!({
        "node": [
            { "title": "A", "metric": { "kind": "checklist", "note": "A.md" } },
            { "title": "B", "childern": {}, "metric": { "kind": "checklist", "file": "A.md" }, "children": { "kind": "checklist", "file": "A.md", "titel_max": 3 } },
        ],
        "plan": [{ "file": "A.md", "optional": true, "secton": "x" }],
        "today": { "check": [] },
    }));
    let p = problems(&d);
    for want in ["\"note\" in node \"A\" metric", "checklist has no `file`", "\"childern\" in node \"B\"",
                 "\"titel_max\" in node \"B\" children", "\"secton\" in [[plan]]", "\"check\" in [today]"] {
        assert!(p.contains(want), "{want} not in {p}");
    }
    assert!(!p.contains("\"file\""), "{p}");
}

#[test]
fn search_reads_the_text_but_not_private_folders() {
    let n = Notes::new("search");
    n.put("Uni/Hours.md", "# x\n- the İstanbul exam is ON monday\n- exam\n- monday\n").put("Diary/a.md", "istanbul exam").put("Istanbul.md", "a city\n");
    let find = |q: &str| model::search_notes(&n.vault(&["Diary"]), q);
    let hits = find("istanbul");
    assert_eq!(hits.iter().map(|h| h["path"].as_str().unwrap()).collect::<Vec<_>>(), ["Istanbul.md", "Uni/Hours.md"]);
    let hits = find("monday ISTANBUL");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["lines"].as_array().unwrap().len(), 1, "{hits:?}");
    assert!(find("exam nothing").is_empty() && find(" a ").is_empty());
}
