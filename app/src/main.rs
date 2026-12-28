//! Atlas desktop window: a native webview on the local Atlas server.
//! Reuses a server that is already running (e.g. a user service); otherwise
//! starts one inside this process. Without a config it shows a first-start
//! page that writes one. `atlas-app check|dump|serve|init` runs the CLI.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use atlas_core::{cli, config, init, server};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{Manager, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;

struct AppState {
    cfg_path: PathBuf,
}

enum Port {
    Free,
    Ours,
    Other,
}

/// Who answers on `port`: nobody, an Atlas server for this config, or something else.
/// Older servers do not report a config id; they count as ours.
fn probe(port: u16, cfg_path: &Path) -> Port {
    let Ok(mut s) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)) else {
        return Port::Free;
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let req = format!("GET /api/ping HTTP/1.0\r\nHost: localhost:{port}\r\n\r\n");
    let mut buf = String::new();
    if s.write_all(req.as_bytes()).is_err() || s.read_to_string(&mut buf).is_err() || !buf.contains("\"atlas\"") {
        return Port::Other;
    }
    match buf.split_once("\"config\":\"").map(|(_, r)| r.split('"').next().unwrap_or("")) {
        Some(id) if id != config::config_id(cfg_path) => Port::Other,
        _ => Port::Ours,
    }
}

enum Start {
    Ready(Url),
    NoConfig,
    Broken(String),
}

/// Make sure a server for this config answers, and return its address.
fn start(cfg_path: &Path) -> Start {
    if !cfg_path.exists() {
        return Start::NoConfig;
    }
    let cfg = match config::load_at_start(cfg_path) {
        Ok(c) => c,
        Err(e) => return Start::Broken(e),
    };
    let port = cfg["server"]["port"].as_u64().unwrap_or(8790) as u16;
    match probe(port, cfg_path) {
        Port::Ours => {}
        Port::Other => return Start::Broken(format!("port {port} is used by another program (or an Atlas with another config): change [server] port in {}", cfg_path.display())),
        Port::Free => {
            if let Err(e) = server::serve(cfg_path, cfg, false) {
                return Start::Broken(format!("cannot start the server on port {port}: {e}"));
            }
            let t = Instant::now();
            while !matches!(probe(port, cfg_path), Port::Ours) && t.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Start::Ready(format!("http://127.0.0.1:{port}/").parse().expect("url"))
}

fn setup_url(error: Option<&str>) -> WebviewUrl {
    let mut u = String::from("setup.html");
    if let Some(e) = error {
        let enc: String = e.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        u += &format!("?error={enc}");
    }
    WebviewUrl::App(u.into())
}

#[tauri::command]
fn known_vaults() -> Vec<init::KnownVault> {
    init::obsidian_vaults()
}

#[tauri::command]
fn config_path(state: tauri::State<'_, AppState>) -> String {
    state.cfg_path.display().to_string()
}

#[tauri::command]
async fn create_config(window: tauri::WebviewWindow, state: tauri::State<'_, AppState>, vault: String) -> Result<(), String> {
    let p = &state.cfg_path;
    if p.exists() {
        let stamp = chrono_stamp();
        let bak = p.with_file_name(format!("atlas.toml.bak-{stamp}"));
        std::fs::rename(p, &bak).map_err(|e| format!("cannot keep the old config as {}: {e}", bak.display()))?;
    }
    init::write(Path::new(&vault), p, true)?;
    match start(p) {
        Start::Ready(url) => window.navigate(url).map_err(|e| e.to_string()),
        Start::NoConfig => Err("the config was not written".into()),
        Start::Broken(e) => Err(e),
    }
}

/// The map's config panel: open the config in the default editor.
#[tauri::command]
fn open_config(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> Result<(), String> {
    app.opener().open_path(state.cfg_path.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

/// The map's config panel: show the config file in the file manager.
#[tauri::command]
fn show_config(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> Result<(), String> {
    app.opener().reveal_item_in_dir(&state.cfg_path).map_err(|e| e.to_string())
}

/// The map's config panel: back to the folder picker (the current config stays until a new folder is picked).
#[tauri::command]
fn change_folder(window: tauri::WebviewWindow) -> Result<(), String> {
    let base = if cfg!(any(windows, target_os = "android")) { "http://tauri.localhost/" } else { "tauri://localhost/" };
    let url = format!("{base}setup.html?again=1").parse::<Url>().map_err(|e| e.to_string())?;
    window.navigate(url).map_err(|e| e.to_string())
}

/// The folder picker, opened from the map: return without changing anything.
#[tauri::command]
fn back_to_map(window: tauri::WebviewWindow, state: tauri::State<'_, AppState>) -> Result<(), String> {
    match start(&state.cfg_path) {
        Start::Ready(url) => window.navigate(url).map_err(|e| e.to_string()),
        Start::NoConfig => Err("there is no config yet: pick a folder".into()),
        Start::Broken(e) => Err(e),
    }
}

fn chrono_stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    secs.to_string()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| cli::COMMANDS.contains(&a.as_str())) {
        std::process::exit(cli::run(args));
    }
    let cfg_path = args.iter().skip_while(|a| *a != "--config").nth(1).map(PathBuf::from).unwrap_or_else(config::default_path);
    let first = match start(&cfg_path) {
        Start::Ready(url) => WebviewUrl::External(url),
        Start::NoConfig => setup_url(None),
        Start::Broken(e) => setup_url(Some(&e)),
    };
    let builder = tauri::Builder::default();
    // Debug builds only: run a script on every page load, for UI tests without input devices.
    #[cfg(debug_assertions)]
    let builder = builder.on_page_load(|w, p| {
        if matches!(p.event(), tauri::webview::PageLoadEvent::Finished)
            && let Ok(js) = std::env::var("ATLAS_TEST_EVAL")
        {
            let _ = w.eval(&js);
        }
    });
    builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState { cfg_path })
        .invoke_handler(tauri::generate_handler![known_vaults, config_path, create_config, open_config, show_config, change_folder, back_to_map])
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", first.clone())
                .title("Atlas")
                .inner_size(1280.0, 820.0)
                .min_inner_size(420.0, 360.0)
                // "open in obsidian" (obsidian://) and other app links: hand them to the system, the
                // window stays on the map (it used to go to a blank "URL can't be shown" page with no way back).
                .on_navigation(|url| {
                    if matches!(url.scheme(), "http" | "https" | "tauri" | "about" | "data" | "blob") {
                        return true;
                    }
                    if let Err(e) = tauri_plugin_opener::open_url(url.as_str(), None::<&str>) {
                        eprintln!("atlas-app: could not open {url}: {e}");
                    }
                    false
                })
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("atlas-app: failed to start");
}
