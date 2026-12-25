//! Tiny accessors for the loosely typed config (TOML turned into JSON values).

use serde_json::Value;

/// Number written either as a TOML number or as text ("79,1" works too).
pub fn number(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse().ok().filter(|v: &f64| v.is_finite())
}

pub fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}

pub fn n(v: &Value, key: &str) -> Option<f64> {
    match v.get(key)? {
        Value::Number(x) => x.as_f64(),
        Value::String(t) => number(t),
        _ => None,
    }
}

pub fn u(v: &Value, key: &str, default: usize) -> usize {
    n(v, key).filter(|x| *x >= 0.0).map(|x| x as usize).unwrap_or(default)
}

/// A value that may be written once or as a list.
pub fn list<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    match v.get(key) {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a.iter().collect(),
        Some(x) => vec![x],
    }
}
