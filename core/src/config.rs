//! Load the TOML config. Paths may start with `~`; relative paths are
//! resolved against the folder of the config file.

use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    base.join("atlas").join("atlas.toml")
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn expand(p: &str, base: &Path) -> String {
    let path = if let Some(rest) = p.strip_prefix("~/") {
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
