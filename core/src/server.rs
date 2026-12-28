//! Local HTTP server: serves the interface and a JSON API. Data is rebuilt in
//! the background whenever a note changes (file watcher), so requests are
//! instant; `/api/data?tag=…&wait=25` long-polls until something changes.

use crate::{config, model, settings, snapshot, spec::s};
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
    port: u16,
    /// Address → its open socket. Follows `hosts` in the config, without a restart.
    listening: Mutex<HashMap<String, Arc<tiny_http::Server>>>,
    retrying: AtomicBool,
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
    days: Arc<Vec<u8>>,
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
        if crate::claude::on(&cfg) {
            let requests = crate::claude::requests(&cfg, &data);
            if let Err(e) = crate::claude::write(&cfg, &requests)
                && let Some(p) = data["problems"].as_array_mut()
            {
                p.push(json!(format!("cannot write {}: {e}", crate::claude::REQUESTS)));
            }
            data["claude"]["requests"] = json!(requests);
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
        // The other days are more than half of the data and rarely change: served on their own too.
        let date = data["today"]["date"].clone();
        let mut days = data.as_object_mut().and_then(|o| o.remove("days")).unwrap_or(json!([]));
        if let Some(d) = days.as_array_mut() {
            d.retain(|d| d["date"] != date);
        }
        let days = serde_json::to_vec(&days).unwrap_or_default();
        data["days_tag"] = json!(tag_of(&days));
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
            st.days = Arc::new(days);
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

    /// The `Host` names of this server; any other name is a page trying to reach it from outside.
    fn answers_to(&self, host: &str) -> bool {
        let Some(name) = host.strip_suffix(&format!(":{}", self.port)) else { return false };
        name == "localhost" || settings::hosts(&self.cfg.read().unwrap()).iter().any(|h| h.eq_ignore_ascii_case(name))
    }

    /// Open the addresses the config lists and close the ones it no longer lists. Returns those
    /// that are not up yet (a VPN at boot, say): they are tried again every 30 s.
    fn listen(self: &Arc<Self>) -> Vec<String> {
        let want = settings::hosts(&self.cfg.read().unwrap());
        let mut on = self.listening.lock().unwrap();
        on.retain(|host, server| {
            let keep = want.contains(host);
            if !keep {
                server.unblock(); // ends its thread, which lets go of the socket
                eprintln!("atlas: no longer listening on {host}");
            }
            keep
        });
        let mut missing = vec![];
        for host in want {
            if on.contains_key(&host) {
                continue;
            }
            match tiny_http::Server::http(format!("{host}:{}", self.port)) {
                Ok(server) => {
                    let server = Arc::new(server);
                    on.insert(host, server.clone());
                    let sh = self.clone();
                    std::thread::spawn(move || {
                        for req in server.incoming_requests() {
                            let sh = sh.clone();
                            std::thread::spawn(move || handle(&sh, req));
                        }
                    });
                }
                Err(e) => {
                    eprintln!("atlas: cannot listen on {host}:{} yet ({e})", self.port);
                    missing.push(host);
                }
            }
        }
        if !missing.is_empty() && !self.retrying.swap(true, Ordering::SeqCst) {
            let sh = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(30));
                sh.retrying.store(false, Ordering::SeqCst);
                sh.listen();
            });
        }
        missing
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
            let map = s(&cfg, "map").map(PathBuf::from).filter(|m| !m.starts_with(&vault));
            for f in [Some(shared.cfg_path.clone()), theme.clone(), map].into_iter().flatten() {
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
        let map = s(&shared.cfg.read().unwrap(), "map").map(|m| Path::new(m).canonicalize().unwrap_or_else(|_| m.into()));
        let config_changed = paths.iter().any(|p| **p == shared.cfg_path || Some(*p) == map.as_ref());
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
                    shared.listen();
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
/// What other devices can reach without a password.
pub fn exposure(cfg: &Value) -> Vec<String> {
    let key = settings::has_key(cfg);
    crate::spec::list(&cfg["server"], "hosts").into_iter().filter_map(Value::as_str).filter_map(|h| {
        let open = || format!("[server] everyone on the network of {h} can read these notes; set a password (settings, or key = \"…\")");
        let Ok(ip) = h.trim_matches(['[', ']']).parse::<std::net::IpAddr>() else {
            return (!key && h != "localhost").then(open);
        };
        if ip.is_unspecified() {
            return Some(format!("[server] hosts: {h:?} listens everywhere but answers to no name; list the exact addresses instead"));
        }
        (!key && !ip.is_loopback() && !settings::is_vpn(&ip)).then(open)
    }).collect()
}

/// Equal without telling, through the time it takes, how much of it was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// What a signed-in device keeps: a digest, so the cookie never holds the password itself.
/// A new password signs every device out.
fn cookie_of(cfg_path: &Path, key: &str) -> String {
    use sha2::Digest;
    let d = sha2::Sha256::digest(format!("atlas:{}:{key}", config::config_id(cfg_path)));
    d.iter().map(|b| format!("{b:02x}")).collect()
}

enum Access { Yes, SetCookie(String), Ask, Wrong }

/// Sent by this computer itself, not by another device or through a proxy.
fn is_here(req: &Request) -> bool {
    let passed_on = ["Forwarded", "X-Forwarded-For", "X-Real-IP", "Via"].iter().any(|h| head(req, h).is_some());
    req.remote_addr().is_some_and(|a| a.ip().is_loopback()) && !passed_on
}

fn head(req: &Request, name: &str) -> Option<String> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
}

/// Sent by the page itself: another website open in the same browser can send a form here, but
/// not this header, and the browser names the site it comes from.
fn from_page(req: &Request) -> bool {
    let host = head(req, "Host").unwrap_or_default();
    let foreign = head(req, "Origin").is_some_and(|o| !o.eq_ignore_ascii_case(&format!("http://{host}")));
    !foreign && head(req, "X-Atlas").is_some()
}

fn body_of(req: &mut Request) -> Result<String, (u16, String)> {
    let mut body = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(req.as_reader(), 64 * 1024), &mut body)
        .map_err(|_| (400, "unreadable request".to_string()))?;
    Ok(body)
}

/// `POST /api/settings`: what the panel changed (see `settings::change`). Only from the computer
/// Atlas runs on: a signed-in phone can tick, but not open doors or change the password.
fn change_settings(shared: &Arc<Shared>, req: &mut Request) -> Result<Value, (u16, String)> {
    if !from_page(req) {
        return Err((403, "not sent by the Atlas page".into()));
    }
    if !is_here(req) {
        return Err((403, "settings can only be changed on the computer Atlas runs on".into()));
    }
    let want: Value = serde_json::from_str(&body_of(req)?).unwrap_or_default();
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = settings::change(&shared.cfg_path, &want)?;
    *shared.cfg.write().unwrap() = cfg.clone();
    *shared.cfg_error.lock().unwrap() = None;
    let missing = shared.listen();
    shared.rebuild();
    let asked = want.pointer("/host/address").and_then(Value::as_str);
    if let Some(m) = missing.iter().find(|m| Some(m.as_str()) == asked) {
        return Err((409, format!("saved, but {m} does not answer yet; Atlas keeps trying")));
    }
    Ok(settings::view(&cfg, shared.port, true))
}

/// `POST /api/tick {path, line, seen, done}`: mark one task. Off unless the config allows it,
/// and from another device only when a password guards the page.
fn tick(shared: &Shared, req: &mut Request) -> Result<(), (u16, String)> {
    let cfg = shared.cfg.read().unwrap().clone();
    let no = |code: u16, why: &str| Err((code, why.to_string()));
    if !model::editable(&cfg) {
        return no(403, "ticking is off: turn it on in the settings");
    }
    if !from_page(req) {
        return no(403, "not sent by the Atlas page");
    }
    if !is_here(req) && !settings::has_key(&cfg) {
        return no(403, "to tick from this device, first set a phone password in the settings on the computer");
    }
    let body = body_of(req)?;
    let v: Value = serde_json::from_str(&body).unwrap_or_default();
    let (Some(path), Some(line), Some(done)) = (v["path"].as_str(), v["line"].as_u64(), v["done"].as_bool()) else {
        return no(400, "incomplete request");
    };
    // one at a time: two quick ticks must not read and write over each other
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let vault = model::vault_of(&cfg);
    match (v["item"].as_str(), v["seen"].as_str()) {
        (Some(item), _) => crate::tick::set_item(&cfg, &vault, path, line as usize, item, done),
        (None, Some(seen)) => crate::tick::set(&vault, path, line as usize, seen, done),
        _ => no(400, "incomplete request"),
    }
}

/// `POST /api/ask {text}`: a line for Claude. The same rule for other devices as ticking.
fn ask(shared: &Shared, req: &mut Request) -> Result<(), (u16, String)> {
    let cfg = shared.cfg.read().unwrap().clone();
    if !from_page(req) {
        return Err((403, "not sent by the Atlas page".into()));
    }
    if !is_here(req) && !settings::has_key(&cfg) {
        return Err((403, "to write from this device, first set a phone password in the settings on the computer".into()));
    }
    let v: Value = serde_json::from_str(&body_of(req)?).unwrap_or_default();
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    crate::claude::ask(&cfg, v["text"].as_str().unwrap_or(""), now())?;
    shared.rebuild();
    Ok(())
}

/// With a password set, other devices need it once (the sign-in page, or `/?key=…`), then a
/// cookie remembers. This computer needs none, unless the request was passed on by a proxy.
fn access(shared: &Shared, req: &Request, given: Option<&str>) -> Access {
    let cfg = shared.cfg.read().unwrap().clone();
    let Some(key) = s(&cfg["server"], "key").filter(|k| !k.is_empty()) else { return Access::Yes };
    if is_here(req) {
        return Access::Yes;
    }
    let want = cookie_of(&shared.cfg_path, key);
    if head(req, "Cookie").is_some_and(|c| c.split(';').filter_map(|p| p.trim().strip_prefix("atlas_key=")).any(|v| same(v, &want))) {
        return Access::Yes;
    }
    let Some(given) = given else { return Access::Ask };
    // One guess at a time, and a wrong one takes half a second: two a second, from all devices.
    static GUESS: Mutex<()> = Mutex::new(());
    let _one = GUESS.lock().unwrap_or_else(|e| e.into_inner());
    if same(given, key) {
        return Access::SetCookie(want);
    }
    std::thread::sleep(Duration::from_millis(500));
    Access::Wrong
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
    connect-src 'self' ipc: http://ipc.localhost; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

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

const LOGIN: &str = include_str!("../../web/dist/login.html");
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

fn handle(shared: &Arc<Shared>, mut req: Request) {
    // DNS-rebinding guard: only answer to the names we listen on
    let host = req.headers().iter().find(|h| h.field.equiv("Host")).map(|h| h.value.as_str().to_lowercase());
    if !host.as_deref().is_some_and(|h| shared.answers_to(h)) {
        return send(req, 403, "text/plain", b"unknown host".to_vec(), &[]);
    }
    let (path, q) = query(req.url());
    let post = *req.method() == tiny_http::Method::Post;
    if !(post && ["/login", "/api/tick", "/api/ask", "/api/settings"].contains(&path.as_str())) && *req.method() != tiny_http::Method::Get {
        return send(req, 405, "text/plain", b"not possible here".to_vec(), &[]);
    }
    let given = if post && path == "/login" {
        Some(body_of(&mut req).ok().and_then(|b| query(&format!("/?{b}")).1.remove("key")).unwrap_or_default())
    } else {
        q.get("key").cloned()
    };
    match access(shared, &req, given.as_deref()) {
        Access::Yes if path == "/login" => return send(req, 303, "text/plain", vec![], &[("Location", "/")]),
        Access::Yes => {}
        // On to the page without the key in its address.
        Access::SetCookie(v) => {
            let cookie = format!("atlas_key={v}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Strict");
            return send(req, 303, "text/plain", vec![], &[("Set-Cookie", &cookie), ("Location", "/")]);
        }
        Access::Ask | Access::Wrong if path.starts_with("/api/") => {
            return send_json(req, 401, &json!({ "error": "this Atlas asks for its password: reload the page" }));
        }
        a => {
            let line = if matches!(a, Access::Wrong) { "<p class=\"bad\">That is not the password.</p>" } else { "<p>This map asks for its password.</p>" };
            return send(req, 401, "text/html; charset=utf-8", LOGIN.replace("<!--message-->", line).into_bytes(), &[]);
        }
    }
    if post {
        let done = match path.as_str() {
            "/api/tick" => tick(shared, &mut req).map(|()| json!({ "ok": true })),
            "/api/ask" => ask(shared, &mut req).map(|()| json!({ "ok": true })),
            _ => change_settings(shared, &mut req),
        };
        return match done {
            Ok(v) => send_json(req, 200, &v),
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
        "/api/settings" => {
            let here = is_here(&req);
            let cfg = shared.cfg.read().unwrap().clone();
            send_json(req, 200, &settings::view(&cfg, shared.port, here))
        }
        "/api/history" => {
            let body = shared.state.lock().unwrap().history.clone();
            send(req, 200, "application/json; charset=utf-8", body.to_vec(), &[]);
        }
        "/api/days" => {
            let body = shared.state.lock().unwrap().days.clone();
            send(req, 200, "application/json; charset=utf-8", body.to_vec(), &[]);
        }
        "/api/search" => {
            let q = q.get("q").map(String::as_str).unwrap_or("");
            send_json(req, 200, &json!({ "notes": model::search_notes(&shared.vault(), q) }))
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
    let shared = Arc::new(Shared {
        cfg_path: cfg_path.canonicalize().unwrap_or(cfg_path.to_path_buf()),
        cfg: RwLock::new(cfg),
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
        names: Mutex::new((None, HashMap::new())),
        port,
        listening: Mutex::default(),
        retrying: AtomicBool::new(false),
        cfg_error: Mutex::new(None),
        history_saved: Mutex::new(None),
        kept: Mutex::default(),
        unsaved: AtomicBool::new(false),
    });
    // The first build runs on the thread that does the later ones: what it keeps is used again.
    let sh = shared.clone();
    let (built, ready) = mpsc::channel();
    let (start, go) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        sh.rebuild();
        let _ = built.send(());
        if go.recv().is_ok() {
            watch(sh);
        }
    });
    ready.recv().map_err(|_| "could not read the notes".to_string())?;
    let missing = shared.listen();
    let bound: Vec<String> = settings::hosts(&shared.cfg.read().unwrap()).iter()
        .filter(|h| !missing.contains(h)).map(|h| format!("http://{h}:{port}")).collect();
    if bound.is_empty() {
        return Err(format!("could not listen on any of {missing:?} port {port}"));
    }
    let _ = start.send(());
    if block {
        loop {
            std::thread::park();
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
