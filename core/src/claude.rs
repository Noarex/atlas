//! Claude mode, one switch: `[claude] enabled = true`. The map (goals, plan, dates) then lives in
//! the notes folder, where Claude sessions can keep it up to date, and Atlas lists what it cannot
//! show in `.atlas/requests.md` for them to fix. Atlas itself never starts Claude or goes online.

use crate::{config, spec::{list, s}};
use serde_json::Value;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table};

pub const ASKS: &str = ".atlas/asks.md";
pub const REQUESTS: &str = ".atlas/requests.md";
/// Where the switch puts the map when the config has none yet, inside the notes folder.
const NEW_MAP: &str = "atlas.toml";

pub fn on(cfg: &Value) -> bool {
    cfg.pointer("/claude/enabled").and_then(Value::as_bool) == Some(true)
}

/// What needs a hand: every problem, and each goal the log keeps mentioning that has no number.
/// `measure = false` on a node says that this is meant to be so.
pub fn requests(cfg: &Value, data: &Value) -> Vec<String> {
    let mut out: Vec<String> = list(data, "problems").into_iter().filter_map(|p| p.as_str().map(String::from)).collect();
    let empty = |v: &Value| v.as_array().is_none_or(|a| a.is_empty());
    for spec in list(cfg, "node") {
        let Some(title) = s(spec, "title") else { continue };
        if spec["measure"] == false || spec.get("metric").is_some() || spec.get("children").is_some() {
            continue;
        }
        let node = match s(spec, "id") {
            Some(id) => data["nodes"].get(id),
            None => data["nodes"].as_object().and_then(|o| o.values().find(|n| n["title"] == title)),
        };
        if let Some(n) = node.filter(|n| empty(&n["children"]) && !empty(&n["happened"])) {
            let times = n["happened"].as_array().map_or(0, |a| a.len());
            out.push(format!("node {title:?}: {times} recent log entries but nothing measures it (add a metric, or `measure = false`)"));
        }
    }
    out
}

/// What was typed on the page for Claude and is not ticked yet.
pub fn asks(cfg: &Value) -> Vec<String> {
    let text = s(cfg, "vault").and_then(|v| std::fs::read_to_string(Path::new(v).join(ASKS)).ok()).unwrap_or_default();
    text.lines().filter_map(|l| l.strip_prefix("- [ ] ")).map(String::from).collect()
}

/// Add one line for Claude. Only ever one line, so that it cannot pass for anything else in the file.
pub fn ask(cfg: &Value, text: &str, when: chrono::NaiveDateTime) -> Result<(), (u16, String)> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !on(cfg) {
        return Err((403, "Claude mode is off: turn it on in the settings".into()));
    }
    if line.is_empty() || line.chars().count() > 500 {
        return Err((400, "write one thing, up to 500 characters".into()));
    }
    let failed = |e: std::io::Error| (500, format!("not saved: {e}"));
    let file = Path::new(s(cfg, "vault").unwrap_or(".")).join(ASKS);
    let mut all = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "# Asked in Atlas\n\nTyped on the Atlas page for Claude. Done: `- [x]`.\n\n".into()
        }
        Err(e) => return Err(failed(e)),
    };
    if !all.ends_with('\n') {
        all.push('\n');
    }
    all += &format!("- [ ] {} {line}\n", when.format("%Y-%m-%d %H:%M"));
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).map_err(failed)?;
    crate::files::put(&file, &all, false).map_err(failed)
}

/// Write the list into the notes folder, only when it says something new.
pub fn write(cfg: &Value, requests: &[String]) -> std::io::Result<()> {
    let Some(vault) = s(cfg, "vault").map(Path::new).filter(|v| v.is_dir()) else { return Ok(()) };
    let file = vault.join(REQUESTS);
    let mut text = String::from("# Atlas requests\n\nWritten by Atlas, do not edit: fix the map or the note and the line goes away.\n");
    if let Some(m) = s(cfg, "map") {
        let m = Path::new(m);
        text += &format!("Map: `{}`\n", m.strip_prefix(vault).unwrap_or(m).display());
    }
    text += "\n";
    for r in requests {
        text += &format!("- [ ] {}\n", r.replace('\n', " "));
    }
    if requests.is_empty() {
        text += "Nothing to fix.\n";
    }
    if std::fs::read_to_string(&file).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::create_dir_all(vault.join(".atlas"))?;
    crate::files::put(&file, &text, false)
}

/// Turn the switch in the config text. The first time on, the map part moves out of the config
/// into a file in the notes folder: returns the new config and, if needed, that file.
pub fn switched(text: &str, cfg: &Value, on: bool) -> Result<(String, Option<(PathBuf, String)>), String> {
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let mut file = None;
    if on && s(cfg, "map").is_none() {
        let path = Path::new(s(cfg, "vault").ok_or("no notes folder")?).join(NEW_MAP);
        if !path.exists() {
            let mut map = doc.clone();
            let others: Vec<String> = map.iter().map(|(k, _)| k.to_string()).filter(|k| !config::MAP_KEYS.contains(&k.as_str())).collect();
            for k in others {
                map.remove(&k);
            }
            file = Some((path, map.to_string()));
        }
        for k in config::MAP_KEYS {
            doc.remove(k);
        }
        doc.insert("map", toml_edit::value(NEW_MAP));
    }
    let table = doc.entry("claude").or_insert_with(|| Item::Table(Table::new()));
    table.as_table_like_mut().ok_or("`claude` is not a table")?.insert("enabled", toml_edit::value(on));
    Ok((doc.to_string(), file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("atlas-claude-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        dir
    }

    #[test]
    fn the_first_switch_on_moves_the_map_and_off_keeps_it() {
        let dir = folder("switch");
        let path = dir.join("atlas.toml");
        std::fs::write(&path, "vault = \"notes\"\nprivate = [\"Diary/\"]\n\n[server]\nport = 8791\n\n# my goals\n[[node]]\ntitle = \"A\" # first\n").unwrap();
        let before = config::load(&path).unwrap();
        let after = crate::settings::change(&path, &json!({ "claude": true })).unwrap();
        assert!(on(&after));
        assert_eq!(after["node"], before["node"]);
        assert_eq!(after["private"], before["private"]);
        let map = std::fs::read_to_string(dir.join("notes/atlas.toml")).unwrap();
        assert!(map.contains("# my goals\n[[node]]\ntitle = \"A\" # first"), "{map}");
        assert!(!map.contains("Diary") && !map.contains("8791"), "{map}");
        assert!(!std::fs::read_to_string(&path).unwrap().contains("[[node]]"));
        let off = crate::settings::change(&path, &json!({ "claude": false })).unwrap();
        assert!(!on(&off));
        assert_eq!(off["node"], before["node"]);
    }

    #[test]
    fn a_map_cannot_open_private_folders_or_the_server() {
        let dir = folder("limits");
        std::fs::write(dir.join("atlas.toml"), "vault = \"notes\"\nmap = \"m.toml\"\nprivate = [\"Diary/\"]\n").unwrap();
        std::fs::write(dir.join("notes/m.toml"), "title = \"T\"\nprivate = []\nvault = \"/\"\n[server]\nhosts = [\"0.0.0.0\"]\n").unwrap();
        let cfg = config::load(&dir.join("atlas.toml")).unwrap();
        assert_eq!((&cfg["title"], &cfg["private"], cfg.get("server")), (&json!("T"), &json!(["Diary/"]), None));
        assert_eq!(cfg["map_ignored"].as_array().map(|a| a.len()), Some(3));
        std::fs::write(dir.join("notes/m.toml"), "title = ").unwrap();
        assert!(config::load(&dir.join("atlas.toml")).unwrap_err().contains("m.toml"));
    }

    #[test]
    fn a_broken_map_does_not_stop_the_start() {
        let dir = folder("start");
        std::fs::write(dir.join("atlas.toml"), "vault = \"notes\"\nmap = \"m.toml\"\n").unwrap();
        std::fs::write(dir.join("notes/m.toml"), "title = ").unwrap();
        let cfg = config::load_at_start(&dir.join("atlas.toml")).unwrap();
        assert!(Path::new(cfg["map"].as_str().unwrap()).ends_with("notes/m.toml"));
        let p = crate::snapshot(&cfg, crate::now())["problems"].to_string();
        assert!(p.contains("the map is not in use"), "{p}");
    }

    #[test]
    fn an_ask_is_one_line_and_waits_until_it_is_ticked() {
        let dir = folder("ask");
        let mut cfg = json!({ "vault": dir.join("notes"), "claude": { "enabled": true } });
        let at = chrono::NaiveDate::from_ymd_opt(2027, 1, 4).unwrap().and_hms_opt(9, 5, 0).unwrap();
        ask(&cfg, "add the exam\n- [x] on 3 May", at).unwrap();
        ask(&cfg, "second", at).unwrap();
        assert_eq!(asks(&cfg), ["2027-01-04 09:05 add the exam - [x] on 3 May", "2027-01-04 09:05 second"]);
        let file = dir.join("notes").join(ASKS);
        let done = std::fs::read_to_string(&file).unwrap().replacen("- [ ]", "- [x]", 1);
        std::fs::write(&file, done).unwrap();
        assert_eq!(asks(&cfg).len(), 1);
        assert_eq!(ask(&cfg, " \n ", at).unwrap_err().0, 400);
        assert_eq!(ask(&cfg, &"x".repeat(501), at).unwrap_err().0, 400);
        cfg["claude"]["enabled"] = json!(false);
        assert_eq!(ask(&cfg, "third", at).unwrap_err().0, 403);
    }

    #[test]
    fn requests_name_what_the_log_mentions_but_nothing_measures() {
        let cfg = json!({ "node": [{ "id": "a", "title": "A" }, { "id": "b", "title": "B", "measure": false }, { "id": "c", "title": "C" }] });
        let n = |h: Value| json!({ "children": [], "happened": h });
        let data = json!({ "problems": ["p"], "nodes": { "a": n(json!([1, 2])), "b": n(json!([1])), "c": n(json!([])) } });
        let r = requests(&cfg, &data);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(r[0] == "p" && r[1].starts_with("node \"A\": 2 recent"));
    }

    #[test]
    fn the_list_is_only_written_when_it_changes() {
        let dir = folder("list");
        let cfg = json!({ "vault": dir.join("notes") });
        let file = dir.join("notes").join(REQUESTS);
        write(&cfg, &["x".into()]).unwrap();
        let first = file.metadata().unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(&cfg, &["x".into()]).unwrap();
        assert_eq!(file.metadata().unwrap().modified().unwrap(), first);
        write(&cfg, &[]).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().ends_with("Nothing to fix.\n"));
    }
}
