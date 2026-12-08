//! Latency to each server in the launcher's list: the time a TCP connection to its host takes,
//! measured once each time the list is shown.

use crate::app::UserEvent;
use crate::servers::Server;
use std::time::{Duration, Instant};
use url::Url;
use winit::event_loop::EventLoopProxy;

const TIMEOUT: Duration = Duration::from_secs(3);

/// Starts measuring; each result is announced with `UserEvent::Ping`. Abort the handle to stop.
pub fn start(servers: &[Server], proxy: EventLoopProxy<UserEvent>) -> tokio::task::JoinHandle<()> {
    let servers = servers.to_vec();
    tokio::spawn(async move {
        let mut pings = tokio::task::JoinSet::new();
        for (index, server) in servers.into_iter().enumerate() {
            let proxy = proxy.clone();
            pings.spawn(async move {
                let target = target(&server).await;
                // The fastest of a few: a first connection also pays one-off costs (routes, a
                // runtime still busy starting up), which isn't the network's latency.
                let mut ms = None;
                if let Some(target) = target {
                    for _ in 0..3 {
                        if let Some(t) = connect_time(target.clone()).await {
                            ms = Some(ms.map_or(t, |m: u32| m.min(t)));
                        }
                    }
                }
                _ = proxy.send_event(UserEvent::Ping(index, ms));
            });
        }
        while pings.join_next().await.is_some() {}
    })
}

/// The game server when it can be found: the socket proxy the entry names (what glacier connects
/// through), else the login server the page's `servers.xml` names; else the site or media host.
async fn target(server: &Server) -> Option<(String, u16)> {
    if let Some(socket) = server.sockets.values().next() {
        return host_port(socket);
    }
    if server.web.is_none()
        && let Some(login) = login_server(server).await
    {
        return Some(login);
    }
    host_port(server.web.as_deref().unwrap_or(&server.media))
}

fn host_port(address: &str) -> Option<(String, u16)> {
    let url = Url::parse(address).ok()?;
    Some((url.host_str()?.to_owned(), url.port_or_known_default()?))
}

/// `<login address="…" port="…"/>` of the page's `servers.xml`, as the client reads it.
async fn login_server(server: &Server) -> Option<(String, u16)> {
    let url = server.page_url().ok()?.join("/servers.xml").ok()?;
    let fetch = async { crate::media_cache::client().get(url).send().await.ok()?.error_for_status().ok()?.text().await.ok() };
    let xml = tokio::time::timeout(TIMEOUT, fetch).await.ok()??;
    let login = &xml[xml.find("<login")?..];
    let login = &login[..login.find('>')?];
    let attribute = |name: &str| {
        let start = login.find(&format!("{name}=\""))? + name.len() + 2;
        Some(login[start..start + login[start..].find('"')?].to_owned())
    };
    Some((attribute("address")?, attribute("port")?.parse().ok()?))
}

/// Tries every address of the host at once (a dead IPv6 route mustn't hide a working IPv4 one).
/// The name lookup isn't timed: only the connection.
async fn connect_time(target: (String, u16)) -> Option<u32> {
    let addresses = tokio::time::timeout(TIMEOUT, tokio::net::lookup_host(target)).await.ok()?.ok()?;
    let start = Instant::now();
    let race = async {
        let mut attempts = tokio::task::JoinSet::new();
        for address in addresses {
            attempts.spawn(tokio::net::TcpStream::connect(address));
        }
        while let Some(done) = attempts.join_next().await {
            if matches!(done, Ok(Ok(_))) {
                return Some(());
            }
        }
        None
    };
    tokio::time::timeout(TIMEOUT, race).await.ok()??;
    Some(start.elapsed().as_millis() as u32)
}
