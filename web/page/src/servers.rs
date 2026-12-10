//! The servers in the launcher's list, kept in the browser's storage.

use crate::is_local;
use crate::server::{self, Server};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use seaweed_embed::host::download;
use url::Url;

/// Their place in the browser's storage.
const SAVED: &str = "glacier.servers";

/// glacier's own, for a server whose site has none that this page may read.
const ICON: &[u8] = include_bytes!("../../icon.png");

/// The server on this computer, through its WebSocket bridge.
pub fn local_wand() -> Server {
    let sockets = ["127.0.0.1", "localhost"].into_iter().flat_map(|host| {
        [(6112, 8080), (9875, 8081)].map(|(port, bridge)| (format!("{host}:{port}"), format!("ws://127.0.0.1:{bridge}")))
    });
    Server { sockets: sockets.collect(), ..server::local_wand() }
}

/// The offline stand-in of tools/seaweed-offline (fake_cp.py: media on 39080, the game server's
/// WebSocket bridges on 39011 and 39012; `offline_base` in the page's address moves them as
/// FAKE_CP_BASE does), for tests on this computer (`?server=offline`).
pub fn offline() -> Server {
    let base: u16 = crate::option("offline_base").and_then(|b| b.parse().ok()).unwrap_or(39000);
    let media = format!("http://127.0.0.1:{}/play/", base + 80);
    let sockets = [(1, 11), (2, 12)].map(|(port, bridge)| (format!("127.0.0.1:{}", base + port), format!("ws://127.0.0.1:{}", base + bridge)));
    Server {
        name: "Offline test".into(),
        media: media.clone(),
        page: Some(media.clone()),
        fonts: vec![format!("{media}v2/client/fonts/en/FontLibrary.swf")],
        sockets: sockets.into(),
        ..Server::default()
    }
}

pub fn load() -> Vec<Server> {
    let saved = crate::storage().and_then(|s| s.get_item(SAVED).ok()?);
    saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| {
        // Browsers keep other sites' pages from the visitor's own computer.
        let local = is_local().then(local_wand);
        local.into_iter().chain([server::cpzero()]).collect()
    })
}

pub fn save(servers: &[Server]) {
    let saved = serde_json::to_string(servers).unwrap_or_default();
    if crate::storage().is_none_or(|s| s.set_item(SAVED, &saved).is_err()) {
        tracing::warn!("Couldn't save the servers in the browser");
    }
}

fn scheme() -> String {
    let protocol = web_sys::window().and_then(|w| w.location().protocol().ok());
    protocol.map_or("https".to_owned(), |p| p.trim_end_matches(':').to_owned())
}

/// The server the launcher's form describes: a website when there are no WebSockets.
pub fn typed(address: &str, name: &str, sockets: &str) -> Result<Server, String> {
    let (address, name) = (address.trim(), name.trim());
    let address = if address.is_empty() || address.contains("://") { address.to_owned() } else { format!("{}://{address}", scheme()) };
    let mut server = Server::from_typed(&address).map_err(|e| e.to_string())?;
    let url = Url::parse(&address).map_err(|e| e.to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http and https addresses work in a browser.".to_owned());
    }
    for socket in sockets.split_whitespace() {
        let parsed = socket.split_once('=').filter(|(from, to)| {
            let port = from.rsplit_once(':').is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok());
            port && Url::parse(to).is_ok_and(|to| matches!(to.scheme(), "ws" | "wss"))
        });
        let Some((from, to)) = parsed else {
            return Err(format!("\"{socket}\" isn't like host:6112=wss://host/login"));
        };
        server.sockets.insert(from.to_owned(), to.to_owned());
    }
    if server.sockets.is_empty() {
        server.web = Some(url.to_string());
        server.media.clear();
    } else if scheme() == "https" && (url.scheme() == "http" || server.sockets.values().any(|to| to.starts_with("ws:"))) {
        return Err("This page is on https, so it can only use https and wss addresses.".to_owned());
    }
    if !name.is_empty() {
        server.name = name.to_owned();
    }
    Ok(server)
}

/// The server a typed address is for, if its play page tells, this page may read that, and the
/// server can be played from here.
pub async fn find(address: &Url) -> Option<Server> {
    let secure = scheme() == "https";
    for page in server::play_pages(address).into_iter().filter(|page| !secure || page.scheme() == "https") {
        let Ok(html) = download(page.as_str()).await else { continue };
        let Some(found) = server::from_play_page(&String::from_utf8_lossy(&html), &page) else { continue };
        let reachable = !secure || found.media.starts_with("https:") && found.sockets.values().all(|to| to.starts_with("wss:"));
        return (reachable && !found.sockets.is_empty()).then_some(found);
    }
    None
}

/// What launcher.swf is given.
pub fn launcher_flashvars(servers: &[Server]) -> Vec<(String, String)> {
    let icon = format!("data:image/png;base64,{}", BASE64_STANDARD.encode(ICON));
    let mut vars = server::launcher_flashvars(servers, "opens in a new tab", |s| Some(crate::kept::icon(s).unwrap_or_else(|| icon.clone())));
    vars.push(("web".to_owned(), scheme()));
    for (i, server) in servers.iter().enumerate() {
        let sockets: Vec<String> = server.sockets.iter().map(|(from, to)| format!("{from}={to}")).collect();
        vars.push((format!("sockets{i}"), sockets.join(" ")));
    }
    vars
}
