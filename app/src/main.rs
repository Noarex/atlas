//! Atlas desktop window: a native webview on the local Atlas server.
//! Reuses a server that is already running (e.g. a user service); otherwise
//! starts one inside this process.
use atlas_core::{config, server};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tauri::{WebviewUrl, WebviewWindowBuilder};

fn alive(port: u16) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let req = format!("GET /api/ping HTTP/1.0\r\nHost: localhost:{port}\r\n\r\n");
    let mut buf = String::new();
    s.write_all(req.as_bytes()).is_ok() && s.read_to_string(&mut buf).is_ok() && buf.contains("atlas")
}

fn main() {
    let cfg_path = std::env::args().skip_while(|a| a != "--config").nth(1).map(Into::into).unwrap_or_else(config::default_path);
    let cfg = config::load(&cfg_path).unwrap_or_else(|e| {
        eprintln!("atlas-app: {e}");
        std::process::exit(2);
    });
    let port = cfg["server"]["port"].as_u64().unwrap_or(8790) as u16;
    if !alive(port) {
        if let Err(e) = server::serve(&cfg_path, cfg, false) {
            eprintln!("atlas-app: {e}");
            std::process::exit(1);
        }
        let t = Instant::now();
        while !alive(port) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let url = format!("http://127.0.0.1:{port}/").parse().expect("url");
    tauri::Builder::default()
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Atlas")
                .inner_size(1280.0, 820.0)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("atlas-app: failed to start");
}
