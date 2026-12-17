//! One window and the Ruffle player shown in it: input, ticking and rendering. A multiplayer game
//! the client starts plays over it (`overlay`): both tick, the game is shown.

use crate::keys::{winit_input_to_ruffle_key_descriptor, winit_to_ruffle_text_control};
use crate::player::Active;
use crate::surface::WindowSurface;
use ruffle_render_wgpu::descriptors::Descriptors;
use ruffle_core::events::{ImeEvent, MouseButton as RuffleButton, MouseWheelDelta};
use ruffle_core::{FloatDuration, Player, PlayerEvent};
use ruffle_render::backend::ViewportDimensions;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, Modifiers, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent};
use winit::keyboard::{Key, NamedKey};
use winit::window::Window;

/// Keys glacier handles itself instead of passing them to the movie.
pub enum Hotkey {
    Fullscreen,
    Stats,
    /// Shows what is redrawn.
    Redraws,
    Settings,
    Menu,
    Launcher,
    /// F9 in devtools builds: mark where snowballs are drawn (see `ruffle_core::inspect::marks`).
    #[cfg(feature = "devtools")]
    Marks,
}

pub struct Pane {
    pub window: Arc<Window>,
    pub surface: WindowSurface,
    pub active: Option<Active>,
    /// A multiplayer game's movie (see `crate::mp`), shown in the place of `active`, which keeps
    /// running hidden with its connection. Only the movie shown is drawn, sized and gets input.
    pub overlay: Option<Active>,
    /// How often each movie (`active`, `overlay`) was advanced (the control socket's `mp-state`).
    pub ticks: (u64, u64),
    mouse: PhysicalPosition<f64>,
    mouse_moved: bool,
    /// Mouse buttons held down in the movie: moves then go at the drag rate.
    held: u8,
    /// How often moves go with no button held (see `set_hover_hz`).
    hover_interval: Duration,
    modifiers: Modifiers,
    /// The finger that plays the mouse.
    finger: Option<u64>,
    /// All fingers on the screen, and whether two of them zoom: until all are up none is the mouse.
    fingers: Vec<(u64, PhysicalPosition<f64>)>,
    pinching: bool,
    /// Phones held sideways: the client's bar beside the game, where there's room (the side bar
    /// module, see `crate::modules`).
    pub side_bar: bool,
    /// When two fingers last moved the movie, and whether that is yet to be shown; see `stretch`.
    pinched: Option<Instant>,
    pinch_unseen: bool,
    /// How the last drawn frame has the stage, while two fingers move it: its scale and where it begins.
    drawn_at: (f64, f64, f64),
    last_tick: Instant,
    /// When the movie's next frame is due (as of the last `tick`).
    pub next_frame: Instant,
    /// When the pointer's position last went to the movie, and a frame was last drawn.
    last_move: Instant,
    last_render: Instant,
    /// How often frames are drawn while things move smoothly (see `set_motion_fps`).
    motion_interval: Duration,
    /// When to ask for the display's refresh rate again, if frames follow it: a new window isn't on
    /// any display yet, and it may move to another.
    next_refresh_check: Option<Instant>,
}

/// The pointer's moves go to the movie at most this often while a button is held (a drag):
/// each one runs the movie's mouse handling through every clip, and a fast mouse reports up
/// to a thousand moves a second.
const MOVE_INTERVAL: Duration = RENDER_INTERVAL;
/// With no button held a move mostly changes what is under the pointer, which the movie also
/// checks after every frame: about once a frame of most movies (the default; see
/// `set_hover_hz`).
const HOVER_INTERVAL: Duration = Duration::from_millis(40);
/// Frames are drawn at most this often (moves ask for one each).
const RENDER_INTERVAL: Duration = Duration::from_micros(16_667);
/// Two fingers that rest this long have the movie drawn anew; see `Pane::stretch`.
const PINCH_REST: Duration = Duration::from_millis(200);
/// How often it is drawn while they bring in parts of it that didn't show.
const PINCH_RENDER: Duration = Duration::from_millis(100);
/// How often the display's refresh rate is looked up (see `Pane::next_refresh_check`).
const REFRESH_CHECK: Duration = Duration::from_secs(2);

impl Pane {
    pub fn new(window: Arc<Window>, descriptors: &Descriptors) -> anyhow::Result<Self> {
        Ok(Self {
            surface: WindowSurface::new(descriptors, &window)?,
            window,
            active: None,
            overlay: None,
            ticks: (0, 0),
            mouse: PhysicalPosition::default(),
            mouse_moved: false,
            held: 0,
            hover_interval: HOVER_INTERVAL,
            modifiers: Modifiers::default(),
            finger: None,
            fingers: Vec::new(),
            pinching: false,
            side_bar: false,
            pinched: None,
            pinch_unseen: false,
            drawn_at: (1.0, 0.0, 0.0),
            last_tick: Instant::now(),
            next_frame: Instant::now(),
            last_move: Instant::now(),
            last_render: Instant::now(),
            motion_interval: RENDER_INTERVAL,
            next_refresh_check: None,
        })
    }

    /// Frames a second drawn while things move smoothly (`settings::VSYNC`: the display's
    /// refresh rate); 0 leaves it to the game's own.
    /// Moves with no button held go to the movie `hz` times a second.
    pub fn set_hover_hz(&mut self, hz: u8) {
        self.hover_interval = Duration::from_secs_f64(1.0 / f64::from(hz.max(1)));
    }

    pub fn set_motion_fps(&mut self, fps: u16) {
        self.next_refresh_check = (fps == crate::settings::VSYNC).then(Instant::now);
        self.motion_interval = match fps {
            0 => RENDER_INTERVAL,
            crate::settings::VSYNC => refresh_interval(&self.window),
            fps => Duration::from_secs_f64(1.0 / f64::from(fps)),
        };
    }

    /// A new movie in the window, in the place of the one there and any game over it.
    pub fn set(&mut self, active: Option<Active>) {
        if self.overlay.is_some() {
            self.set_overlay(None);
        }
        self.active = active;
        self.last_tick = Instant::now();
    }

    /// Shows a multiplayer game's movie over the client's, or the client's again (dropping the
    /// game). The movie leaving view loses the focus and any button or finger held on it.
    pub fn set_overlay(&mut self, overlay: Option<Active>) {
        self.send(PlayerEvent::FocusLost);
        (self.finger, self.pinching, self.pinched, self.pinch_unseen) = (None, false, None, false);
        self.fingers.clear();
        self.overlay = overlay;
        if self.window.has_focus() {
            self.send(PlayerEvent::FocusGained);
        }
        // The window's surface takes the size and frames of the movie shown, all of it drawn anew.
        self.resize(self.window.inner_size());
        self.surface.show_next();
    }

    /// The client's movie (glacier's launcher, or a server's client), shown or not.
    pub fn player(&self) -> Option<MutexGuard<'_, Player>> {
        self.active.as_ref().map(|a| a.player.lock().expect("player lock"))
    }

    /// The movie on the screen: a multiplayer game's over the client's, else the client's.
    pub fn shown(&self) -> Option<MutexGuard<'_, Player>> {
        self.overlay.as_ref().or(self.active.as_ref()).map(|a| a.player.lock().expect("player lock"))
    }

    /// The multiplayer game's movie, if one plays.
    pub fn game(&self) -> Option<MutexGuard<'_, Player>> {
        self.overlay.as_ref().map(|a| a.player.lock().expect("player lock"))
    }

    /// Whether the task of player `generation` is for a movie in this window (the hidden client's
    /// too: its connection lives in tasks).
    pub fn owns(&self, generation: u64) -> bool {
        [&self.active, &self.overlay].into_iter().flatten().any(|a| a.generation == generation)
    }

    pub fn resize(&self, size: PhysicalSize<u32>) {
        if let Some(mut player) = self.shown() {
            let ss = self.surface.supersample();
            let (width, height) = ss.frame_size(size.width.max(1), size.height.max(1));
            player.set_viewport_dimensions(ViewportDimensions {
                width,
                height,
                scale_factor: self.window.scale_factor() * ss.scale,
            });
            self.window.request_redraw();
        }
    }

    /// Renders now; returns whether a frame was drawn.
    pub fn redraw(&mut self) -> bool {
        self.surface.show_next();
        if self.pinched.is_some() {
            self.drawn_at = self.stage_at();
        }
        self.shown().map(|mut p| p.render()).is_some()
    }

    fn stage_at(&self) -> (f64, f64, f64) {
        let Some(mut player) = self.shown() else { return (1.0, 0.0, 0.0) };
        let ((x, y), (far, _)) = (player.stage_to_viewport(0.0, 0.0), player.stage_to_viewport(1000.0, 0.0));
        ((far - x) / 1000.0, x, y)
    }

    /// While two fingers move the movie, its last frame is moved and scaled instead of drawing
    /// anew at every size on the way. Returns whether that is all there is to do.
    fn stretch(&mut self) -> bool {
        let Some(pinched) = self.pinched else { return false };
        if !self.pinching || pinched.elapsed() >= PINCH_REST {
            self.pinched = None;
            return false;
        }
        if !self.pinch_unseen {
            return true;
        }
        let (now, drawn) = (self.stage_at(), self.drawn_at);
        let scale = now.0 / drawn.0;
        let (x, y) = (now.1 - drawn.1 * scale, now.2 - drawn.2 * scale);
        // Parts come in that the last frame doesn't have: drawn, though less often.
        let ((width, height), _) = self.drawn_size();
        let missing = x > 1.0 || y > 1.0 || x + f64::from(width) * scale < f64::from(width) - 1.0 || y + f64::from(height) * scale < f64::from(height) - 1.0;
        if missing && self.last_render.elapsed() >= PINCH_RENDER {
            return false;
        }
        self.pinch_unseen = false;
        self.surface.stretch(scale, x, y);
        true
    }

    pub fn render_if_needed(&mut self) -> bool {
        if self.next_refresh_check.is_some_and(|at| at <= Instant::now()) {
            self.motion_interval = refresh_interval(&self.window);
            self.next_refresh_check = Some(Instant::now() + REFRESH_CHECK);
        }
        let pinched = self.pinched.is_some();
        if self.stretch() {
            return false;
        }
        let since = self.last_render.elapsed();
        // A wake-up may come a little early; a frame due within a millisecond is due now.
        let since = since + Duration::from_millis(1);
        if since < RENDER_INTERVAL.min(self.motion_interval) && !pinched {
            return false;
        }
        if pinched {
            self.drawn_at = self.stage_at();
        }
        let Some(mut player) = self.shown() else {
            return false;
        };
        let needed = pinched || (player.needs_render() && since >= RENDER_INTERVAL) || player.in_motion();
        if needed {
            // Timed from the start, so the time drawing takes doesn't stretch the cadence.
            let start = Instant::now();
            player.render();
            drop(player);
            self.last_render = start;
            self.pinch_unseen = false;
        }
        needed
    }

    /// Where the stage is in the viewport: its scale, and the viewport point of its corner.
    fn stage_place(&self) -> Option<(f64, f64, f64, f64)> {
        let mut player = self.shown()?;
        let width = f64::from(player.movie_width());
        let ((x, y), (far, _)) = (player.stage_to_viewport(0.0, 0.0), player.stage_to_viewport(width, 0.0));
        Some(((far - x) / width, x, y, width))
    }

    /// The modules wanted now.
    fn wanted_modules(&self) -> Vec<&'static str> {
        crate::modules::ALL.iter().map(|(name, _)| *name).filter(|name| *name != "side_bar" || self.side_bar).collect()
    }

    /// Loads the modules wanted and not loaded, takes away the others; test builds load anew one
    /// whose file changed. Not until the game's AS3 movie is on the stage.
    fn update_modules(&mut self) {
        let wanted = self.wanted_modules();
        let Some(active) = self.active.as_mut() else { return };
        tracing::trace!("modules wanted {wanted:?}, on the stage {:?}", active.modules);
        let mut player = active.player.lock().expect("player lock");
        active.modules.retain(|(name, _)| {
            let keep = wanted.contains(name);
            if !keep {
                player.call_if_exposed(&format!("glacier_unload_{name}"), []);
                player.unload_module(name);
            }
            keep
        });
        for name in wanted {
            #[cfg(feature = "devtools")]
            let changed = crate::modules::changed_at(name);
            #[cfg(not(feature = "devtools"))]
            let changed = None;
            let loaded = active.modules.iter().position(|(n, _)| *n == name);
            if loaded.is_some_and(|i| active.modules[i].1 == changed) {
                continue;
            }
            let Some(bytes) = crate::modules::bytes(name) else { continue };
            if loaded.is_some() {
                tracing::info!("module {name} changed: loaded anew");
                player.call_if_exposed(&format!("glacier_unload_{name}"), []);
            }
            if player.load_module(name, bytes.into_owned()) {
                tracing::info!("module {name} loaded");
                active.modules.retain(|(n, _)| *n != name);
                active.modules.push((name, changed));
            }
        }
    }

    #[cfg_attr(not(target_os = "android"), expect(dead_code, reason = "Back is a phone's"))]
    /// The Back button: a module may take it (the side bar closes its chat box); returns whether one did.
    /// Not under a multiplayer game.
    pub fn back(&mut self) -> bool {
        if self.overlay.is_some() {
            return false;
        }
        let answer = self.player().and_then(|mut p| p.call_if_exposed("glacier_back", []));
        matches!(answer, Some(ruffle_core::external::Value::Bool(true)))
    }

    /// Advances the movies; returns when the next wants a frame.
    pub fn tick(&mut self) -> Option<Instant> {
        self.update_modules();
        // A pending move waits out its interval (the wake-up below comes back for it).
        let move_interval = self.move_interval();
        if self.last_move.elapsed() >= move_interval {
            self.flush_mouse();
        }
        let now = Instant::now();
        let dt = FloatDuration::from_std(now.duration_since(self.last_tick));
        let advance = dt.as_millis() > 0.0;
        if advance {
            self.last_tick = now;
        }
        let active = self.active.as_mut()?;
        let mut player = active.player.lock().expect("player lock");
        if advance {
            player.tick(dt);
            self.ticks.0 += 1;
        }
        if let Some(ui) = &active.ui
            && player.load_stage_overlay(ui.to_vec())
        {
            active.ui = None;
        }
        let mut next = now + player.time_til_next_frame();
        drop(player);
        // The client hidden under a game keeps going: its connection's data is read in its ticks.
        if let Some(overlay) = &self.overlay {
            let mut game = overlay.player.lock().expect("player lock");
            if advance {
                game.tick(dt);
                self.ticks.1 += 1;
            }
            next = next.min(now + game.time_til_next_frame());
        }
        self.next_frame = next;
        let player = self.shown()?;
        if self.mouse_moved {
            next = next.min(self.last_move + move_interval);
        }
        if player.in_motion() {
            next = next.min(self.last_render + self.motion_interval);
        } else if player.needs_render() {
            next = next.min(self.last_render + RENDER_INTERVAL);
        }
        Some(next)
    }

    /// Puts the movie's pointer at window pixel (x, y), as a mouse there would (the move reaches
    /// the movie like a real one, at most every MOVE_INTERVAL or HOVER_INTERVAL).
    pub fn point(&mut self, x: f64, y: f64) {
        self.mouse = PhysicalPosition::new(x, y);
        self.mouse_moved = true;
        if let Some(mut player) = self.shown() {
            player.set_mouse_in_stage(true);
        }
    }

    /// The size of what the movie is drawn into, and how much larger than the window that is.
    pub fn drawn_size(&self) -> ((u32, u32), f64) {
        let (window, ss) = (self.window.inner_size(), self.surface.supersample());
        (ss.frame_size(window.width, window.height), ss.scale)
    }

    /// How movies are supersampled (see `crate::lanczos`).
    pub fn set_supersample(&mut self, ss: crate::lanczos::Supersample) {
        if self.surface.supersample() != ss {
            self.surface.set_supersample(ss);
            self.resize(self.window.inner_size());
        }
    }

    /// A window position as the movie's viewport has it.
    fn to_viewport(&self, x: f64, y: f64) -> (f64, f64) {
        let scale = self.surface.supersample().scale;
        (x * scale, y * scale)
    }

    pub fn send(&mut self, event: PlayerEvent) {
        self.flush_mouse();
        let event = match event {
            PlayerEvent::MouseDown { x, y, button, index } => {
                let (x, y) = self.to_viewport(x, y);
                PlayerEvent::MouseDown { x, y, button, index }
            }
            PlayerEvent::MouseUp { x, y, button } => {
                let (x, y) = self.to_viewport(x, y);
                PlayerEvent::MouseUp { x, y, button }
            }
            event => event,
        };
        match event {
            PlayerEvent::MouseDown { .. } => self.held = self.held.saturating_add(1),
            PlayerEvent::MouseUp { .. } => self.held = self.held.saturating_sub(1),
            PlayerEvent::FocusLost => self.held = 0,
            _ => {}
        }
        if let Some(mut player) = self.shown() {
            player.handle_event(event);
        }
    }

    fn move_interval(&self) -> Duration {
        if self.held > 0 { MOVE_INTERVAL } else { self.hover_interval }
    }

    fn flush_mouse(&mut self) {
        if self.mouse_moved {
            self.last_move = Instant::now();
        }
        if std::mem::take(&mut self.mouse_moved)
            && let Some(mut player) = self.shown()
        {
            let (x, y) = self.to_viewport(self.mouse.x, self.mouse.y);
            player.handle_event(PlayerEvent::MouseMove { x, y });
        }
    }

    /// Feeds a window event to the movie, or returns the hotkey it was.
    pub fn input(&mut self, event: WindowEvent) -> Option<Hotkey> {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                if position != self.mouse {
                    self.mouse = position;
                    self.mouse_moved = true;
                }
            }
            WindowEvent::CursorEntered { .. } | WindowEvent::CursorLeft { .. } => {
                let inside = matches!(event, WindowEvent::CursorEntered { .. });
                self.flush_mouse();
                if let Some(mut player) = self.shown() {
                    player.set_mouse_in_stage(inside);
                }
                if !inside {
                    self.send(PlayerEvent::MouseLeave);
                }
            }
            WindowEvent::Focused(focused) => {
                self.send(if focused { PlayerEvent::FocusGained } else { PlayerEvent::FocusLost });
            }
            WindowEvent::MouseInput { button, state, .. } => {
                let (x, y) = (self.mouse.x, self.mouse.y);
                let left = button == MouseButton::Left;
                let button = match button {
                    MouseButton::Left => RuffleButton::Left,
                    MouseButton::Right => RuffleButton::Right,
                    MouseButton::Middle => RuffleButton::Middle,
                    _ => RuffleButton::Unknown,
                };
                match state {
                    ElementState::Pressed => self.send(PlayerEvent::MouseDown { x, y, button, index: None }),
                    ElementState::Released if left => self.release(x, y, button),
                    ElementState::Released => self.send(PlayerEvent::MouseUp { x, y, button }),
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let delta = match delta {
                    MouseScrollDelta::LineDelta(_, dy) => MouseWheelDelta::Lines(dy.into()),
                    MouseScrollDelta::PixelDelta(pos) => MouseWheelDelta::Pixels(pos.y),
                };
                self.send(PlayerEvent::MouseWheel { delta });
            }
            WindowEvent::Touch(touch) => self.touch(touch),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers,
            WindowEvent::KeyboardInput { event, .. } => return self.key(event),
            WindowEvent::Ime(Ime::Preedit(text, cursor)) => {
                self.send(PlayerEvent::Ime(ImeEvent::Preedit(text, cursor)));
            }
            WindowEvent::Ime(Ime::Commit(text)) => self.send(PlayerEvent::Ime(ImeEvent::Commit(text))),
            _ => {}
        }
        None
    }

    /// Two fingers zoom and move the movie. Returns whether the touch was for that.
    fn pinch(&mut self, touch: Touch) -> bool {
        let before = self.fingers.clone();
        match touch.phase {
            TouchPhase::Started => {
                self.fingers.retain(|(id, _)| *id != touch.id);
                self.fingers.push((touch.id, touch.location));
            }
            TouchPhase::Moved => {
                if let Some((_, at)) = self.fingers.iter_mut().find(|(id, _)| *id == touch.id) {
                    *at = touch.location;
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => self.fingers.retain(|(id, _)| *id != touch.id),
        }
        if !self.pinching && self.fingers.len() < 2 {
            return false;
        }
        if !std::mem::replace(&mut self.pinching, !self.fingers.is_empty()) && self.finger.take().is_some() {
            // The first finger was no click: its button goes up far from what it went down on.
            let (x, y) = (-10_000.0, -10_000.0);
            self.point(x, y);
            self.send(PlayerEvent::MouseUp { x, y, button: RuffleButton::Left });
        }
        if touch.phase == TouchPhase::Moved
            && let ([(_, a), (_, b), ..], [(_, c), (_, d), ..]) = (&before[..], &self.fingers[..])
        {
            let apart = |a: &PhysicalPosition<f64>, b: &PhysicalPosition<f64>| (a.x - b.x).hypot(a.y - b.y).max(1.0);
            let middle = |a: &PhysicalPosition<f64>, b: &PhysicalPosition<f64>| self.to_viewport((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
            let (factor, from, to) = (apart(c, d) / apart(a, b), middle(a, b), middle(c, d));
            if self.pinched.is_none() {
                self.drawn_at = self.stage_at();
            }
            if let Some(mut player) = self.shown() {
                player.pinch_stage(factor, from, to);
            }
            self.pinched = Some(Instant::now());
            self.pinch_unseen = true;
        }
        true
    }

    /// The first finger down is the mouse with its left button held.
    fn touch(&mut self, touch: Touch) {
        if self.pinch(touch) {
            return;
        }
        match (touch.phase, self.finger) {
            (TouchPhase::Started, None) => self.finger = Some(touch.id),
            (TouchPhase::Started, _) => return,
            (_, Some(finger)) if finger == touch.id => {}
            _ => return,
        }
        let (x, y) = (touch.location.x, touch.location.y);
        self.point(x, y);
        let button = RuffleButton::Left;
        match touch.phase {
            TouchPhase::Started => self.send(PlayerEvent::MouseDown { x, y, button, index: None }),
            TouchPhase::Moved => {}
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.finger = None;
                self.release(x, y, button);
                #[cfg(target_os = "android")]
                crate::android::tapped(y, self.surface.supersample().scale);
            }
        }
    }

    /// The left button goes up at window pixel (x, y): modules hear of it (stage pixels) before the
    /// game does and after (the side bar's buttons toggle). Not under a multiplayer game.
    fn release(&mut self, x: f64, y: f64, button: RuffleButton) {
        use ruffle_core::external::Value;
        let modules = self.overlay.is_none();
        let at = self.stage_place().filter(|_| modules).map(|(scale, sx, sy, _)| {
            let (vx, vy) = self.to_viewport(x, y);
            ((vx - sx) / scale, (vy - sy) / scale)
        });
        if let (Some((px, py)), Some(mut player)) = (at, self.player()) {
            player.call_if_exposed("glacier_pointer_up", [Value::Number(px), Value::Number(py)]);
        }
        self.send(PlayerEvent::MouseUp { x, y, button });
        if let Some(mut player) = self.player().filter(|_| modules) {
            player.call_if_exposed("glacier_pointer_done", []);
        }
    }


    /// What the on-screen keyboard typed, after taking back `back` characters.
    #[cfg(target_os = "android")]
    pub fn typed(&mut self, back: usize, text: &str) {
        use ruffle_core::events::{KeyDescriptor, KeyLocation, LogicalKey, NamedKey, PhysicalKey, TextControlCode};
        let press = |physical_key, logical_key| KeyDescriptor { physical_key, logical_key, key_location: KeyLocation::Standard };
        for _ in 0..back {
            let key = press(PhysicalKey::Backspace, LogicalKey::Named(NamedKey::Backspace));
            self.send(PlayerEvent::KeyDown { key });
            self.send(PlayerEvent::TextControl { code: TextControlCode::Backspace });
            self.send(PlayerEvent::KeyUp { key });
        }
        for codepoint in text.chars() {
            let enter = codepoint == '\n';
            let key = if enter {
                press(PhysicalKey::Enter, LogicalKey::Named(NamedKey::Enter))
            } else {
                press(PhysicalKey::Unknown, LogicalKey::Character(codepoint))
            };
            self.send(PlayerEvent::KeyDown { key });
            if enter {
                self.send(PlayerEvent::TextControl { code: TextControlCode::Enter });
            } else {
                self.send(PlayerEvent::TextInput { codepoint });
            }
            self.send(PlayerEvent::KeyUp { key });
        }
    }

    fn key(&mut self, event: KeyEvent) -> Option<Hotkey> {
        if event.state == ElementState::Pressed {
            let ctrl = self.modifiers.state().control_key();
            match event.logical_key.as_ref() {
                Key::Named(NamedKey::F11) => return Some(Hotkey::Fullscreen),
                Key::Named(NamedKey::F3) => return Some(Hotkey::Stats),
                Key::Named(NamedKey::F4) => return Some(Hotkey::Redraws),
                #[cfg(feature = "devtools")]
                Key::Named(NamedKey::F9) => return Some(Hotkey::Marks),
                Key::Named(NamedKey::F12) => return Some(Hotkey::Settings),
                Key::Named(NamedKey::F2) => return Some(Hotkey::Menu),
                Key::Character("l") if ctrl => return Some(Hotkey::Launcher),
                _ => {}
            }
        }
        let key = winit_input_to_ruffle_key_descriptor(&event);
        if event.state == ElementState::Released {
            self.send(PlayerEvent::KeyUp { key });
            return None;
        }
        self.send(PlayerEvent::KeyDown { key });
        if let Some(code) = winit_to_ruffle_text_control(&event, self.modifiers) {
            self.send(PlayerEvent::TextControl { code });
        } else if let Some(text) = event.text {
            for codepoint in text.chars() {
                self.send(PlayerEvent::TextInput { codepoint });
            }
        }
        None
    }
}

/// One frame per display refresh (60 on a 60 Hz display, 250 on 250 Hz), or 60 a second if the
/// display's rate is unknown.
fn refresh_interval(window: &Window) -> Duration {
    #[cfg(target_os = "android")]
    let millihertz = {
        let _ = window;
        Some(crate::android::refresh_rate())
    };
    #[cfg(not(target_os = "android"))]
    let millihertz = window.current_monitor().and_then(|m| m.refresh_rate_millihertz());
    millihertz.filter(|&mhz| mhz >= 30_000).map_or(RENDER_INTERVAL, |mhz| {
        let hz = f64::from(mhz) / 1000.0;
        Duration::from_secs_f64(1.0 / hz)
    })
}
