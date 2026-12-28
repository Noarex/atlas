//! The command line: `atlas [serve|check|dump|init]`. The desktop app runs the
//! same commands when it is started with one of them.
use crate::{config, init, server, snapshot};
use serde_json::Value;
use std::path::PathBuf;

pub const COMMANDS: &[&str] = &["serve", "check", "dump", "init", "backfill", "help", "-h", "--help", "-V", "--version"];

const HELP: &str = "atlas: a live progress map for a folder of markdown notes

usage: atlas [serve|check|dump|init|backfill] [--config PATH]

  serve          start the local server (default)
  check          print what Atlas reads from your notes, and any config problems (then exit 1)
  dump           print the full JSON snapshot
  init [FOLDER]  write a starter config for a notes folder (default: your last
                 opened Obsidian vault); --force overwrites an existing config
  backfill [DAYS] fill the progress history for past days from the notes' git
                 history (all days since the first commit by default); --force
                 rebuilds days that already have a record

config: $ATLAS_CONFIG, else ~/.config/atlas/atlas.toml (%APPDATA%\\atlas\\atlas.toml on Windows)
reference: docs/config.md";

pub fn run(args: Vec<String>) -> i32 {
    let mut args = args.into_iter();
    let (mut cmd, mut cfg_path, mut rest, mut force) = (String::from("serve"), config::default_path(), vec![], false);
    let mut cmd_set = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" | "-c" => cfg_path = PathBuf::from(args.next().unwrap_or_default()),
            "--force" | "-f" => force = true,
            "-h" | "--help" | "help" => {
                println!("{HELP}");
                return 0;
            }
            "-V" | "--version" => {
                println!("atlas {}", env!("CARGO_PKG_VERSION"));
                return 0;
            }
            other if !cmd_set => {
                cmd = other.to_string();
                cmd_set = true;
            }
            other => rest.push(other.to_string()),
        }
    }
    if cmd == "init" {
        let folder = match rest.first() {
            Some(f) => PathBuf::from(f),
            None => match init::obsidian_vaults().into_iter().next() {
                Some(v) => v.path,
                None => std::env::current_dir().unwrap_or_default(),
            },
        };
        return match init::write(&folder, &cfg_path, force) {
            Ok(p) => {
                println!("wrote {} for {}\nnext: atlas check, then atlas serve", p.display(), folder.display());
                0
            }
            Err(e) => {
                eprintln!("atlas: {e}");
                1
            }
        };
    }
    let loaded = if cmd == "serve" { config::load_at_start(&cfg_path) } else { config::load(&cfg_path) };
    let cfg = match loaded {
        Ok(c) => c,
        Err(e) => {
            let hint = if cfg_path.exists() { String::new() } else { "\n\nno config yet: run `atlas init /path/to/notes`".into() };
            eprintln!("atlas: {e}{hint}\n\n{HELP}");
            return 2;
        }
    };
    let now = crate::now();
    match cmd.as_str() {
        "serve" => match server::serve(&cfg_path, cfg, true) {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("atlas: {e}");
                1
            }
        },
        "dump" => {
            println!("{}", serde_json::to_string_pretty(&snapshot(&cfg, now)).unwrap());
            0
        }
        "backfill" => {
            let days = rest.first().and_then(|d| d.parse().ok());
            match crate::history::backfill(&cfg, &cfg_path, days, force) {
                Ok((filled, skipped)) => {
                    println!("history: {filled} days filled, {skipped} already recorded -> {}",
                             crate::history::path(&cfg_path).display());
                    0
                }
                Err(e) => {
                    eprintln!("atlas: {e}");
                    1
                }
            }
        }
        "check" => {
            let mut d = snapshot(&cfg, now);
            if let Some(p) = d["problems"].as_array_mut() {
                p.extend(server::exposure(&cfg).into_iter().map(Value::from));
            }
            check(&d);
            i32::from(d["problems"].as_array().is_some_and(|p| !p.is_empty()))
        }
        _ => {
            eprintln!("{HELP}");
            2
        }
    }
}

fn check(d: &Value) {
    let t = &d["today"];
    let len = |v: &Value| v.as_array().map_or(0, |a| a.len());
    println!("today {}: {} plan items, {} log entries", t["label"].as_str().unwrap_or("?"), len(&t["plan"]), len(&t["log"]));
    for c in t["checks"].as_array().into_iter().flatten() {
        let state = if c["done"].as_bool() == Some(true) { format!("done {}", c["time"].as_str().unwrap_or("")) } else { "not yet".into() };
        println!("  check {:<14} {state}", c["name"].as_str().unwrap_or("?"));
    }
    fn walk(d: &Value, id: &str, depth: usize) {
        let n = &d["nodes"][id];
        if n["leaf"].as_bool() == Some(true) {
            return;
        }
        let pct = n["pct"].as_f64().map(|p| format!("{:>3.0}%", p * 100.0)).unwrap_or_else(|| "   -".into());
        let m = &n["metric"];
        let mt = m.get("error").or(m.get("text")).and_then(Value::as_str).unwrap_or(if m.is_null() { "no data" } else { "" });
        let len = |v: &Value| v.as_array().map_or(0, |a| a.len());
        println!("{}{pct}  {}  [{mt}]  children={} happened={} next={}", "  ".repeat(depth),
                 n["title"].as_str().unwrap_or("?"), len(&n["children"]), len(&n["happened"]), len(&n["next"]));
        for c in n["children"].as_array().into_iter().flatten() {
            walk(d, c.as_str().unwrap_or(""), depth + 1);
        }
    }
    if let Some(root) = d["root"].as_str() {
        walk(d, root, 0);
    }
    println!("nodes: {}, road: {} milestones, theme: {}", d["nodes"].as_object().map_or(0, |o| o.len()),
             len(&d["road"]), d["theme"]["name"].as_str().unwrap_or("?"));
    if let Some(r) = d["claude"]["requests"].as_array() {
        println!("claude: on, {} request(s)", r.len());
        r.iter().for_each(|r| println!("  request: {}", r.as_str().unwrap_or("")));
    }
    for p in d["problems"].as_array().into_iter().flatten() {
        println!("problem: {}", p.as_str().unwrap_or(""));
    }
}
