use atlas_core::{config, server, snapshot};
use serde_json::Value;
use std::path::PathBuf;

const HELP: &str = "atlas: a read-only progress map for a folder of markdown notes

usage: atlas [serve|check|dump] [--config PATH]

  serve   start the local server (default)
  check   print what Atlas reads from your notes, and any config problems
  dump    print the full JSON snapshot

config: $XDG_CONFIG_HOME/atlas/atlas.toml (see example/atlas.toml)";

fn main() {
    let mut args = std::env::args().skip(1);
    let mut cmd = String::from("serve");
    let mut cfg_path = config::default_path();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" | "-c" => cfg_path = PathBuf::from(args.next().unwrap_or_default()),
            "-h" | "--help" | "help" => return println!("{HELP}"),
            "-V" | "--version" => return println!("atlas {}", env!("CARGO_PKG_VERSION")),
            other => cmd = other.to_string(),
        }
    }
    let cfg = match config::load(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("atlas: {e}\n\n{HELP}");
            std::process::exit(2);
        }
    };
    let now = atlas_core::now();
    match cmd.as_str() {
        "serve" => match server::serve(&cfg_path, cfg, true) {
            Ok(_) => {}
            Err(e) => {
                eprintln!("atlas: {e}");
                std::process::exit(1);
            }
        },
        "dump" => println!("{}", serde_json::to_string_pretty(&snapshot(&cfg, now)).unwrap()),
        "check" => check(&snapshot(&cfg, now)),
        _ => {
            eprintln!("{HELP}");
            std::process::exit(2);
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
    for p in d["problems"].as_array().into_iter().flatten() {
        println!("problem: {}", p.as_str().unwrap_or(""));
    }
}
