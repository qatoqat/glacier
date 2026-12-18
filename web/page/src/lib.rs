//! glacier in a browser page: seaweed's web player (`seaweed_embed::host`, seaweed-web under the
//! desktop's name for seaweed-embed) with the desktop's launcher (launcher/launcher.swf), then a
//! server's game under the in-game UI (launcher/ui.swf); their calls are answered here. The
//! settings, logs and friends are the desktop's own files. In the page's address,
//! `server=cpzero` (or `local`, or on this computer `offline`) skips the launcher.
//!
//! The UI shares the stage with the server's movie, whose scripts could make the same calls, so
//! the `glacier_` ones are answered only when the UI's own code makes them (a module's code, or
//! the launcher's while it is the root movie), and the ones that change something only while
//! the user's input is being handled, as a movie could click the UI's buttons by script
//! (`Glacier::call`). The server list only changes while the launcher plays, and no server's
//! code ever runs in the launcher's player.

#[allow(dead_code)] // The desktop's own parts.
#[path = "../../../src/friends.rs"]
mod friends;
#[path = "../../../src/detail.rs"]
mod detail;
#[path = "../../../src/logs.rs"]
mod logs;
#[allow(dead_code)] // The desktop's window sizes.
#[path = "../../../src/settings.rs"]
mod settings;
#[path = "../../../src/server.rs"]
mod server;
mod engine;
mod kept;
mod player;
mod saves;
mod servers;

use detail::Detail;
use engine::Value;
use friends::{Call, Friends};
use seaweed_embed::host::{self, Movie, download, in_input, is_fullscreen, open_tab, set_fullscreen, show};
use seaweed_embed::{ExternalCx, ModuleOptions, RenderMode, Session, Storage};
use server::Server;
use settings::{Renderer, Settings, VSYNC};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use url::Url;
use wasm_bindgen::prelude::*;
use web_sys::{Event, HtmlElement, KeyboardEvent};

const LAUNCHER: &[u8] = include_bytes!("../../../launcher/launcher.swf");
const UI: &[u8] = include_bytes!("../../../launcher/ui.swf");

/// The settings' place in the browser's storage. The movies' own saves are kept under names with
/// a `/` (host, path and name), so none can be this one.
const SAVED: &str = "glacier.settings";

/// The game's size in the page (a class of `#game`), and its place in the browser's storage.
const SIZES: [&str; 4] = ["fill", "small", "normal", "large"];
const SAVED_SIZE: &str = "glacier.size";
const SAVED_PLACE: &str = "glacier.place";
/// Where the game and its bar are in a taller window: at its top, a little below, or in the middle.
const PLACES: [&str; 3] = ["top", "gap", "centre"];
const SAVED_GAP: &str = "glacier.gap";
/// How far below its bar the game is.
const GAPS: [&str; 3] = ["none", "near", "far"];
/// The player chosen last with the top bar's switch, in the browser's storage: Ruffle's page, one
/// folder up, goes on to this one when it is "seaweed". The two pages share the site's storage:
/// the same settings, servers and saves.
const SAVED_PLAYER: &str = "glacier.player";

/// What waits for the player, which is busy when the page hears of it.
enum Todo {
    Calls(Vec<Call>),
    Disney(String, Vec<Value>),
    Buddy(String, String),
    Settings,
    Menu(String),
    UiReady,
    /// The client started a multiplayer game (`NO_MULTIPLAYER`).
    Multiplayer,
}

/// What the page says when the client starts a multiplayer game (Card-Jitsu Snow): the apps play
/// it over the client, but its session comes from the server's own site, which lets no other site
/// read its answer. The client then goes on as if the game had ended.
const NO_MULTIPLAYER: &str = "Card-Jitsu Snow plays in the Glacier app (Windows, Linux, Android), not on the web.";

/// Shows `text` in the page's `#message`, until the next click.
fn say(text: &str) {
    if let Some(message) = element("message") {
        message.set_text_content(Some(text));
    }
}


struct Glacier {
    settings: RefCell<Settings>,
    friends: RefCell<Friends>,
    todo: RefCell<Vec<Todo>>,
    servers: RefCell<Vec<Server>>,
    /// The server being played; none in the launcher.
    current: RefCell<Option<Server>>,
    /// A server is being connected to.
    pending: Cell<bool>,
    /// Whether the client has loaded its start screen (`server::is_start_screen`).
    started: Cell<bool>,
    /// The typed address no game was found at.
    not_found: RefCell<String>,
    size: Cell<&'static str>,
    place: Cell<&'static str>,
    gap: Cell<&'static str>,
    ui_loaded: Cell<bool>,
    ui_ready: Cell<bool>,
    /// What the renderer runs on, for the settings window.
    active: RefCell<String>,
    focused: Cell<bool>,
    /// Where `media*.clubpenguin.com` requests of the game go.
    media_root: RefCell<Option<Url>>,
    /// Since the last stats: ms of work, and when that was.
    worked: Cell<f64>,
    since: Cell<f64>,
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn option(wanted: &str) -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    let mut options = search.trim_start_matches('?').split('&').map(|o| o.split_once('=').unwrap_or((o, "")));
    options.find(|(name, _)| *name == wanted).map(|(_, value)| value.to_owned())
}

/// Whether the page runs on the visitor's own computer (`public` in its address: as if not).
fn is_local() -> bool {
    let host = web_sys::window().and_then(|w| w.location().hostname().ok());
    matches!(host.as_deref(), Some("127.0.0.1" | "localhost")) && option("public").is_none()
}

/// What the page is at: `launcher`, `connecting`, or nothing for a game.
fn set_body_class(class: &str) {
    if let Some(body) = web_sys::window().and_then(|w| w.document()?.body()) {
        body.set_class_name(class);
    }
}

fn element(id: &str) -> Option<HtmlElement> {
    web_sys::window()?.document()?.get_element_by_id(id)?.dyn_into().ok()
}

/// glacier's version, and on one's own computer when this build was made: the tool that builds the
/// page writes both there.
fn version() -> Option<String> {
    let root = web_sys::window()?.document()?.document_element()?;
    let version = root.get_attribute("data-version")?;
    if !is_local() {
        return Some(version);
    }
    let ms: f64 = root.get_attribute("data-built")?.parse().ok()?;
    let date = js_sys::Date::new(&ms.into());
    let (year, month, day) = (date.get_full_year(), date.get_month() + 1, date.get_date());
    let (hours, minutes, seconds) = (date.get_hours(), date.get_minutes(), date.get_seconds());
    Some(format!("{version} ({:02}{month:02}{day:02}{hours:02}{minutes:02}{seconds:02})", year % 100))
}

/// Log lines go to the console window's list (logs.rs) and, warnings and errors, to the browser's.
fn set_up_logs() {
    use tracing_subscriber::layer::SubscriberExt;
    let subscriber = tracing_subscriber::registry().with(logs::Recent).with(Console);
    let _ = tracing::subscriber::set_global_default(subscriber);
}

struct Console;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Console {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
        struct Message(String);
        impl tracing::field::Visit for Message {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write;
                let _ = if field.name() == "message" { write!(self.0, "{value:?}") } else { write!(self.0, " {}={value:?}", field.name()) };
            }
        }
        let level = *event.metadata().level();
        if level > tracing::Level::INFO {
            return;
        }
        let mut message = Message(String::new());
        event.record(&mut message);
        let line = format!("{}: {}", event.metadata().target(), message.0).into();
        match level {
            tracing::Level::ERROR => web_sys::console::error_1(&line),
            tracing::Level::WARN => web_sys::console::warn_1(&line),
            _ => web_sys::console::log_1(&line),
        }
    }
}

#[wasm_bindgen(start)]
async fn start() {
    set_up_logs();
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&info.to_string().into());
        show(&format!("Glacier stopped: {info}"));
    }));
    let saved = storage().and_then(|s| s.get_item(SAVED).ok()?);
    let mut settings: Settings = saved.and_then(|s| serde_json::from_str(&s).ok())
        // As the Ruffle-based page did: a page is drawn at the display's rate anyway.
        .unwrap_or_else(|| Settings { motion_fps: VSYNC, ..Settings::default() });
    // The desktop's renderer names; a page has WebGPU or WebGL behind "vulkan".
    if settings.renderer == Renderer::OpenGl {
        settings.renderer = Renderer::Vulkan;
    }
    let page = Rc::new(Glacier {
        settings: RefCell::new(settings),
        friends: RefCell::default(),
        todo: RefCell::default(),
        servers: RefCell::new(servers::load()),
        current: RefCell::default(),
        pending: Cell::new(false),
        started: Cell::new(false),
        not_found: RefCell::default(),
        size: Cell::new(SIZES[0]),
        place: Cell::new(PLACES[0]),
        gap: Cell::new(GAPS[0]),
        ui_loaded: Cell::new(false),
        ui_ready: Cell::new(false),
        active: RefCell::default(),
        focused: Cell::new(true),
        media_root: RefCell::default(),
        worked: Cell::new(0.0),
        since: Cell::new(0.0),
    });
    PAGE.with(|p| *p.borrow_mut() = Some(page.clone()));
    if let Some(size) = storage().and_then(|s| s.get_item(SAVED_SIZE).ok()?) {
        page.resize(&size);
    }
    for (item, now) in [(SAVED_PLACE, &page.place), (SAVED_GAP, &page.gap)] {
        if let Some(choice) = storage().and_then(|s| s.get_item(item).ok()?) {
            page.choose(now, &choice);
        }
    }
    button(&page, "menu", |page| page.call_ui("glacier_toggle_menu"));
    button(&page, "open-menu", |page| page.call_ui("glacier_toggle_menu"));
    button(&page, "home", Glacier::go_home);
    button(&page, "stats", Glacier::toggle_stats);
    button(&page, "settings", |page| page.call_ui("glacier_toggle_settings"));
    button(&page, "switch", |_| switch_player());
    button(&page, "full", |_| _ = set_fullscreen(true));
    // Opens the page's own popover.
    button(&page, "get", |_| {});
    watch_fullscreen(&page);
    close_message_on_click();
    if let Err(e) = host::set_up(page.clone()) {
        return show(&format!("Glacier can't start: {e}"));
    }
    match option("server").as_deref() {
        Some("cpzero") => connect(page, server::cpzero()).await,
        Some("local") => connect(page, servers::local_wand()).await,
        Some("offline") if is_local() => connect(page, servers::offline()).await,
        _ => launcher(page, None).await,
    }
}

thread_local! {
    static PAGE: RefCell<Option<Rc<Glacier>>> = const { RefCell::new(None) };
}

fn spawn<F: Future<Output = ()> + 'static>(task: impl FnOnce(Rc<Glacier>) -> F) {
    if let Some(page) = PAGE.with(|page| page.borrow().clone()) {
        wasm_bindgen_futures::spawn_local(task(page));
    }
}

/// The renderer the settings ask for.
fn render_mode(settings: &Settings) -> RenderMode {
    match settings.renderer {
        Renderer::Auto => RenderMode::Auto,
        Renderer::Software => RenderMode::Cpu,
        Renderer::Vulkan | Renderer::OpenGl => RenderMode::Gpu,
    }
}

async fn play(page: &Rc<Glacier>, mut movie: Movie, server: Option<Server>) {
    let title = server.as_ref().map_or("Glacier".to_owned(), |server| format!("Glacier | {}", server.name));
    let class = if server.is_some() { "" } else { "launcher" };
    page.ui_loaded.set(false);
    page.ui_ready.set(false);
    page.started.set(false);
    page.friends.take();
    page.todo.replace(vec![Todo::Settings]);
    page.media_root.replace(server.as_ref().and_then(|s| s.media_root().ok()));
    page.current.replace(server);
    if let Some(document) = web_sys::window().and_then(|w| w.document()) {
        document.set_title(&title);
    }
    set_body_class(class);
    let settings = page.settings.borrow().clone();
    movie.mode = Some(render_mode(&settings));
    movie.letterbox = Some(player::letterbox(settings.side_color()));
    movie.object_id = Some("glacier".to_owned());
    let played = host::play(movie).await;
    match played {
        Ok(()) => show(""),
        Err(e) => show(&format!("The player didn't start: {e}")),
    }
    page.pending.set(false);
}

/// Shows the launcher, in place of the game if one is played.
async fn launcher(page: Rc<Glacier>, error: Option<String>) {
    let mut flashvars = servers::launcher_flashvars(&page.servers.borrow());
    flashvars.extend(error.map(|error| ("error".to_owned(), error)));
    let url = "https://glacier.invalid/launcher.swf".to_owned();
    let servers = page.servers.borrow().clone();
    let fonts = kept::fonts(&servers).await;
    play(&page, Movie { url, data: LAUNCHER.to_vec(), flashvars, fonts, ..Movie::default() }, None).await;
}

/// Gets the icons not kept yet, and shows each in the launcher as it arrives.
async fn missing_icons(page: Rc<Glacier>) {
    let servers = page.servers.borrow().clone();
    for (index, server) in servers.iter().enumerate().filter(|(_, s)| kept::icon(s).is_none()) {
        let Some(icon) = kept::fetch_icon(server).await else { continue };
        // The list may have changed meanwhile.
        let site = server::icon_site(server);
        let same = page.servers.borrow().get(index).is_some_and(|now| server::icon_site(now) == site);
        if same && page.current.borrow().is_none() {
            page.later(Todo::Calls(vec![("glacier_icon", vec![Value::Number(index as f64), Value::String(icon)])]));
        }
    }
}

/// Downloads a server's client and plays it, or says in the launcher why it can't.
async fn connect(page: Rc<Glacier>, server: Server) {
    page.pending.set(true);
    let first = element("player").is_some_and(|player| player.child_element_count() == 0);
    set_body_class("connecting");
    if first {
        show(&format!("Connecting to {}…", server.name));
    }
    let others = page.servers.borrow().clone();
    match client(&server, &others).await {
        Ok(movie) => {
            play(&page, movie, Some(server)).await;
            friends_data(page).await;
        }
        Err(e) => {
            let error = format!("{} can't be played here: {e}", server.name);
            page.pending.set(false);
            if first || page.current.borrow().is_some() {
                launcher(page, Some(error)).await;
            } else {
                set_body_class("launcher");
                page.list(&page.servers.borrow(), &[("error", &error)]);
            }
        }
    }
}

/// Adds a server, or brings the same one of the list up to date.
fn add(servers: &mut Vec<Server>, server: Server) -> Server {
    match servers.iter_mut().find(|s| s.is(&server)) {
        Some(known) => *known = server.clone(),
        None => servers.push(server.clone()),
    }
    server
}

/// A typed address without WebSockets: plays the server its play page tells of. Without one it
/// asks for them, and given the same again keeps a website, which opens in a tab. `edited` is the
/// place in the list of an edited one, which is only saved.
async fn look_up(page: Rc<Glacier>, address: String, name: String, edited: Option<usize>) {
    // Asked once already: it is to be a website.
    let again = page.not_found.take() == address;
    let found = match Url::parse(&address) {
        Ok(url) if !again => servers::find(&url).await,
        _ => None,
    };
    page.pending.set(false);
    if found.is_none() && !again {
        let button = if edited.is_some() { "SAVE" } else { "CONNECT" };
        let error = format!("No game found there. Press {button} again to open it in a new tab, or fill in its WebSockets.");
        if edited.is_some() {
            page.later(Todo::Calls(vec![("glacier_say", vec![Value::String(error)])]));
        } else {
            let typed = [("typed", address.as_str()), ("typed_name", &name), ("typed_sockets", ""), ("error", &error)];
            page.list(&page.servers.borrow(), &typed);
        }
        page.not_found.replace(address);
        return;
    }
    let host = || Url::parse(&address).ok().and_then(|url| Some(url.host_str()?.to_owned())).unwrap_or_default();
    let mut server = found.unwrap_or_else(|| Server { name: host(), web: Some(address.clone()), ..Server::default() });
    if !name.is_empty() {
        server.name = name;
    }
    {
        let mut servers = page.servers.borrow_mut();
        match edited.and_then(|index| servers.get_mut(index)) {
            Some(old) => *old = server.clone(),
            None => _ = add(&mut servers, server.clone()),
        }
        servers::save(&servers);
    }
    if server.web.is_none() && edited.is_none() {
        page.pending.set(true);
        return connect(page, server).await;
    }
    page.list(&page.servers.borrow(), &[]);
    if let (Some(web), None) = (server.web.as_deref(), edited) {
        open_tab(web);
    }
}

async fn client(server: &Server, others: &[Server]) -> Result<Movie, String> {
    let wrong = |e: anyhow::Error| e.to_string();
    let url = server.client_url().map_err(wrong)?;
    let data = download(url.as_str()).await.map_err(|e| match e.strip_prefix("HTTP ") {
        Some(status) => format!("its game file answers {status}."),
        // The browser doesn't tell a page which.
        None => "it is offline, or doesn't let other sites' pages load its files.".to_owned(),
    })?;
    if swf::decompress_swf(&data[..]).is_err() {
        return Err("there is no Flash client at its address.".to_owned());
    }
    // A server without fonts borrows those kept of others, for glacier's own windows.
    let mut fonts = if server.fonts.is_empty() { kept::fonts(others).await } else { Vec::new() };
    for font in &server.fonts {
        match kept::font(font).await {
            Ok(library) => fonts.push(library),
            Err(e) => tracing::warn!("{font}: {e:?}"),
        }
    }
    let storage = match saves::Saves::open(server::save_folder(server.page_url().ok().as_ref(), &url)).await {
        Ok(saves) => Some(Box::new(saves) as Box<dyn Storage>),
        Err(e) => {
            tracing::warn!("The game's saves won't be kept: {e:?}");
            None
        }
    };
    Ok(Movie {
        url: url.to_string(),
        data,
        flashvars: server.flashvars().map_err(wrong)?,
        page: Some(server.page_url().map_err(wrong)?.to_string()),
        storage,
        sockets: server.sockets.clone().into_iter().collect(),
        fonts,
        ..Movie::default()
    })
}

/// The settings window shows whether the page is fullscreen, which Esc and F11 change too.
fn watch_fullscreen(page: &Rc<Glacier>) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
    let page = page.clone();
    let changed = Closure::<dyn FnMut()>::new(move || page.call_ui("glacier_refresh"));
    let _ = document.add_event_listener_with_callback("fullscreenchange", changed.as_ref().unchecked_ref());
    changed.forget();
}

/// A message over the game goes at the next click.
fn close_message_on_click() {
    let Some(window) = web_sys::window() else { return };
    let close = Closure::<dyn FnMut()>::new(|| show(""));
    let _ = window.add_event_listener_with_callback_and_bool("pointerdown", close.as_ref().unchecked_ref(), true);
    close.forget();
}

/// To the other player's page, with the same address options (`server=...`), remembered for the
/// next visit.
fn switch_player() {
    if let Some(storage) = storage() {
        let _ = storage.set_item(SAVED_PLAYER, "ruffle");
    }
    let Some(location) = web_sys::window().map(|w| w.location()) else { return };
    let rest = format!("{}{}", location.search().unwrap_or_default(), location.hash().unwrap_or_default());
    let _ = location.assign(&format!("../{rest}"));
}

/// A button of the page around the game. The game keeps the keyboard.
fn button(page: &Rc<Glacier>, id: &str, press: impl Fn(&Glacier) + 'static) {
    let Some(button) = element(id) else { return };
    let page = page.clone();
    let click = Closure::<dyn FnMut(Event)>::new(move |_| press(&page));
    let keep_focus = Closure::<dyn FnMut(Event)>::new(|event: Event| event.prevent_default());
    let _ = button.add_event_listener_with_callback("click", click.as_ref().unchecked_ref());
    let _ = button.add_event_listener_with_callback("mousedown", keep_focus.as_ref().unchecked_ref());
    click.forget();
    keep_focus.forget();
}

/// The buddy panel's public files: worlds, room names and the web panel's icons.
async fn friends_data(page: Rc<Glacier>) {
    async fn text(url: Option<Url>) -> String {
        let Some(url) = url else { return String::new() };
        match download(url.as_str()).await {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => {
                tracing::debug!("{url}: {e}");
                String::new()
            }
        }
    }
    let Some(server) = page.current.borrow().clone() else { return };
    let Some(site) = server.page_url().ok().and_then(|p| p.join("/").ok()) else { return };
    page.friends.borrow_mut().avatar_base = site.to_string();
    let worlds = friends::parse_worlds(&text(site.join("servers.xml").ok()).await);
    let images = friends::parse_images(&text(site.join("content/images.jsonp").ok()).await);
    let rooms = server.media_url().ok().and_then(|p| p.join("en/web_service/game_configs/rooms.jsonp").ok());
    let rooms = friends::parse_rooms(&text(rooms).await);
    // The player went elsewhere meanwhile.
    if page.current.borrow().as_ref().is_none_or(|now| now.media != server.media) {
        return;
    }
    let mut friends = page.friends.borrow_mut();
    (friends.worlds, friends.images, friends.rooms) = (worlds, images, rooms);
    if page.ui_ready.get() {
        page.todo.borrow_mut().push(Todo::Calls(friends.panel_ready()));
        host::wake();
    }
}

/// The client's media hosts (`media*.clubpenguin.com`), pointed at the server's media root.
fn rewrite(url: Url, root: Option<&Url>) -> Url {
    let Some(root) = root else { return url };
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

impl Glacier {
    fn later(&self, todo: Todo) -> Option<Value> {
        self.todo.borrow_mut().push(todo);
        host::wake();
        Some(Value::Undefined)
    }

    fn toggle_stats(&self) {
        let next = self.settings.borrow().next_stats();
        self.set("stats_level", &next);
    }

    /// Starts the server's client again.
    fn start_over(&self) {
        let current = self.current.borrow().clone();
        if let Some(server) = current
            && !self.pending.replace(true)
        {
            spawn(|page| connect(page, server));
        }
    }

    /// Back to the server list; asks first in a game, which it ends.
    fn go_home(&self) {
        let leave = |window: web_sys::Window| window.confirm_with_message("Leave the game and go to the server list?").unwrap_or(false);
        if self.current.borrow().is_none() || web_sys::window().is_some_and(leave) {
            self.later(Todo::Menu("launcher".to_owned()));
        }
    }

    fn call_ui(&self, name: &'static str) {
        if self.ui_ready.get() {
            self.later(Todo::Calls(vec![(name, Vec::new())]));
        }
    }

    /// Gives the launcher the list anew.
    fn list(&self, servers: &[Server], more: &[(&str, &str)]) {
        let more = more.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
        let vars = servers::launcher_flashvars(servers).into_iter().chain(more);
        let vars = Value::Object(vars.map(|(name, value)| (name, Value::String(value))).collect());
        self.later(Todo::Calls(vec![("glacier_servers", vec![vars])]));
        spawn(missing_icons);
    }

    /// The launcher's calls.
    fn pick(&self, name: &str, args: &[Value]) {
        if self.pending.get() || self.current.borrow().is_some() {
            return;
        }
        let text = |i: usize| match args.get(i) {
            Some(Value::String(s)) => s.as_str(),
            _ => "",
        };
        let index = match args.first() {
            Some(Value::Number(index)) => Some(*index as usize),
            _ => None,
        };
        let say = |e: String| _ = self.later(Todo::Calls(vec![("glacier_say", vec![Value::String(e)])]));
        let mut servers = self.servers.borrow_mut();
        let picked = match (name, index) {
            ("glacier_connect", Some(index)) => servers.get(index).cloned(),
            ("glacier_connect", None) => match servers::typed(text(0), text(1), text(2)) {
                Ok(Server { web: Some(web), .. }) => {
                    self.pending.set(true);
                    let name = text(1).trim().to_owned();
                    return spawn(|page| look_up(page, web, name, None));
                }
                Ok(server) => Some(add(&mut servers, server)),
                Err(e) => {
                    let typed = [("typed", text(0)), ("typed_name", text(1)), ("typed_sockets", text(2)), ("error", &e)];
                    return self.list(&servers, &typed);
                }
            },
            ("glacier_edit", Some(index)) if index < servers.len() => match servers::typed(text(1), text(2), text(3)) {
                // The same address: the rest of what is known of the server stays.
                Ok(new) if text(1).trim() == servers[index].address() && (new.web.is_none() || servers[index].web.is_some()) => {
                    let name = if text(2).trim().is_empty() { servers[index].name.clone() } else { new.name };
                    let media = if new.web.is_none() && servers[index].web.is_some() { new.media } else { servers[index].media.clone() };
                    servers[index] = Server { name, media, web: new.web, sockets: new.sockets, ..servers[index].clone() };
                    None
                }
                Ok(Server { web: Some(web), .. }) => {
                    self.pending.set(true);
                    let name = text(2).trim().to_owned();
                    return spawn(move |page| look_up(page, web, name, Some(index)));
                }
                Ok(new) => {
                    servers[index] = new;
                    None
                }
                Err(e) => return say(e),
            },
            ("glacier_forget", Some(index)) if index < servers.len() => {
                servers.remove(index);
                None
            }
            _ => return,
        };
        servers::save(&servers);
        match picked {
            Some(Server { web: Some(web), .. }) => {
                open_tab(&web);
                self.list(&servers, &[]);
            }
            Some(server) => {
                self.pending.set(true);
                spawn(|page| connect(page, server));
            }
            None => self.list(&servers, &[]),
        }
    }

    /// The game's size in the page.
    fn resize(&self, size: &str) {
        if let Some(size) = SIZES.into_iter().find(|s| *s == size) {
            self.size.set(size);
            self.lay_out();
        }
    }

    /// Sets `now`, the game's place or the gap under its bar.
    fn choose(&self, now: &Cell<&'static str>, choice: &str) {
        let all = if std::ptr::eq(now, &self.gap) { GAPS } else { PLACES };
        if let Some(choice) = all.into_iter().find(|c| *c == choice) {
            now.set(choice);
            self.lay_out();
        }
    }

    /// The page's styles do the rest.
    fn lay_out(&self) {
        if let Some(root) = web_sys::window().and_then(|w| w.document()?.document_element()) {
            root.set_class_name(&format!("{} {} {}", self.size.get(), self.place.get(), self.gap.get()));
        }
    }

    fn set(&self, key: &str, value: &Value) {
        if let ("game_place" | "bar_gap", Value::String(choice)) = (key, value) {
            let (item, now) = if key == "bar_gap" { (SAVED_GAP, &self.gap) } else { (SAVED_PLACE, &self.place) };
            self.choose(now, choice);
            if let Some(storage) = storage() {
                let _ = storage.set_item(item, now.get());
            }
            return;
        }
        if let ("window_size", Value::String(size)) = (key, value) {
            let _ = set_fullscreen(size == "fullscreen");
            self.resize(size);
            if let Some(storage) = storage() {
                let _ = storage.set_item(SAVED_SIZE, self.size.get());
            }
            return;
        }
        let mut settings = self.settings.borrow_mut();
        if !settings.set(key, value) {
            return;
        }
        let saved = serde_json::to_string(&*settings).unwrap_or_default();
        if storage().is_none_or(|s| s.set_item(SAVED, &saved).is_err()) {
            tracing::warn!("Couldn't save the settings in the browser");
        }
        self.later(Todo::Settings);
    }

    /// The settings as the settings window takes them, without what a browser has no use for.
    fn settings_value(&self) -> Value {
        let mut value = self.settings.borrow().to_value();
        if let Value::Object(map) = &mut value {
            map.insert("web".to_owned(), Value::Bool(true));
            let coarse = web_sys::window().and_then(|w| w.match_media("(pointer: coarse)").ok()?).is_some_and(|m| m.matches());
            map.insert("touch".to_owned(), Value::Bool(coarse));
            map.insert("active".to_owned(), Value::String(self.active.borrow().clone()));
            map.insert("version".to_owned(), Value::String(version().unwrap_or_default()));
            let size = if is_fullscreen() { "fullscreen" } else { self.size.get() };
            map.insert("window_size".to_owned(), Value::String(size.to_owned()));
            map.insert("game_place".to_owned(), Value::String(self.place.get().to_owned()));
            map.insert("bar_gap".to_owned(), Value::String(self.gap.get().to_owned()));
        }
        value
    }

    /// Brings the player in line with the settings; skipped modules apply on the next load, the
    /// renderer on the next movie.
    fn apply(&self, session: &mut Session) {
        let settings = self.settings.borrow();
        settings.apply_to(session);
        // VSync (and 0, off) draws at the browser's animation frames: the display's rate.
        let fps = match settings.motion_fps {
            VSYNC => 0.0,
            fps => f32::from(fps),
        };
        session.set_smooth_motion(settings.motion(), fps);
        let root = web_sys::window().and_then(|w| w.document()?.document_element());
        if let Some(root) = root {
            let _ = root.set_attribute("style", &format!("--sides: #{:06x}", settings.side_color()));
        }
        drop(settings);
        self.apply_sound(session);
        if !self.settings.borrow().stats {
            self.show_stats(session, "");
        }
    }

    /// The master volume; seaweed has no per-movie levels yet (music, ambience, effects).
    fn apply_sound(&self, session: &mut Session) {
        let (master, _rules, _effects) = self.settings.borrow().sound(self.focused.get());
        session.set_volume(master);
    }

    fn show_stats(&self, session: &mut Session, lines: &str) {
        if self.ui_ready.get() {
            session.player.call_callback("glacier_stats", &[Value::String(lines.to_owned())]);
        }
    }

    /// F3: frames drawn a second, the share of the time the page's one thread worked, and the
    /// engine's memory. (A page can't know its processes' CPU time or whole memory.)
    fn stats(&self, session: &mut Session, now: f64) {
        let elapsed = now - self.since.get();
        if elapsed < 1000.0 {
            return;
        }
        let worked = self.worked.take();
        self.since.set(now);
        self.active.replace(session.renderer_name());
        if !self.settings.borrow().stats {
            return;
        }
        let second = session.last_second();
        let memory = core::arch::wasm32::memory_size(0) / 16;
        let mut lines = format!("{} fps\nCPU main {:.0}%\n{memory} MiB", second.frames, 100.0 * worked / elapsed);
        if self.settings.borrow().stats_more {
            let longest = second.longest_frame.as_secs_f64() * 1000.0;
            let renderer = self.active.borrow().clone();
            let detail = Detail { second, gpu: None, longest, size: session.canvas_size(), scale: 1.0, renderer: &renderer };
            lines = format!("{lines}\n{}", detail.lines());
        }
        self.show_stats(session, &lines);
        // For scripts that test the page.
        if let Some(element) = element("player") {
            let _ = element.set_attribute("data-stats", &lines.replace('\n', " | "));
        }
    }

    fn run(&self, session: &mut Session, todo: Todo) {
        let calls = match todo {
            Todo::Calls(calls) => calls,
            Todo::Disney(name, args) => self.friends.borrow_mut().disney(&name, &args),
            Todo::Buddy(action, id) => self.friends.borrow_mut().buddy(&action, id),
            Todo::Settings => return self.apply(session),
            Todo::UiReady => self.friends.borrow().panel_ready(),
            Todo::Multiplayer => {
                say(NO_MULTIPLAYER);
                if session.player.call_callback("handleMPInstanceClose", &[Value::Undefined]).is_none() {
                    tracing::debug!("The movie has no handleMPInstanceClose");
                }
                return;
            }
            Todo::Menu(choice) => {
                let here = web_sys::window().and_then(|w| Url::parse(&w.location().href().ok()?).ok());
                let Some(mut here) = here else { return };
                here.set_query(None);
                match choice.as_str() {
                    "launcher" if !self.pending.replace(true) => {
                        // A reload stays in the launcher.
                        if let Some(history) = web_sys::window().and_then(|w| w.history().ok()) {
                            let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(here.as_str()));
                        }
                        spawn(|page| launcher(page, None));
                    }
                    "launcher" => {}
                    "window" => open_tab(here.as_str()),
                    _ => tracing::warn!("Unknown menu choice {choice}"),
                }
                return;
            }
        };
        for (name, args) in calls {
            session.player.call_callback(name, &args);
        }
    }

    /// Whether glacier's own code is calling: one of its modules (the UI), or the launcher while
    /// it is the root movie.
    fn is_own_call(&self, cx: &ExternalCx<'_>) -> bool {
        cx.caller.module.is_some() || (self.current.borrow().is_none() && !cx.caller.avm1)
    }
}

impl host::Page for Glacier {
    fn frame(&self, session: &mut Session, now: f64) {
        // glacier's in-game UI goes on the stage once the movie has run its first frame.
        if !self.ui_loaded.get() && session.player.ticks() > 0 {
            self.ui_loaded.set(true);
            if let Err(e) = session.player.load_module("ui", UI, &ModuleOptions::default()) {
                tracing::error!("glacier's UI: {e}");
            }
        }
        let todo = std::mem::take(&mut *self.todo.borrow_mut());
        for todo in todo {
            self.run(session, todo);
        }
        let focused = web_sys::window().and_then(|w| w.document()).is_none_or(|d| d.has_focus().unwrap_or(true));
        if self.focused.replace(focused) != focused {
            self.apply_sound(session);
        }
        self.stats(session, now);
    }

    fn busy(&self, ms: f64) {
        self.worked.set(self.worked.get() + ms);
    }

    fn call(&self, cx: &mut ExternalCx<'_>, name: &str, args: &[Value]) -> Option<Value> {
        // The client's Disney Friends bridge only talks to a page whose API answers toString.
        if name == "Disney.Friends.API.toString" {
            return Some(Value::String("[object Object]".into()));
        }
        if name.starts_with("Disney.") {
            return self.later(Todo::Disney(name.to_owned(), args.to_vec()));
        }
        if name == "launchMPGame" {
            return self.later(Todo::Multiplayer);
        }
        // The server's own page would run its captcha here. This one can't, and has no token.
        match name {
            "triggerCaptcha" | "grecaptchaSubmit" => {
                show("This server wants a sign-in check, which the web version of Glacier can't do yet.\nUse the desktop version or the server's own page. (Click to close)");
                return Some(Value::Undefined);
            }
            "getCaptchaToken" => return Some(Value::Null),
            _ => {}
        }
        if !name.starts_with("glacier_") {
            return None;
        }
        let picks = matches!(name, "glacier_connect" | "glacier_edit" | "glacier_forget");
        let acts = picks || matches!(name, "glacier_set" | "glacier_menu" | "glacier_buddy");
        if !self.is_own_call(cx) || (acts && !in_input()) {
            tracing::warn!("The game called {name}: ignored");
            return Some(Value::Undefined);
        }
        let text = |i: usize| match args.get(i) {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        match name {
            _ if picks => {
                self.pick(name, args);
                Some(Value::Undefined)
            }
            "glacier_settings" => Some(self.settings_value()),
            "glacier_set" => {
                self.set(&text(0), args.get(1).unwrap_or(&Value::Undefined));
                Some(Value::Undefined)
            }
            "glacier_menu" => self.later(Todo::Menu(text(0))),
            "glacier_buddy" => self.later(Todo::Buddy(text(0), text(1))),
            // A module's reach into the game's AVM1 display objects (seaweed's avm1_view).
            "glacier_avm1" => Some(cx.avm1_view(&text(0), args.get(1..).unwrap_or_default())),
            "glacier_logs" => {
                let entries = logs::recent(&text(0), 300).into_iter();
                Some(Value::List(entries.map(|e| Value::List(e.into_iter().map(Value::String).collect())).collect()))
            }
            "glacier_log_counts" => {
                let (errors, warnings) = logs::counts();
                let count = |n: usize| Value::Number(n as f64);
                Some(Value::Object([("error".to_owned(), count(errors)), ("warn".to_owned(), count(warnings))].into()))
            }
            // The input lock belongs to the desktop's control socket.
            _ => Some(Value::Undefined),
        }
    }

    fn callback_available(&self, name: &str) {
        match name {
            "glacier_stats" => {
                self.ui_ready.set(true);
                // The settings again, for the UI's first stats.
                self.later(Todo::Settings);
            }
            "glacier_roster" => _ = self.later(Todo::UiReady),
            "glacier_icon" => spawn(missing_icons),
            _ => {}
        }
    }

    fn key(&self, event: &KeyboardEvent) -> bool {
        if event.shift_key() {
            return false;
        }
        match event.key().as_str() {
            "F2" => self.call_ui("glacier_toggle_menu"),
            "F12" => self.call_ui("glacier_toggle_settings"),
            "F3" => self.toggle_stats(),
            "F11" => _ = set_fullscreen(!is_fullscreen()),
            _ => return false,
        }
        true
    }

    fn route(&self, url: &str) -> Option<String> {
        let url = Url::parse(url).ok()?;
        let url = rewrite(url, self.media_root.borrow().as_ref());
        if server::is_start_screen(&url) && self.started.replace(true) {
            self.start_over();
        }
        let skipped = self.settings.borrow().skipped_modules().iter().any(|text| url.path().contains(text));
        (!skipped).then(|| url.to_string())
    }

    fn socket(&self, host: &str, port: u16) {
        let mut friends = self.friends.borrow_mut();
        if friends.joined(host, port) {
            self.todo.borrow_mut().push(Todo::Calls(vec![friends.refresh()]));
            host::wake();
        }
    }

    /// As on the desktop: a client that would leave its page starts over.
    fn navigate(&self, url: &str, target: &str) {
        let base = self.current.borrow().as_ref().and_then(|s| s.page_url().ok());
        let resolved = match &base {
            Some(base) => base.join(url).ok(),
            None => Url::parse(url).ok(),
        };
        if self.current.borrow().is_some() && matches!(target, "" | "_self" | "_top" | "_parent") && !url.starts_with("javascript:") {
            self.start_over();
        } else if let Some(url) = resolved.map(|u| rewrite(u, self.media_root.borrow().as_ref())) {
            open_tab(url.as_str());
        }
    }
}
