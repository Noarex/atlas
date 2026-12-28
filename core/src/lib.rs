//! Atlas: a live progress map built from a folder of markdown notes.

pub mod claude;
pub mod cli;
pub mod config;
pub mod dates;
pub mod files;
pub mod history;
pub mod init;
pub mod md;
pub mod model;
pub mod server;
pub mod settings;
pub mod spec;
pub mod theme;
pub mod tick;

use serde_json::Value;

/// Build the full picture for `now`, including the theme.
pub fn snapshot(cfg: &Value, now: chrono::NaiveDateTime) -> Value {
    let mut data = model::build(cfg, now);
    data["theme"] = theme::load(cfg);
    data["pinned"] = Value::Bool(std::env::var_os("ATLAS_NOW").is_some());
    if claude::on(cfg) {
        data["claude"] = serde_json::json!({ "map": cfg["map"], "requests": claude::requests(cfg, &data), "asks": claude::asks(cfg) });
    }
    data["version"] = Value::String(env!("CARGO_PKG_VERSION").into());
    data
}

/// Current local time. `ATLAS_NOW=2027-01-04T10:00` pins it (demos, tests).
pub fn now() -> chrono::NaiveDateTime {
    std::env::var("ATLAS_NOW")
        .ok()
        .and_then(|v| chrono::NaiveDateTime::parse_from_str(&v, "%Y-%m-%dT%H:%M").ok())
        .unwrap_or_else(|| chrono::Local::now().naive_local())
}
