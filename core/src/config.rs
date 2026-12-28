//! Load the TOML config. Paths may start with `~`; relative paths are
//! resolved against the folder of the config file.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// `$ATLAS_CONFIG`, else `%APPDATA%\atlas\atlas.toml` on Windows and
/// `$XDG_CONFIG_HOME/atlas/atlas.toml` (default `~/.config`) everywhere else.
pub fn default_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ATLAS_CONFIG").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData").join("Roaming"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".config"))
    };
    base.join("atlas").join("atlas.toml")
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn expand(p: &str, base: &Path) -> String {
    let path = if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        home().join(rest)
    } else if p == "~" {
        home()
    } else {
        base.join(p)
    };
    path.to_string_lossy().into_owned()
}

/// What a map file in the notes folder may set. The rest (which folders are private, who may
/// connect, the password) stays with this computer: notes are often synced and shared.
pub const MAP_KEYS: &[&str] = &["title", "locale", "daily", "plan", "today", "road", "node"];

pub fn load(path: &Path) -> Result<Value, String> {
    let mut cfg = local(path)?;
    add_map(&mut cfg)?;
    Ok(cfg)
}

/// For the start of the server: with a broken map there is no last good one to keep, and a page
/// that names the mistake is better than none.
pub fn load_at_start(path: &Path) -> Result<Value, String> {
    let mut cfg = local(path)?;
    if let Err(e) = add_map(&mut cfg) {
        cfg["map_error"] = Value::String(e);
    }
    Ok(cfg)
}

fn local(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let toml: toml::Value = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut cfg = serde_json::to_value(toml).map_err(|e| e.to_string())?;
    let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let vault = cfg.get("vault").and_then(Value::as_str).ok_or("config needs `vault = \"path/to/notes\"`")?;
    cfg["vault"] = Value::String(expand(vault, &base));
    if let Some(f) = cfg.pointer("/theme/follow").and_then(Value::as_str).map(String::from) {
        cfg["theme"]["follow"] = Value::String(expand(&f, &base));
    }
    Ok(cfg)
}

fn add_map(cfg: &mut Value) -> Result<(), String> {
    if let Some(m) = cfg.get("map").and_then(Value::as_str).map(String::from) {
        let file = PathBuf::from(expand(&m, Path::new(cfg["vault"].as_str().unwrap_or("."))));
        cfg["map"] = Value::String(file.to_string_lossy().into_owned());
        let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read the map {}: {e}", file.display()))?;
        let map: serde_json::Map<String, Value> = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        let (known, other): (Vec<_>, Vec<_>) = map.into_iter().partition(|(k, _)| MAP_KEYS.contains(&k.as_str()));
        known.into_iter().for_each(|(k, v)| cfg[k] = v);
        if !other.is_empty() {
            cfg["map_ignored"] = other.into_iter().map(|(k, _)| Value::String(k)).collect();
        }
    }
    Ok(())
}

/// A short stable id of a config file (FNV-1a of its full path). `/api/ping`
/// reports it so the desktop app can tell its own server from another one.
pub fn config_id(path: &Path) -> String {
    let full = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut h: u64 = 0xcbf29ce484222325;
    for b in full.to_string_lossy().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}
