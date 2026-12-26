//! The one thing Atlas can write into a note, and only when ticking is switched on: the mark
//! of a task. For a task line that is a single byte in place (`[ ]` ↔ `[x]`), and only if the
//! line in the file is still the line the page showed. For an item in a row of a plan table it
//! is the `✓ ` in front of it.

use crate::{md, model::{self, Vault}, spec::{list, s}};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom, Write};

/// Set the task on `line` (from 0) of `rel` to done or open. `seen` is the line as it was shown.
pub fn set(vault: &Vault, rel: &str, line: usize, seen: &str, done: bool) -> Result<(), (u16, String)> {
    let no = |code: u16, why: &str| Err((code, why.to_string()));
    // the same gate as reading: private folders, `only`, links out of the folder
    if !rel.ends_with(".md") || vault.read(rel).is_none() {
        return no(404, "note not available");
    }
    let mut file = match std::fs::OpenOptions::new().read(true).write(true).open(vault.root.join(rel)) {
        Ok(f) => f,
        Err(e) => return no(403, &format!("cannot write this note: {e}")),
    };
    let mut bytes = vec![];
    if let Err(e) = file.read_to_end(&mut bytes) {
        return no(500, &e.to_string());
    }
    let Ok(text) = std::str::from_utf8(&bytes) else { return no(409, "this note is not plain UTF-8 text") };
    let bom = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let body = &text[bom..];
    let Some(now) = body.split('\n').nth(line) else { return no(409, "the note has changed: look again") };
    if now.trim_end_matches('\r') != seen.trim_end_matches('\r') {
        return no(409, "the note has changed: look again");
    }
    // a line inside a code block or a comment is not a task
    let Some((at, mark)) = md::visible(body).get(line).filter(|l| !l.is_empty()).and_then(|_| md::mark_of(now.trim_end_matches('\r'))) else {
        return no(400, "this line is not a task");
    };
    if mark == b'-' {
        return no(409, "this task was given up in the note");
    }
    let start = bom + body.split('\n').take(line).map(|l| l.len() + 1).sum::<usize>();
    if matches!(mark, b'x' | b'X') == done {
        return Ok(());
    }
    file.seek(SeekFrom::Start((start + at) as u64))
        .and_then(|_| file.write_all(if done { b"x" } else { b" " }))
        .map_err(|e| (500, format!("not saved: {e}")))
}

/// Where the item `raw` sits in a table row: between two pipes or separators, and only once.
pub fn spot(line: &str, raw: &str, sep: &str) -> Option<usize> {
    let sep = sep.trim();
    let ends = |t: &str| t.is_empty() || t.ends_with('|') || !sep.is_empty() && t.ends_with(sep);
    let starts = |t: &str| t.is_empty() || t.starts_with('|') || !sep.is_empty() && t.starts_with(sep);
    let mut found = line.match_indices(raw).map(|(i, _)| i)
        .filter(|i| ends(line[..*i].trim_end()) && starts(line[i + raw.len()..].trim_start()));
    found.next().filter(|_| !raw.is_empty() && found.next().is_none())
}

/// The item with its mark set or taken away. None if that is not possible by its mark alone:
/// given up, or done because of a tick further on in its text.
pub fn flip(raw: &str, done: bool) -> Option<String> {
    let (was, dropped) = model::classify(raw);
    if dropped || was == done {
        return None;
    }
    let new = if done {
        raw.strip_prefix("[ ]").map_or_else(|| format!("✓ {raw}"), |rest| format!("[x]{rest}"))
    } else {
        let stars = raw.len() - raw.trim_start_matches('*').len();
        let (bold, text) = raw.split_at(stars);
        let bare = ["[x]", "[X]"].iter().find_map(|m| text.strip_prefix(m)).map(|t| format!("[ ]{t}"))
            .or_else(|| ["✓", "✅"].iter().find_map(|m| text.strip_prefix(m)).map(|t| t.trim_start().to_string()))?;
        format!("{bold}{bare}")
    };
    (model::classify(&new).0 == done).then_some(new)
}

/// Tick the item `raw` in the table row on `line` of `rel`, one of the notes under `[[plan]]`.
pub fn set_item(cfg: &Value, vault: &Vault, rel: &str, line: usize, raw: &str, done: bool) -> Result<(), (u16, String)> {
    let no = |code: u16, why: &str| Err((code, why.to_string()));
    let seps: Vec<&str> = list(cfg, "plan").into_iter()
        .filter(|p| s(p, "file") == Some(rel) && p.get("tick") != Some(&Value::Bool(false)))
        .map(|p| s(p, "split").unwrap_or(model::DEFAULT_SPLIT)).collect();
    if seps.is_empty() {
        return no(403, "this note is not a plan that can be ticked");
    }
    if vault.read(rel).is_none() {
        return no(404, "note not available");
    }
    let path = vault.root.join(rel);
    let text = std::fs::read_to_string(&path).map_err(|e| (409, format!("cannot read this note: {e}")))?;
    let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
    let row = text[start..].split('\n').next().unwrap_or("");
    let Some(at) = seps.iter().find_map(|sep| spot(row, raw, sep)) else {
        return no(409, "the note has changed: look again");
    };
    let Some(new) = flip(raw, done) else { return no(409, "its mark is part of the text: change it in the note") };
    let at = start + at;
    crate::files::replace(&path, &format!("{}{new}{}", &text[..at], &text[at + raw.len()..]), false)
        .map_err(|e| (500, format!("not saved: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_in_a_row_gets_its_mark_and_nothing_else_moves() {
        let row = "| Mon | ✓ gym · **2 blocks** (series) · call [[Ann|her]] · call · [ ] pay |";
        assert_eq!(spot(row, "call", " · "), row.rfind("call"), "the whole item, not a part of another");
        assert_eq!(spot(row, "blocks", " · "), None);
        assert_eq!(spot("| a · a |", "a", " · "), None, "twice in the row: not clear which");
        assert_eq!(flip("**2 blocks** (series)", true).unwrap(), "✓ **2 blocks** (series)");
        assert_eq!(flip("✓ gym", false).unwrap(), "gym");
        assert_eq!(flip("**✓ gym**", false).unwrap(), "**gym**");
        assert_eq!(flip("[ ] pay", true).unwrap(), "[x] pay");
        assert_eq!(flip("[x] pay", false).unwrap(), "[ ] pay");
        assert_eq!(flip("call the doctor ✓ (report taken)", false), None);
        assert_eq!(flip("~~gym~~", true), None);
        assert_eq!(flip("bus (ticket ✓)", true).unwrap(), "✓ bus (ticket ✓)");
        assert_eq!(flip("✓ bus (ticket ✓)", false).unwrap(), "bus (ticket ✓)");
    }

    #[test]
    fn a_plan_row_is_ticked_only_where_the_config_allows() {
        let dir = std::env::temp_dir().join(format!("atlas-row-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = "# Plan\r\n\r\n| Day | Items |\r\n|---|---|\r\n| Mon 4 Jan | gym · read |\r\n";
        std::fs::write(dir.join("Plan.md"), note).unwrap();
        std::fs::write(dir.join("Other.md"), note).unwrap();
        let cfg = serde_json::json!({"plan": [{"file": "Plan.md"}, {"file": "Other.md", "tick": false}]});
        let vault = Vault::new(&dir, &[]);
        set_item(&cfg, &vault, "Plan.md", 4, "read", true).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("Plan.md")).unwrap(), note.replace("read", "✓ read"));
        assert_eq!(set_item(&cfg, &vault, "Plan.md", 4, "read", true).unwrap_err().0, 409, "changed since the page was drawn");
        set_item(&cfg, &vault, "Plan.md", 4, "✓ read", false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("Plan.md")).unwrap(), note);
        assert_eq!(set_item(&cfg, &vault, "Other.md", 4, "read", true).unwrap_err().0, 403);
        assert_eq!(set_item(&cfg, &vault, "../Plan.md", 4, "read", true).unwrap_err().0, 403);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
