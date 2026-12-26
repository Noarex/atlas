//! Small markdown helpers. Atlas never writes to the notes folder: every
//! function here takes text and returns plain data, so each one can be
//! tested on a string.

use fancy_regex::Regex as FRegex;
use regex::Regex;
use std::sync::LazyLock;

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.*?)\s*#*\s*$").unwrap());
static CHECK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)[-*+]\s+\[([ xX])\]\s+(.*)$").unwrap());
static TABLE_SEP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$").unwrap());
static WIKILINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([^\]|#]+)(#[^\]|]*)?(\|([^\]]+))?\]\]").unwrap());
static IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap());
static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*(.+?)\*\*").unwrap());
static ITALIC: LazyLock<FRegex> =
    LazyLock::new(|| FRegex::new(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])").unwrap());
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]*)`").unwrap());
static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());

/// Split a leading `---` block into flat key/value pairs and the body.
pub fn frontmatter(text: &str) -> (Vec<(String, String)>, &str) {
    if !text.starts_with("---") {
        return (vec![], text);
    }
    let Some(end) = text[3..].find("\n---").map(|e| e + 3) else {
        return (vec![], text);
    };
    let mut meta = vec![];
    for line in text[3..end].lines() {
        if line.contains(':') && !line.starts_with([' ', '\t', '-']) {
            let (k, v) = line.split_once(':').unwrap();
            meta.push((k.trim().to_string(), v.trim().trim_matches('"').to_string()));
        }
    }
    let body = text.get(end + 4..).unwrap_or("");
    (meta, body.trim_start_matches('\n'))
}

#[derive(Debug, Clone)]
pub struct Section {
    pub level: usize,
    pub title: String,
    /// first line index after the heading
    pub start: usize,
    /// exclusive
    pub end: usize,
}

/// Every heading with the line range of its content (until the next heading
/// of the same or a higher level). Fenced code is skipped.
pub fn sections(lines: &[&str]) -> Vec<Section> {
    let mut found: Vec<(usize, String, usize)> = vec![];
    let mut fence = false;
    for (i, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        if let Some(c) = HEADING.captures(line) {
            found.push((c[1].len(), c[2].to_string(), i));
        }
    }
    let mut out = vec![];
    for (n, (level, title, at)) in found.iter().enumerate() {
        let end = found[n + 1..]
            .iter()
            .find(|(l2, _, _)| l2 <= level)
            .map(|(_, _, a)| *a)
            .unwrap_or(lines.len());
        out.push(Section { level: *level, title: title.clone(), start: at + 1, end });
    }
    out
}

/// Text under the first heading whose plain title starts with `title`
/// (case-insensitive). No title returns the whole text.
pub fn section(text: &str, title: Option<&str>) -> Option<String> {
    let Some(title) = title.filter(|t| !t.is_empty()) else {
        return Some(text.to_string());
    };
    let want = title.to_lowercase();
    let lines: Vec<&str> = text.lines().collect();
    sections(&lines)
        .into_iter()
        .find(|s| plain(&s.title).to_lowercase().starts_with(&want))
        .map(|s| lines[s.start..s.end].join("\n"))
}

pub type Table = Vec<Vec<String>>;

/// Every pipe table as rows (header row first, separator removed).
/// Cells keep their inline markdown.
pub fn tables(text: &str) -> Vec<Table> {
    let mut out = vec![];
    let mut current: Table = vec![];
    for line in text.lines().chain(std::iter::once("")) {
        let s = line.trim();
        if s.starts_with('|') {
            if TABLE_SEP.is_match(s) {
                continue;
            }
            current.push(split_row(s).into_iter().map(|c| c.trim().to_string()).collect());
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
    }
    out
}

/// Pipes inside `[[a|b]]` and escaped `\|` are not cell separators.
fn split_row(row: &str) -> Vec<String> {
    let mut row = row.trim();
    row = row.strip_prefix('|').unwrap_or(row);
    row = row.strip_suffix('|').unwrap_or(row);
    let mut cells = vec![];
    let mut buf = String::new();
    let mut depth = 0usize;
    let b = row.as_bytes();
    let mut i = 0;
    while i < row.len() {
        if row[i..].starts_with("[[") {
            depth += 1;
            buf.push_str("[[");
            i += 2;
            continue;
        }
        if depth > 0 && row[i..].starts_with("]]") {
            depth -= 1;
            buf.push_str("]]");
            i += 2;
            continue;
        }
        if b[i] == b'\\' && b.get(i + 1) == Some(&b'|') {
            buf.push('|');
            i += 2;
            continue;
        }
        let ch = row[i..].chars().next().unwrap();
        if ch == '|' && depth == 0 {
            cells.push(std::mem::take(&mut buf));
        } else {
            buf.push(ch);
        }
        i += ch.len_utf8();
    }
    cells.push(buf);
    cells
}

#[derive(Debug, Clone)]
pub struct CheckItem {
    pub done: bool,
    pub text: String,
    pub line: usize,
    /// headings above the item
    pub path: Vec<String>,
}

pub fn checklist(text: &str) -> Vec<CheckItem> {
    let mut items = vec![];
    let mut stack: Vec<(usize, String)> = vec![];
    let mut fenced = false;
    for (i, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced {
            continue;
        }
        if let Some(h) = HEADING.captures(line) {
            let level = h[1].len();
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                stack.pop();
            }
            stack.push((level, plain(&h[2])));
            continue;
        }
        if let Some(m) = CHECK.captures(line) {
            items.push(CheckItem {
                done: &m[2] != " ",
                text: m[3].trim().to_string(),
                line: i,
                path: stack.iter().map(|(_, t)| t.clone()).collect(),
            });
        }
    }
    items
}

/// Inline markdown to readable plain text.
pub fn plain(s: &str) -> String {
    use std::borrow::Cow;
    // Each pattern needs a literal: without it the pass is skipped (most log text has none).
    let mut s = Cow::Borrowed(s);
    if s.contains("[[") {
        s = WIKILINK.replace_all(&s, |c: &regex::Captures| {
            c.get(4).or(c.get(1)).map(|m| m.as_str().to_string()).unwrap_or_default()
        }).into_owned().into();
    }
    if s.contains("![") { s = IMAGE.replace_all(&s, "").into_owned().into(); }
    if s.contains("](") { s = LINK.replace_all(&s, "$1").into_owned().into(); }
    if s.contains("**") { s = BOLD.replace_all(&s, "$1").into_owned().into(); }
    if s.contains('*') { s = ITALIC.replace_all(&s, "$1").into_owned().into(); }
    if s.contains('`') { s = CODE.replace_all(&s, "$1").into_owned().into(); }
    if s.contains("<!--") { s = COMMENT.replace_all(&s, "").into_owned().into(); }
    let mut out = String::with_capacity(s.len());
    for w in s.split_whitespace() {
        if !out.is_empty() { out.push(' '); }
        out.push_str(w);
    }
    out
}

/// True when the whole item is crossed out (~~like this~~).
pub fn struck(s: &str) -> bool {
    let t = s.trim();
    t.len() >= 4 && t.starts_with("~~") && t.ends_with("~~") && t.matches("~~").count() == 2
}

/// First prose paragraph (skips headings, quotes, tables, lists).
pub fn first_paragraph(body: &str, limit: usize) -> String {
    let mut para: Vec<&str> = vec![];
    for line in body.lines() {
        let s = line.trim();
        if s.is_empty() {
            if !para.is_empty() {
                break;
            }
            continue;
        }
        if ["#", "|", ">", "- ", "* ", "<!--", "```"].iter().any(|p| s.starts_with(p)) {
            if !para.is_empty() {
                break;
            }
            continue;
        }
        para.push(s);
    }
    let text = plain(&para.join(" "));
    if text.chars().count() <= limit {
        text
    } else {
        let cut: String = text.chars().take(limit - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text() {
        assert_eq!(plain("**Bold** [[Note|alias]] and [[Other]] `x` *it*"), "Bold alias and Other x it");
    }

    #[test]
    fn table_with_wikilink_pipe() {
        let t = tables("| a | b |\n|---|---|\n| [[x|y]] | 2 |\n");
        assert_eq!(t[0][1], vec!["[[x|y]]", "2"]);
    }

    #[test]
    fn section_and_checklist() {
        let text = "# A\n## Phase 1\n- [x] one\n- [ ] two\n## Phase 2\n- [ ] three\n# B\nx";
        let body = section(text, Some("a")).unwrap();
        let items = checklist(&body);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].path, vec!["Phase 1"]);
        assert!(items[0].done && !items[1].done);
        assert!(section(text, Some("missing")).is_none());
    }

    #[test]
    fn struck_items() {
        assert!(struck("~~gone~~"));
        assert!(!struck("~~a~~ b ~~c~~"));
    }
}
