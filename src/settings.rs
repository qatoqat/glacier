//! Glacier's own settings, kept in `~/.config/glacier/settings.toml` and changed from the
//! in-game settings window (F12). Shared with the web page (web/page), which keeps them in the
//! browser's storage instead.

use ruffle_render_wgpu::damage;
use ruffle_core::external::Value;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[cfg(not(target_family = "wasm"))]
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub renderer: Renderer,
    pub stats: bool,
    /// The stats with their second level (`detail`).
    pub stats_more: bool,
    /// Volume levels, 0–100: all sound, then music, room ambience and other effects, each
    /// with its own mute.
    pub master: u8,
    pub music: u8,
    pub ambience: u8,
    pub effects: u8,
    pub master_mute: bool,
    pub music_mute: bool,
    pub ambience_mute: bool,
    pub effects_mute: bool,
    /// Silent while glacier's window isn't focused.
    pub background_mute: bool,
    /// Frames drawn per second while the window isn't focused (0: as many as in front). The
    /// game itself keeps running at its own rate.
    pub background_fps: u8,
    /// Drawing quality ("low", "medium", "high", "best"): how far vector edges are smoothed
    /// (1x, 2x, 4x, up to 16x multisampling), which costs the GPU most.
    pub quality: String,
    /// Frames drawn per second while things move, between the game's own (24 a second for
    /// most): 0 for just the game's, VSYNC for the display's refresh rate. Smoother, with
    /// about one game frame of delay and more drawing.
    pub motion_fps: u16,
    /// With smooth motion, the longest jump (pixels) of something that was still that glides;
    /// longer ones snap (a light put in place rather than a puffle hopping).
    pub motion_hop: u8,
    /// Client modules not loaded, from the next server load: the new-player intro and quests,
    /// and the puffle tricks and mine HUDs.
    pub skip_intro: bool,
    pub skip_huds: bool,
    /// Leaves out the stamp book and chat-phrase suggestions (~13 MB in Town).
    pub skip_extras: bool,
    /// How often a pointer move with no button held reaches the game (25 or 60 a second):
    /// each one runs the game's mouse handling through every clip, but what follows the
    /// pointer (a penguin turning to face it) keeps up with the faster rate.
    pub hover_hz: u8,
    /// With smooth motion, frames new things (a penguin joining, clothing as it loads) stay
    /// hidden, so their art being placed and shrunk to size isn't seen: 0, 2 or 4.
    pub hide_new: u8,
    /// With smooth motion, animation frames glide too, not only scripted moves (walks,
    /// throws): smoother scenery, but a character's layers can drift out of step.
    pub smooth_frames: bool,
    /// With smooth motion, a dancing penguin (its body, clothing and shadow) is drawn where it
    /// is rather than gliding: its layers can trail one another when smoothed.
    pub still_dancers: bool,
    /// What is around the game where the window has another shape (see `SIDES`).
    pub sides: String,
    /// The client's own border with its round corners; without, the game is a little larger.
    pub game_border: bool,
    /// Downloaded releases: look for a newer one at the start (see `update.rs`).
    pub check_updates: bool,
    /// Which internet addresses to connect to: "auto" (both, whichever answers first), "ipv4" or
    /// "ipv6" (`crate::net::Family`).
    pub network: String,
    /// Phones: how the screen is held (see `ORIENTATIONS`), and whether the keyboard stays open.
    pub orientation: String,
    pub keyboard_always: bool,
    /// Phones held sideways: the client's bar beside the game, its chat box only while chatting.
    pub side_bar: bool,
    /// The side bar's panel ends rounded at the window's top and bottom, else running off them.
    pub side_bar_ends: bool,
    /// With smooth motion, how snowballs (things just made) move: 0 in steps as in Flash, 1
    /// gliding a frame behind, 2 on time.
    pub snowball: u8,
    /// With smooth motion, walked puffles follow where the game puts them like a spring, so
    /// they speed up and slow down instead of starting and stopping dead: 0 off, 1 light
    /// (settles in 0.08 s), 2 smooth (0.15 s), 3 half (0.04 s).
    pub puffle_ease: u8,
    /// Puffle easing's curve: 0 in and out (a spring), 1 in only, 2 out only.
    pub puffle_curve: u8,
    /// How eagerly scripts' garbage is collected: 0 lower CPU, 1 balanced, 2 lower memory
    /// (Town with 40 penguins: ~3.5%, ~5% and ~5.5% of the main thread for ~695, ~656 and
    /// ~645 MB).
    pub gc_mode: u8,
    /// Keys of the optional optimizations switched off (`ruffle_core::inexact::ALL`; only in
    /// builds with the `inexact` feature, each of which may differ from Flash Player): the rest,
    /// new ones included, run.
    pub optimizations_off: Vec<String>,
    /// Text drawn from outlines rasterized at their exact size (sharper small text).
    pub sharp_text: bool,
    /// Drawn larger than the window and shrunk back (`crate::lanczos`): 0 off, 15 (1.5x) or
    /// 20 (2x); the filter is Lanczos with 3 or 2 lobes, or 1 for a tent.
    pub supersample_scale: u8,
    pub supersample_filter: u8,
    /// The adapter this run actually renders with, for the settings window.
    #[serde(skip)]
    pub active: String,
    /// glacier's version, for the menu.
    #[serde(skip)]
    pub version: String,
    /// The window's size now, and the one the settings window asked for.
    #[serde(skip)]
    pub window: Option<WindowSize>,
    #[serde(skip)]
    pub new_window: Option<WindowSize>,
}

/// The window sizes on offer: the game's own, smaller, larger, or the whole screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowSize {
    Small,
    Normal,
    Large,
    Fullscreen,
}

impl WindowSize {
    const ALL: [(Self, &str); 4] =
        [(Self::Small, "small"), (Self::Normal, "normal"), (Self::Large, "large"), (Self::Fullscreen, "fullscreen")];

    /// Width and height; none for the whole screen.
    pub fn size(self) -> Option<(f64, f64)> {
        match self {
            Self::Small => Some((712.0, 450.0)),
            Self::Normal => Some((950.0, 600.0)),
            Self::Large => Some((1425.0, 900.0)),
            Self::Fullscreen => None,
        }
    }

    /// The one a window this big has.
    pub fn of(width: f64, height: f64) -> Option<Self> {
        Self::ALL.into_iter().map(|(size, _)| size).find(|size| {
            size.size().is_some_and(|(w, h)| (w - width).abs() <= 1.0 && (h - height).abs() <= 1.0)
        })
    }

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(size, _)| *size == self).map_or("", |(_, name)| name)
    }
}

/// `motion_fps` for the display's own refresh rate.
pub const VSYNC: u16 = 1;

impl Default for Settings {
    fn default() -> Self {
        Self {
            renderer: Renderer::Auto,
            stats: false,
            stats_more: false,
            master: 100,
            music: 100,
            ambience: 100,
            effects: 100,
            master_mute: false,
            music_mute: false,
            ambience_mute: false,
            effects_mute: false,
            background_mute: true,
            background_fps: 0,
            quality: "high".into(),
            // Phones draw each refresh: a tap should answer at once.
            motion_fps: if cfg!(target_os = "android") { VSYNC } else { 0 },
            motion_hop: if cfg!(target_os = "android") { 5 } else { 30 },
            skip_intro: false,
            skip_huds: false,
            skip_extras: false,
            hover_hz: 25,
            hide_new: 0,
            smooth_frames: cfg!(target_os = "android"),
            still_dancers: false,
            sides: "blue".into(),
            game_border: true,
            check_updates: true,
            network: "auto".into(),
            orientation: "sideways".into(),
            keyboard_always: false,
            // Phones held sideways have room beside the game; most windows don't.
            side_bar: cfg!(target_os = "android"),
            side_bar_ends: true,
            snowball: 1,
            puffle_ease: 0,
            puffle_curve: 0,
            gc_mode: 1,
            optimizations_off: Vec::new(),
            sharp_text: true,
            supersample_scale: 0,
            supersample_filter: 3,
            active: String::new(),
            version: String::new(),
            window: None,
            new_window: None,
        }
    }
}

impl Settings {
    pub fn stage_quality(&self) -> ruffle_render::quality::StageQuality {
        use ruffle_render::quality::StageQuality as Q;
        match self.quality.as_str() {
            "low" => Q::Low,
            "medium" => Q::Medium,
            // As many samples as the GPU takes, up to 16 (Ruffle's "best" is 4, as "high"):
            // small text especially needs more than 4 to look smooth.
            "best" => Q::High16x16,
            _ => Q::High,
        }
    }
}

/// The choices for `Settings::sides`; blue is the client's own outer border's.
pub const SIDES: [(&str, u32); 4] = [("blue", 0x22A4F3), ("navy", 0x00325F), ("grey", 0x202225), ("black", 0x000000)];

const ORIENTATIONS: [&str; 3] = ["sideways", "upright", "auto"];

const NETWORKS: [&str; 3] = ["auto", "ipv4", "ipv6"];

/// How much of the game, at each edge, hides its border and corners: 6 of 480 pixels.
const BORDER: f64 = 0.0125;

/// Where the client's sounds come from: the movie a sound plays in, by URL.
const MUSIC: &str = "/music/";
const ROOMS: &str = "/rooms/";

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    #[default]
    Auto,
    Vulkan,
    OpenGl,
    Software,
}

impl Renderer {
    const ALL: [(Renderer, &str); 4] =
        [(Renderer::Auto, "auto"), (Renderer::Vulkan, "vulkan"), (Renderer::OpenGl, "opengl"), (Renderer::Software, "software")];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(r, _)| *r == self).map(|(_, n)| *n).unwrap_or("auto")
    }

    /// Backends to try in order; `WGPU_BACKEND` still overrides.
    #[cfg(not(target_family = "wasm"))]
    pub fn backends(self) -> Vec<wgpu::Backends> {
        if let Some(backends) = wgpu::Backends::from_env() {
            return vec![backends];
        }
        match self {
            // What most of the drawing was tuned on, then Windows' own.
            Renderer::Auto if cfg!(windows) => vec![wgpu::Backends::VULKAN, wgpu::Backends::DX12, wgpu::Backends::GL],
            Renderer::Auto => vec![wgpu::Backends::PRIMARY, wgpu::Backends::GL],
            Renderer::Vulkan => vec![wgpu::Backends::VULKAN],
            Renderer::OpenGl | Renderer::Software => vec![wgpu::Backends::GL],
        }
    }

    /// Software rendering is Mesa's llvmpipe behind OpenGL, chosen by environment variables
    /// that must be set before any other thread starts.
    #[cfg(not(target_family = "wasm"))]
    pub fn apply_env(self) {
        if self == Renderer::Software {
            // SAFETY: called first thing in `main`, before glacier starts any thread.
            unsafe {
                std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
                std::env::set_var("GALLIUM_DRIVER", "llvmpipe");
            }
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(path()).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let path = path();
        let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
            std::fs::write(&path, toml::to_string(self).unwrap_or_default())
        });
        if let Err(e) = written {
            tracing::warn!("Couldn't save {}: {e}", path.display());
        }
    }
}

impl Settings {
    /// The drawing quality, smooth motion and engine settings, on the movie playing now.
    pub fn apply_to(&self, player: &mut ruffle_core::Player) {
        player.set_quality(self.stage_quality());
        // Supersampling smooths edges already: multisampling too only if the row is off.
        let optimizations = self.optimization_mask();
        let supersampled = matches!(self.supersample_scale, 15 | 20);
        let no_msaa = supersampled && optimizations & ruffle_core::inexact::NO_MSAA_SUPERSAMPLED != 0;
        player.renderer_mut().set_max_sample_count(if no_msaa { 1 } else { u32::MAX });
        player.set_smooth_motion(self.motion_fps != 0);
        player.set_smooth_motion_hop(u32::from(self.motion_hop));
        player.set_hide_new(u32::from(self.hide_new));
        // CP's snowballs (ballnormal<n> and their arc and shadow) show at the hand at once.
        player.set_hide_new_except(vec![".ballnormal".to_owned()]);
        player.set_smooth_frames(self.smooth_frames);
        player.set_still_dancers(self.still_dancers);
        // CP's penguins dance on their art clip's frame 26.
        player.set_dance_frame("art_mc".to_owned(), 26);
        player.set_young_glides(self.snowball);
        // Sleep and work factors (see `Player::set_gc_pacing`), measured in a 40-penguin room.
        let (gc_sleep, gc_work) = [(0.5, 0.5), (0.25, 0.25), (0.15, 0.2)][usize::from(self.gc_mode.min(2))];
        player.set_gc_pacing(gc_sleep, gc_work);
        // CP's walked puffles (the client names them puffleAvatarClip<n>).
        let puffle_ease = [0.0, 0.08, 0.15, 0.04][usize::from(self.puffle_ease.min(3))];
        let puffle_curve = match self.puffle_curve {
            1 => ruffle_core::Ease::In,
            2 => ruffle_core::Ease::Out,
            _ => ruffle_core::Ease::InOut,
        };
        player.set_eased(vec!["puffleAvatarClip".to_owned()], puffle_ease, puffle_curve);
        player.set_sharp_text(self.sharp_text);
        player.set_letterbox_color(ruffle_core::Color::from_rgb(self.side_color(), 255));
        player.set_stage_crop(self.crop());
        player.set_inexact(optimizations);
        let skip_hidden = optimizations & ruffle_core::inexact::SKIP_HIDDEN != 0;
        damage::SKIP_HIDDEN.store(skip_hidden, std::sync::atomic::Ordering::Relaxed);
        let skip_tiny = optimizations & ruffle_core::inexact::SKIP_TINY_MOVES != 0;
        damage::SKIP_TINY_MOVES.store(skip_tiny, std::sync::atomic::Ordering::Relaxed);
    }

    /// The share of the game left out at each edge.
    fn crop(&self) -> f64 {
        if self.game_border { 0.0 } else { BORDER }
    }

    pub fn side_color(&self) -> u32 {
        SIDES.iter().find(|(name, _)| *name == self.sides).map_or(SIDES[0].1, |(_, color)| *color)
    }

    pub fn to_value(&self) -> Value {
        let mut map = BTreeMap::from([
            ("renderer".to_owned(), Value::String(self.renderer.name().to_owned())),
            ("active".to_owned(), Value::String(self.active.clone())),
            ("version".to_owned(), Value::String(self.version.clone())),
            ("window_size".to_owned(), Value::String(self.window.map_or("", WindowSize::name).to_owned())),
        ]);
        map.insert("sides".to_owned(), Value::String(self.sides.clone()));
        map.insert("orientation".to_owned(), Value::String(self.orientation.clone()));
        map.insert("network".to_owned(), Value::String(self.network.clone()));
        // For the launcher's connecting screen, which lays itself out.
        map.insert("side_color".to_owned(), Value::Number(f64::from(self.side_color())));
        map.insert("crop".to_owned(), Value::Number(self.crop()));
        // Lists slide under a finger; a phone's window has one size.
        map.insert("touch".to_owned(), Value::Bool(cfg!(target_os = "android")));
        map.insert("phone".to_owned(), Value::Bool(cfg!(target_os = "android")));
        map.insert("redraws".to_owned(), Value::Bool(damage::flashing()));
        map.insert("stats_level".to_owned(), Value::Number(f64::from(self.stats_level())));
        for (key, level) in self.levels() {
            map.insert(key.to_owned(), Value::Number(f64::from(level)));
        }
        for (key, on) in self.switches() {
            map.insert(key.to_owned(), Value::Bool(on));
        }
        map.insert("background_fps".to_owned(), Value::Number(f64::from(self.background_fps)));
        map.insert("quality".to_owned(), Value::String(self.quality.clone()));
        map.insert("motion_fps".to_owned(), Value::Number(f64::from(self.motion_fps)));
        map.insert("motion_hop".to_owned(), Value::Number(f64::from(self.motion_hop)));
        map.insert("hover_hz".to_owned(), Value::Number(f64::from(self.hover_hz)));
        map.insert("snowball".to_owned(), Value::Number(f64::from(self.snowball)));
        map.insert("puffle_ease".to_owned(), Value::Number(f64::from(self.puffle_ease)));
        map.insert("puffle_curve".to_owned(), Value::Number(f64::from(self.puffle_curve)));
        map.insert("gc_mode".to_owned(), Value::Number(f64::from(self.gc_mode)));
        // The optional optimizations, a row each on the settings screen.
        let optimizations = ruffle_core::inexact::ALL.iter().map(|o| {
            let mut row = BTreeMap::new();
            row.insert("key".to_owned(), Value::String(o.key.to_owned()));
            row.insert("label".to_owned(), Value::String(o.label.to_owned()));
            row.insert("gives_up".to_owned(), Value::String(o.gives_up.to_owned()));
            row.insert("on".to_owned(), Value::Bool(!self.optimizations_off.iter().any(|k| k == o.key)));
            Value::Object(row)
        });
        map.insert("optimizations".to_owned(), Value::List(optimizations.collect()));
        map.insert("supersample_scale".to_owned(), Value::Number(f64::from(self.supersample_scale)));
        map.insert("supersample_filter".to_owned(), Value::Number(f64::from(self.supersample_filter)));
        map.insert("hide_new".to_owned(), Value::Number(f64::from(self.hide_new)));
        Value::Object(map)
    }

    /// 0: no stats, 1: the first level, 2: both.
    fn stats_level(&self) -> u8 {
        u8::from(self.stats) + u8::from(self.stats && self.stats_more)
    }

    /// F3: the next level, or none after the last.
    pub fn next_stats(&self) -> Value {
        Value::Number(f64::from((self.stats_level() + 1) % 3))
    }

    fn levels(&self) -> [(&'static str, u8); 4] {
        [("master", self.master), ("music", self.music), ("ambience", self.ambience), ("effects", self.effects)]
    }

    fn switches(&self) -> [(&'static str, bool); 17] {
        [
            ("stats", self.stats),
            ("master_mute", self.master_mute),
            ("music_mute", self.music_mute),
            ("ambience_mute", self.ambience_mute),
            ("effects_mute", self.effects_mute),
            ("background_mute", self.background_mute),
            ("skip_intro", self.skip_intro),
            ("skip_huds", self.skip_huds),
            ("skip_extras", self.skip_extras),
            ("smooth_frames", self.smooth_frames),
            ("still_dancers", self.still_dancers),
            ("sharp_text", self.sharp_text),
            ("game_border", self.game_border),
            ("check_updates", self.check_updates),
            ("keyboard_always", self.keyboard_always),
            ("side_bar", self.side_bar),
            ("side_bar_ends", self.side_bar_ends),
        ]
    }

    /// The master volume (0–1) and the player's per-movie levels (see
    /// `Player::set_sound_levels`), silent while muted or, if so set, in the background.
    pub fn sound(&self, focused: bool) -> (f32, Vec<(String, i32)>, i32) {
        let level = |value: u8, muted: bool| if muted { 0 } else { i32::from(value) };
        let silent = self.master_mute || (self.background_mute && !focused);
        let master = if silent { 0.0 } else { f32::from(self.master) / 100.0 };
        let rules = vec![
            (MUSIC.to_owned(), level(self.music, self.music_mute)),
            (ROOMS.to_owned(), level(self.ambience, self.ambience_mute)),
        ];
        (master, rules, level(self.effects, self.effects_mute))
    }

    /// URL texts of the client modules not to load.
    pub fn skipped_modules(&self) -> Vec<&'static str> {
        let mut skip = Vec::new();
        if self.skip_intro {
            skip.extend(["/intro_to_cp", "/quest/"]);
        }
        if self.skip_huds {
            skip.extend(["/puffle_tricks_hud/", "/gold_nuggets_hud"]);
        }
        if self.skip_extras {
            skip.extend(["/client/stamps.swf", "/client/phrase_autocomplete.swf"]);
        }
        skip
    }

    /// Applies and saves one change from the settings window; false for an unknown one.
    pub fn set(&mut self, key: &str, value: &Value) -> bool {
        match (key, value) {
            ("renderer", Value::String(name)) => match Renderer::ALL.iter().find(|(_, n)| n == name) {
                Some((renderer, _)) => self.renderer = *renderer,
                None => return false,
            },
            ("window_size", Value::String(name)) => match WindowSize::ALL.iter().find(|(_, n)| n == name) {
                Some((size, _)) => {
                    // Shown as chosen at once; the window itself follows (`App::apply_settings`).
                    self.window = Some(*size);
                    self.new_window = Some(*size);
                }
                None => return false,
            },
            ("background_fps", Value::Number(n)) => self.background_fps = n.clamp(0.0, 60.0) as u8,
            ("motion_fps", Value::Number(n)) if [0, 48, 60, VSYNC].contains(&(*n as u16)) => self.motion_fps = *n as u16,
            ("hide_new", Value::Number(n)) if [0, 2, 4].contains(&(*n as u8)) => self.hide_new = *n as u8,
            ("hover_hz", Value::Number(n)) if [25, 60].contains(&(*n as u8)) => self.hover_hz = *n as u8,
            ("snowball", Value::Number(n)) if (0.0..=2.0).contains(n) => self.snowball = *n as u8,
            ("puffle_ease", Value::Number(n)) if (0.0..=3.0).contains(n) => self.puffle_ease = *n as u8,
            ("puffle_curve", Value::Number(n)) if (0.0..=2.0).contains(n) => self.puffle_curve = *n as u8,
            ("gc_mode", Value::Number(n)) if (0.0..=2.0).contains(n) => self.gc_mode = *n as u8,
            ("supersample_scale", Value::Number(n)) if [0, 15, 20].contains(&(*n as u8)) => self.supersample_scale = *n as u8,
            ("supersample_filter", Value::Number(n)) if (1.0..=3.0).contains(n) => self.supersample_filter = *n as u8,
            ("motion_hop", Value::Number(n)) => self.motion_hop = n.clamp(0.0, 50.0).round() as u8,
            ("sides", Value::String(name)) if SIDES.iter().any(|(n, _)| n == name) => self.sides = name.clone(),
            ("orientation", Value::String(name)) if ORIENTATIONS.contains(&name.as_str()) => self.orientation = name.clone(),
            ("network", Value::String(name)) if NETWORKS.contains(&name.as_str()) => {
                self.network = name.clone();
                #[cfg(not(target_family = "wasm"))]
                crate::net::Family::named(name).choose();
            }
            ("quality", Value::String(q)) if ["low", "medium", "high", "best"].contains(&q.as_str()) => self.quality = q.clone(),
            (key, Value::Number(n)) if self.levels().iter().any(|(k, _)| *k == key) => {
                let level = n.clamp(0.0, 100.0).round() as u8;
                match key {
                    "master" => self.master = level,
                    "music" => self.music = level,
                    "ambience" => self.ambience = level,
                    _ => self.effects = level,
                }
            }
            // Not kept: for looking into something.
            ("redraws", Value::Bool(on)) => damage::set_flashing(*on),
            ("stats_level", Value::Number(level)) => (self.stats, self.stats_more) = (*level >= 1.0, *level >= 2.0),
            (key, Value::Bool(on)) => match key {
                "stats" => self.stats = *on,
                "master_mute" => self.master_mute = *on,
                "music_mute" => self.music_mute = *on,
                "ambience_mute" => self.ambience_mute = *on,
                "effects_mute" => self.effects_mute = *on,
                "background_mute" => self.background_mute = *on,
                "skip_intro" => self.skip_intro = *on,
                "skip_huds" => self.skip_huds = *on,
                "skip_extras" => self.skip_extras = *on,
                "smooth_frames" => self.smooth_frames = *on,
                "still_dancers" => self.still_dancers = *on,
                "sharp_text" => self.sharp_text = *on,
                "game_border" => self.game_border = *on,
                "check_updates" => self.check_updates = *on,
                "keyboard_always" => self.keyboard_always = *on,
                "side_bar" => self.side_bar = *on,
                "side_bar_ends" => self.side_bar_ends = *on,
                key if key.starts_with("opt:") => {
                    let key = &key[4..];
                    if !ruffle_core::inexact::ALL.iter().any(|o| o.key == key) {
                        return false;
                    }
                    self.optimizations_off.retain(|k| k != key);
                    if !*on {
                        self.optimizations_off.push(key.to_owned());
                    }
                }
                _ => return false,
            },
            _ => return false,
        }
        #[cfg(not(target_family = "wasm"))]
        self.save();
        true
    }
}

#[cfg(not(target_family = "wasm"))]
fn path() -> PathBuf {
    crate::paths::config().join("settings.toml")
}

impl Settings {
    /// The `ruffle_core::inexact` mask of the optimizations switched on.
    pub fn optimization_mask(&self) -> u32 {
        ruffle_core::inexact::ALL
            .iter()
            .filter(|o| !self.optimizations_off.iter().any(|k| k == o.key))
            .fold(0, |mask, o| mask | o.bit)
    }
}
