//! Small markdown helpers. Nothing here writes to the notes folder: every
//! function here takes text and returns plain data, so each one can be
//! tested on a string.

use fancy_regex::Regex as FRegex;
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.*?)\s*#*\s*$").unwrap());
static CHECK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d{1,9}[.)])\s+\[([ xX/<>!?-])\]\s+(.*)$").unwrap());
static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ {0,3}((?:> ?)+)").unwrap());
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
    if text.lines().next().is_none_or(|l| l.trim_end() != "---") {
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

/// A line without its blockquote markers, and how many there were.
fn unquote(line: &str) -> (usize, &str) {
    match QUOTE.captures(line) {
        Some(c) => (c[1].matches('>').count(), &line[c[0].len()..]),
        None => (0, line),
    }
}

/// The lines a reader sees as text: code blocks (``` and ~~~) and comments (`<!-- -->`,
/// Obsidian's `%% %%`) become empty lines, so line numbers stay the same.
pub fn visible(text: &str) -> Vec<Cow<'_, str>> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<Cow<str>> = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize, usize)> = None; // character, length, quote depth
    let mut until: Option<&str> = None; // the end mark of an open comment
    for (i, line) in lines.iter().enumerate() {
        if let Some(end) = until {
            out.push("".into());
            if let Some(at) = line.find(end) {
                until = None;
                *out.last_mut().unwrap() = Cow::Borrowed(&line[at + end.len()..]);
            }
            continue;
        }
        let (depth, inner) = unquote(line);
        let t = inner.trim();
        let mark = t.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| t.chars().take_while(|c| *c == m).count());
        if let Some((m, n, d)) = fence {
            if depth >= d {
                out.push("".into());
                if mark == Some(m) && run >= n && t.len() == run {
                    fence = None;
                }
                continue;
            }
            fence = None; // the quote the block was in has ended
        }
        if let Some(m) = mark.filter(|m| run >= 3 && !(*m == '`' && t[run..].contains('`'))) {
            fence = Some((m, run, depth));
            out.push("".into());
            continue;
        }
        if !line.contains("<!--") && !line.contains("%%") {
            out.push(Cow::Borrowed(line));
            continue;
        }
        let mut rest = *line;
        let mut kept = String::new();
        // An opening mark without an end anywhere below is ordinary text.
        while let Some((at, open, close)) = [("<!--", "-->"), ("%%", "%%")].into_iter()
            .filter_map(|(o, c)| rest.find(o).map(|at| (at, o, c))).min()
        {
            let after = &rest[at + open.len()..];
            let in_code = rest[..at].matches('`').count() % 2 == 1;
            // Over several lines `%%` counts only at the start of a line.
            let block = open == "<!--" || rest[..at].trim().is_empty() && kept.trim().is_empty();
            if let Some(e) = after.find(close).filter(|_| !in_code) {
                kept.push_str(&rest[..at]);
                rest = &after[e + close.len()..];
            } else if !in_code && block && lines[i + 1..].iter().any(|l| l.contains(close)) {
                kept.push_str(&rest[..at]);
                rest = "";
                until = Some(close);
            } else {
                kept.push_str(&rest[..at + open.len()]);
                rest = after;
            }
        }
        kept.push_str(rest);
        out.push(kept.into());
    }
    out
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
/// of the same or a higher level). Code and comments are skipped.
pub fn sections(text: &str) -> Vec<Section> {
    let lines = visible(text);
    let mut found: Vec<(usize, String, usize)> = vec![];
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with('#')
            && let Some(c) = HEADING.captures(line)
        {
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

/// Text under the heading `title` (case-insensitive): the heading with exactly that
/// text, else the first one that starts with it. No title returns the whole text.
pub fn section(text: &str, title: Option<&str>) -> Option<String> {
    section_at(text, title).map(|(body, _)| body)
}

/// The same, with the line of the text it starts on (from 0).
pub fn section_at(text: &str, title: Option<&str>) -> Option<(String, usize)> {
    let Some(title) = title.filter(|t| !t.is_empty()) else {
        return Some((text.to_string(), 0));
    };
    let want = title.to_lowercase();
    let all: Vec<(String, Section)> = sections(text).into_iter().map(|s| (plain(&s.title).to_lowercase(), s)).collect();
    let (_, s) = all.iter().find(|(t, _)| *t == want).or_else(|| all.iter().find(|(t, _)| t.starts_with(&want)))?;
    Some((text.lines().skip(s.start).take(s.end - s.start).collect::<Vec<_>>().join("\n"), s.start))
}

pub type Table = Vec<Vec<String>>;

/// Every pipe table as rows (header row first, separator removed), also inside quotes
/// and without the outer pipes. Cells keep their inline markdown.
pub fn tables(text: &str) -> Vec<Table> {
    tables_at(text).into_iter().map(|t| t.into_iter().map(|(_, row)| row).collect()).collect()
}

/// The same, each row with its line in the text (from 0).
pub fn tables_at(text: &str) -> Vec<Vec<(usize, Vec<String>)>> {
    let lines = visible(text);
    let rows: Vec<&str> = lines.iter().map(|l| unquote(l).1.trim()).collect();
    let is_sep = |s: &str| s.contains('|') && TABLE_SEP.is_match(s);
    let mut out = vec![];
    let mut current = vec![];
    let mut ruled = false; // the separator row was seen: from here any line with a pipe is a row
    for (i, s) in rows.iter().copied().chain(std::iter::once("")).enumerate() {
        let next_is_sep = || rows.get(i + 1).is_some_and(|n| is_sep(n));
        if is_sep(s) && !current.is_empty() {
            ruled = true;
        } else if s.starts_with('|') || s.contains('|') && (ruled || next_is_sep()) {
            current.push((i, split_row(s).into_iter().map(|c| c.trim().to_string()).collect()));
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
            ruled = false;
        }
    }
    out
}

/// Pipes inside `[[a|b]]` and escaped `\|` are not cell separators.
fn split_row(row: &str) -> Vec<String> {
    let mut row = row.trim();
    row = row.strip_prefix('|').unwrap_or(row);
    row = row.strip_suffix('|').filter(|r| !r.ends_with('\\')).unwrap_or(row);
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
    /// given up: `- [-]`, or the whole text crossed out
    pub dropped: bool,
    pub text: String,
    /// line in the text, from 0
    pub line: usize,
    /// headings above the item
    pub path: Vec<String>,
}

/// Where the mark of a task line sits (in bytes), and the mark.
pub fn mark_of(line: &str) -> Option<(usize, u8)> {
    let rest = unquote(line).1;
    let m = CHECK.captures(rest)?.get(1)?;
    Some((line.len() - rest.len() + m.start(), rest.as_bytes()[m.start()]))
}

/// Every task (`- [ ]`, `1. [x]`, also inside quotes and callouts). `x` is done, `-` is
/// given up, any other mark is still open.
pub fn checklist(text: &str) -> Vec<CheckItem> {
    let mut items = vec![];
    let mut stack: Vec<(usize, String)> = vec![];
    for (at, line) in visible(text).iter().enumerate() {
        if line.starts_with('#')
            && let Some(h) = HEADING.captures(line)
        {
            let level = h[1].len();
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                stack.pop();
            }
            stack.push((level, plain(&h[2])));
            continue;
        }
        if !line.contains('[') {
            continue;
        }
        if let Some(m) = CHECK.captures(unquote(line).1) {
            items.push(CheckItem {
                done: matches!(&m[1], "x" | "X"),
                dropped: &m[1] == "-" || struck(&m[2]),
                text: m[2].trim().to_string(),
                line: at,
                path: stack.iter().map(|(_, t)| t.clone()).collect(),
            });
        }
    }
    items
}

/// Inline markdown to readable plain text.
pub fn plain(s: &str) -> String {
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
    fn code_and_comments_hold_no_data() {
        let t = "- [x] a\n~~~\n- [x] no\n~~~\n````md\n```\n- [x] no\n```\n- [x] no\n````\n<!--\n- [x] no\n-->\n%%\n- [x] no\n%%\n- [ ] b <!-- note -->\n> ```\n> - [x] no\n- [ ] c\n`<!--` is text\n- [ ] 50%% d\n";
        let got: Vec<String> = checklist(t).into_iter().map(|i| i.text).collect();
        assert_eq!(got, ["a", "b", "c", "50%% d"]);
        assert_eq!(visible(t).len(), t.lines().count());
        assert!(section("```\n# A\n```\n<!--\n# A\n-->\n", Some("A")).is_none());
        assert_eq!(tables("```\n| a |\n|---|\n| 9 |\n```\n| b |\n|---|\n| 1 |\n"), vec![vec![vec!["b"], vec!["1"]]]);
    }

    #[test]
    fn task_forms() {
        let t = "1. [x] numbered\n> [!todo] list\n> - [ ] quoted\n- [-] given up\n- [ ] ~~crossed out~~\n- [/] half\n- [a] not a task\n- [link](x) no\n";
        let got: Vec<(String, bool, bool)> = checklist(t).into_iter().map(|i| (i.text, i.done, i.dropped)).collect();
        let want = [("numbered", true, false), ("quoted", false, false), ("given up", false, true), ("~~crossed out~~", false, true), ("half", false, false)];
        assert_eq!(got, want.map(|(t, a, b)| (t.to_string(), a, b)));
    }

    #[test]
    fn uneven_tables() {
        let rows = |t: &str| tables(t).into_iter().map(|t| t.into_iter().map(|r| r.join("/")).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert_eq!(rows("d | n\n--- | ---\n1 | 2\n3 | 4\n\ntext | more\n"), [["d/n", "1/2", "3/4"]]);
        assert_eq!(rows("| d | n |\n|---|---|\n1 | 2 |\n| 3 | 4\n"), [["d/n", "1/2", "3/4"]]);
        assert_eq!(rows("> | d | n |\n> |---|---|\n> | 1 | a \\|\n"), [["d/n", "1/a |"]]);
        assert_eq!(rows("| no | rule |\n| 1 | 2 |\n"), [["no/rule", "1/2"]]);
    }

    #[test]
    fn the_exact_heading_wins() {
        let t = "# Week 10\nold\n# Week\nnew\n# Weekend\nx";
        assert_eq!(section(t, Some("week")).unwrap(), "new");
        assert_eq!(section(t, Some("weeke")).unwrap(), "x");
    }

    #[test]
    fn struck_items() {
        assert!(struck("~~gone~~"));
        assert!(!struck("~~a~~ b ~~c~~"));
    }
}
