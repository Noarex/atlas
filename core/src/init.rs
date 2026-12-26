//! `atlas init`: look at a notes folder and write a starter config, so a new
//! user sees their own notes on the first start instead of an empty screen.
use crate::config;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, serde::Serialize)]
pub struct KnownVault {
    pub name: String,
    pub path: PathBuf,
}

/// Vaults Obsidian knows about, most recently used first.
pub fn obsidian_vaults() -> Vec<KnownVault> {
    let home = config::home();
    let mut files = vec![];
    if cfg!(windows) {
        if let Some(a) = std::env::var_os("APPDATA") {
            files.push(PathBuf::from(a).join("obsidian").join("obsidian.json"));
        }
    } else if cfg!(target_os = "macos") {
        files.push(home.join("Library/Application Support/obsidian/obsidian.json"));
    } else {
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
        files.push(xdg.join("obsidian/obsidian.json"));
        files.push(home.join(".var/app/md.obsidian.Obsidian/config/obsidian/obsidian.json"));
    }
    let mut out: Vec<(i64, KnownVault)> = vec![];
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let Ok(json) = serde_json::from_str::<Value>(&text) else { continue };
        for v in json["vaults"].as_object().into_iter().flat_map(|o| o.values()) {
            let Some(p) = v["path"].as_str().map(PathBuf::from).filter(|p| p.is_dir()) else { continue };
            if out.iter().any(|(_, k)| k.path == p) {
                continue;
            }
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            out.push((v["ts"].as_i64().unwrap_or(0), KnownVault { name, path: p }));
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    out.into_iter().map(|(_, v)| v).collect()
}

/// Obsidian's moment.js date format to strftime (the common tokens).
pub fn moment_to_strftime(m: &str) -> String {
    let mut out = String::new();
    let mut rest = m;
    const TOKENS: &[(&str, &str)] = &[
        ("YYYY", "%Y"), ("YY", "%y"), ("MMMM", "%B"), ("MMM", "%b"), ("MM", "%m"), ("M", "%-m"),
        ("DDDD", "%j"), ("DD", "%d"), ("Do", "%-d"), ("D", "%-d"), ("dddd", "%A"), ("ddd", "%a"),
        ("ww", "%V"), ("WW", "%V"), ("gggg", "%G"), ("GGGG", "%G"),
    ];
    'outer: while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('[') {
            let end = r.find(']').unwrap_or(r.len());
            out.push_str(&r[..end].replace('%', "%%"));
            rest = r.get(end + 1..).unwrap_or("");
            continue;
        }
        for (tok, rep) in TOKENS {
            if let Some(r) = rest.strip_prefix(tok) {
                out.push_str(rep);
                rest = r;
                continue 'outer;
            }
        }
        let c = rest.chars().next().unwrap();
        if c == '%' { out.push_str("%%") } else { out.push(c) }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// (folder, strftime format) of the daily notes, from Obsidian's settings or
/// by finding the folder with the most `YYYY-MM-DD.md` files.
fn daily_notes(vault: &Path) -> Option<(String, String)> {
    if let Ok(text) = std::fs::read_to_string(vault.join(".obsidian/daily-notes.json"))
        && let Ok(j) = serde_json::from_str::<Value>(&text) {
            let folder = j["folder"].as_str().unwrap_or("").trim_matches('/').to_string();
            let fmt = moment_to_strftime(j["format"].as_str().filter(|f| !f.is_empty()).unwrap_or("YYYY-MM-DD"));
            return Some((folder, fmt));
        }
    let dated = regex::Regex::new(r"^\d{4}-\d{2}-\d{2}\.md$").unwrap();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for f in walk(vault, 3) {
        if dated.is_match(f.file_name().and_then(|n| n.to_str()).unwrap_or("")) {
            let dir = f.parent().and_then(|p| p.strip_prefix(vault).ok()).map(|p| p.to_string_lossy().replace('\\', "/"));
            *counts.entry(dir.unwrap_or_default()).or_default() += 1;
        }
    }
    let (dir, n) = counts.into_iter().max_by_key(|(_, n)| *n)?;
    (n >= 2).then(|| (dir, "%Y-%m-%d".to_string()))
}

/// Markdown files up to `depth` folders down, skipping hidden folders.
fn walk(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if depth > 0 {
                out.extend(walk(&p, depth - 1));
            }
        } else if name.ends_with(".md") {
            out.push(p);
        }
    }
    out
}

/// Folders whose tasks say nothing about progress: old, thrown away or not real work.
const ASIDE: &str = "archive|archives|archived|trash|templates|template|attachments|assets|scratch|scratchpad|sandbox|drafts|inbox|someday|abandoned";

/// Pattern for a path inside such a folder; Obsidian's own template folder is added.
/// Numbered and marked names count too ("4 Archive", "99 - Templates", "_archive").
fn aside(vault: &Path) -> String {
    let own = std::fs::read_to_string(vault.join(".obsidian/templates.json")).ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|j| j["folder"].as_str().map(|f| f.trim_matches('/').to_string()))
        .filter(|f| !f.is_empty() && !f.contains('\''));
    let own = own.map(|f| format!("|^{}/", regex::escape(&f))).unwrap_or_default();
    format!(r"(?i)(^|/)[\d\W_]*({ASIDE})/{own}")
}

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The starter config text for `vault`.
pub fn starter(vault: &Path) -> String {
    let name = vault.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Notes".into());
    let is_obsidian = vault.join(".obsidian").is_dir();
    let daily = daily_notes(vault);
    let mut t = String::new();
    t += "# Atlas config, written by `atlas init`. Atlas reloads it when you save.\n";
    t += "# Every key is explained in docs/config.md (https://github.com/Noarex/atlas).\n\n";
    t += &format!("title = {}\nvault = {}\n", q(&name), q(&vault.to_string_lossy()));
    if is_obsidian {
        t += &format!("obsidian_vault = {}        # \"open in Obsidian\" links\n", q(&name));
    }
    t += "private = []                  # folders Atlas must never read, e.g. [\"Journal\"]\n";
    t += "# only = [\"Courses\"]         # or the other way round: read nothing but these\n\n";
    t += "[server]\nhosts = [\"127.0.0.1\"]        # add a VPN/LAN address to open Atlas on your phone\nport = 8790\n";
    t += "# key = \"...\"                # asked once on every other device; set it for a LAN address\n\n";
    t += "[locale]\nday_starts_at = 5             # 00:00-04:59 still counts as the previous day\n";
    t += "# months = [\"Jan\", \"Feb\", ...]  # month names your notes use, if not English\n";
    t += "# date_order = \"dmy\"         # how to read 04/05/2027: \"dmy\" or \"mdy\"\n\n";
    t += "[theme]\nname = \"gruvbox\"              # gruvbox | slate | nord\n\n";
    let daily_dir = daily.as_ref().map(|(d, _)| d.clone());
    match &daily {
        Some((dir, fmt)) => {
            let path = if dir.is_empty() { "{date}.md".to_string() } else { format!("{dir}/{{date}}.md") };
            t += "# Daily notes: list items (\"- read 20 pages\", \"- 14:05 read 20 pages\") become the log.\n";
            t += &format!("[daily]\npath = {}\ndate_format = {}\nlookback_days = 28\n", q(&path), q(fmt));
            t += "# entry = '^- \\((?P<time>\\d{1,2}:\\d{2})\\) (?P<text>.+)$'   # your own pattern, here only \"- (14:05) text\"\n\n";
        }
        None => {
            t += "# Daily notes: list items (\"- read 20 pages\", \"- 14:05 read 20 pages\") become the log.\n";
            t += "# [daily]\n# path = \"Daily/{date}.md\"\n# date_format = \"%Y-%m-%d\"\n\n";
        }
    }
    t += "# Things to tick off every day, matched against today's log lines:\n";
    t += "# [[today.checks]]\n# name = \"Reading\"\n# pattern = '(?i)read.*pages'\n\n";
    t += "# A plan table (| date | items |) for Home's plan and \"next 3 days\":\n";
    t += "# [[plan]]\n# file = \"Plan.md\"\n# section = \"Week\"\n\n";
    t += "# Dates on the road:\n";
    t += "# [[road.milestone]]\n# date = \"2027-06-30\"\n# label = \"Thesis handed in\"\n\n";
    t += "# ------------------------------------------------------------------ tree\n";
    t += "# A first sketch: one node per top folder, and it counts ticked tasks (- [x])\n";
    t += "# out of all tasks. That is a count, not progress: a small task weighs as much as a big one,\n";
    t += "# so no percent is shown (show_pct = false). For a real goal, point [node.metric] at what you measure: kind counter /\n";
    t += "# range / table / latest / countdown / composite.\n";
    t += "# `exclude` leaves out tasks in archives, templates and the like. Given-up tasks (- [-],\n";
    t += "# or crossed out) are never counted.\n\n";
    let aside = aside(vault);
    let skip = regex::Regex::new(&aside).ok();
    t += &format!("[[node]]\nid = \"root\"\ntitle = {}\n", q(&name));
    let mut folders: Vec<String> = std::fs::read_dir(vault)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && Some(n) != daily_dir.as_ref())
        .filter(|n| !walk(&vault.join(n), 4).is_empty())
        .collect();
    folders.sort_by_key(|f| f.to_lowercase());
    let (left_out, folders): (Vec<String>, Vec<String>) =
        folders.into_iter().partition(|f| skip.as_ref().is_some_and(|r| r.is_match(&format!("{f}/"))));
    if !left_out.is_empty() {
        t += &format!("\n# Left out: {}\n", left_out.join(", ").replace(['\n', '\r'], " "));
    }
    let mut used = vec!["root".to_string()];
    for f in folders {
        let mut id = crate::model::slug(&f);
        if id.is_empty() || used.contains(&id) {
            id = format!("folder-{}", used.len());
        }
        used.push(id.clone());
        let g = f.replace('[', "[[]").replace('*', "[*]").replace('?', "[?]");
        t += &format!("\n[[node]]\nid = {}\nparent = \"root\"\ntitle = {}\nkeywords = [{}]\n", q(&id), q(&f), q(&f));
        t += &format!("[node.metric]\nkind = \"checklist\"\nglob = {}\nexclude = '{aside}'\nunit = \"tasks\"\nshow_pct = false\n", q(&format!("{g}/**/*.md")));
        t += &format!("[node.children]\nkind = \"files\"\nglob = {}\n", q(&format!("{g}/*.md")));
    }
    t
}

/// Write the starter config; refuses to replace an existing one unless `force`.
pub fn write(vault: &Path, cfg_path: &Path, force: bool) -> Result<PathBuf, String> {
    let vault = vault.canonicalize().map_err(|e| format!("{}: {e}", vault.display()))?;
    if !vault.is_dir() {
        return Err(format!("{} is not a folder", vault.display()));
    }
    if cfg_path.exists() && !force {
        return Err(format!("{} already exists (use --force to replace it)", cfg_path.display()));
    }
    if let Some(dir) = cfg_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = starter(&vault);
    toml::from_str::<toml::Value>(&text).map_err(|e| format!("internal: starter config does not parse: {e}"))?;
    std::fs::write(cfg_path, text).map_err(|e| format!("{}: {e}", cfg_path.display()))?;
    Ok(cfg_path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moment_formats() {
        assert_eq!(moment_to_strftime("YYYY-MM-DD"), "%Y-%m-%d");
        assert_eq!(moment_to_strftime("YYYY/MM/DD dddd"), "%Y/%m/%d %A");
        assert_eq!(moment_to_strftime("[Week] ww, YYYY"), "Week %V, %Y");
        assert_eq!(moment_to_strftime("DD.MM.YY"), "%d.%m.%y");
    }

    #[test]
    fn starter_leaves_archives_and_templates_out() {
        let v = std::env::temp_dir().join(format!("atlas-init-{}", std::process::id()));
        for f in ["Work/a.md", "Work/Archive/old.md", "4 Archive/x.md", "Meta/Forms/f.md", "Drafting/d.md"] {
            let p = v.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "- [x] t\n").unwrap();
        }
        std::fs::create_dir_all(v.join(".obsidian")).unwrap();
        std::fs::write(v.join(".obsidian/templates.json"), r#"{"folder":"Meta/Forms"}"#).unwrap();
        let text = starter(&v);
        let mut cfg: Value = serde_json::to_value(toml::from_str::<toml::Value>(&text).unwrap()).unwrap();
        cfg["vault"] = Value::from(v.to_str().unwrap());
        let d = crate::model::build(&cfg, crate::now());
        std::fs::remove_dir_all(&v).unwrap();
        let got: Vec<(&str, &str)> = d["nodes"].as_object().unwrap().values().filter(|n| n["leaf"] != true)
            .map(|n| (n["title"].as_str().unwrap(), n["metric"]["text"].as_str().unwrap_or("-"))).skip(1).collect();
        assert_eq!(got, [("Drafting", "1/1 tasks"), ("Meta", "-"), ("Work", "1/1 tasks")], "{text}");
        assert!(text.contains("# Left out: 4 Archive"));
    }

    #[test]
    fn starter_for_example_parses_and_finds_daily() {
        let v = Path::new(env!("CARGO_MANIFEST_DIR")).join("../example/vault").canonicalize().unwrap();
        let text = starter(&v);
        let cfg: toml::Value = toml::from_str(&text).unwrap();
        assert_eq!(cfg["daily"]["path"].as_str(), Some("Daily/{date}.md"));
        let titles: Vec<&str> = cfg["node"].as_array().unwrap().iter().map(|n| n["title"].as_str().unwrap()).collect();
        assert!(titles.contains(&"Courses") && !titles.contains(&"Daily"), "{titles:?}");
    }
}
