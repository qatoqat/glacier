//! glacier in a browser page: ruffle_web's player (`ruffle_web::glacier`) with the desktop's
//! launcher (launcher/launcher.swf), then a server's game under the in-game UI (launcher/ui.swf);
//! their calls are answered here. The settings, logs, friends and supersampling are the desktop's
//! own files. In the page's address, `server=cpzero` (or `local`) skips the launcher.
//!
//! The UI shares the stage with the server's movie, whose scripts could make the same calls, so
//! the `glacier_` ones are answered only when the UI's own code makes them, and the ones that change
//! something only while the user's input is being handled, as a movie could click the UI's
//! buttons by script (`Glacier::call`). The server list only changes while the launcher plays,
//! and no server's code ever runs in the launcher's player.

#[allow(dead_code)] // The desktop's own parts.
#[path = "../../../src/friends.rs"]
mod friends;
#[path = "../../../src/detail.rs"]
mod detail;
#[path = "../../../src/lanczos.rs"]
mod lanczos;
#[path = "../../../src/logs.rs"]
mod logs;
#[allow(dead_code)] // The desktop's window sizes.
#[path = "../../../src/settings.rs"]
mod settings;
#[path = "../../../src/server.rs"]
mod server;
mod servers;
mod gpu;
mod kept;
mod saves;
mod target;

use detail::Detail;
use friends::{Call, Friends};
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use lanczos::Supersample;
use ruffle_core::backend::storage::StorageBackend;
use ruffle_core::context::UpdateContext;
use ruffle_core::external::{ExternalInterface, Value};
use ruffle_core::{Player, inexact, swf};
use ruffle_web::glacier::{LogLayer, Movie, Page, Renderer, download, in_input, is_fullscreen, open_tab, set_fullscreen, show};
use server::Server;
use settings::{Settings, VSYNC};
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::rc::Rc;
use url::Url;
use wasm_bindgen::prelude::*;
use web_sys::{Event, HtmlCanvasElement, HtmlElement, KeyboardEvent, Storage};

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
/// The player chosen last with the top bar's switch, in the browser's storage: the page's start
/// script (`web/src/main.rs`) goes on to seaweed's page, `seaweed/` next to this one, when it is
/// "seaweed". The two pages share the site's storage: the same settings, servers and saves.
const SAVED_PLAYER: &str = "glacier.player";

/// Frames are drawn at most this often (ms), unless things move smoothly; also how often pointer
/// moves go to the movie while a button is held.
const RENDER_INTERVAL: f64 = 1000.0 / 60.0;

/// Optimizations with nothing to do in a browser: no threads, mapped files or program pages.
const NOT_HERE: u32 = inexact::BACKGROUND_TESSELLATION | inexact::RELEASE_MAPPED | inexact::RELEASE_CODE;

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
    /// `motion_fps` as saved, while the page's address (`fps=24`) overrides it.
    saved_motion: Cell<Option<u16>>,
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
    /// The uncompressed bytes of the launcher and the UI, to know their code by.
    own: [Vec<u8>; 2],
    ui_loaded: Cell<bool>,
    ui_ready: Cell<bool>,
    /// What the renderer runs on, for the settings window.
    active: Rc<Cell<&'static str>>,
    supersamples: Rc<Cell<bool>>,
    supersample: Rc<Cell<Supersample>>,
    focused: Cell<bool>,
    last_render: Cell<f64>,
    /// When the next frame between the game's own is due (see `frame`).
    motion_due: Cell<f64>,
    /// Since the last stats: frames drawn, ms of work, and when that was.
    frames: Cell<u32>,
    /// `damage::stats` then.
    redraws: Cell<[u64; 5]>,
    /// The longest time between two frames since then (ms).
    longest: Cell<f64>,
    /// Times the graphics card while the detailed stats show.
    gpu: Rc<RefCell<Option<gpu::Timer>>>,
    worked: Cell<f64>,
    since: Cell<f64>,
}

fn storage() -> Option<Storage> {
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

fn game_canvas() -> Option<HtmlCanvasElement> {
    element("player")?.query_selector("canvas").ok()??.dyn_into().ok()
}

#[wasm_bindgen(start)]
async fn start() {
    let saved = storage().and_then(|s| s.get_item(SAVED).ok()?);
    let mut settings = saved.and_then(|s| serde_json::from_str(&s).ok())
        // Smooth motion by default: unlike the desktop's window, a page is drawn at the display's rate anyway.
        .unwrap_or_else(|| Settings { motion_fps: VSYNC, ..Settings::default() });
    let plain = option("fps").as_deref() == Some("24");
    let saved_motion = plain.then(|| std::mem::replace(&mut settings.motion_fps, 0));
    let page = Rc::new(Glacier {
        supersample: Rc::new(Cell::new(Supersample::from_setting(settings.supersample_scale, settings.supersample_filter))),
        settings: RefCell::new(settings),
        saved_motion: Cell::new(saved_motion),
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
        own: [LAUNCHER, UI].map(|movie| swf::decompress_swf(movie).map(|movie| movie.data).unwrap_or_default()),
        ui_loaded: Cell::new(false),
        ui_ready: Cell::new(false),
        active: Rc::default(),
        supersamples: Rc::default(),
        focused: Cell::new(true),
        last_render: Cell::new(0.0),
        motion_due: Cell::new(0.0),
        frames: Cell::new(0),
        redraws: Cell::default(),
        longest: Cell::new(0.0),
        gpu: Rc::default(),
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
    if let Err(e) = ruffle_web::glacier::set_up(page.clone()) {
        return show(&format!("Glacier can't start: {e}"));
    }
    match option("server").as_deref() {
        Some("cpzero") => connect(page, server::cpzero()).await,
        Some("local") => connect(page, servers::local_wand()).await,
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

async fn play(page: &Rc<Glacier>, movie: Movie, server: Option<Server>) {
    let title = server.as_ref().map_or("Glacier".to_owned(), |server| format!("Glacier | {}", server.name));
    let class = if server.is_some() { "" } else { "launcher" };
    let played = ruffle_web::glacier::play(movie, || {
        page.ui_loaded.set(false);
        page.ui_ready.set(false);
        page.started.set(false);
        page.friends.take();
        page.todo.replace(vec![Todo::Settings]);
        page.current.replace(server);
        if let Some(document) = web_sys::window().and_then(|w| w.document()) {
            document.set_title(&title);
        }
        set_body_class(class);
        show("");
    });
    if let Err(e) = played.await {
        show(&format!("The player didn't start: {e}"));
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
/// asks for them, and given the same again keeps a website, which opens in a tab. `edited` is the place in the list of an edited one, which
/// is only saved.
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
    let mut servers = page.servers.borrow_mut();
    let host = || Url::parse(&address).ok().and_then(|url| Some(url.host_str()?.to_owned())).unwrap_or_default();
    let mut server = found.unwrap_or_else(|| Server { name: host(), web: Some(address.clone()), ..Server::default() });
    if !name.is_empty() {
        server.name = name;
    }
    match edited.and_then(|index| servers.get_mut(index)) {
        Some(old) => *old = server.clone(),
        None => _ = add(&mut servers, server.clone()),
    }
    servers::save(&servers);
    if server.web.is_none() && edited.is_none() {
        drop(servers);
        page.pending.set(true);
        return connect(page, server).await;
    }
    page.list(&servers, &[]);
    if let (Some(Ok(url)), None) = (server.web.as_deref().map(Url::parse), edited) {
        open_tab(&url);
    }
}

async fn client(server: &Server, others: &[Server]) -> Result<Movie, String> {
    let wrong = |e: anyhow::Error| e.to_string();
    let url = server.client_url().map_err(wrong)?;
    let data = download(url.as_str()).await.map_err(|e| match e.as_string() {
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
    let saves = match saves::Saves::open(server::save_folder(server.page_url().ok().as_ref(), &url)).await {
        Ok(saves) => Some(Box::new(saves) as Box<dyn StorageBackend>),
        Err(e) => {
            tracing::warn!("The game's saves won't be kept: {e:?}");
            None
        }
    };
    Ok(Movie {
        url: url.to_string(),
        data,
        flashvars: server.flashvars().map_err(wrong)?,
        page: Some(server.page_url().map_err(wrong)?),
        media_root: Some(server.media_root().map_err(wrong)?),
        saves,
        sockets: server.sockets.clone().into_iter().collect(),
        fonts,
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

/// To the other player's page, with the same address options (`server=...`), remembered for the
/// next visit.
fn switch_player() {
    if let Some(storage) = storage() {
        let _ = storage.set_item(SAVED_PLAYER, "seaweed");
    }
    let Some(location) = web_sys::window().map(|w| w.location()) else { return };
    let rest = format!("{}{}", location.search().unwrap_or_default(), location.hash().unwrap_or_default());
    let _ = location.assign(&format!("seaweed/{rest}"));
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
                tracing::debug!("{url}: {e:?}");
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
    }
}

impl Glacier {
    fn later(&self, todo: Todo) -> Option<Value> {
        self.todo.borrow_mut().push(todo);
        Some(Value::Undefined)
    }

    /// Has the frames drawn timed (each until `busy`) while the detailed stats show.
    fn time_gpu(&self) {
        let mut gpu = self.gpu.borrow_mut();
        let canvas = game_canvas().filter(|_| self.settings.borrow().stats && self.settings.borrow().stats_more);
        let Some(canvas) = canvas else {
            *gpu = None;
            return;
        };
        if gpu.as_ref().is_none_or(|gpu| !gpu.is_for(&canvas)) {
            *gpu = gpu::Timer::new(canvas);
        }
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
                if let Ok(url) = Url::parse(&web) {
                    open_tab(&url);
                }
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
        if key == "motion_fps" {
            self.saved_motion.set(None);
        }
        let saved = Settings { motion_fps: self.saved_motion.get().unwrap_or(settings.motion_fps), ..settings.clone() };
        let saved = serde_json::to_string(&saved).unwrap_or_default();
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
            map.insert("active".to_owned(), Value::String(self.active.get().to_owned()));
            map.insert("version".to_owned(), Value::String(version().unwrap_or_default()));
            let size = if is_fullscreen() { "fullscreen" } else { self.size.get() };
            map.insert("window_size".to_owned(), Value::String(size.to_owned()));
            map.insert("game_place".to_owned(), Value::String(self.place.get().to_owned()));
            map.insert("bar_gap".to_owned(), Value::String(self.gap.get().to_owned()));
            if let Some(Value::List(rows)) = map.get_mut("optimizations") {
                let hidden = |key: &str| inexact::ALL.iter().any(|o| o.key == key && o.bit & NOT_HERE != 0);
                rows.retain(|row| !matches!(row, Value::Object(row) if matches!(row.get("key"), Some(Value::String(key)) if hidden(key))));
            }
        }
        value
    }

    /// Brings the player in line with the settings; skipped modules apply on the next load.
    fn apply(&self, player: &mut Player) {
        let settings = self.settings.borrow();
        if self.supersamples.get() {
            self.supersample.set(Supersample::from_setting(settings.supersample_scale, settings.supersample_filter));
        }
        settings.apply_to(player);
        let root = web_sys::window().and_then(|w| w.document()?.document_element());
        if let Some(root) = root {
            let _ = root.set_attribute("style", &format!("--sides: #{:06x}", settings.side_color()));
        }
        self.apply_sound(player);
        if !settings.stats {
            self.show_stats(player, "");
        }
    }

    fn apply_sound(&self, player: &mut Player) {
        let (master, rules, effects) = self.settings.borrow().sound(self.focused.get());
        player.set_volume(master);
        player.set_sound_levels(rules, effects);
    }

    fn show_stats(&self, player: &mut Player, lines: &str) {
        if self.ui_ready.get() {
            player.call_internal_interface("glacier_stats", [Value::String(lines.to_owned())]);
        }
    }

    /// F3: frames drawn a second, the share of the time the page's one thread worked on them, and
    /// the engine's memory. (A page can't know its processes' CPU time or whole memory.)
    fn stats(&self, player: &mut Player, now: f64) {
        let elapsed = now - self.since.get();
        if elapsed < 1000.0 {
            return;
        }
        let (frames, worked) = (self.frames.take(), self.worked.take());
        self.since.set(now);
        if self.settings.borrow().stats {
            let memory = core::arch::wasm32::memory_size(0) / 16;
            let fps = f64::from(frames) * 1000.0 / elapsed;
            let mut lines = format!("{fps:.0} fps\nCPU main {:.0}%\n{memory} MiB", 100.0 * worked / elapsed);
            let redraws = ruffle_render_wgpu::damage::stats();
            let before = self.redraws.replace(redraws);
            let (longest, gpu) = (self.longest.take(), self.gpu.borrow().as_ref().map(|gpu| 100.0 * gpu.take() / elapsed));
            if self.settings.borrow().stats_more {
                let scale = self.supersample.get().scale;
                let up = |n: u32| (f64::from(n) * scale).round() as u32;
                let size = game_canvas().map_or((0, 0), |canvas| (up(canvas.width()), up(canvas.height())));
                let detail = Detail { seconds: elapsed / 1000.0, redraws, before, gpu, longest, size, scale, renderer: self.active.get() };
                lines = format!("{lines}\n{}", detail.lines());
            }
            self.show_stats(player, &lines);
            // For scripts that test the page.
            if let Some(element) = element("player") {
                let _ = element.set_attribute("data-stats", &lines.replace('\n', " | "));
            }
        }
    }

    fn run(&self, player: &mut Player, todo: Todo) {
        let calls = match todo {
            Todo::Calls(calls) => calls,
            Todo::Disney(name, args) => self.friends.borrow_mut().disney(&name, &args),
            Todo::Buddy(action, id) => self.friends.borrow_mut().buddy(&action, id),
            Todo::Settings => return self.apply(player),
            Todo::UiReady => self.friends.borrow().panel_ready(),
            Todo::Multiplayer => {
                say(NO_MULTIPLAYER);
                if player.call_if_exposed("handleMPInstanceClose", [Value::Undefined]).is_none() {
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
                    "window" => open_tab(&here),
                    _ => tracing::warn!("Unknown menu choice {choice}"),
                }
                return;
            }
        };
        for (name, args) in calls {
            player.call_internal_interface(name, args);
        }
    }
}

impl Page for Glacier {
    fn log(&self) -> Option<LogLayer> {
        Some(Box::new(logs::Recent))
    }

    fn renderer(&self, webgpu: bool) -> LocalBoxFuture<'static, Result<Renderer, Box<dyn Error>>> {
        let lazy = self.settings.borrow().optimization_mask() & inexact::LAZY_PIPELINES != 0;
        ruffle_render_wgpu::LAZY_PIPELINES.store(lazy, std::sync::atomic::Ordering::Relaxed);
        let (active, supersamples) = (self.active.clone(), self.supersamples.clone());
        let (supersample, gpu) = (self.supersample.clone(), self.gpu.clone());
        async move {
            let (renderer, canvas, on) = target::renderer(webgpu, supersample, gpu).await?;
            active.set(on.name);
            supersamples.set(on.supersamples);
            Ok((renderer, canvas))
        }
        .boxed_local()
    }

    fn frame(&self, player: &mut Player, now: f64) -> bool {
        if !self.ui_loaded.get() {
            self.ui_loaded.set(player.load_stage_overlay(UI.to_vec()));
        }
        let todo = std::mem::take(&mut *self.todo.borrow_mut());
        for todo in todo {
            self.run(player, todo);
        }
        let focused = web_sys::window().and_then(|w| w.document()).is_none_or(|d| d.has_focus().unwrap_or(true));
        if self.focused.replace(focused) != focused {
            self.apply_sound(player);
        }
        self.stats(player, now);

        let (motion_fps, background_fps) = {
            let settings = self.settings.borrow();
            (settings.motion_fps, settings.background_fps)
        };
        // An animation frame may come a little early.
        let since = now - self.last_render.get() + 1.0;
        if !focused && background_fps != 0 && since < 1000.0 / f64::from(background_fps) {
            return false;
        }
        let motion_interval = match motion_fps {
            VSYNC => 0.0,
            0 => RENDER_INTERVAL,
            fps => 1000.0 / f64::from(fps),
        };
        // Due times a fixed step apart, so 48 a second stays 48 on a 60 Hz display.
        let due = self.motion_due.get();
        let moving = player.is_playing() && player.in_motion() && now + 1.0 >= due;
        if moving {
            self.motion_due.set((due + motion_interval).max(now - motion_interval));
        }
        let draw = moving || (player.needs_render() && since >= RENDER_INTERVAL);
        if draw {
            self.longest.set(self.longest.get().max(now - self.last_render.replace(now)));
            self.frames.set(self.frames.get() + 1);
            self.time_gpu();
        }
        draw
    }

    fn busy(&self, ms: f64) {
        self.worked.set(self.worked.get() + ms);
        if let Some(gpu) = &*self.gpu.borrow() {
            gpu.stop();
        }
    }

    fn call(&self, context: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Option<Value> {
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
        if !name.starts_with("glacier_") {
            return None;
        }
        let picks = matches!(name, "glacier_connect" | "glacier_edit" | "glacier_forget");
        let acts = picks || matches!(name, "glacier_set" | "glacier_menu" | "glacier_buddy");
        if !self.own.iter().any(|movie| ExternalInterface::called_only_by(context, movie)) || (acts && !in_input()) {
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
            "glacier_stats" => self.ui_ready.set(true),
            "glacier_roster" => _ = self.later(Todo::UiReady),
            "glacier_icon" => spawn(missing_icons),
            _ => {}
        }
    }

    fn key(&self, event: &KeyboardEvent) -> bool {
        match event.key().as_str() {
            "F2" => self.call_ui("glacier_toggle_menu"),
            "F12" => self.call_ui("glacier_toggle_settings"),
            "F3" => self.toggle_stats(),
            "F4" => {
                ruffle_render_wgpu::damage::set_flashing(!ruffle_render_wgpu::damage::flashing());
                self.call_ui("glacier_refresh");
            }
            "F11" => _ = set_fullscreen(!is_fullscreen()),
            _ => return false,
        }
        true
    }

    fn skips(&self, url: &Url) -> bool {
        if server::is_start_screen(url) && self.started.replace(true) {
            self.start_over();
        }
        self.settings.borrow().skipped_modules().iter().any(|text| url.path().contains(text))
    }

    fn socket(&self, host: &str, port: u16) {
        let mut friends = self.friends.borrow_mut();
        if friends.joined(host, port) {
            self.later(Todo::Calls(vec![friends.refresh()]));
        }
    }

    /// As on the desktop: a client that would leave its page starts over.
    fn navigate(&self, url: Url, target: &str) {
        if self.current.borrow().is_some() && matches!(target, "" | "_self" | "_top" | "_parent") && url.scheme() != "javascript" {
            self.start_over();
        } else {
            open_tab(&url);
        }
    }

    fn move_interval(&self, held: bool) -> f64 {
        if held { RENDER_INTERVAL } else { 1000.0 / f64::from(self.settings.borrow().hover_hz.max(1)) }
    }

    fn supersample(&self) -> f64 {
        self.supersample.get().scale
    }
}
