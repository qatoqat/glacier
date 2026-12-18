use crate::app::UserEvent;
use async_channel::{Receiver, Sender};
use ruffle_core::backend::navigator::{
    ErrorResponse, NavigationMethod, NavigatorBackend, OwnedFuture, Request, SuccessResponse,
};
use ruffle_core::indexmap::IndexMap;
use ruffle_core::loader::Error;
use ruffle_core::socket::{SocketAction, SocketHandle};
use ruffle_core::tag_utils::SwfBytes;
use ruffle_frontend_utils::backends::navigator::NavigatorInterface;
use crate::prefetch::{Body, Preloaded};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io;
use std::path::Path;
use std::time::Duration;
use url::{ParseError, Url};
use winit::event_loop::EventLoopProxy;

#[derive(Clone)]
pub struct Interface(pub EventLoopProxy<UserEvent>);

impl NavigatorInterface for Interface {
    fn navigate_to_website(&self, url: Url) {
        let _ = self.0.send_event(UserEvent::OpenLink(url));
    }

    async fn open_file(&self, path: &Path) -> io::Result<File> {
        File::open(path)
    }

    async fn confirm_socket(&self, _host: &str, _port: u16) -> bool {
        true
    }
}

/// Sends the client's hard-coded `media*.clubpenguin.com` requests to the chosen server,
/// and routes sockets listed in `sockets` (`"host:port"` → WebSocket URL) through proxies.
/// When a server's client navigates its page away (a reload, or "Learn More" after a
/// disconnect), the app reloads that client instead, back at its start screen. Media whose
/// path contains a `skip` text fails to load (optional client modules turned off in settings).
/// A multiplayer game's movie (`for_game`) goes back to the client instead.
pub struct Rewriting<N> {
    inner: N,
    skip: Vec<String>,
    /// Whether the client has loaded its start screen (`server::is_start_screen`).
    started: std::cell::Cell<bool>,
    media_root: Option<Url>,
    sockets: BTreeMap<String, String>,
    /// Bodies fetched before the player started; each is handed out once, then dropped, so the
    /// client SWF (several MB) isn't kept on the heap for the whole session.
    preloaded: std::cell::RefCell<HashMap<String, SwfBytes>>,
    proxy: EventLoopProxy<UserEvent>,
    /// The movie is a multiplayer game over the client's (see `crate::mp`).
    game: bool,
}

impl<N> Rewriting<N> {
    pub fn new(
        inner: N,
        media_root: Option<Url>,
        sockets: BTreeMap<String, String>,
        preloaded: HashMap<String, SwfBytes>,
        proxy: EventLoopProxy<UserEvent>,
        skip: Vec<String>,
    ) -> Self {
        Self { inner, skip, started: Default::default(), media_root, sockets, preloaded: preloaded.into(), proxy, game: false }
    }

    /// For a multiplayer game's movie: its `javascript:returnToClubPenguin(…)` links, and leaving
    /// its page, go back to the client; its sockets are no game worlds of the client's.
    pub fn for_game(self) -> Self {
        Self { game: true, ..self }
    }

    fn rewrite(&self, url: Url) -> Url {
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

    fn rewrite_str(&self, url: &str) -> Option<String> {
        let parsed = Url::parse(url).ok()?;
        let rewritten = self.rewrite(parsed.clone());
        (rewritten != parsed).then(|| rewritten.to_string())
    }
}

impl<N: NavigatorBackend> NavigatorBackend for Rewriting<N> {
    fn navigate_to_url(
        &self,
        url: &str,
        target: &str,
        vars_method: Option<(NavigationMethod, IndexMap<String, String>)>,
    ) {
        tracing::info!("navigate to {url} ({target})");
        let leaves_page = matches!(target, "" | "_self" | "_top" | "_parent") && !url.starts_with("javascript:");
        if self.game {
            let back = crate::mp::return_link(url).or(leaves_page.then_some(None));
            if let Some(command) = back {
                let _ = self.proxy.send_event(UserEvent::GameOver(command));
                return;
            }
        } else if leaves_page && self.media_root.is_some() {
            let _ = self.proxy.send_event(UserEvent::Reload);
            return;
        }
        self.inner.navigate_to_url(url, target, vars_method);
    }

    fn fetch(&self, mut request: Request) -> OwnedFuture<Box<dyn SuccessResponse>, ErrorResponse> {
        if let Some(url) = self.rewrite_str(request.url()) {
            request.set_url(url);
        }
        let asked = request.url().to_owned();
        if self.resolve_url(&asked).is_ok_and(|url| crate::server::is_start_screen(&url)) && self.started.replace(true) {
            let _ = self.proxy.send_event(UserEvent::Reload);
        }
        if let Ok(url) = self.resolve_url(&asked)
            && let Some(body) = self.preloaded.borrow_mut().remove(url.as_str())
        {
            tracing::debug!("fetch {asked} -> preloaded {url}");
            let response = Preloaded { url: url.to_string(), body: Some(Body::Shared(body)) };
            return Box::pin(async move { Ok(Box::new(response) as Box<dyn SuccessResponse>) });
        }
        // Server media comes from glacier's disk cache when the server agrees it's current.
        if request.method() == NavigationMethod::Get
            && request.body().is_none()
            && let Ok(url) = self.resolve_url(&asked)
            && crate::media_cache::cacheable(&url)
        {
            let skipped = self.skip.iter().any(|text| url.path().contains(text));
            return Box::pin(async move {
                if skipped {
                    tracing::debug!("skipping {url} (settings: misc)");
                    return Err(ErrorResponse { url: asked, error: Error::FetchError("skipped in settings".into()) });
                }
                match crate::media_cache::get(&url).await {
                    Ok((body, url)) => {
                        tracing::debug!("fetch {asked} -> media {url}");
                        Ok(Box::new(Preloaded { url, body: Some(body) }) as Box<dyn SuccessResponse>)
                    }
                    Err(e) => {
                        tracing::debug!("fetch {asked} failed: {e}");
                        Err(ErrorResponse { url: asked, error: Error::FetchError(e.to_string()) })
                    }
                }
            });
        }
        let response = self.inner.fetch(request);
        Box::pin(async move {
            let response = response.await;
            match &response {
                Ok(ok) => tracing::debug!("fetch {asked} -> {}", ok.url()),
                Err(e) => tracing::debug!("fetch {asked} failed: {:?}", e.error),
            }
            response
        })
    }

    fn resolve_url(&self, url: &str) -> Result<Url, ParseError> {
        self.inner.resolve_url(url).map(|u| self.rewrite(u))
    }

    fn spawn_future(&mut self, future: OwnedFuture<(), Error>) {
        self.inner.spawn_future(future);
    }

    fn pre_process_url(&self, url: Url) -> Url {
        self.rewrite(self.inner.pre_process_url(url))
    }

    fn connect_socket(
        &mut self,
        host: String,
        port: u16,
        timeout: Duration,
        handle: SocketHandle,
        receiver: Receiver<Vec<u8>>,
        sender: Sender<SocketAction>,
    ) {
        if !self.game {
            let _ = self.proxy.send_event(UserEvent::Socket(host.clone(), port));
        }
        // Test builds: the control socket's `send` writes to the latest game socket too (the
        // client's, not a multiplayer game's).
        #[cfg(feature = "devtools")]
        let receiver = if self.game { receiver } else {
            let (inject, injected) = async_channel::unbounded::<Vec<u8>>();
            *INJECT.lock().expect("inject lock") = Some(inject);
            let (merged_tx, merged) = async_channel::unbounded::<Vec<u8>>();
            let (a, b) = (receiver, merged_tx.clone());
            self.inner.spawn_future(Box::pin(async move {
                while let Ok(data) = a.recv().await {
                    if b.send(data).await.is_err() { break; }
                }
                Ok(())
            }));
            self.inner.spawn_future(Box::pin(async move {
                while let Ok(data) = injected.recv().await {
                    if merged_tx.send(data).await.is_err() { break; }
                }
                Ok(())
            }));
            merged
        };
        match self.sockets.get(&format!("{host}:{port}")) {
            Some(url) => {
                tracing::info!("Socket to {host}:{port} via {url}");
                let bridge = crate::websocket::bridge(url.clone(), timeout, handle, receiver, sender);
                self.inner.spawn_future(Box::pin(async move {
                    bridge.await;
                    Ok(())
                }));
            }
            None => {
                tracing::info!("Socket to {host}:{port}");
                let tcp = crate::websocket::tcp(host, port, timeout, handle, receiver, sender);
                self.inner.spawn_future(Box::pin(async move {
                    tcp.await;
                    Ok(())
                }));
            }
        }
    }
}

/// The latest game socket's outgoing side, for the control socket's `send` (test builds).
#[cfg(feature = "devtools")]
pub static INJECT: std::sync::Mutex<Option<async_channel::Sender<Vec<u8>>>> = std::sync::Mutex::new(None);
