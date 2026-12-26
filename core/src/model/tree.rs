//! The map: nodes and steps, their percent from the bottom up, and the log lines and plan
//! items that belong to each.

use super::*;

thread_local! {
    /// The keywords of all nodes, compiled once and kept until one of them changes.
    static KEYWORDS: RefCell<Option<Rc<Keywords>>> = const { RefCell::new(None) };
}

pub fn slug(text: &str) -> String {
    static RX: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[^\w.]+").unwrap());
    let s = RX.replace_all(&text.to_lowercase(), "-").trim_matches('-').to_string();
    let s: String = s.chars().take(48).collect();
    if s.is_empty() { "x".into() } else { s }
}

/// Words that say nothing about what a step is about.
pub(super) const COMMON: &[&str] = &[
    "a", "an", "the", "and", "or", "of", "to", "in", "on", "at", "by", "for", "from", "with", "into", "about", "my", "your",
    "our", "this", "that", "is", "are", "be", "it", "its", "as", "up", "do", "some", "all",
];

/// What ties a step to the log: its section number ("13.2 Dot product" → 13.2), or its first
/// two telling words with whatever stands between them ("Read the paper on …" → Read the paper).
pub fn leaf_keyword(title: &str) -> String {
    static NUM: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*(\d+(?:\.\d+)+)").unwrap());
    if let Some(c) = NUM.captures(title) {
        return c[1].to_string();
    }
    let words = title_words(title);
    let telling: Vec<usize> = (0..words.len()).filter(|i| !COMMON.contains(&words[*i].to_lowercase().as_str())).take(2).collect();
    match (telling.first(), telling.last()) {
        (Some(a), Some(b)) => words[*a..=*b].join(" "),
        _ => words.join(" "),
    }
}

pub(super) fn title_words(title: &str) -> Vec<&str> {
    title.split(|c: char| c.is_whitespace() || ":(),·".contains(c))
        .map(|w| w.trim_matches(|c: char| "\"'“”‘’.;!?…*_".contains(c)))
        .filter(|w| w.contains(char::is_alphanumeric))
        .collect()
}

/// Steps whose keyword is the same although their titles differ use the whole title, or a
/// log line about one would show up under all of them.
pub(super) fn part_shared_keywords(nodes: &mut Obj) {
    /// a keyword's first title, and whether a different one came after it
    type Titles<'a> = (&'a str, bool);
    let leaf_key = |n: &Value| (n["leaf"] == true).then(|| n["keywords"][0].as_str().map(str::to_lowercase)).flatten();
    let mut seen: HashMap<String, Titles> = HashMap::new();
    for n in nodes.values() {
        if let Some(k) = leaf_key(n) {
            let title = n["title"].as_str().unwrap_or("");
            let (first, several) = seen.entry(k).or_insert((title, false));
            *several = *several || *first != title && first.to_lowercase() != title.to_lowercase();
        }
    }
    let shared: HashSet<String> = seen.into_iter().filter(|(_, (_, several))| *several).map(|(k, _)| k).collect();
    if shared.is_empty() {
        return;
    }
    for n in nodes.values_mut() {
        if leaf_key(n).is_some_and(|k| shared.contains(&k)) {
            n["keywords"] = json!([title_words(n["title"].as_str().unwrap_or("")).join(" ")]);
        }
    }
}

pub(super) struct Tree {
    nodes: Obj,
}

/// A node before it has its place in the tree.
struct Seed {
    slug: String,
    node: Obj,
    /// the seed it hangs from (None: the node whose children these are)
    under: Option<usize>,
}

impl Seed {
    fn new(node: Value) -> Seed {
        let node = obj(node);
        let named = |k: &str| node.get(k).and_then(Value::as_str);
        let slug = slug(named("id").filter(|s| !s.is_empty()).or_else(|| named("title")).unwrap_or(""));
        let mut full = Obj::new();
        for key in ["children", "keywords", "happened", "next"] {
            full.insert(key.into(), json!([]));
        }
        full.extend(node);
        Seed { slug, node: full, under: None }
    }
}

impl Tree {
    fn add(&mut self, parent: Option<&str>, seed: &Seed) -> String {
        let base = match parent {
            Some(p) => format!("{p}/{}", seed.slug),
            None => seed.slug.clone(),
        };
        let (mut nid, mut k) = (base.clone(), 2);
        while self.nodes.contains_key(&nid) {
            nid = format!("{base}-{k}");
            k += 1;
        }
        let mut full = seed.node.clone();
        full.insert("id".into(), json!(nid));
        full.insert("parent".into(), json!(parent));
        self.nodes.insert(nid.clone(), Value::Object(full));
        if let Some(p) = parent
            && let Some(ch) = self.nodes[p]["children"].as_array_mut() {
                ch.push(json!(nid));
            }
        nid
    }

    fn get(&self, id: &str) -> &Value {
        &self.nodes[id]
    }
}

pub(super) fn obj(v: Value) -> Obj {
    match v {
        Value::Object(m) => m,
        _ => Obj::new(),
    }
}

/// A checklist item's title. With `title_max` set (long log-style items), a leading
/// `**bold**` part is the title, and the result is cut to that many characters.
pub(super) fn short_title(text: &str, max: Option<usize>) -> String {
    let Some(max) = max.filter(|m| *m > 1) else { return md::plain(text) };
    let t = text.trim_start();
    let lead = t.strip_prefix("**").and_then(|r| r.find("**").map(|e| &r[..e]));
    let title = md::plain(lead.unwrap_or(t)).trim_end_matches([':', ' ', '.']).to_string();
    if title.chars().count() <= max {
        title
    } else {
        let cut: String = title.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

fn build_children(ctx: &Ctx, spec: &Value, parent: &str, tree: &mut Tree) -> Result<(), String> {
    let title = tree.get(parent)["title"].as_str().unwrap_or("").to_string();
    let seeds = if s(spec, "kind") == Some("files") {
        Rc::new(children(ctx, spec, &title)) // depends on the folder, not on one note
    } else {
        ctx.kept_for("children", spec, &title, || children(ctx, spec, &title))
    };
    let mut ids: Vec<String> = vec![];
    for seed in seeds.as_ref().as_ref().map_err(String::clone)? {
        let id = tree.add(Some(seed.under.map_or(parent, |i| &ids[i])), seed);
        ids.push(id);
    }
    Ok(())
}

/// The nodes that one `children` entry gives to the node called `parent_title`.
fn children(ctx: &Ctx, spec: &Value, parent_title: &str) -> Result<Vec<Seed>, String> {
    let file = s(spec, "file");
    let mut out: Vec<Seed> = vec![];
    match s(spec, "kind").unwrap_or("") {
        "checklist" => {
            let Some(body) = ctx.body(spec) else { return Ok(out) };
            let mut groups: Vec<(String, Vec<md::CheckItem>)> = vec![];
            for item in md::checklist(&body) {
                let key = item.path.last().cloned().unwrap_or_else(|| parent_title.to_string());
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some(g) => g.1.push(item),
                    None => groups.push((key, vec![item])),
                }
            }
            static PAREN: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(r"\s*\(.*?\)\s*$").unwrap());
            // One group with no heading of its own: leaves hang straight off the parent.
            let flat = groups.len() == 1 && groups[0].0 == parent_title;
            for (heading, items) in groups {
                let done = items.iter().filter(|i| i.done && !i.dropped).count();
                let total = items.iter().filter(|i| !i.dropped).count();
                let mut under = None;
                if !flat {
                    under = Some(out.len());
                    out.push(Seed::new(json!({
                    "title": PAREN.replace(&heading, "").to_string(), "note": file, "anchor": heading,
                    "metric": { "value": done, "target": total, "pct": (total > 0).then_some(done as f64 / total as f64),
                                "text": format!("{done}/{total}") },
                    })));
                }
                for item in items {
                    let title = short_title(&item.text, n(spec, "title_max").map(|v| v as usize));
                    out.push(Seed { under, ..Seed::new(json!({
                        "title": title, "leaf": true, "done": (!item.dropped).then_some(item.done), "note": file,
                        "keywords": [leaf_keyword(&title)],
                    })) });
                }
            }
        }
        "list" => {
            let Some(body) = ctx.body(spec) else { return Ok(out) };
            let rx = ctx.re(s(spec, "pattern").ok_or("missing pattern")?)?;
            let smax = n(spec, "stage_max").filter(|v| *v != 0.0).unwrap_or(1.0);
            let done_rx = s(spec, "done").map(|p| ctx.re(p)).transpose()?;
            for line in body.lines() {
                let Some(h) = match_start(&rx, line) else { continue };
                let title = md::plain(h.get("title").unwrap_or(line));
                let title = title.trim_matches(|c| c == ' ' || c == '·').to_string();
                let stage = h.num("stage");
                let finished = done_rx.as_ref().is_some_and(|d| d.is_match(line).unwrap_or(false));
                let p = if finished { Some(1.0) } else { stage.map(|st| st / smax) };
                let parts: Vec<String> =
                    line.trim_start_matches(['-', ' ']).split(" · ").map(md::plain).collect();
                let next = match h.get("next") {
                    Some(d) if !d.is_empty() => json!([{ "date": d, "text": format!("review {title}"), "source": file }]),
                    _ => json!([]),
                };
                let text = if finished {
                    "done".to_string()
                } else if stage.is_some() {
                    format!("stage {}/{}", fmt(stage), fmt(Some(smax)))
                } else {
                    String::new()
                };
                out.push(Seed::new(json!({
                    "title": title, "leaf": true, "note": file, "anchor": s(spec, "section"),
                    "metric": { "value": stage, "target": smax, "pct": p, "text": text },
                    "details": parts[1..], "next": next, "keywords": [leaf_keyword(&title)],
                })));
            }
        }
        "files" => {
            static DATED: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(r"^(\d{4}-\d{2}-\d{2})\s*(.*)").unwrap());
            for rel in ctx.glob(spec, s(spec, "glob").ok_or("missing glob")?)? {
                let stem = Path::new(&rel).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let (date, title) = match DATED.captures(&stem) {
                    Some(c) => (Some(c[1].to_string()), c[2].to_string()),
                    None => (None, stem.clone()),
                };
                let kw = if spec.get("match_log").and_then(Value::as_bool).unwrap_or(false) {
                    json!([leaf_keyword(&title)])
                } else {
                    json!([])
                };
                out.push(Seed::new(json!({ "title": title, "leaf": true, "note": rel, "date": date, "keywords": kw })));
            }
        }
        "table" => {
            let Some(body) = ctx.body(spec) else { return Ok(out) };
            let Some(table) = ctx.table(spec, &body) else { return Ok(out) };
            let (tcol, dcol) = (u(spec, "title_col", 1), u(spec, "detail_col", 2));
            for row in table.iter().skip(1) {
                if row.len() <= tcol {
                    continue;
                }
                let details: Vec<String> = row.get(dcol).map(|c| vec![md::plain(c)]).unwrap_or_default();
                out.push(Seed::new(json!({
                    "title": md::plain(&row[tcol]), "leaf": true, "note": file,
                    "anchor": s(spec, "section"), "date": md::plain(&row[0]), "details": details,
                })));
            }
        }
        other => return Err(format!("unknown children kind: {other}")),
    }
    Ok(out)
}

/// Percent and size bottom-up. A `calm` node (a hobby, say) and everything under it is
/// shown in a neutral colour and does not pull its parent's percent down. A percent that
/// leaves out parts without data says so in `measured`: [parts with data, all parts].
pub(super) fn rollup(nodes: &mut Obj, id: &str, calm_in: bool) -> (Option<f64>, u64) {
    let calm = calm_in || nodes[id].get("calm").and_then(Value::as_bool).unwrap_or(false);
    let kids = nodes[id]["children"].take(); // back in its place below
    let (mut known, mut size) = (vec![], 1u64);
    let (mut with, mut all) = (0, 0);
    for k in kids.as_array().into_iter().flatten().filter_map(Value::as_str) {
        let own_calm = nodes[k].get("calm").and_then(Value::as_bool).unwrap_or(false);
        let (p, sz) = rollup(nodes, k, calm);
        if calm || !own_calm {
            known.extend(p);
            if nodes[k]["leaf"] != true {
                all += 1;
                with += p.is_some() as u32;
            }
        }
        size += sz;
    }
    let node = nodes[id].as_object_mut().unwrap();
    node.insert("children".into(), kids);
    node.insert("calm".into(), json!(calm));
    let mut own = node.get("metric").and_then(|m| m.get("pct")).and_then(Value::as_f64);
    if own.is_none() && node.get("leaf") == Some(&Value::Bool(true)) {
        own = node.get("done").and_then(Value::as_bool).map(|d| if d { 1.0 } else { 0.0 });
    }
    let p = own.or_else(|| (!known.is_empty()).then(|| known.iter().sum::<f64>() / known.len() as f64));
    if own.is_none() && p.is_some() && with < all {
        node.insert("measured".into(), json!([with, all]));
    }
    node.insert("pct".into(), json!(p));
    node.insert("size".into(), json!(size));
    (p, size)
}

pub(super) fn keywords(node: &Value) -> impl Iterator<Item = &str> {
    node["keywords"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|k| k.chars().count() >= 3)
}

/// One keyword as a pattern, still without a look at where it begins and ends. A title is
/// matched word by word: "Chain rule: basics" also finds "chain rule (basics)".
pub(super) fn loose(k: &str, leaf: bool) -> String {
    if !leaf {
        return regex::escape(k);
    }
    k.split(' ').map(regex::escape).collect::<Vec<_>>().join(r#"[\s:(),·'"/*_.;!?…–—-]+"#)
}

/// A keyword and where it may stand: at the start of a word ("art" is not in "started").
struct Key { rx: regex::Regex, first: char, last: char, whole: bool }

impl Key {
    /// In a step's own title, endings are fine on longer words ("report" finds "reports"), not
    /// on short ones ("art" would find "article"). Keywords from the config may always go on.
    fn new(k: &str, leaf: bool) -> Key {
        Key {
            rx: regex::RegexBuilder::new(&loose(k, leaf)).case_insensitive(true).build().expect("escaped keyword"),
            first: k.chars().next().unwrap_or(' '), last: k.chars().last().unwrap_or(' '),
            whole: leaf && k.rsplit(' ').next().is_some_and(|w| w.chars().count() < 5),
        }
    }

    fn is_in(&self, text: &str) -> bool {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let mut from = 0;
        while let Some(m) = self.rx.find_at(text, from) {
            let before = text[..m.start()].chars().next_back();
            let mut after = text[m.end()..].chars();
            let next = after.next();
            let starts = !word(self.first) || before.is_none_or(|c| !word(c) && !(self.first.is_ascii_digit() && c == '.'));
            let ends = if self.last.is_ascii_digit() {
                // 13.2 is neither in 13.25 nor in 13.2.1
                next.is_none_or(|c| !c.is_ascii_digit() && !(c == '.' && after.next().is_some_and(|d| d.is_ascii_digit())))
            } else {
                !(self.whole && word(self.last)) || next.is_none_or(|c| !word(c))
            };
            if starts && ends {
                return true;
            }
            from = m.start() + text[m.start()..].chars().next().map_or(1, char::len_utf8);
        }
        false
    }
}

/// What a node is looked for by: whether it is a step (their keywords are matched more
/// strictly), and its keywords.
type KeyList<'a> = (bool, Vec<&'a str>);

fn key_list(node: &Value) -> Option<KeyList<'_>> {
    let keys: Vec<&str> = keywords(node).collect();
    (!keys.is_empty()).then(|| (node["leaf"] == true, keys))
}

/// The keywords of all nodes together, and which of them each text was found to hold.
struct Keywords {
    lists: Vec<(bool, Vec<String>)>,
    set: regex::RegexSet,
    /// compiled when some text comes close to one of the list
    keys: Vec<std::cell::OnceCell<Vec<Key>>>,
    seen: RefCell<HashMap<String, Rc<[usize]>>>,
}

impl Keywords {
    fn new(lists: &BTreeSet<KeyList>) -> Keywords {
        let any = lists.iter().map(|(leaf, keys)| keys.iter().map(|k| loose(k, *leaf)).collect::<Vec<_>>().join("|"));
        Keywords {
            set: regex::RegexSetBuilder::new(any).case_insensitive(true).size_limit(1 << 28).dfa_size_limit(1 << 25).build().expect("escaped keywords"),
            lists: lists.iter().map(|(leaf, keys)| (*leaf, keys.iter().map(|k| k.to_string()).collect())).collect(),
            keys: lists.iter().map(|_| Default::default()).collect(),
            seen: RefCell::default(),
        }
    }

    fn are(&self, lists: &BTreeSet<KeyList>) -> bool {
        self.lists.len() == lists.len() && self.lists.iter().zip(lists).all(|(a, b)| a.0 == b.0 && a.1 == b.1)
    }

    /// The lists that `text` holds a keyword of: one pass for all of them, then a closer look.
    fn found_in(&self, text: &str) -> Rc<[usize]> {
        let mut seen = self.seen.borrow_mut();
        if let Some(hit) = seen.get(text) {
            return hit.clone();
        }
        if seen.len() >= 20_000 {
            seen.clear(); // lines that were edited or are out of the log window by now
        }
        let hit: Rc<[usize]> = self.set.matches(text).into_iter().filter(|i| {
            let (leaf, list) = &self.lists[*i];
            self.keys[*i].get_or_init(|| list.iter().map(|k| Key::new(k, *leaf)).collect()).iter().any(|k| k.is_in(text))
        }).collect();
        seen.insert(text.to_string(), hit.clone());
        hit
    }
}

/// The log lines and the open plan items from today on that belong to each list of keywords.
struct Mentions<'a> {
    all: Rc<Keywords>,
    log: Vec<Vec<(&'a Day, &'a Line)>>,
    plan: Vec<Vec<&'a PlanItem>>,
}

fn mentions<'a>(ctx: &'a Ctx, nodes: &Obj) -> Mentions<'a> {
    let lists: BTreeSet<KeyList> = nodes.values().filter_map(key_list).collect();
    let all = KEYWORDS.with(|c| {
        let mut c = c.borrow_mut();
        match &*c {
            Some(k) if k.are(&lists) => k.clone(),
            _ => c.insert(Rc::new(Keywords::new(&lists))).clone(),
        }
    });
    let mut m = Mentions { all: all.clone(), log: vec![vec![]; lists.len()], plan: vec![vec![]; lists.len()] };
    for (day, line) in ctx.entries() {
        for i in all.found_in(&line.text).iter() {
            m.log[*i].push((day, line));
        }
    }
    for p in ctx.plan.iter().filter(|p| p.date >= ctx.today && !p.done && !p.dropped) {
        for i in all.found_in(&p.text).iter() {
            m.plan[*i].push(p);
        }
    }
    m
}

fn attach_log(m: &Mentions, node: &mut Value) {
    let Some((leaf, keys)) = key_list(node) else { return };
    // the lists are in the order of the set they came from
    let place = m.all.lists.binary_search_by(|(l, k)| l.cmp(&leaf).then_with(|| k.iter().map(String::as_str).cmp(keys.iter().copied())));
    let Ok(at) = place else { return };
    let log = &m.log[at];
    let from = log.len().saturating_sub(if leaf { 12 } else { 40 });
    node["happened"] = log[from..].iter().rev()
        .map(|(day, l)| json!({ "date": iso(day.date), "time": l.time, "text": l.text, "source": day.source }))
        .collect();
    let mut seen = HashSet::new();
    let planned = m.plan[at].iter().filter(|p| seen.insert((p.date, p.text.as_str()))).take(8)
        .map(|p| json!({ "date": iso(p.date), "text": p.text, "source": p.source }));
    if let Some(next) = node["next"].as_array_mut() {
        next.extend(planned);
        next.sort_by(|a, b| a["date"].as_str().unwrap_or("").cmp(b["date"].as_str().unwrap_or("")));
    }
}

pub fn build_tree(ctx: &Ctx) -> (Obj, Option<String>, Vec<String>) {
    let mut tree = Tree { nodes: Obj::new() };
    let mut root: Option<String> = None;
    let mut by_cfg: HashMap<String, String> = HashMap::new();
    let mut problems = vec![];
    // Several goals side by side: the notes folder itself is the top, without a percent of
    // its own (an average over unrelated goals says nothing).
    let tops = list(ctx.cfg, "node").into_iter().filter(|n| s(n, "title").is_some() && s(n, "parent").is_none()).count();
    let shared = (tops > 1).then(|| {
        let folder = ctx.vault.root.file_name().map(|f| f.to_string_lossy().into_owned());
        let title = s(ctx.cfg, "title").map(String::from).or(folder).unwrap_or("Atlas".into());
        tree.add(None, &Seed::new(json!({ "id": "all", "title": title })))
    });
    root.clone_from(&shared);
    for spec in list(ctx.cfg, "node") {
        let Some(title) = s(spec, "title") else {
            problems.push("a [[node]] without a title was skipped".into());
            continue;
        };
        let parent = match s(spec, "parent") {
            Some(p) => by_cfg.get(p).cloned(),
            None => shared.clone(),
        };
        if s(spec, "parent").is_some() && parent.is_none() {
            problems.push(format!("node {title:?}: parent {:?} not found (define parents first)", s(spec, "parent").unwrap()));
        }
        let id = tree.add(parent.as_deref(), &Seed::new(json!({
            "id": s(spec, "id"), "title": title, "note": s(spec, "note"), "summary": s(spec, "summary"),
            "keywords": spec.get("keywords").cloned().unwrap_or(json!([])), "icon": s(spec, "icon"),
            "calm": spec.get("calm").and_then(Value::as_bool).unwrap_or(false),
        })));
        if let Some(note) = s(spec, "note").filter(|n| ctx.vault.read(n).is_none()) {
            ctx.warn(format!("{note}: no such note (moved, renamed, or private)"));
        }
        let lost = ctx.lost.get();
        let m = metric(ctx, spec.get("metric"));
        if let Some(e) = m.get("error").and_then(Value::as_str) {
            problems.push(format!("node {title:?}: {e}"));
        }
        for p in m.get("parts").and_then(Value::as_array).into_iter().flatten() {
            if let Some(e) = p["error"].as_str() {
                problems.push(format!("node {title:?} part {:?}: {e}", p["name"].as_str().unwrap_or("")));
            }
        }
        tree.nodes[&id]["metric"] = m;
        by_cfg.insert(s(spec, "id").unwrap_or(title).to_string(), id.clone());
        root.get_or_insert(id.clone());
        for ch in list(spec, "children") {
            if let Err(e) = build_children(ctx, ch, &id, &mut tree) {
                problems.push(format!("node {title:?} children: {e}"));
                ctx.lost.set(ctx.lost.get() + 1);
            }
        }
        if ctx.lost.get() > lost || tree.nodes[&id]["metric"]["error"].is_string() {
            tree.nodes[&id]["lost"] = json!(true);
        }
    }
    part_shared_keywords(&mut tree.nodes);
    let mentions = mentions(ctx, &tree.nodes);
    for node in tree.nodes.values_mut() {
        if node["leaf"] != true && !s(node, "summary").is_some_and(|s| !s.is_empty())
            && let Some(text) = s(node, "note").and_then(|n| ctx.vault.text(n)) {
                let summary = ctx.kept(&text, "summary", "", || md::first_paragraph(md::frontmatter(&text).1, 400));
                node["summary"] = json!(*summary);
            }
        attach_log(&mentions, node);
    }
    if let Some(r) = &root {
        rollup(&mut tree.nodes, r, false);
        if shared.is_some() {
            tree.nodes[r]["pct"] = Value::Null;
        }
    }
    (tree.nodes, root, problems)
}

