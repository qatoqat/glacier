use crate::app::UserEvent;
use crate::navigator::{Interface, Rewriting};
use crate::prefetch::Prefetched;
use ruffle_core::backend::storage::{MemoryStorageBackend, StorageBackend};
use ruffle_core::backend::navigator::{OwnedFuture, SocketMode};
use ruffle_core::config::Letterbox;
use ruffle_core::external::ExternalInterfaceProvider;
use ruffle_core::{LoadBehavior, Player, PlayerBuilder};
use ruffle_frontend_utils::backends::audio::CpalAudioBackend;
use ruffle_frontend_utils::backends::navigator::{ExternalNavigatorBackend, FutureSpawner};
use ruffle_frontend_utils::content::{ContentDescriptor, PlayingContent};
use ruffle_render::quality::StageQuality;
use ruffle_core::swf::Color;
use ruffle_render_wgpu::backend::{WgpuRenderBackend, create_wgpu_instance, request_adapter_and_device};
use ruffle_render_wgpu::descriptors::Descriptors;
use crate::surface::WindowSurface;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use url::Url;
use winit::event_loop::{EventLoopClosed, EventLoopProxy};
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
    /// A multiplayer game the client started (see `crate::mp`), embedded as its page does.
    pub game: bool,
}

impl Movie {
    /// One of glacier's own SWFs (launcher, buddy panel), with cached server fonts.
    pub fn local(url: Url, flashvars: Vec<(String, String)>) -> Self {
        let prefetched = Prefetched { fonts: crate::prefetch::cached_fonts(), ..Default::default() };
        Self { url, flashvars, media_root: None, page_url: None, sockets: BTreeMap::new(), prefetched, ui: false, game: false }
    }
}

pub struct Task(pub async_task::Runnable<u64>);

struct Spawner {
    proxy: EventLoopProxy<UserEvent>,
    generation: u64,
}

impl<E: std::error::Error + 'static> FutureSpawner<E> for Spawner {
    fn spawn(&self, future: OwnedFuture<(), E>) {
        let future = async {
            if let Err(e) = future.await {
                tracing::error!("Async error: {e}");
            }
        };
        let proxy = self.proxy.clone();
        let schedule = move |runnable| {
            // Wakers can fire while the waking side holds a lock (an async channel closing as
            // its player is dropped at exit). If the event loop is gone, dropping the bounced
            // task here would drop its future inside that lock and deadlock; leak it instead.
            if let Err(EventLoopClosed(event)) = proxy.send_event(UserEvent::Task(Task(runnable))) {
                std::mem::forget(event);
            }
        };
        let (runnable, task) = async_task::Builder::new()
            .metadata(self.generation)
            .spawn_local(|_| future, schedule);
        task.detach();
        runnable.schedule();
    }
}

pub struct Active {
    pub player: Arc<Mutex<Player>>,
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

pub fn start(
    movie: Movie,
    bridge: Box<dyn ExternalInterfaceProvider>,
    window: &Arc<Window>,
    surface: &WindowSurface,
    descriptors: &Arc<Descriptors>,
    proxy: &EventLoopProxy<UserEvent>,
    skip: Vec<String>,
) -> anyhow::Result<Active> {
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    let size = window.inner_size();
    let target = surface.target(&descriptors.device, window);
    let renderer = WgpuRenderBackend::new(descriptors.clone(), target)
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;

    // glacier's own movies save nothing.
    let saves: Box<dyn StorageBackend> = match &movie.page_url {
        Some(page) => Box::new(crate::saves::Saves::new(saves_folder(Some(page), &movie.url))),
        None => Box::new(MemoryStorageBackend::default()),
    };
    let content = PlayingContent::DirectFile(ContentDescriptor::new_remote(movie.url.clone()));
    let navigator = ExternalNavigatorBackend::new(
        movie.page_url.unwrap_or_else(|| movie.url.clone()),
        None,
        None,
        Spawner { proxy: proxy.clone(), generation },
        None,
        false,
        HashSet::new(),
        SocketMode::Allow,
        Rc::new(content),
        Interface(proxy.clone()),
    );

    let mut ui = crate::fonts::FontUi::new(movie.prefetched.fonts);
    if movie.game {
        // A game that can't load goes back to the client.
        let proxy = proxy.clone();
        ui = ui.on_failure(move || {
            let _ = proxy.send_event(UserEvent::GameOver(None));
        });
    }
    let navigator = Rewriting::new(navigator, movie.media_root, movie.sockets, movie.prefetched.files, proxy.clone(), skip);
    let navigator = if movie.game { navigator.for_game() } else { navigator };
    let mut builder = PlayerBuilder::new()
        .with_navigator(navigator)
        .with_renderer(renderer)
        .with_storage(saves)
        .with_ui(ui)
        .with_video(ruffle_video_software::backend::SoftwareVideoBackend::new())
        .with_external_interface(bridge)
        .with_autoplay(true)
        .with_letterbox(Letterbox::On)
        .with_quality(StageQuality::High)
        .with_load_behavior(LoadBehavior::Streaming);
    if movie.game {
        // As long as the server's page lets scripts run (its Ruffle's `maxExecutionDuration`).
        builder = builder.with_max_execution_duration(std::time::Duration::from_secs(120));
    }
    match CpalAudioBackend::new(None) {
        Ok(audio) => builder = builder.with_audio(audio),
        Err(e) => tracing::error!("No audio: {e}"),
    }
    let player = builder.build();
    {
        let mut lock = player.lock().expect("fresh player lock");
        // Like an HTML embed's bgcolor: the client's stage is white, which flashed for a frame
        // between the launcher's loader and the client's identical one. A game's page embeds
        // it on light blue, in direct mode (Stage3D).
        let background = if movie.game { 0x22A4F3 } else { 0x00529B };
        lock.set_background_color(Some(Color::from_rgb(background, 255)));
        if movie.game {
            lock.set_window_mode("direct");
        }
        // The light blue of the client's own outer border, not black bars.
        lock.set_letterbox_color(Color::from_rgb(0x22A4F3, 255));
        lock.set_viewport_dimensions(ruffle_render::backend::ViewportDimensions {
            width: surface.supersample().frame_size(size.width, size.height).0,
            height: surface.supersample().frame_size(size.width, size.height).1,
            scale_factor: window.scale_factor() * surface.supersample().scale,
        });
        lock.fetch_root_movie(movie.url.to_string(), movie.flashvars, Box::new(|_| {}));
    }
    Ok(Active { player, generation, ui: movie.ui.then(crate::ui), modules: Vec::new() })
}

pub fn gpu(window: &Arc<Window>, backends: wgpu::Backends) -> anyhow::Result<Descriptors> {
    let display = Some(Box::new(window.clone()) as Box<dyn wgpu::wgt::WgpuHasDisplayHandle>);
    let instance = create_wgpu_instance(backends, wgpu::BackendOptions::default(), display);
    let surface = instance.create_surface(window.clone())?;
    let result = futures::executor::block_on(request_adapter_and_device(
        backends,
        &instance,
        Some(&surface),
        wgpu::PowerPreference::HighPerformance,
    ));
    drop(surface);
    match result {
        Ok((adapter, device, queue)) => Ok(Descriptors::new(instance, adapter, device, queue)),
        Err(e) => {
            tracing::warn!("{backends:?}: {e}");
            Err(anyhow::anyhow!("{e}"))
        }
    }
}
