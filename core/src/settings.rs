//! The settings panel: the few things the page itself may change in the config file, all under
//! `[server]`. Everything else in the file, comments included, stays as it is.

use crate::{config, spec::{list, s}};
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::Path;
use toml_edit::{Array, DocumentMut, Item, Table, Value as Toml};

pub const SHORTEST_KEY: usize = 6;

/// An address of a VPN such as Tailscale (100.64.0.0/10, fd7a:115c:a1e0::/48): it decides by
/// itself who gets in. A home or public network does not.
pub fn is_vpn(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.octets()[0] == 100 && v.octets()[1] & 0xc0 == 64,
        IpAddr::V6(v) => v.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

fn ip_of(host: &str) -> Option<IpAddr> {
    host.trim_matches(['[', ']']).parse().ok()
}

pub fn is_this_computer(host: &str) -> bool {
    host == "localhost" || ip_of(host).is_some_and(|ip| ip.is_loopback())
}

pub fn hosts(cfg: &Value) -> Vec<String> {
    let hosts: Vec<String> = list(&cfg["server"], "hosts").into_iter().filter_map(|v| v.as_str().map(String::from)).collect();
    if hosts.is_empty() { vec!["127.0.0.1".into()] } else { hosts }
}

pub fn has_key(cfg: &Value) -> bool {
    s(&cfg["server"], "key").is_some_and(|k| !k.is_empty())
}

/// The addresses this computer has towards a VPN and towards its own network. Connecting a UDP
/// socket only picks a route: nothing is sent.
fn own_addresses() -> Vec<IpAddr> {
    let towards = |to: [u8; 4]| {
        let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        sock.connect((Ipv4Addr::from(to), 9)).ok()?;
        Some(sock.local_addr().ok()?.ip())
    };
    let vpn = towards([100, 100, 100, 100]).filter(is_vpn);
    let home = towards([192, 0, 2, 1]).filter(|ip| matches!(ip, IpAddr::V4(v) if v.is_private()));
    vpn.into_iter().chain(home).collect()
}

/// What the panel shows. The password itself never leaves the config file.
pub fn view(cfg: &Value, port: u16, here: bool) -> Value {
    if !here {
        return json!({ "here": false });
    }
    let on = hosts(cfg);
    let mut all: Vec<String> = on.iter().filter(|h| !is_this_computer(h)).cloned().collect();
    for ip in own_addresses() {
        if !all.iter().any(|h| ip_of(h) == Some(ip)) {
            all.push(ip.to_string());
        }
    }
    let addresses: Vec<Value> = all.iter().map(|h| json!({
        "host": h, "url": format!("http://{h}:{port}"), "on": on.contains(h),
        "vpn": ip_of(h).is_some_and(|ip| is_vpn(&ip)),
    })).collect();
    json!({ "here": true, "edit": crate::model::editable(cfg), "key": has_key(cfg), "claude": crate::claude::on(cfg), "addresses": addresses })
}

/// Apply `{claude: bool}`, or `{edit?: bool, key?: "…" ("" removes it), host?: {address, on}}` to the config file and
/// return the config as it is now.
pub fn change(path: &Path, want: &Value) -> Result<Value, (u16, String)> {
    let no = |why: &str| Err((400, why.to_string()));
    let cfg = config::load(path).map_err(|e| (409, format!("the config has a mistake, fix it first: {e}")))?;
    if let Some(v) = want.get("claude") {
        let Some(on) = v.as_bool() else { return no("claude must be true or false") };
        return switch_claude(path, &cfg, on).map_err(|e| (500, format!("not saved: {e}")));
    }
    let mut set: Vec<(&str, Toml)> = vec![];
    let (mut key, mut open) = (has_key(&cfg), hosts(&cfg));

    if let Some(v) = want.get("edit") {
        let Some(on) = v.as_bool() else { return no("edit must be true or false") };
        set.push(("edit", on.into()));
    }
    if let Some(v) = want.get("key") {
        let Some(k) = v.as_str() else { return no("the password must be text") };
        if !k.is_empty() && (k.chars().count() < SHORTEST_KEY || k.chars().any(char::is_control) || k.trim() != k) {
            return no(&format!("the password needs at least {SHORTEST_KEY} characters, without a space at the start or end"));
        }
        key = !k.is_empty();
        set.push(("key", k.into()));
    }
    if let Some(v) = want.get("host") {
        let (Some(h), Some(on)) = (v["address"].as_str(), v["on"].as_bool()) else { return no("incomplete address") };
        if ip_of(h).is_none_or(|ip| ip.is_loopback() || ip.is_unspecified()) && !(open.iter().any(|o| o == h) && !on && !is_this_computer(h)) {
            return no("not an address another device could use");
        }
        open.retain(|o| o != h);
        if on {
            open.push(h.to_string());
        }
        if open.is_empty() {
            open.push("127.0.0.1".into());
        }
        set.push(("hosts", Toml::Array(open.iter().map(String::as_str).collect::<Array>())));
    }
    if set.is_empty() {
        return no("nothing to change");
    }
    let bare = |h: &String| !is_this_computer(h) && !ip_of(h).is_some_and(|ip| is_vpn(&ip));
    if !key && open.iter().any(bare) && (want.get("host").is_some_and(|h| h["on"] == true) || want.get("key").is_some()) {
        return Err((409, "everyone on that network could read your notes: an open network address needs a password".into()));
    }

    let failed = |e: String| (500, format!("not saved: {e}"));
    let text = std::fs::read_to_string(path).map_err(|e| failed(e.to_string()))?;
    let new = edited(&text, &set).map_err(failed)?;
    let secret = s(&toml::from_str::<Value>(&new).map_err(|e| failed(e.to_string()))?["server"], "key").is_some_and(|k| !k.is_empty());
    crate::files::replace(path, &new, secret).map_err(|e| failed(e.to_string()))?;
    config::load(path).map_err(failed)
}

/// The map file is written first and the old config kept beside it when the map moves out, so no
/// step in between can lose a goal.
fn switch_claude(path: &Path, cfg: &Value, on: bool) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let (new, map) = crate::claude::switched(&text, cfg, on)?;
    let secret = has_key(cfg);
    if let Some((file, map)) = map {
        crate::files::put(&path.with_extension("before-claude.toml"), &text, secret).map_err(|e| e.to_string())?;
        crate::files::put(&file, &map, false).map_err(|e| e.to_string())?;
    }
    crate::files::replace(path, &new, secret).map_err(|e| e.to_string())?;
    config::load(path)
}

/// `text` with these values under `[server]`; comments and order stay.
fn edited(text: &str, set: &[(&str, Toml)]) -> Result<String, String> {
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let server = doc.entry("server").or_insert_with(|| Item::Table(Table::new()));
    let server = server.as_table_like_mut().ok_or("`server` is not a table")?;
    for (k, v) in set {
        match server.get_mut(k).and_then(Item::as_value_mut) {
            Some(old) => {
                let decor = old.decor().clone(); // the comment behind the value
                *old = v.clone();
                *old.decor_mut() = decor;
            }
            // "no password" where there was none needs no line
            None if *k == "key" && v.as_str() == Some("") => {}
            None => {
                server.insert(k, toml_edit::value(v.clone()));
            }
        }
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CFG: &str = "# my map\nvault = \".\" # notes\n\n[server]\n# phone\nport = 8790\nkey = \"old one\"  # shared\n\n[[goals]]\nid = \"a\" # first\n";

    #[test]
    fn a_change_keeps_every_comment() {
        let new = edited(CFG, &[("edit", true.into()), ("key", "a \"new\" one".into())]).unwrap();
        assert_eq!(new, CFG.replace("\"old one\"", "'a \"new\" one'").replace("# shared\n", "# shared\nedit = true\n"));
        let gone = edited(CFG, &[("key", "".into())]).unwrap();
        assert_eq!(gone, CFG.replace("old one", ""));
    }

    #[test]
    fn a_config_without_a_server_table_gets_one() {
        let new = edited("vault = \".\" # notes\n\n[locale]\na = 1\n", &[("edit", true.into()), ("key", "".into())]).unwrap();
        let v: Value = toml::from_str(&new).unwrap();
        assert_eq!(v, json!({ "vault": ".", "locale": { "a": 1 }, "server": { "edit": true } }));
        assert!(new.starts_with("vault = \".\" # notes\n"));
        let inline = edited("vault = \".\"\nserver = { port = 9000 }\n", &[("edit", true.into())]).unwrap();
        assert_eq!(toml::from_str::<Value>(&inline).unwrap()["server"], json!({ "port": 9000, "edit": true }));
    }

    #[test]
    fn a_network_address_is_only_opened_with_a_password() {
        let dir = std::env::temp_dir().join(format!("atlas-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("atlas.toml");
        std::fs::write(&path, "vault = \".\"\n").unwrap();
        let code = |want: Value| change(&path, &want).map(|c| hosts(&c)).map_err(|e| e.0);
        let lan = |on: bool| json!({ "host": { "address": "192.168.1.5", "on": on } });
        assert_eq!(code(lan(true)), Err(409));
        assert_eq!(code(json!({ "key": "short" })), Err(400));
        assert_eq!(code(json!({ "key": "long enough" })), Ok(vec!["127.0.0.1".into()]));
        assert_eq!(code(lan(true)), Ok(vec!["127.0.0.1".into(), "192.168.1.5".into()]));
        assert_eq!(code(json!({ "key": "" })), Err(409)); // still open to the network
        assert_eq!(code(lan(false)), Ok(vec!["127.0.0.1".into()]));
        assert_eq!(code(json!({ "key": "" })), Ok(vec!["127.0.0.1".into()]));
        for bad in ["127.0.0.1", "0.0.0.0", "nonsense"] {
            assert_eq!(code(json!({ "host": { "address": bad, "on": true } })), Err(400), "{bad}");
        }
        assert_eq!(code(json!({ "host": { "address": "127.0.0.1", "on": false } })), Err(400));
        assert_eq!(code(json!({})), Err(400));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            change(&path, &json!({ "key": "long enough" })).unwrap();
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
