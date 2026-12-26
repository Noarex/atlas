//! Read-only access to the notes: which may be read, how they are found, and their text now
//! or at a past git commit.

use super::*;

/// Read-only access to the notes folder, with a small per-build cache.
pub struct Vault {
    pub root: PathBuf,
    private: Vec<String>,
    /// `!path` entries of `private`: the exceptions inside a private folder.
    public: Vec<String>,
    /// `only`: when not empty, nothing outside these folders and notes is read.
    only: Vec<String>,
    cache: RefCell<HashMap<String, Option<Rc<Text>>>>,
    /// Where the notes found by `walk` really are: no need to resolve and check them again.
    found: RefCell<HashMap<String, PathBuf>>,
    /// Set when the notes are read as they were at a past git commit (`atlas backfill`).
    git: Option<GitRev>,
}

/// The notes folder at one commit: file list from `git ls-tree`, contents through one
/// long-lived `git cat-file --batch` (one process per day instead of one per file).
pub struct GitRev {
    rev: String,
    prefix: String,
    files: Vec<String>,
    cat: RefCell<(Child, BufReader<ChildStdout>)>,
}

impl Drop for GitRev {
    fn drop(&mut self) {
        let mut c = self.cat.borrow_mut();
        let _ = c.0.kill();
        let _ = c.0.wait();
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// When the first commit of the notes repository was made (None: not a repository).
pub fn first_commit(root: &Path) -> Option<NaiveDateTime> {
    let out = git(root, &["log", "--reverse", "--format=%ct", "HEAD"]).ok()?;
    let ts: i64 = out.lines().next()?.trim().parse().ok()?;
    Some(chrono::DateTime::from_timestamp(ts, 0)?.with_timezone(&chrono::Local).naive_local())
}

/// Last commit made before `when` (local time), if the notes folder is in a git repository.
pub fn commit_before(root: &Path, when: NaiveDateTime) -> Option<String> {
    let at = when.format("%Y-%m-%d %H:%M:%S").to_string();
    let r = git(root, &["rev-list", "-1", &format!("--before={at}"), "HEAD"]).ok()?;
    Some(r.trim().to_string()).filter(|r| !r.is_empty())
}

impl Vault {
    pub fn new(root: &Path, private: &[String]) -> Vault {
        Vault {
            root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
            private: private.iter().filter(|p| !p.starts_with('!')).map(|p| format!("{}/", p.trim_matches('/'))).collect(),
            public: private.iter().filter_map(|p| p.strip_prefix('!')).map(|p| format!("{}/", p.trim_matches('/'))).collect(),
            only: vec![],
            cache: RefCell::new(HashMap::new()),
            found: RefCell::new(HashMap::new()),
            git: None,
        }
    }

    /// Read nothing but these folders and notes (an empty list: no limit).
    pub fn only(mut self, only: &[String]) -> Vault {
        self.only = only.iter().map(|p| format!("{}/", p.trim_matches('/'))).collect();
        self
    }

    /// The notes as they were at commit `rev`.
    pub fn at_commit(root: &Path, private: &[String], rev: &str) -> Result<Vault, String> {
        let mut v = Vault::new(root, private);
        let prefix = git(&v.root, &["rev-parse", "--show-prefix"])?.trim().to_string();
        let mut files: Vec<String> = git(&v.root, &["-c", "core.quotepath=off", "ls-tree", "-r", "--name-only", "--full-tree", rev])?
            .lines()
            .filter_map(|l| l.strip_prefix(prefix.as_str()).map(String::from))
            .collect();
        files.sort();
        let mut child = Command::new("git")
            .arg("-C").arg(&v.root).args(["cat-file", "--batch"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("git cat-file: {e}"))?;
        let out = BufReader::new(child.stdout.take().ok_or("git cat-file: no stdout")?);
        v.git = Some(GitRev { rev: rev.to_string(), prefix, files, cat: RefCell::new((child, out)) });
        Ok(v)
    }

    fn read_at(g: &GitRev, rel: &str) -> Option<String> {
        // Only ask for files that exist: git answers a missing name with free text, not a header.
        g.files.binary_search_by(|f| f.as_str().cmp(rel)).ok()?;
        let mut c = g.cat.borrow_mut();
        let (child, out) = &mut *c;
        writeln!(child.stdin.as_mut()?, "{}:{}{}", g.rev, g.prefix, rel).ok()?;
        child.stdin.as_mut()?.flush().ok()?;
        let mut head = String::new();
        out.read_line(&mut head).ok()?;
        let mut parts = head.split_whitespace();
        let (_, kind, size) = (parts.next()?, parts.next()?, parts.next()?);
        let size: usize = size.parse().ok()?;
        let mut buf = vec![0u8; size + 1];
        out.read_exact(&mut buf).ok()?;
        buf.pop();
        (kind == "blob").then(|| String::from_utf8_lossy(&buf).into_owned())
    }

    /// Hidden folders and the configured private prefixes are never served.
    pub fn allowed(&self, rel: &str) -> bool {
        let rel = rel.replace('\\', "/");
        let rel = rel.trim_start_matches('/');
        if rel.split('/').any(|p| p.starts_with('.')) {
            return false;
        }
        let with = format!("{rel}/");
        if !self.only.is_empty() && !self.only.iter().any(|p| with.starts_with(p.as_str())) {
            return false;
        }
        !self.private.iter().any(|p| with.starts_with(p.as_str())) || self.public.iter().any(|p| with.starts_with(p.as_str()))
    }

    pub fn path(&self, rel: &str) -> Option<PathBuf> {
        let p = self.root.join(rel).canonicalize().ok()?;
        let r = p.strip_prefix(&self.root).ok()?;
        self.allowed(&r.to_string_lossy()).then_some(p)
    }

    /// Full path, change time (where the system knows it) and size of a note on disk; None if
    /// there is no such note, or at a past commit.
    pub(super) fn stamp(&self, rel: &str) -> Option<(PathBuf, Option<SystemTime>, u64)> {
        if self.git.is_some() {
            return None;
        }
        // Most days of the log window may have no note: ask for the file before resolving its path.
        let known = self.found.borrow().get(rel).cloned();
        let m = match &known {
            Some(p) => p.metadata().ok()?,
            None => self.root.join(rel).metadata().ok()?,
        };
        let p = known.or_else(|| self.path(rel))?;
        Some((p, m.modified().ok(), m.len()))
    }

    pub fn read(&self, rel: &str) -> Option<Rc<String>> {
        self.text(rel).map(|t| t.text.clone())
    }

    /// A note with what was already made from it: the same one until the file changes.
    pub(super) fn text(&self, rel: &str) -> Option<Rc<Text>> {
        if let Some(hit) = self.cache.borrow().get(rel) {
            return hit.clone();
        }
        // The time is taken before reading: a write in between is noticed at the next build.
        let stamp = self.stamp(rel);
        let kept = stamp.as_ref().and_then(|(p, at, len)| {
            TEXTS.with(|c| c.borrow().get(p).filter(|k| (Some(k.0), k.1) == (*at, *len)).map(|k| k.2.clone()))
        });
        let text = match kept {
            None if stamp.is_some() || self.git.is_some() => self.read_fresh(rel).map(Text::new),
            kept => kept,
        };
        if let (Some((p, Some(at), len)), Some(text)) = (stamp, &text) {
            TEXTS.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() > 5000 {
                    c.clear();
                }
                c.insert(p, (at, len, text.clone()));
            });
        }
        self.cache.borrow_mut().insert(rel.to_string(), text.clone());
        text
    }

    /// Read a note without keeping its text (for passes over a whole folder).
    pub(super) fn read_fresh(&self, rel: &str) -> Option<Rc<String>> {
        let text = match &self.git {
            Some(g) => (self.allowed(rel) && !rel.contains("..")).then(|| Vault::read_at(g, rel)).flatten().map(Rc::new),
            None => self
                .path(rel)
                .filter(|p| p.is_file())
                .and_then(|p| std::fs::read(p).ok())
                .map(|b| Rc::new(String::from_utf8_lossy(&b).into_owned())),
        };
        // Windows line ends and a leading BOM would break `^…$` patterns and the first heading.
        text.map(|t| if t.starts_with('\u{feff}') || t.contains("\r\n") {
            Rc::new(t.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
        } else { t })
    }

    pub fn glob(&self, pattern: &str) -> Vec<String> {
        let Ok(p) = glob::Pattern::new(pattern) else { return vec![] };
        let opts = glob::MatchOptions { require_literal_separator: true, ..Default::default() };
        if let Some(g) = &self.git {
            return g.files.iter()
                .filter(|rel| rel.ends_with(".md") && !rel.split('/').any(|c| c.starts_with('.')) && self.allowed(rel) && p.matches_with(rel, opts))
                .cloned()
                .collect();
        }
        // Only walk below the fixed part of the pattern, and only as deep as it can match.
        let parts: Vec<&str> = pattern.split('/').collect();
        let fixed = parts[..parts.len() - 1].iter().take_while(|p| !p.contains(['*', '?', '['])).count();
        let depth = if pattern.contains("**") { usize::MAX } else { parts.len() - fixed };
        let mut out = self.notes(&parts[..fixed].join("/"), depth);
        out.retain(|rel| p.matches_with(rel, opts));
        out
    }

    /// Every note that may be served in `start` (a folder, "" for all), `depth` levels deep, sorted.
    /// Linked folders are followed, except out of the notes folder or back into a folder being walked.
    pub fn notes(&self, start: &str, depth: usize) -> Vec<String> {
        let mut out = vec![];
        if let Ok(real) = self.root.join(start).canonicalize() && real.starts_with(&self.root) {
            self.walk(start.trim_matches('/'), depth, &mut vec![real], &mut out);
        }
        out.sort();
        out
    }

    fn walk(&self, rel: &str, depth: usize, open: &mut Vec<PathBuf>, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(self.root.join(rel)).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let sub = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(kind) = entry.file_type() else { continue };
            let is_dir = kind.is_dir() || kind.is_symlink() && entry.path().is_dir();
            if !is_dir {
                if sub.ends_with(".md") && self.allowed(&sub) {
                    if kind.is_file() {
                        self.found.borrow_mut().insert(sub.clone(), open[open.len() - 1].join(&name));
                    }
                    out.push(sub);
                }
                continue;
            }
            let inside = format!("{sub}/");
            if depth <= 1 || !(self.allowed(&sub) || !name.starts_with('.') && self.public.iter().chain(&self.only).any(|p| p.starts_with(&inside))) {
                continue;
            }
            let real = if kind.is_symlink() {
                let Ok(real) = entry.path().canonicalize() else { continue };
                if !real.starts_with(&self.root) || open.iter().any(|o| o.starts_with(&real)) {
                    continue;
                }
                real
            } else {
                open[open.len() - 1].join(&name)
            };
            open.push(real);
            self.walk(&sub, depth - 1, open, out);
            open.pop();
        }
    }
}

