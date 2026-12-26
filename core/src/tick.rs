//! The one thing Atlas can write, and only with `[server] edit = true`: the mark of a task.
//! It changes a single byte in place (`[ ]` ↔ `[x]`), and only if the line in the file is
//! still the line the page showed.

use crate::{md, model::Vault};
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
