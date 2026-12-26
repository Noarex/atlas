//! Local HTTP server: serves the interface and a JSON API. Data is rebuilt in
//! the background whenever a note changes (file watcher), so requests are
//! instant; `/api/data?tag=…&wait=25` long-polls until something changes.

use crate::{config, model, snapshot, spec::s};
use notify::{RecursiveMode, Watcher};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};
use tiny_http::{Header, Request, Response};

pub struct Shared {
    cfg_path: PathBuf,
    cfg: RwLock<Value>,
    state: Mutex<State>,
    changed: Condvar,
    names: Mutex<(Option<Instant>, HashMap<String, String>)>,
    allowed_hosts: Vec<String>,
    /// Why the last config edit was not applied (the previous config stays in use).
    cfg_error: Mutex<Option<String>>,
    history_saved: Mutex<Option<Instant>>,
    kept: Mutex<Kept>,
    unsaved: AtomicBool,
}

/// The progress history in memory, read again only when the file was written by someone else
/// (`atlas backfill`), and turned into bytes only when it changed.
#[derive(Default)]
struct Kept {
    stamp: Option<(std::time::SystemTime, u64)>,
    all: crate::history::History,
    bytes: Arc<Vec<u8>>,
}

fn stamp(p: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = p.metadata().ok()?;
    Some((m.modified().ok()?, m.len()))
}

#[derive(Default)]
struct State {
    tag: String,
    body: Arc<Vec<u8>>,
    history: Arc<Vec<u8>>,
}

fn tag_of(bytes: &[u8]) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn now() -> chrono::NaiveDateTime {
    crate::now()
}

impl Shared {
    fn rebuild(&self) {
        let cfg = self.cfg.read().unwrap().clone();
        let mut data = snapshot(&cfg, now());
        if let Some(e) = self.cfg_error.lock().unwrap().as_ref()
            && let Some(p) = data["problems"].as_array_mut()
        {
            p.insert(0, json!(format!("config edit not applied, still using the last good one: {e}")));
        }
        if let Some(p) = data["problems"].as_array_mut() {
            p.extend(exposure(&cfg).into_iter().map(Value::from));
        }
        // Keep a dated record of progress (not when the clock is pinned for a demo).
        let hfile = crate::history::path(&self.cfg_path);
        let mut kept = self.kept.lock().unwrap();
        let mut changed = false;
        let now_at = stamp(&hfile);
        if kept.bytes.is_empty() || now_at != kept.stamp {
            // Today's record from memory may be newer than the file (it is saved every 30 s).
            let last = kept.all.iter().next_back().map(|(d, v)| (d.clone(), v.clone()));
            kept.all = crate::history::load(&hfile);
            kept.stamp = now_at;
            if let Some((d, v)) = last && kept.all.contains_key(&d) {
                kept.all.insert(d, v);
            }
            changed = true;
        }
        if std::env::var_os("ATLAS_NOW").is_none() && let Some(date) = data["today"]["date"].as_str().map(String::from) {
            let day = crate::history::record(&data, &kept.all, &date);
            if crate::history::put(&mut kept.all, &date, day) {
                changed = true;
                self.unsaved.store(true, Ordering::Relaxed);
            }
            // The whole file is written each time, so not on every keystroke or synced note:
            // a skipped save is made up by a later rebuild (there is one every minute).
            if self.unsaved.load(Ordering::Relaxed) && self.may_save_history() {
                match crate::history::save(&hfile, &kept.all) {
                    Ok(()) => {
                        self.unsaved.store(false, Ordering::Relaxed);
                        kept.stamp = stamp(&hfile);
                    }
                    Err(e) => {
                        if let Some(p) = data["problems"].as_array_mut() {
                            p.push(json!(format!("cannot write the progress history: {e}")));
                        }
                    }
                }
            }
        }
        // The history only grows, so it is served on its own and fetched again when its tag changes.
        if changed {
            kept.bytes = Arc::new(serde_json::to_vec(&kept.all).unwrap_or_default());
        }
        let hist = kept.bytes.clone();
        drop(kept);
        data["history_tag"] = json!(tag_of(&hist));
        data["config_path"] = json!(self.cfg_path.display().to_string());
        let generated = data.as_object_mut().and_then(|o| o.remove("generated"));
        // The tag covers everything but the time; both go in front of the bytes already written.
        let bytes = serde_json::to_vec(&data).unwrap_or_default();
        let tag = tag_of(&bytes);
        let mut st = self.state.lock().unwrap();
        if st.tag != tag {
            let mut body = format!("{{\"generated\":{},\"tag\":\"{tag}\",", generated.unwrap_or(Value::Null)).into_bytes();
            body.extend_from_slice(bytes.get(1..).unwrap_or(b"}"));
            st.tag = tag;
            st.body = Arc::new(body);
            st.history = hist;
            self.changed.notify_all();
        }
    }

    fn may_save_history(&self) -> bool {
        let mut last = self.history_saved.lock().unwrap();
        let due = last.is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
        if due {
            *last = Some(Instant::now());
        }
        due
    }

    fn vault(&self) -> model::Vault {
        let cfg = self.cfg.read().unwrap();
        model::vault_of(&cfg)
    }

    /// Wikilink target → note path (by file name or by path without `.md`).
    fn resolve(&self, name: &str) -> Option<String> {
        let mut names = self.names.lock().unwrap();
        if names.0.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            let mut index = HashMap::new();
            let mut notes = self.vault().notes("", usize::MAX);
            // two notes with one name: the one closer to the top wins
            notes.sort_by_key(|rel| rel.matches('/').count());
            for rel in notes {
                let no_ext = rel.strip_suffix(".md").unwrap_or(&rel).to_lowercase();
                let stem = no_ext.rsplit('/').next().unwrap_or(&no_ext).to_string();
                index.entry(stem).or_insert(rel.clone());
                index.insert(no_ext, rel);
            }
            *names = (Some(Instant::now()), index);
        }
        let key = name.trim().trim_end_matches(".md").to_lowercase();
        names.1.get(&key).cloned()
    }
}

// ------------------------------------------------------------------ watching
fn watch(shared: Arc<Shared>) {
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = match notify::recommended_watcher(tx) {
        Ok(w) => Some(w),
        Err(e) => {
            eprintln!("atlas: file watching unavailable ({e}); refreshing every 60s");
            None
        }
    };
    let watched = |shared: &Shared, w: &mut Option<notify::RecommendedWatcher>| -> (PathBuf, Option<PathBuf>) {
        let cfg = shared.cfg.read().unwrap();
        let vault = PathBuf::from(s(&cfg, "vault").unwrap_or("."));
        let vault = vault.canonicalize().unwrap_or(vault);
        let theme = cfg.pointer("/theme/follow").and_then(Value::as_str).map(PathBuf::from);
        if let Some(w) = w.as_mut() {
            if let Err(e) = w.watch(&vault, RecursiveMode::Recursive) {
                eprintln!("atlas: cannot watch {}: {e}", vault.display());
            }
            for f in [Some(shared.cfg_path.clone()), theme.clone()].into_iter().flatten() {
                if let Some(dir) = f.parent() {
                    let _ = w.watch(dir, RecursiveMode::NonRecursive);
                }
            }
        }
        (vault, theme)
    };
    let (mut vault, mut theme) = watched(&shared, &mut watcher);
    let mut built = Instant::now();
    loop {
        // counted from the last rebuild: unrelated writes must not push the minute check back
        let first = match rx.recv_timeout(Duration::from_secs(60).saturating_sub(built.elapsed())) {
            Ok(ev) => Some(ev),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_secs(60));
                None
            }
        };
        let timed_out = first.is_none() || built.elapsed() >= Duration::from_secs(60);
        // Only writes count. Reading notes raises open/close events, and the rebuild itself
        // reads every note: reacting to those would rebuild forever.
        let is_write = |e: &notify::Event| !matches!(e.kind, notify::EventKind::Access(_));
        let mut events: Vec<notify::Event> = first.into_iter().flatten().filter(is_write).collect();
        if !events.is_empty() {
            // let a burst of writes (git pull, sync) settle
            let until = Instant::now() + Duration::from_millis(300);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                match rx.recv_timeout(left) {
                    Ok(Ok(ev)) if is_write(&ev) => events.push(ev),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        }
        let notes = shared.vault();
        let paths: Vec<&PathBuf> = events.iter().flat_map(|e| e.paths.iter()).collect();
        let config_changed = paths.iter().any(|p| **p == shared.cfg_path);
        let relevant = timed_out
            || events.iter().any(|e| e.need_rescan())
            || config_changed
            || paths.iter().any(|p| {
                Some(*p) == theme.as_ref()
                    || p.strip_prefix(&vault).is_ok_and(|rel| {
                        let r = rel.to_string_lossy();
                        notes.allowed(&r) && (r.ends_with(".md") || p.is_dir() || !p.exists())
                    })
            });
        if config_changed {
            match config::load(&shared.cfg_path) {
                Ok(cfg) => {
                    *shared.cfg.write().unwrap() = cfg;
                    *shared.cfg_error.lock().unwrap() = None;
                    (vault, theme) = watched(&shared, &mut watcher);
                    eprintln!("atlas: config reloaded");
                }
                Err(e) => {
                    eprintln!("atlas: config not reloaded: {e}");
                    *shared.cfg_error.lock().unwrap() = Some(e);
                }
            }
        }
        if relevant {
            built = Instant::now();
            // A panic here would end this thread and leave an old page that still says "live".
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shared.rebuild())).is_err() {
                eprintln!("atlas: rebuild failed, still serving the last good page");
            }
        }
    }
}

// ------------------------------------------------------------------ access
/// What other devices can reach without a key. A VPN such as Tailscale (100.64.0.0/10,
/// fd7a:115c:a1e0::/48) already decides who gets in; a home or public network does not.
pub fn exposure(cfg: &Value) -> Vec<String> {
    let key = s(&cfg["server"], "key").is_some_and(|k| !k.is_empty());
    crate::spec::list(&cfg["server"], "hosts").into_iter().filter_map(Value::as_str).filter_map(|h| {
        let open = || format!("[server] everyone on the network of {h} can read these notes; set key = \"…\" to ask for a password");
        let Ok(ip) = h.trim_matches(['[', ']']).parse::<std::net::IpAddr>() else {
            return (!key && h != "localhost").then(open);
        };
        if ip.is_unspecified() {
            return Some(format!("[server] hosts: {h:?} listens everywhere but answers to no name; list the exact addresses instead"));
        }
        let vpn = match ip {
            std::net::IpAddr::V4(v) => v.octets()[0] == 100 && v.octets()[1] & 0xc0 == 64,
            std::net::IpAddr::V6(v) => v.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        };
        (!key && !ip.is_loopback() && !vpn).then(open)
    }).collect()
}

/// Equal without telling, through the time it takes, how much of it was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// Hex form of the key: safe in a cookie whatever characters it has.
fn cookie_of(key: &str) -> String {
    key.bytes().map(|b| format!("{b:02x}")).collect()
}

enum Access { Yes, SetCookie(String), No }

/// Sent by this computer itself, not by another device or through a proxy.
fn is_here(req: &Request) -> bool {
    let passed_on = ["Forwarded", "X-Forwarded-For", "X-Real-IP", "Via"].iter().any(|h| head(req, h).is_some());
    req.remote_addr().is_some_and(|a| a.ip().is_loopback()) && !passed_on
}

fn head(req: &Request, name: &str) -> Option<String> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
}

/// `POST /api/tick {path, line, seen, done}`: mark one task. Off unless the config allows it,
/// and from another device only when a key guards the page.
fn tick(shared: &Shared, req: &mut Request) -> Result<(), (u16, String)> {
    let cfg = shared.cfg.read().unwrap().clone();
    let no = |code: u16, why: &str| Err((code, why.to_string()));
    if !model::editable(&cfg) {
        return no(403, "read-only: ticking needs edit = true under [server]");
    }
    // Another website open in the same browser can send a form here, but not this header,
    // and the browser names the site it comes from.
    let host = head(req, "Host").unwrap_or_default();
    let foreign = head(req, "Origin").is_some_and(|o| !o.eq_ignore_ascii_case(&format!("http://{host}")));
    if foreign || head(req, "X-Atlas").as_deref() != Some("tick") {
        return no(403, "not sent by the Atlas page");
    }
    if !is_here(req) && s(&cfg["server"], "key").is_none_or(str::is_empty) {
        return no(403, "ticking from another device needs a key under [server]");
    }
    let mut body = String::new();
    if std::io::Read::read_to_string(&mut std::io::Read::take(req.as_reader(), 64 * 1024), &mut body).is_err() {
        return no(400, "unreadable request");
    }
    let v: Value = serde_json::from_str(&body).unwrap_or_default();
    let (Some(path), Some(line), Some(seen), Some(done)) = (v["path"].as_str(), v["line"].as_u64(), v["seen"].as_str(), v["done"].as_bool()) else {
        return no(400, "incomplete request");
    };
    // one at a time: two quick ticks must not read and write over each other
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    crate::tick::set(&model::vault_of(&cfg), path, line as usize, seen, done)
}

/// With `[server] key` set, other devices need it once (`/?key=…`), then a cookie remembers.
/// This computer needs none, unless the request was passed on by a proxy.
fn access(shared: &Shared, req: &Request, q: &HashMap<String, String>) -> Access {
    let cfg = shared.cfg.read().unwrap();
    let Some(key) = s(&cfg["server"], "key").filter(|k| !k.is_empty()) else { return Access::Yes };
    if is_here(req) {
        return Access::Yes;
    }
    let want = cookie_of(key);
    if head(req, "Cookie").is_some_and(|c| c.split(';').filter_map(|p| p.trim().strip_prefix("atlas_key=")).any(|v| same(v, &want))) {
        return Access::Yes;
    }
    if q.get("key").is_some_and(|k| same(k, key)) { Access::SetCookie(want) } else { Access::No }
}

// ------------------------------------------------------------------ http
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or(()) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query(url: &str) -> (String, HashMap<String, String>) {
    let (path, q) = url.split_once('?').unwrap_or((url, ""));
    let params = q
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect();
    (decode(path), params)
}

fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

/// Notes are shown as text, but if markup ever slipped through, this keeps it from loading or
/// sending anything. `ipc:` is the desktop app's own channel.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
    connect-src 'self' ipc: http://ipc.localhost; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn send(req: Request, code: u16, ctype: &str, body: Vec<u8>, extra: &[(&str, &str)]) {
    // Phones on a slow link: the data is mostly text and shrinks to about a quarter.
    let away = req.remote_addr().is_some_and(|a| !a.ip().is_loopback());
    let gzip = body.len() > 1024 && away
        && req.headers().iter().any(|h| h.field.equiv("Accept-Encoding") && h.value.as_str().contains("gzip"));
    let packed = if gzip {
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&body).and_then(|_| z.finish()).ok()
    } else {
        None
    };
    let gzip = packed.is_some();
    let mut r = Response::from_data(packed.unwrap_or(body))
        .with_status_code(code)
        .with_header(header("Content-Type", ctype))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header("Content-Security-Policy", CSP));
    if gzip {
        r = r.with_header(header("Content-Encoding", "gzip"));
    }
    for (k, v) in extra {
        r = r.with_header(header(k, v));
    }
    let _ = req.respond(r);
}

fn send_json(req: Request, code: u16, v: &Value) {
    send(req, code, "application/json; charset=utf-8", serde_json::to_vec(v).unwrap_or_default(), &[]);
}

const INDEX: &str = include_str!("../../web/dist/index.html");
const APP: &str = include_str!("../../web/dist/app.js");
const STYLE: &str = include_str!("../../web/dist/style.css");

fn asset(name: &str) -> Option<(&'static str, Vec<u8>)> {
    let ctype = match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => return None,
    };
    if let Some(dir) = std::env::var_os("ATLAS_WEB_DIR") {
        if name.contains("..") {
            return None;
        }
        return std::fs::read(Path::new(&dir).join(name)).ok().map(|b| (ctype, b));
    }
    let body = match name {
        "index.html" => INDEX,
        "app.js" => APP,
        "style.css" => STYLE,
        _ => return None,
    };
    Some((ctype, body.as_bytes().to_vec()))
}

fn handle(shared: &Shared, mut req: Request) {
    // DNS-rebinding guard: only answer to the names we listen on
    let host = req.headers().iter().find(|h| h.field.equiv("Host")).map(|h| h.value.as_str().to_lowercase());
    if !host.as_deref().is_some_and(|h| shared.allowed_hosts.iter().any(|a| a == h)) {
        return send(req, 403, "text/plain", b"unknown host".to_vec(), &[]);
    }
    let (path, q) = query(req.url());
    let write = *req.method() == tiny_http::Method::Post && path == "/api/tick";
    if !write && *req.method() != tiny_http::Method::Get {
        return send(req, 405, "text/plain", b"read-only".to_vec(), &[]);
    }
    match access(shared, &req, &q) {
        Access::Yes => {}
        // On to the page without the key in its address.
        Access::SetCookie(v) => {
            let cookie = format!("atlas_key={v}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict");
            return send(req, 303, "text/plain", vec![], &[("Set-Cookie", &cookie), ("Location", "/")]);
        }
        Access::No => {
            std::thread::sleep(Duration::from_millis(500)); // guessing stays slow
            return send(req, 401, "text/plain; charset=utf-8", b"This Atlas asks for its key: open /?key=<the key from [server] in atlas.toml>".to_vec(), &[]);
        }
    }
    if write {
        return match tick(shared, &mut req) {
            Ok(()) => send_json(req, 200, &json!({ "ok": true })),
            Err((code, why)) => send_json(req, code, &json!({ "error": why })),
        };
    }
    match path.as_str() {
        "/api/ping" => send_json(req, 200, &json!({ "atlas": env!("CARGO_PKG_VERSION"), "config": config::config_id(&shared.cfg_path) })),
        "/api/data" => {
            let wait = q.get("wait").and_then(|w| w.parse::<u64>().ok()).unwrap_or(0).min(55);
            let tag = q.get("tag").cloned().unwrap_or_default();
            let deadline = Instant::now() + Duration::from_secs(wait);
            let mut st = shared.state.lock().unwrap();
            while st.tag == tag && !tag.is_empty() {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { break };
                st = shared.changed.wait_timeout(st, left).unwrap().0;
            }
            let (cur, body) = (st.tag.clone(), st.body.clone());
            drop(st);
            if cur == tag {
                send_json(req, 200, &json!({ "unchanged": true, "tag": cur }));
            } else {
                send(req, 200, "application/json; charset=utf-8", body.to_vec(), &[("ETag", &cur)]);
            }
        }
        "/api/history" => {
            let body = shared.state.lock().unwrap().history.clone();
            send(req, 200, "application/json; charset=utf-8", body.to_vec(), &[]);
        }
        "/api/note" => {
            let rel = q.get("path").cloned().unwrap_or_default();
            let text = if rel.ends_with(".md") { shared.vault().read(&rel) } else { None };
            match text {
                Some(t) => send_json(req, 200, &json!({ "path": rel, "text": *t })),
                None => send_json(req, 404, &json!({ "error": format!("note not available: {rel}") })),
            }
        }
        "/api/resolve" => {
            let p = shared.resolve(q.get("name").map(String::as_str).unwrap_or(""));
            send_json(req, 200, &json!({ "path": p }))
        }
        _ => {
            let name = path.trim_start_matches('/');
            let name = if name.is_empty() { "index.html" } else { name };
            match asset(name) {
                Some((ctype, body)) => send(req, 200, ctype, body, &[]),
                None => send(req, 404, "text/plain", b"not found".to_vec(), &[]),
            }
        }
    }
}

/// Start everything; returns the bound addresses. Blocks if `block`.
pub fn serve(cfg_path: &Path, cfg: Value, block: bool) -> Result<Vec<String>, String> {
    let port = crate::spec::n(&cfg["server"], "port").unwrap_or(8790.0) as u16;
    let mut hosts: Vec<String> = crate::spec::list(&cfg["server"], "hosts")
        .into_iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    if hosts.is_empty() {
        hosts.push("127.0.0.1".into());
    }
    let mut allowed = vec![format!("localhost:{port}")];
    allowed.extend(hosts.iter().map(|h| format!("{h}:{port}")));
    let shared = Arc::new(Shared {
        cfg_path: cfg_path.canonicalize().unwrap_or(cfg_path.to_path_buf()),
        cfg: RwLock::new(cfg),
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
        names: Mutex::new((None, HashMap::new())),
        allowed_hosts: allowed,
        cfg_error: Mutex::new(None),
        history_saved: Mutex::new(None),
        kept: Mutex::default(),
        unsaved: AtomicBool::new(false),
    });
    shared.rebuild();
    let listen = |addr: &str| -> Result<std::thread::JoinHandle<()>, String> {
        let server = tiny_http::Server::http(addr).map_err(|e| e.to_string())?;
        let sh = shared.clone();
        Ok(std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let sh = sh.clone();
                std::thread::spawn(move || handle(&sh, req));
            }
        }))
    };
    let (mut bound, mut threads, mut missing) = (vec![], vec![], vec![]);
    for host in &hosts {
        let addr = format!("{host}:{port}");
        match listen(&addr) {
            Ok(t) => {
                bound.push(format!("http://{addr}"));
                threads.push(t);
            }
            Err(e) => {
                eprintln!("atlas: cannot listen on {addr} yet ({e}); retrying every 30 s");
                missing.push(addr);
            }
        }
    }
    if bound.is_empty() {
        return Err(format!("could not listen on any of {hosts:?} port {port}"));
    }
    if !missing.is_empty() {
        // An address that is not up yet (a VPN interface at boot, say) is retried in the background.
        let sh = shared.clone();
        std::thread::spawn(move || {
            while !missing.is_empty() {
                std::thread::sleep(Duration::from_secs(30));
                missing.retain(|addr| match tiny_http::Server::http(addr.as_str()) {
                    Ok(server) => {
                        eprintln!("atlas: now listening on {addr}");
                        let sh = sh.clone();
                        std::thread::spawn(move || {
                            for req in server.incoming_requests() {
                                let sh = sh.clone();
                                std::thread::spawn(move || handle(&sh, req));
                            }
                        });
                        false
                    }
                    Err(_) => true,
                });
            }
        });
    }
    let sh = shared.clone();
    std::thread::spawn(move || watch(sh));
    if block {
        for t in threads {
            let _ = t.join();
        }
    }
    Ok(bound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_addresses_are_reported() {
        let n = |hosts: Value, key: Value| exposure(&json!({ "server": { "hosts": hosts, "key": key } })).len();
        assert_eq!(n(json!(["127.0.0.1", "localhost", "[::1]", "100.101.2.3"]), Value::Null), 0);
        assert_eq!(n(json!(["192.168.1.5", "100.200.2.3", "0.0.0.0", "mybox"]), Value::Null), 4);
        assert_eq!(n(json!(["192.168.1.5", "mybox"]), json!("s3cret")), 0);
        assert_eq!(n(json!(["0.0.0.0"]), json!("s3cret")), 1);
    }
}
