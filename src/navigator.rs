//! Where a movie's loads and sockets go. Loads: the client's hard-coded `media*.clubpenguin.com`
//! requests go to the chosen server, bodies fetched before the player started are handed out
//! once, server media comes from glacier's disk cache, and media whose path contains a `skip`
//! text fails (optional client modules turned off in settings). Sockets listed in `sockets`
//! (`"host:port"` → WebSocket URL) go through those proxies, others are plain TCP.
//!
//! seaweed asks on the main thread (`seaweed_embed::net::HostFetcher`, `HostSockets`); the
//! work runs on glacier's tokio runtime and its results enter the movie at the next frame.
//! At most `PER_HOST` requests go to one host at a time, as in a browser.

use crate::app::UserEvent;
use crate::engine::SwfBytes;
use seaweed_core::loader::{Request, Response};
use seaweed_core::socket::{ConnectError, SocketEvent};
use seaweed_embed::net::{HostFetcher, HostSockets, Link, Outgoing, Reply, Waker, Writer};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use url::Url;
use winit::event_loop::EventLoopProxy;

/// Requests in flight to one host at a time (a browser's limit, which Flash content was made
/// under). The clothing catalogue asks for some 80 pictures at once; a single-threaded media
/// server (the local CPPS's Python one) keeps 5 connections waiting, and the kernel drops the
/// others' SYNs, which retry after 1, 3, 7 s...: the catalogue took over 15 s to open.
const PER_HOST: usize = 6;

/// The request slots of `url`'s host (see `PER_HOST`).
fn host_slots(url: &Url) -> Arc<tokio::sync::Semaphore> {
    static SLOTS: Mutex<BTreeMap<String, Arc<tokio::sync::Semaphore>>> = Mutex::new(BTreeMap::new());
    let host = format!("{}:{}", url.host_str().unwrap_or_default(), url.port_or_known_default().unwrap_or(0));
    let mut slots = SLOTS.lock().expect("host slots lock");
    Arc::clone(slots.entry(host).or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(PER_HOST))))
}

/// Where a movie's requests go.
pub struct Routes {
    /// The page the client would sit on in a browser; relative URLs resolve against it.
    pub page: Url,
    pub media_root: Option<Url>,
    pub sockets: BTreeMap<String, String>,
    pub skip: Vec<String>,
    /// Bodies fetched before the player started; each is handed out once, then dropped, so
    /// the client SWF (several MB) isn't kept for the whole session.
    preloaded: Mutex<HashMap<String, SwfBytes>>,
    /// Whether the client has loaded its start screen (`server::is_start_screen`).
    started: std::sync::atomic::AtomicBool,
    proxy: Mutex<EventLoopProxy<UserEvent>>,
    /// The movie is a multiplayer game over the client's (see `crate::mp`): its sockets are no
    /// game worlds of the client's.
    game: bool,
}

impl Routes {
    pub fn new(
        page: Url,
        media_root: Option<Url>,
        sockets: BTreeMap<String, String>,
        preloaded: HashMap<String, SwfBytes>,
        proxy: EventLoopProxy<UserEvent>,
        skip: Vec<String>,
        game: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            page,
            media_root,
            sockets,
            skip,
            preloaded: Mutex::new(preloaded),
            started: Default::default(),
            proxy: Mutex::new(proxy),
            game,
        })
    }

    fn send(&self, event: UserEvent) {
        let _ = self.proxy.lock().expect("proxy lock").send_event(event);
    }

    /// The client's media hosts, pointed at the server's media root.
    pub fn rewrite(&self, url: Url) -> Url {
        let Some(root) = &self.media_root else {
            return url;
        };
        let is_media = url.host_str().is_some_and(|host| {
            host.strip_suffix(".clubpenguin.com")
                .and_then(|sub| sub.strip_prefix("media"))
                .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
        });
        if !is_media {
            return url;
        }
        let mut path = url.path().trim_start_matches('/').to_owned();
        if let Some(query) = url.query() {
            path = format!("{path}?{query}");
        }
        root.join(&path).unwrap_or(url)
    }

    /// A URL as the movie gave it, resolved against the page and rewritten.
    pub fn resolve(&self, url: &str) -> Option<Url> {
        self.page.join(url).ok().map(|u| self.rewrite(u))
    }

    /// Whether a navigation leaves the client's page (glacier reloads the client instead).
    pub fn leaves_page(&self, url: &str, target: &str) -> bool {
        matches!(target, "" | "_self" | "_top" | "_parent") && !url.starts_with("javascript:") && self.media_root.is_some()
    }

    /// The fetcher seaweed's loads go through.
    pub fn fetcher(self: &Arc<Self>, wake: Waker) -> HostFetcher {
        let routes = Arc::clone(self);
        HostFetcher::new(move |request, reply| routes.fetch(request, reply), Some(wake))
    }

    fn fetch(&self, request: Request, reply: Reply) {
        let asked = request.url.clone();
        let Some(url) = self.resolve(&asked) else {
            tracing::debug!("fetch {asked}: not a URL");
            return reply.send(Response::Err { status: 0 });
        };
        if crate::server::is_start_screen(&url) && self.started.swap(true, std::sync::atomic::Ordering::Relaxed) {
            self.send(UserEvent::Reload);
        }
        if let Some(body) = self.preloaded.lock().expect("preloaded lock").remove(url.as_str()) {
            tracing::debug!("fetch {asked} -> preloaded {url}");
            return reply.send(Response::Shared { body, status: 200 });
        }
        if url.scheme() == "file" {
            let Ok(path) = url.to_file_path() else {
                return reply.send(Response::Err { status: 0 });
            };
            tokio::task::spawn_blocking(move || {
                reply.send(match std::fs::read(&path) {
                    Ok(body) => Response::Ok { body, status: 0 },
                    Err(_) => Response::Err { status: 0 },
                })
            });
            return;
        }
        // Server media comes from glacier's disk cache when the server agrees it's current.
        if request.post.is_none() && crate::media_cache::cacheable(&url) {
            if self.skip.iter().any(|text| url.path().contains(text)) {
                tracing::debug!("skipping {url} (settings: misc)");
                return reply.send(Response::Err { status: 0 });
            }
            tokio::spawn(async move {
                let _slot = host_slots(&url).acquire_owned().await;
                match crate::media_cache::get(&url).await {
                    Ok((body, at)) => {
                        tracing::debug!("fetch {asked} -> media {at}");
                        reply.send(body.into_response(200));
                    }
                    Err(e) => {
                        tracing::debug!("fetch {asked} failed: {e}");
                        reply.send(Response::Err { status: 404 });
                    }
                }
            });
            return;
        }
        tokio::spawn(async move {
            let _slot = host_slots(&url).acquire_owned().await;
            let client = crate::media_cache::client();
            let builder = match request.post {
                Some((body, mime)) => client.post(url.as_str()).header("content-type", mime).body(body),
                None => client.get(url.as_str()),
            };
            let response = match builder.send().await {
                Ok(r) => r,
                Err(e) => {
                    tracing::debug!("fetch {asked} failed: {e}");
                    return reply.send(Response::Err { status: 0 });
                }
            };
            let status = response.status().as_u16();
            if !response.status().is_success() {
                tracing::debug!("fetch {asked}: status {status}");
                return reply.send(Response::Err { status });
            }
            match response.bytes().await {
                Ok(body) => {
                    tracing::debug!("fetch {asked} -> {} bytes", body.len());
                    reply.send(Response::Ok { body: body.to_vec(), status })
                }
                Err(_) => reply.send(Response::Err { status }),
            }
        });
    }

    /// The socket host seaweed's connections go through.
    pub fn sockets(self: &Arc<Self>, wake: Waker) -> HostSockets {
        let routes = Arc::clone(self);
        HostSockets::new(move |host, port, timeout_ms, link| routes.connect(host, port, timeout_ms, link), Some(wake))
    }

    fn connect(&self, host: &str, port: u16, timeout_ms: u32, link: Link) -> Writer {
        if !self.game {
            self.send(UserEvent::Socket(host.to_owned(), port));
        }
        let (tx, rx) = async_channel::unbounded::<Outgoing>();
        // Test builds: the control socket's `send` writes to the latest game socket too (the
        // client's, not a multiplayer game's).
        #[cfg(feature = "devtools")]
        if !self.game {
            *INJECT.lock().expect("inject lock") = Some(tx.clone());
        }
        let timeout = Duration::from_millis(u64::from(timeout_ms.max(1)));
        match self.sockets.get(&format!("{host}:{port}")) {
            Some(url) => {
                tracing::info!("Socket to {host}:{port} via {url}");
                tokio::spawn(crate::websocket::bridge(url.clone(), timeout, link, rx));
            }
            None => {
                tracing::info!("Socket to {host}:{port}");
                tokio::spawn(tcp(host.to_owned(), port, timeout, link, rx));
            }
        }
        Box::new(move |o| drop(tx.try_send(o)))
    }
}

/// A plain TCP connection for the movie, counted for the stats (`crate::traffic`).
async fn tcp(host: String, port: u16, timeout: Duration, link: Link, outgoing: async_channel::Receiver<Outgoing>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let stream = match tokio::time::timeout(timeout, crate::net::connect(&host, port)).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            tracing::warn!("Socket {host}:{port}: {e}");
            return link.report(SocketEvent::Error(ConnectError::Failed));
        }
        Err(_) => {
            tracing::warn!("Socket {host}:{port}: timed out");
            return link.report(SocketEvent::Error(ConnectError::TimedOut));
        }
    };
    let _ = stream.set_nodelay(true);
    let _watch = crate::traffic::watch(&stream);
    link.report(SocketEvent::Connected);
    let (mut read, mut write) = stream.into_split();
    let incoming = async {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    tracing::trace!("{host}:{port} <- {}", String::from_utf8_lossy(&buf[..n]));
                    crate::traffic::received(n);
                    link.report(SocketEvent::Data(buf[..n].to_vec()));
                }
            }
        }
        link.report(SocketEvent::Closed);
    };
    let sending = async {
        while let Ok(o) = outgoing.recv().await {
            match o {
                Outgoing::Data(data) => {
                    tracing::trace!("{host}:{port} -> {}", String::from_utf8_lossy(&data));
                    crate::traffic::sent(data.len());
                    if write.write_all(&data).await.is_err() {
                        // The movie hears of it: the reading side, dropped with this, may not.
                        return link.report(SocketEvent::Closed);
                    }
                }
                Outgoing::Close => break,
            }
        }
        let _ = write.shutdown().await;
    };
    futures::future::select(Box::pin(incoming), Box::pin(sending)).await;
}

/// The latest game socket's outgoing side, for the control socket's `send` (test builds).
#[cfg(feature = "devtools")]
pub static INJECT: Mutex<Option<async_channel::Sender<Outgoing>>> = Mutex::new(None);
