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

pub fn load(path: &Path) -> Result<Value, String> {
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
