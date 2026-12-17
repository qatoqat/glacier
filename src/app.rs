use crate::external::Bridge;
use crate::friends::Friends;
use crate::pane::{Hotkey, Pane};
use crate::player::{self, Movie, Task};
use crate::prefetch::{self, Prefetched};
use crate::servers::{self, Server};
use crate::settings::Settings;
use crate::stats::Stats;
use crate::{browser, captcha};
use ruffle_core::external::Value;
use ruffle_render_wgpu::descriptors::Descriptors;
use std::sync::{Arc, Mutex};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::{Fullscreen, Window, WindowId};

mod buddies;
mod control;
mod game;
mod menu;
mod settings;

pub enum UserEvent {
    Task(Task),
    ConnectIndex(usize),
    /// A typed address and the name to give the server (empty: its host).
    ConnectTyped(String, String),
    Forget(usize),
    /// Server N's new address and name (empty: its host), from the launcher's edit page.
    Edit(usize, String, String),
    /// Server N answered a connection in this many milliseconds, or didn't.
    Ping(usize, Option<u32>),
    /// The launcher can show pings.
    PingReady,
    /// Prefetch for connection attempt N finished.
    Start(u64, Server, Box<Prefetched>),
    /// Connection attempt N could not reach its server.
    ConnectFailed(u64, String),
    /// Connection attempt N is this far through its prefetch (0..1).
    Progress(u64, f64),
    /// The client's own loading screen for attempt N, as a cached asset library.
    Loader(u64, Url),
    CaptchaNeeded(Url),
    Captcha(Result<String, String>),
    /// An ExternalInterface call to the Disney Friends page API: (name, args).
    Disney(String, Vec<Value>),
    /// A buddy panel action: (action, player id).
    Buddy(String, String),
    PanelReady,
    /// The in-game settings window changed a setting.
    SettingsChanged,
    /// The movie's glacier UI can show the stats.
    UiReady,
    /// Server N's favicon is now cached at this URL.
    Icon(usize, Url),
    /// A choice from the F2 menu: "launcher" or "window".
    Menu(String),
    /// The client navigated its page away: reload it.
    Reload,
    /// Connection attempt N to this server found no Flash client, only a site.
    WebClient(u64, Box<Server>, Url),
    /// A line from the control socket, and where its answer goes.
    Control(String, std::sync::mpsc::Sender<String>),
    /// The on-screen keyboard took back this many characters and typed these.
    #[cfg(target_os = "android")]
    Typed(usize, String),
    /// See `android::Java_com_qatoqat_glacier_Main_tour`.
    #[cfg(all(target_os = "android", feature = "tour"))]
    Tour(String),
    /// There is a newer release.
    Update(crate::update::Update),
    /// The launcher's update button was clicked.
    InstallUpdate,
    /// How far the update is.
    Updating(String),
    Updated(Result<(), String>),
    /// The phone's Back button.
    #[cfg(target_os = "android")]
    Back,
    /// The padlock in glacier's UI was clicked.
    LockToggle,
    /// The movie opens this page in the browser.
    OpenLink(Url),
    /// The movie opened a socket to this host and port (a game world, perhaps).
    Socket(String, u16),
    /// Where the padlock is on the stage: x, y, width, height in stage pixels.
    LockArea([f64; 4]),
    /// The client starts a multiplayer game (`launchMPGame`) with these details.
    LaunchMp(Value),
    /// Multiplayer game launch N got its session, or couldn't.
    MpSession(u64, Result<String, String>),
    /// Back to the client from a multiplayer game not started, with a command for it.
    ReturnToCp(Option<String>),
    /// The multiplayer game's movie ended the game (`returnToClubPenguin`), with a command for the
    /// client. Once the game is gone this comes too late and does nothing.
    GameOver(Option<String>),
}

/// A page to open in the browser.
enum Page {
    /// A server's own site, in an app window; glacier then closes.
    Server(Server),
    Link(Url),
}

pub struct App {
    proxy: EventLoopProxy<UserEvent>,
    launcher_url: Url,
    servers: Vec<Server>,
    descriptors: Option<Arc<Descriptors>>,
    main: Option<Pane>,
    friends: Friends,
    token: Arc<Mutex<Option<String>>>,
    captcha_running: bool,
    title: String,
    stats: Stats,
    settings: Arc<Mutex<Settings>>,
    /// Whether the current movie has glacier's UI up, which shows the stats.
    ui_ready: bool,
    /// Whether the launcher is showing, which takes server icons as they arrive.
    on_launcher: bool,
    /// Measures the launcher's server pings while it is showing.
    pinging: Option<tokio::task::JoinHandle<()>>,
    /// Close glacier at the next chance (a server opened in a browser instead).
    quit: bool,
    /// Pages waiting for the desktop's activation token, oldest first.
    opening: std::collections::VecDeque<Page>,
    /// The newer release there is, and whether it is being installed.
    update: Option<crate::update::Update>,
    updating: bool,
    /// The server whose client is playing, to reload it.
    current: Option<Server>,
    /// The connection attempt being prefetched; further connects are ignored until it ends.
    pending: Option<u64>,
    attempts: u64,
    /// Whether glacier's window has the focus, for muting in the background.
    focused: bool,
    /// With the control socket on, whether the desktop's own input is kept from the movie so
    /// it can't upset a test (all but pointing at the padlock); None without it.
    input_lock: Option<bool>,
    /// The padlock's area on the stage, and where the desktop's pointer is in the window.
    lock_area: Option<[f64; 4]>,
    pointer: (f64, f64),
    /// The window has no screen (Android, in the background).
    suspended: bool,
    /// When a frame was last drawn while in the background.
    background_frame: std::time::Instant,
    /// The multiplayer game asked for, until its movie plays (see `game.rs`).
    game: Option<game::Launch>,
    game_launches: u64,
}

impl App {
    pub fn new(proxy: EventLoopProxy<UserEvent>, launcher_url: Url, settings: Settings) -> Self {
        let servers = servers::load();
        crate::player::move_saves(&servers);
        Self {
            proxy,
            launcher_url,
            servers,
            descriptors: None,
            main: None,
            friends: Friends::default(),
            token: Arc::default(),
            captcha_running: false,
            title: "Glacier".into(),
            stats: Stats::new(),
            settings: Arc::new(Mutex::new(settings)),
            ui_ready: false,
            on_launcher: false,
            pinging: None,
            quit: false,
            opening: Default::default(),
            update: None,
            updating: false,
            current: None,
            pending: None,
            attempts: 0,
            focused: true,
            input_lock: std::env::var_os("GLACIER_CONTROL").map(|_| true),
            lock_area: None,
            pointer: (0.0, 0.0),
            suspended: false,
            background_frame: std::time::Instant::now(),
            game: None,
            game_launches: 0,
        }
    }

    fn bridge(&self, page_url: Option<Url>, captcha: Option<Url>) -> Bridge {
        Bridge::new(self.proxy.clone(), page_url, captcha, self.token.clone(), self.settings.clone())
    }

    fn play(&mut self, movie: Movie, captcha: Option<Url>, title: &str) {
        let bridge = self.bridge(movie.page_url.clone(), captcha);
        let (Some(main), Some(descriptors)) = (&mut self.main, &self.descriptors) else {
            return;
        };
        main.set(None);
        self.game = None;
        // The text field it was for is gone.
        #[cfg(target_os = "android")]
        crate::android::want_keyboard(false);
        self.ui_ready = false;
        self.on_launcher = false;
        if let Some(pinging) = self.pinging.take() {
            pinging.abort();
        }
        self.friends.clear();
        *self.token.lock().expect("token lock") = None;
        #[allow(unused_mut)]
        let mut skip: Vec<String> = self.settings.lock().expect("settings lock").skipped_modules().into_iter().map(str::to_owned).collect();
        // Test builds: more URL texts to skip, comma-separated.
        #[cfg(feature = "devtools")]
        if let Ok(more) = std::env::var("GLACIER_SKIP") {
            skip.extend(more.split(',').filter(|s| !s.is_empty()).map(str::to_owned));
        }
        let lazy = self.settings.lock().expect("settings lock").optimization_mask() & ruffle_core::inexact::LAZY_PIPELINES != 0;
        ruffle_render_wgpu::LAZY_PIPELINES.store(lazy, std::sync::atomic::Ordering::Relaxed);
        match player::start(movie, Box::new(bridge), &main.window, &main.surface, descriptors, &self.proxy, skip) {
            Ok(active) => main.set(Some(active)),
            Err(e) => tracing::error!("Couldn't start player: {e}"),
        }
        main.window.set_title(title);
        self.title = title.to_owned();
        self.apply_sound();
        self.apply_drawing();
    }

    /// Shows the launcher, with an `error` or a `note` line under the server list.
    fn launcher(&mut self, message: Option<(&str, String)>) {
        self.pending = None;
        let mut flashvars = servers::launcher_flashvars(&self.servers);
        if let Some((kind, text)) = message {
            flashvars.push((kind.to_owned(), text));
        }
        if let Some(update) = &self.update {
            flashvars.push(("update".to_owned(), self.update_label(update)));
        }
        // For UI work: GLACIER_SWF=<file> opens that SWF in place of the launcher.
        let url = std::env::var_os("GLACIER_SWF")
            .and_then(|path| Url::from_file_path(std::path::absolute(path).ok()?).ok())
            .unwrap_or_else(|| self.launcher_url.clone());
        let movie = Movie { ui: true, ..Movie::local(url, flashvars) };
        self.play(movie, None, "Glacier");
        self.on_launcher = true;
        self.set_icon(None);
    }

    /// Test builds: a new build of glacier's own SWFs (`GLACIER_UI`, `GLACIER_SWF`) is swapped in as
    /// its file changes, without starting over: the UI on the stage as it is, the launcher anew.
    #[cfg(feature = "devtools")]
    fn swap_own_swfs(&mut self) {
        static SEEN: Mutex<(Option<std::time::Instant>, [Option<std::time::SystemTime>; 2])> = Mutex::new((None, [None; 2]));
        let mut seen = SEEN.lock().expect("swap lock");
        if seen.0.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500)) {
            return;
        }
        seen.0 = Some(std::time::Instant::now());
        for (i, var) in ["GLACIER_UI", "GLACIER_SWF"].into_iter().enumerate() {
            let Some(path) = std::env::var_os(var) else { continue };
            let Ok(changed) = std::fs::metadata(&path).and_then(|m| m.modified()) else { continue };
            if std::mem::replace(&mut seen.1[i], Some(changed)).is_none_or(|before| before == changed) {
                continue;
            }
            tracing::info!("{} changed: swapped in", std::path::Path::new(&path).display());
            if i == 1 {
                if self.on_launcher {
                    self.launcher(None);
                }
            } else if let (Ok(bytes), Some(mut player)) = (std::fs::read(&path), self.main.as_ref().and_then(|m| m.player())) {
                player.reload_stage_overlay(bytes);
            }
        }
    }

    fn update_label(&self, update: &crate::update::Update) -> String {
        if self.updating { "Updating…".to_owned() } else { format!("Update to {}", update.version) }
    }

    /// `busy`: the launcher takes no clicks meanwhile.
    fn show_update(&self, label: String, busy: bool) {
        if self.on_launcher && self.pending.is_none() {
            self.game_call("glacier_update", vec![Value::String(label), Value::Bool(busy)]);
        }
    }

    fn updated(&mut self, result: Result<(), String>) {
        self.updating = false;
        let Some(update) = self.update.clone() else { return };
        match result {
            // On Android its installer goes on from here, or the player says no there.
            Ok(()) if cfg!(target_os = "android") => self.show_update(self.update_label(&update), false),
            Ok(()) => {
                tracing::info!("Updated to {}", update.version);
                self.update = None;
                // Not out of a game: the next start is the new version.
                if self.on_launcher && self.pending.is_none() && crate::update::restart() {
                    self.quit = true;
                } else {
                    self.show_update(String::new(), false);
                }
            }
            Err(e) => {
                tracing::warn!("Update failed: {e}");
                self.show_update(self.update_label(&update), false);
                if self.on_launcher {
                    self.game_call("glacier_say", vec![Value::String(format!("Update failed: {e}"))]);
                }
            }
        }
    }

    fn connect(&mut self, server: Server) {
        if self.pending.is_some() {
            return;
        }
        if server.web.is_some() {
            // (a second click while the first is on its way)
            if !self.opening.iter().any(|p| matches!(p, Page::Server(_))) {
                self.open_page(Page::Server(server));
            }
            return;
        }
        self.attempts += 1;
        self.pending = Some(self.attempts);
        prefetch::fetch(server, self.attempts, self.proxy.clone());
    }

    /// Asks the desktop for an activation token, then opens the page with it (at once where
    /// there are none).
    fn open_page(&mut self, page: Page) {
        #[cfg(target_os = "linux")]
        if let Some(main) = &self.main {
            use winit::platform::startup_notify::WindowExtStartupNotify;
            if main.window.request_activation_token().is_ok() {
                self.opening.push_back(page);
                return;
            }
        }
        self.open_now(page, None);
    }

    fn open_now(&mut self, page: Page, token: Option<String>) {
        match page {
            Page::Server(server) => match browser::open_app(server.web.as_deref().unwrap_or_default(), token) {
                // The site plays in its browser window; the server list has done its job.
                Ok(by) => {
                    tracing::info!("{} opened in {by}", server.name);
                    self.quit = true;
                }
                Err(e) => self.launcher(Some(("error", format!("Couldn't open a browser: {e}")))),
            },
            Page::Link(url) => {
                if let Err(e) = browser::open(url.as_str(), token) {
                    tracing::warn!("Couldn't open {url}: {e}");
                }
            }
        }
    }

    fn start(&mut self, server: Server, mut prefetched: Prefetched) {
        // A typed address is remembered once its server has answered.
        let typed = prefetched.typed.take().and_then(|typed| self.servers.iter().position(|s| s.is(&typed)));
        let listed = self.servers.iter().any(|s| s.is(&server));
        if typed.is_some() || !listed {
            match typed {
                Some(at) if listed => _ = self.servers.remove(at),
                Some(at) => self.servers[at] = server.clone(),
                None => self.servers.push(server.clone()),
            }
            servers::save(&self.servers);
            crate::icons::fetch_missing(&self.servers, self.proxy.clone());
        }
        let rooms = std::mem::take(&mut prefetched.rooms);
        let worlds = std::mem::take(&mut prefetched.worlds);
        let friend_images = std::mem::take(&mut prefetched.friend_images);
        let movie = server.client_url().and_then(|url| {
            Ok(Movie {
                url,
                flashvars: server.flashvars()?,
                media_root: Some(server.media_root()?),
                page_url: Some(server.page_url()?),
                sockets: server.sockets.clone(),
                prefetched,
                ui: true,
                game: false,
            })
        });
        let captcha = server.captcha.as_deref().and_then(|c| Url::parse(c).ok());
        match movie {
            Ok(movie) => {
                tracing::info!("Connecting to {} ({})", server.name, server.media);
                let origin = movie.page_url.as_ref().and_then(|p| p.join("/").ok());
                self.play(movie, captcha, &format!("Glacier | {}", server.name));
                self.set_icon(Some(&server));
                self.current = Some(server.clone());
                self.friends.rooms = rooms;
                self.friends.worlds = worlds;
                self.friends.images = friend_images;
                self.friends.avatar_base = origin.map(|o| o.to_string()).unwrap_or_default();
            }
            Err(e) => self.launcher(Some(("error", e.to_string()))),
        }
    }

    fn captcha_done(&mut self, result: Result<String, String>) {
        self.captcha_running = false;
        match result {
            Ok(token) => {
                *self.token.lock().expect("token lock") = Some(token.clone());
                self.game_call("finishedCaptcha", vec![Value::String(token)]);
            }
            Err(e) => tracing::warn!("Sign-in check failed: {e}"),
        }
    }

    /// A typed address whose site has no Flash client (an HTML5 one, like CPJourney's Yukon):
    /// remembered and opened like New Club Penguin, in a browser app window.
    fn web_client(&mut self, typed: Server, site: Url) {
        self.pending = None;
        if self.servers.iter().any(|s| s.media == typed.media) {
            return self.launcher(Some(("error", format!("{} has no Flash client.", typed.media))));
        }
        let server = Server { name: typed.name, web: Some(site.to_string()), ..Default::default() };
        self.servers.push(server.clone());
        servers::save(&self.servers);
        crate::icons::fetch_missing(&self.servers, self.proxy.clone());
        self.connect(server);
    }

    fn connect_typed(&mut self, typed: &str, name: String) {
        if self.pending.is_some() {
            return;
        }
        match Server::from_typed(typed) {
            Ok(server) if name.is_empty() => self.connect(server),
            Ok(server) => self.connect(Server { name, ..server }),
            Err(e) => self.launcher(Some(("error", e.to_string()))),
        }
    }

    fn edit(&mut self, index: usize, typed: &str, name: String) {
        if self.pending.is_some() {
            return;
        }
        let Some(old) = self.servers.get(index) else { return };
        // The same address: only the name changed.
        let same = typed.trim() == old.address();
        let address = if same {
            Ok((old.web.clone(), old.media.clone(), String::new()))
        } else if old.web.is_some() {
            Ok((Some(typed.trim().to_owned()), old.media.clone(), String::new()))
        } else {
            Server::from_typed(typed).map(|s| (None, s.media, s.name))
        };
        match address {
            Ok((web, media, host)) => {
                let old = self.servers[index].clone();
                let name = if name.is_empty() { if host.is_empty() { old.name.clone() } else { host } } else { name };
                // What else is known of a server goes with its address.
                self.servers[index] = if same { Server { name, ..old } } else { Server { name, media, web, ..Default::default() } };
                servers::save(&self.servers);
                crate::icons::fetch_missing(&self.servers, self.proxy.clone());
                self.launcher(None);
            }
            Err(e) => self.game_call("glacier_say", vec![Value::String(e.to_string())]),
        }
    }

    fn game_call(&self, name: &str, args: Vec<Value>) {
        if let Some(mut player) = self.main.as_ref().and_then(|m| m.player()) {
            player.call_internal_interface(name, args);
        }
    }

    fn hotkey(&mut self, key: Hotkey) {
        let Some(main) = &self.main else { return };
        match key {
            Hotkey::Fullscreen => {
                let next = match main.window.fullscreen() {
                    Some(_) => None,
                    None => Some(Fullscreen::Borderless(None)),
                };
                main.window.set_fullscreen(next);
            }
            Hotkey::Stats => self.toggle_stats(),
            Hotkey::Redraws => {
                ruffle_render_wgpu::damage::set_flashing(!ruffle_render_wgpu::damage::flashing());
                self.game_call("glacier_refresh", Vec::new());
            }
            #[cfg(feature = "devtools")]
            Hotkey::Marks => {
                // Marks on screen, and every draw recorded: saved to snowballs.txt in the cache
                // folder (with the smooth motion settings in force) when turned off again.
                let on = !ruffle_core::inspect::marking();
                ruffle_core::inspect::marks(on.then_some(".ballnormal"));
                if on {
                    ruffle_core::inspect::trace_start(".ballnormal");
                } else {
                    let settings = self.settings.lock().expect("settings lock");
                    let header = format!(
                        "# motion_fps={} smooth_frames={} snowball={} hop={}",
                        settings.motion_fps, settings.smooth_frames, settings.snowball, settings.motion_hop
                    );
                    drop(settings);
                    let lines = ruffle_core::inspect::trace_take();
                    let path = crate::paths::cache().join("snowballs.txt");
                    let text = std::iter::once(header).chain(lines).collect::<Vec<_>>().join("\n");
                    match std::fs::write(&path, text) {
                        Ok(()) => tracing::info!("snowball draws saved to {}", path.display()),
                        Err(e) => tracing::warn!("couldn't save {}: {e}", path.display()),
                    }
                }
            }
            // The client's menus would open unseen under a multiplayer game; the menu key (and a
            // phone's Back) leaves the game instead, a way out of one that is stuck.
            Hotkey::Settings if main.overlay.is_some() => {}
            Hotkey::Menu if main.overlay.is_some() => self.return_to_client(None),
            Hotkey::Settings => self.game_call("glacier_toggle_settings", Vec::new()),
            Hotkey::Menu => self.game_call("glacier_toggle_menu", Vec::new()),
            Hotkey::Launcher => self.launcher(None),
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let (Some(main), Some(descriptors)) = (&self.main, &self.descriptors) {
            if self.suspended {
                self.suspended = false;
                if let Err(e) = main.surface.resume(descriptors, &main.window) {
                    tracing::error!("No screen: {e}");
                }
                main.resize(main.window.inner_size());
                if let Some(mut player) = main.player() {
                    player.set_is_playing(true);
                }
                if let Some(mut game) = main.game() {
                    game.set_is_playing(true);
                }
            }
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Glacier")
            .with_inner_size(test_window_size().unwrap_or(LogicalSize::new(950.0, 600.0)));
        // Wayland names the window's desktop entry (and so its icon) by this app ID.
        #[cfg(target_os = "linux")]
        let attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(attrs, "glacier", "glacier");
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        let choices = self.settings.lock().expect("settings lock").renderer.backends();
        let mut errors = Vec::new();
        let descriptors = choices.into_iter().find_map(|backends| player::gpu(&window, backends).map_err(|e| errors.push(format!("{backends:?}: {e}"))).ok());
        let descriptors = Arc::new(descriptors.unwrap_or_else(|| panic!("no usable graphics\n{}", errors.join("\n"))));
        self.note_adapter(&descriptors);
        let main = Pane::new(window, &descriptors).expect("create window surface");
        self.main = Some(main);
        self.apply_settings();
        self.descriptors = Some(descriptors);
        crate::icons::fetch_missing(&self.servers, self.proxy.clone());
        crate::update::clean_up();
        if self.settings.lock().expect("settings lock").check_updates {
            crate::update::check(self.proxy.clone());
        }
        self.launcher(None);
    }

    /// Android: the app went to the background.
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.suspended = true;
        if let Some(main) = &self.main {
            if let Some(mut player) = main.player() {
                player.set_is_playing(false);
            }
            if let Some(mut game) = main.game() {
                game.set_is_playing(false);
            }
            main.surface.suspend();
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Task(Task(runnable)) => {
                let generation = *runnable.metadata();
                if self.main.as_ref().is_some_and(|p| p.owns(generation)) {
                    runnable.run();
                }
            }
            UserEvent::ConnectIndex(i) => match self.servers.get(i).cloned() {
                Some(server) => self.connect(server),
                None => self.launcher(Some(("error", format!("No server #{i}")))),
            },
            UserEvent::ConnectTyped(typed, name) => self.connect_typed(&typed, name),
            UserEvent::Forget(_) if self.pending.is_some() => {}
            UserEvent::Forget(i) => {
                if i < self.servers.len() {
                    self.servers.remove(i);
                    servers::save(&self.servers);
                }
                self.launcher(None);
            }
            UserEvent::Edit(i, typed, name) => self.edit(i, &typed, name),
            UserEvent::Ping(index, ms) if self.on_launcher => {
                self.game_call("glacier_ping", vec![Value::Number(index as f64), Value::Number(ms.map_or(-1.0, f64::from))]);
            }
            UserEvent::Ping(..) => {}
            UserEvent::PingReady if self.on_launcher => {
                self.pinging = Some(crate::ping::start(&self.servers, self.proxy.clone()));
                // Found while the launcher was loading.
                if let Some(update) = &self.update {
                    self.show_update(self.update_label(update), false);
                }
            }
            UserEvent::PingReady => {}
            UserEvent::CaptchaNeeded(url) => {
                if !std::mem::replace(&mut self.captcha_running, true) {
                    *self.token.lock().expect("token lock") = None;
                    captcha::request(url.to_string(), self.proxy.clone());
                }
            }
            UserEvent::Captcha(result) => self.captcha_done(result),
            UserEvent::Start(attempt, server, prefetched) if self.pending == Some(attempt) => {
                self.pending = None;
                self.start(server, *prefetched);
            }
            UserEvent::ConnectFailed(attempt, message) if self.pending == Some(attempt) => {
                self.launcher(Some(("error", message)));
            }
            UserEvent::WebClient(attempt, server, site) if self.pending == Some(attempt) => self.web_client(*server, site),
            UserEvent::Progress(attempt, fraction) if self.pending == Some(attempt) => {
                self.game_call("glacier_progress", vec![Value::Number(fraction)]);
            }
            UserEvent::Loader(attempt, library) if self.pending == Some(attempt) => {
                self.game_call("glacier_loader", vec![Value::String(library.to_string())]);
            }
            // A connection the user abandoned (Ctrl+L) or a duplicate.
            UserEvent::Start(..)
            | UserEvent::ConnectFailed(..)
            | UserEvent::WebClient(..)
            | UserEvent::Progress(..)
            | UserEvent::Loader(..) => {}
            UserEvent::Disney(name, args) => {
                let calls = self.friends.disney(&name, &args);
                self.game_calls(calls);
            }
            UserEvent::Buddy(action, id) => {
                let calls = self.friends.buddy(&action, id);
                self.game_calls(calls);
            }
            UserEvent::PanelReady => {
                self.game_calls(self.friends.panel_ready());
            }
            UserEvent::Update(update) => {
                let label = self.update_label(&update);
                self.update = Some(update);
                self.show_update(label, false);
            }
            UserEvent::InstallUpdate => {
                if let Some(update) = self.update.clone().filter(|_| !self.updating) {
                    self.updating = true;
                    crate::update::install(update, self.proxy.clone());
                }
            }
            UserEvent::Updating(label) => self.show_update(label, true),
            UserEvent::Updated(result) => self.updated(result),
            UserEvent::SettingsChanged => self.apply_settings(),
            UserEvent::Control(line, reply) => self.control(&line, reply),
            UserEvent::UiReady => {
                self.ui_ready = true;
                self.show_lock();
            }
            UserEvent::LockArea(area) => self.lock_area = Some(area),
            UserEvent::Socket(host, port) => {
                if self.friends.joined(&host, port) {
                    self.game_calls(vec![self.friends.refresh()]);
                }
            }
            UserEvent::OpenLink(url) => self.open_page(Page::Link(url)),
            #[cfg(all(target_os = "android", feature = "tour"))]
            UserEvent::Tour(what) => match (what.strip_prefix("redraws "), Url::parse(&what)) {
                (Some(on), _) => ruffle_render_wgpu::damage::set_flashing(on == "on"),
                (None, Ok(url)) => {
                    self.play(Movie { ui: true, ..Movie::local(url, Vec::new()) }, None, "Glacier");
                    self.stats.more = Some("Vulkan".into());
                    self.stats.set_enabled(true);
                }
                _ => {}
            },
            #[cfg(target_os = "android")]
            #[cfg(target_os = "android")]
            UserEvent::Back if self.main.as_mut().is_some_and(|main| main.back()) => {}
            #[cfg(target_os = "android")]
            UserEvent::Back => {
                // All of the movie shows again: the menu is in its middle.
                if let Some(mut player) = self.main.as_ref().and_then(|main| main.shown()) {
                    player.pinch_stage(0.0, (0.0, 0.0), (0.0, 0.0));
                }
                self.hotkey(Hotkey::Menu);
            }
            #[cfg(target_os = "android")]
            UserEvent::Typed(back, text) => {
                if let Some(main) = &mut self.main {
                    main.typed(back, &text);
                }
            }
            UserEvent::LockToggle => self.toggle_lock(),
            UserEvent::Menu(choice) => self.menu(&choice),
            UserEvent::Reload => {
                if let Some(server) = self.current.clone() {
                    tracing::info!("Reloading {}", server.name);
                    self.connect(server);
                }
            }
            UserEvent::Icon(index, url) if self.on_launcher => {
                self.game_call("glacier_icon", vec![Value::Number(index as f64), Value::String(url.into())]);
            }
            UserEvent::Icon(..) => {}
            UserEvent::LaunchMp(details) => {
                let server = self.current.clone();
                self.launch_game(&details, server.as_ref(), None);
            }
            UserEvent::MpSession(launch, session) => self.game_session(launch, session),
            UserEvent::ReturnToCp(command) => self.return_to_client(command),
            UserEvent::GameOver(command) if self.main.as_ref().is_none_or(|main| main.overlay.is_none()) => {
                tracing::debug!("A game gone already ended ({command:?}): ignored");
            }
            UserEvent::GameOver(command) => self.return_to_client(command),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.main.as_ref().is_some_and(|m| m.window.id() == id) && self.locked_out(&event) {
            return;
        }
        let Some(pane) = self.main.as_mut().filter(|m| m.window.id() == id) else { return };
        match event {
            WindowEvent::CloseRequested => {
                crate::crash::log("no crash: the desktop asked the window to close");
                event_loop.exit();
            }
            WindowEvent::Destroyed => {
                crate::crash::log("the window was destroyed");
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => {
                if pane.redraw() {
                    self.stats.frame();
                }
            }
            WindowEvent::Resized(size) => {
                pane.resize(size);
                self.note_window_size();
            }
            WindowEvent::Focused(focused) => {
                pane.input(WindowEvent::Focused(focused));
                self.focused = focused;
                self.apply_sound();
            }
            WindowEvent::ActivationTokenDone { token, .. } => {
                if let Some(page) = self.opening.pop_front() {
                    self.open_now(page, Some(token.into_raw()));
                }
            }
            other => {
                if let Some(key) = pane.input(other) {
                    self.hotkey(key);
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.quit {
            return event_loop.exit();
        }
        let mut next = None;
        let draw = self.may_draw();
        let background_due = self.background_due();
        #[cfg(target_os = "android")]
        let started = crate::android::hint::cpu_time();
        if let Some(pane) = &mut self.main {
            next = pane.tick();
            if draw && pane.render_if_needed() {
                self.stats.frame();
            } else if !draw {
                // A skipped draw leaves the render time behind, so the wake-up it asks for has
                // passed already: wake for the movie's next frame or the next background draw.
                next = next.map(|n| n.max(pane.next_frame.min(background_due)));
            }
        }
        #[cfg(target_os = "android")]
        {
            let worked = crate::android::hint::cpu_time().saturating_sub(started);
            if worked > std::time::Duration::from_micros(200) {
                crate::android::hint::worked(worked);
                crate::android::hint::log(worked);
            }
        }
        #[cfg(feature = "devtools")]
        self.swap_own_swfs();
        // Test builds on a phone: what is off the stage but still run each frame.
        #[cfg(all(target_os = "android", feature = "devtools"))]
        {
            static NEXT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
            let now = std::time::Instant::now();
            let mut next = NEXT.lock().expect("orphans lock");
            if next.is_none_or(|next| now >= next) {
                *next = Some(now + std::time::Duration::from_secs(30));
                if let Some(mut player) = self.main.as_ref().and_then(|main| main.player()) {
                    tracing::info!("ORPHANS {}", ruffle_core::inspect::orphan_classes(&mut player));
                }
            }
        }
        let drawn = || self.main.as_ref().map_or(((0, 0), 1.0), |main| main.drawn_size());
        if let Some(lines) = self.stats.update(drawn) {
            self.show_stats(&lines);
            #[cfg(feature = "tour")]
            tracing::info!("STATS {}", lines.replace('\n', " | "));
        }
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

/// Test builds: `GLACIER_WINDOW=<width>x<height>` opens the window that size (logical pixels).
/// Desktops honour an app's size when its window opens, not always later (crust doesn't).
fn test_window_size() -> Option<LogicalSize<f64>> {
    if !cfg!(feature = "devtools") {
        return None;
    }
    let size = std::env::var("GLACIER_WINDOW").ok()?;
    let (width, height) = size.split_once('x')?;
    Some(LogicalSize::new(width.parse().ok()?, height.parse().ok()?))
}
