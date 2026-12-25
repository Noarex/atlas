//! Three built-in colour sets. Atlas can follow a file that holds the name of
//! the current desktop theme; there are no custom colours on purpose.

use crate::spec::s;
use serde_json::{Map, Value, json};

pub const KEYS: [&str; 16] = [
    "bg", "bg_alt", "surface", "overlay", "text", "subtext", "muted", "accent",
    "border", "red", "green", "yellow", "blue", "magenta", "cyan", "orange",
];

pub const THEMES: [(&str, [&str; 16]); 3] = [
    ("gruvbox", ["#282828", "#1d2021", "#3c3836", "#504945", "#ebdbb2", "#d5c4a1", "#928374", "#fabd2f",
                 "#d79921", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#fe8019"]),
    ("slate",   ["#323842", "#1e1e2e", "#45475a", "#585b70", "#cdd6f4", "#a6adc8", "#6c7086", "#74c7ec",
                 "#81a1c1", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#cba6f7", "#94e2d5", "#fab387"]),
    ("nord",    ["#2e3440", "#242933", "#3b4252", "#4c566a", "#eceff4", "#d8dee9", "#616e88", "#88c0d0",
                 "#81a1c1", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#8fbcbb", "#d08770"]),
];

pub fn colors(name: &str) -> Option<Value> {
    let (_, c) = THEMES.iter().find(|(n, _)| *n == name)?;
    let mut m = Map::new();
    for (k, v) in KEYS.iter().zip(c.iter()) {
        m.insert(k.to_string(), json!(v));
    }
    Some(Value::Object(m))
}

/// `[theme] name = "nord"` fixes the theme; `follow = "path"` reads the name
/// from a file (first word), falling back to `name`, then gruvbox.
pub fn load(cfg: &Value) -> Value {
    let t = &cfg["theme"];
    let fixed = s(t, "name").unwrap_or("gruvbox").to_lowercase();
    let followed = s(t, "follow")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|txt| txt.split_whitespace().next().map(|w| w.to_lowercase()));
    let name = followed.filter(|n| colors(n).is_some()).unwrap_or(fixed);
    let name = if colors(&name).is_some() { name } else { "gruvbox".into() };
    json!({ "name": name, "colors": colors(&name), "available": THEMES.iter().map(|(n, _)| *n).collect::<Vec<_>>() })
}
