//! Files fetched before a client starts: the client SWF, SWF font libraries (Ruffle web's
//! `fontSources`), the client's `servers.xml` and the room names.

use crate::app::UserEvent;
use crate::servers::Server;
use encoding_rs::Encoding;
use ruffle_core::backend::navigator::{OwnedFuture, SuccessResponse};
use ruffle_core::tag_utils::SwfBytes;
use ruffle_core::loader::Error;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use url::Url;
use winit::event_loop::EventLoopProxy;

/// What glacier downloads before a client starts.
#[derive(Default)]
pub struct Prefetched {
    pub fonts: Vec<Vec<u8>>,
    /// Absolute URL → body, served from memory when the client asks for it.
    pub files: HashMap<String, SwfBytes>,
    /// Room id → display name, for the buddy panel.
    pub rooms: HashMap<String, String>,
    pub worlds: Vec<crate::friends::World>,
    pub friend_images: Vec<(String, String)>,
    /// The typed server whose play page told of the one started.
    pub typed: Option<Server>,
}

/// The server a typed address is for, if its play page tells.
async fn find(typed: &Server) -> Option<Server> {
    let known = typed.page.is_some() || typed.client.is_some() || !typed.sockets.is_empty();
    let address = Url::parse(&typed.media).ok().filter(|url| !known && matches!(url.scheme(), "http" | "https"))?;
    let search = async {
        for page in crate::server::play_pages(&address) {
            let Ok(html) = get(page.as_str()).await else { continue };
            if let Some(found) = crate::server::from_play_page(&String::from_utf8_lossy(&html), &page) {
                return Some(found);
            }
        }
        None
    };
    let mut found = tokio::time::timeout(std::time::Duration::from_secs(10), search).await.ok()??;
    // A name of the player's own, not the address it was typed with.
    if address.host_str() != Some(&typed.name) {
        found.name = typed.name.clone();
    }
    Some(found)
}

/// Only a SWF (some sites answer any path with their HTML page).
fn swf(bytes: Vec<u8>) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(matches!(bytes.get(..3), Some(b"FWS" | b"CWS" | b"ZWS")), "the client isn't a SWF");
    Ok(bytes)
}

/// The server's site root, if it answers with an HTML page.
async fn web_page(server: &Server) -> Option<Url> {
    let site = Url::parse(&server.media).ok()?.join("/").ok()?;
    let response = crate::media_cache::client().get(site.as_str()).send().await.ok()?.error_for_status().ok()?;
    let html = response.headers().get("content-type")?.to_str().ok()?.starts_with("text/html");
    // Where redirects ended up, e.g. https for a typed bare host.
    html.then(|| response.url().clone())
}

async fn get(url: &str) -> reqwest::Result<Vec<u8>> {
    Ok(crate::media_cache::client().get(url).send().await?.error_for_status()?.bytes().await?.to_vec())
}

/// Downloads the client SWF (which also checks the server is reachable), `server.fonts` and the
/// page's `servers.xml`, then asks the app to start connection `attempt`.
/// The client reads its login address from `servers.xml` only once, early on; on a slow first
/// connection to the page's host that read loses the race and the client dials host:0.
pub fn fetch(mut server: Server, attempt: u64, proxy: EventLoopProxy<UserEvent>) {
    tokio::spawn(async move {
        let mut prefetched = Prefetched::default();
        // Not in the window's thread: the keyring may ask for its password.
        let _ = tokio::task::spawn_blocking(crate::saves::unlock).await;
        if let Some(found) = find(&server).await {
            prefetched.typed = Some(std::mem::replace(&mut server, found));
        }
        let client = match server.client_url() {
            Ok(url) => url,
            Err(e) => return drop(proxy.send_event(UserEvent::ConnectFailed(attempt, e.to_string()))),
        };
        let report = |fraction: f64| drop(proxy.send_event(UserEvent::Progress(attempt, fraction)));
        let cached = crate::loader::cached(&client);
        if let Some(library) = &cached {
            let _ = proxy.send_event(UserEvent::Loader(attempt, library.clone()));
        }
        // The client is most of the wait; the rest (cached fonts, two small files) fills the last fifth.
        let fetched = get_with_progress(client.as_str(), |fraction| report(fraction * 0.8)).await;
        match fetched.map_err(anyhow::Error::from).and_then(swf) {
            Ok(bytes) => {
                if let Some(library) = crate::loader::store(&client, &bytes)
                    && cached.is_none()
                {
                    let _ = proxy.send_event(UserEvent::Loader(attempt, library));
                }
                prefetched.files.insert(client.to_string(), bytes.into());
            }
            Err(e) => {
                // No Flash client there, but a site: maybe one with its own HTML5 client.
                if let Some(site) = web_page(&server).await {
                    return drop(proxy.send_event(UserEvent::WebClient(attempt, Box::new(server.clone()), site)));
                }
                let message = format!("Couldn't reach {}: {e}", server.name);
                return drop(proxy.send_event(UserEvent::ConnectFailed(attempt, message)));
            }
        }
        for url in &server.fonts {
            match font_library(url).await {
                Ok(bytes) => prefetched.fonts.push(bytes),
                Err(e) => tracing::warn!("Font library {url}: {e}"),
            }
        }
        if let Ok(url) = server.page_url().and_then(|page| Ok(page.join("/servers.xml")?)) {
            match get(url.as_str()).await {
                Ok(bytes) => {
                    prefetched.worlds = crate::friends::parse_worlds(&String::from_utf8_lossy(&bytes));
                    prefetched.files.insert(url.to_string(), bytes.into());
                }
                Err(e) => tracing::warn!("{url}: {e}"),
            }
        }
        if let Ok(url) = server.page_url().and_then(|page| Ok(page.join("/content/images.jsonp")?)) {
            match get(url.as_str()).await {
                Ok(bytes) => prefetched.friend_images = crate::friends::parse_images(&String::from_utf8_lossy(&bytes)),
                Err(e) => tracing::debug!("{url}: {e}"),
            }
        }
        if let Ok(url) = server.media_url().and_then(|m| Ok(m.join("en/web_service/game_configs/rooms.jsonp")?)) {
            match get(url.as_str()).await {
                Ok(bytes) => prefetched.rooms = crate::friends::parse_rooms(&String::from_utf8_lossy(&bytes)),
                Err(e) => tracing::warn!("{url}: {e}"),
            }
        }
        report(1.0);
        let _ = proxy.send_event(UserEvent::Start(attempt, server, Box::new(prefetched)));
    });
}

/// Like `get`, reporting the fraction downloaded (when the size is known) about every 50 ms.
async fn get_with_progress(url: &str, report: impl Fn(f64)) -> reqwest::Result<Vec<u8>> {
    let mut response = crate::media_cache::client().get(url).send().await?.error_for_status()?;
    let total = response.content_length().filter(|&n| n > 0);
    let mut body = Vec::with_capacity(total.unwrap_or(0) as usize);
    let mut last = std::time::Instant::now();
    while let Some(chunk) = response.chunk().await? {
        body.extend_from_slice(&chunk);
        if let Some(total) = total
            && last.elapsed() >= std::time::Duration::from_millis(50)
        {
            report(body.len() as f64 / total as f64);
            last = std::time::Instant::now();
        }
    }
    report(1.0);
    Ok(body)
}

fn font_cache() -> PathBuf {
    crate::paths::cache().join("fonts")
}

/// A font library from the on-disk cache, downloading it the first time.
async fn font_library(url: &str) -> anyhow::Result<Vec<u8>> {
    let name: String = url.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let path = font_cache().join(format!("{name}.swf"));
    if let Ok(bytes) = std::fs::read(&path) {
        return Ok(bytes);
    }
    let bytes = get(url).await?;
    std::fs::create_dir_all(font_cache())?;
    std::fs::write(&path, &bytes)?;
    Ok(bytes)
}

/// Every cached font library, so the launcher can use the servers' fonts too.
pub fn cached_fonts() -> Vec<Vec<u8>> {
    let Ok(entries) = std::fs::read_dir(font_cache()) else {
        return Vec::new();
    };
    entries.flatten().filter_map(|entry| std::fs::read(entry.path()).ok()).collect()
}

/// A response whose body is already in memory.
pub struct Preloaded {
    pub url: String,
    pub body: Option<Body>,
}

/// A response body: bytes of its own, or shared ones such as a memory-mapped cached SWF,
/// which a movie then uses in place (`shared_body`).
pub enum Body {
    Owned(Vec<u8>),
    Shared(SwfBytes),
}

impl Body {
    fn len(&self) -> usize {
        match self {
            Body::Owned(bytes) => bytes.len(),
            Body::Shared(bytes) => bytes.len(),
        }
    }

    pub fn into_vec(self) -> Vec<u8> {
        match self {
            Body::Owned(bytes) => bytes,
            Body::Shared(bytes) => bytes.to_vec(),
        }
    }
}

impl SuccessResponse for Preloaded {
    fn url(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.url)
    }

    fn set_url(&mut self, url: String) {
        self.url = url;
    }

    fn body(self: Box<Self>) -> OwnedFuture<Vec<u8>, Error> {
        Box::pin(async move { Ok(self.body.map(Body::into_vec).unwrap_or_default()) })
    }

    fn shared_body(self: Box<Self>) -> OwnedFuture<SwfBytes, Error> {
        Box::pin(async move {
            Ok(match self.body {
                Some(Body::Shared(bytes)) => bytes,
                Some(Body::Owned(bytes)) => bytes.into(),
                None => SwfBytes::default(),
            })
        })
    }

    fn text_encoding(&self) -> Option<&'static Encoding> {
        None
    }

    fn status(&self) -> u16 {
        200
    }

    fn redirected(&self) -> bool {
        false
    }

    fn next_chunk(&mut self) -> OwnedFuture<Option<Vec<u8>>, Error> {
        let chunk = self.body.take().map(Body::into_vec);
        Box::pin(async move { Ok(chunk) })
    }

    fn expected_length(&self) -> Result<Option<u64>, Error> {
        Ok(self.body.as_ref().map(|b| b.len() as u64))
    }
}
