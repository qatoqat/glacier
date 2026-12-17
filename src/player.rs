use crate::app::UserEvent;
use crate::navigator::Routes;
use crate::prefetch::Prefetched;
use seaweed_embed::{Embedder, MemoryStorage, Rgba, Session, SessionOptions};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use url::Url;
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

/// What to play and how to reach its server.
pub struct Movie {
    pub url: Url,
    pub flashvars: Vec<(String, String)>,
    /// Where the client's hard-coded `media*.clubpenguin.com` URLs should point.
    pub media_root: Option<Url>,
    /// The page the client would sit on in a browser; relative URLs resolve against it.
    pub page_url: Option<Url>,
    pub sockets: BTreeMap<String, String>,
    pub prefetched: Prefetched,
    /// Whether glacier's in-game UI goes on the stage once the client's root movie is up.
    pub ui: bool,
    /// A multiplayer game the client started (see `crate::mp`), played in the client's place.
    pub game: bool,
}

/// What answers a movie's ExternalInterface calls and page links, once it knows where the
/// movie's requests go: the server's page (`crate::external::Bridge`) or a multiplayer game's
/// (`crate::mp::Bridge`).
pub trait Host: Embedder + Sized + 'static {
    fn with_routes(self, routes: Arc<Routes>) -> Self;
}

impl Movie {
    /// One of glacier's own SWFs (launcher, buddy panel), with cached server fonts.
    pub fn local(url: Url, flashvars: Vec<(String, String)>) -> Self {
        let prefetched = Prefetched { fonts: crate::prefetch::cached_fonts(), ..Default::default() };
        Self { url, flashvars, media_root: None, page_url: None, sockets: BTreeMap::new(), prefetched, ui: false, game: false }
    }
}

pub struct Active {
    pub session: Session,
    pub generation: u64,
    /// glacier's in-game UI, until it is on the stage.
    pub ui: Option<std::borrow::Cow<'static, [u8]>>,
    /// The modules on the stage, and (test builds) when their files last changed.
    pub modules: Vec<(&'static str, Option<std::time::SystemTime>)>,
}

fn saves_folder(page: Option<&Url>, client: &Url) -> std::path::PathBuf {
    crate::paths::data().join("saves").join(crate::server::save_folder(page, client))
}

/// Gives the listed servers what their games saved before each server had a folder of its own
/// (under `sharedobjects/<host>`). Once: a server added later must not get another one's.
pub fn move_saves(servers: &[crate::server::Server]) {
    if crate::paths::data().join("saves").exists() {
        return;
    }
    for server in servers.iter().filter(|s| s.web.is_none()) {
        let (Ok(client), Ok(page)) = (server.client_url(), server.page_url()) else { continue };
        let Some(host) = client.host_str() else { continue };
        let old = crate::paths::data().join("sharedobjects").join(host);
        if old.is_dir()
            && let Err(e) = copy_folder(&old, &saves_folder(Some(&page), &client).join(host))
        {
            tracing::warn!("Couldn't copy the saves of {}: {e}", server.name);
        }
    }
    if let Err(e) = std::fs::create_dir_all(crate::paths::data().join("saves")) {
        tracing::warn!("Couldn't create the saves folder: {e}");
    }
}

fn copy_folder(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The colour outside the stage (the client's own outer border's light blue by default).
pub fn letterbox(color: u32) -> Rgba {
    Rgba::new((color >> 16) as u8, (color >> 8) as u8, color as u8, 255)
}

/// The root movie's bytes: fetched before the player started, or one of glacier's own files.
fn root_bytes(movie: &mut Movie) -> anyhow::Result<crate::engine::SwfBytes> {
    if let Some(body) = movie.prefetched.files.remove(movie.url.as_str()) {
        return Ok(body);
    }
    if movie.url.scheme() == "file" {
        let path = movie.url.to_file_path().map_err(|()| anyhow::anyhow!("bad path {}", movie.url))?;
        return Ok(std::fs::read(path)?.into());
    }
    anyhow::bail!("{} was not fetched", movie.url)
}

pub fn start(
    mut movie: Movie,
    bridge: impl Host,
    window: &Arc<Window>,
    proxy: &EventLoopProxy<UserEvent>,
    skip: Vec<String>,
    settings: &crate::settings::Settings,
) -> anyhow::Result<Active> {
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    let swf = root_bytes(&mut movie)?;
    let options = SessionOptions {
        mode: settings.renderer.mode(),
        letterbox: Some(letterbox(settings.side_color())),
        audio: true,
        // A server's client may be hidden under a multiplayer game, and must come back with its
        // pictures in the GPU-only modes too.
        keep_definitions: movie.page_url.is_some() && !movie.game,
        ..SessionOptions::default()
    };
    let mut session = Session::new(Arc::clone(window), swf, options).map_err(|e| anyhow::anyhow!(e))?;
    let page = movie.page_url.clone().unwrap_or_else(|| movie.url.clone());
    let preloaded = std::mem::take(&mut movie.prefetched.files);
    let routes = Routes::new(page, movie.media_root.clone(), movie.sockets.clone(), preloaded, proxy.clone(), skip, movie.game);
    let wake: seaweed_embed::net::Waker = {
        let proxy = Mutex::new(proxy.clone());
        Arc::new(move || {
            let _ = proxy.lock().expect("proxy lock").send_event(UserEvent::Wake(generation));
        })
    };
    let player = &mut session.player;
    // trace() output and script errors go to glacier's log (target glacier::movie).
    player.set_collect_traces(true);
    player.set_movie_url(movie.url.as_str());
    player.set_flashvars(movie.flashvars);
    player.set_fetcher(Box::new(routes.fetcher(Arc::clone(&wake))));
    player.set_socket_host(Box::new(routes.sockets(wake)));
    player.set_embedder(Box::new(bridge.with_routes(routes)));
    // glacier's own movies save nothing.
    match &movie.page_url {
        Some(page) => {
            let media_host = movie.media_root.as_ref().and_then(|m| m.host_str()).map(str::to_owned);
            player.set_storage(Box::new(crate::saves::Saves::new(saves_folder(Some(page), &movie.url), media_host)))
        }
        None => player.set_storage(Box::new(MemoryStorage::default())),
    }
    // Device fonts from the servers' font libraries (Ruffle web's `fontSources`).
    for library in std::mem::take(&mut movie.prefetched.fonts) {
        seaweed_core::text::add_device_font_library(library);
    }
    Ok(Active { session, generation, ui: movie.ui.then(crate::ui), modules: Vec::new() })
}
