//! One window and the seaweed session shown in it: input, ticking and drawing. A multiplayer game
//! the client starts plays in its place (`overlay`): both tick, the game is shown.

use crate::engine::Value;
use crate::player::Active;
use seaweed_embed::core::text_input::TextControl;
use seaweed_embed::{InputEvent, ModuleOptions, MouseButton, Session};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, Modifiers, MouseButton as WinitButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent};
use winit::keyboard::{Key, NamedKey};
use winit::window::Window;

/// Keys glacier handles itself instead of passing them to the movie.
pub enum Hotkey {
    Fullscreen,
    Stats,
    /// Shows what is redrawn (not on seaweed: the stats tell the share redrawn).
    Redraws,
    Settings,
    Menu,
    Launcher,
    /// F9 in devtools builds (Ruffle's draw marks; nothing on seaweed).
    #[cfg(feature = "devtools")]
    Marks,
}

pub struct Pane {
    pub window: Arc<Window>,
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
    /// When the movie's next frame is due (as of the last `tick`).
    pub next_frame: Instant,
    /// When the pointer's position last went to the movie.
    last_move: Instant,
}

/// The pointer's moves go to the movie at most this often while a button is held (a drag).
const MOVE_INTERVAL: Duration = Duration::from_micros(16_667);
/// With no button held a move mostly changes what is under the pointer, which the movie also
/// checks after every frame: about once a frame of most movies (the default; see
/// `set_hover_hz`).
const HOVER_INTERVAL: Duration = Duration::from_millis(40);

impl Pane {
    pub fn new(window: Arc<Window>) -> Self {
        Self {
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
            next_frame: Instant::now(),
            last_move: Instant::now(),
        }
    }

    /// Moves with no button held go to the movie `hz` times a second.
    pub fn set_hover_hz(&mut self, hz: u8) {
        self.hover_interval = Duration::from_secs_f64(1.0 / f64::from(hz.max(1)));
    }

    /// A new movie in the window, in the place of the one there and any game over it.
    pub fn set(&mut self, active: Option<Active>) {
        if self.overlay.is_some() {
            self.set_overlay(None);
        }
        // The old movie's saves are written before it goes.
        let replaced = if let Some(old) = &mut self.active {
            old.session.player.flush_shared_objects();
            true
        } else {
            false
        };
        self.active = None;
        // The old movie's heap (hundreds of MB after a session in rooms) goes back to the
        // system now, not at the next 10 s trim (main.rs).
        #[cfg(all(target_os = "linux", not(feature = "mimalloc")))]
        if replaced {
            let _ = std::thread::Builder::new().name("malloc-trim".into()).spawn(|| {
                // SAFETY: malloc_trim only releases free memory back to the system.
                unsafe { libc::malloc_trim(0) };
            });
        }
        #[cfg(not(all(target_os = "linux", not(feature = "mimalloc"))))]
        let _ = replaced;
        self.active = active;
    }

    /// Shows a multiplayer game's movie in the client's place, or the client's again (dropping
    /// the game). The client must be hidden (`Session::hide`) before the game's session opens,
    /// as only one session can hold the window's surface. The movie leaving view loses the focus
    /// and any button or finger held on it.
    pub fn set_overlay(&mut self, overlay: Option<Active>) {
        let client_hidden = self.active.as_ref().is_some_and(|a| a.session.hidden());
        if overlay.is_none() && self.overlay.is_none() && !client_hidden {
            return;
        }
        self.send(InputEvent::FocusLost);
        (self.finger, self.pinching) = (None, false);
        self.fingers.clear();
        if let Some(mut game) = self.overlay.take() {
            game.session.player.flush_shared_objects();
            // Its surface (and Stage3D device) go before the client takes the window back.
            drop(game);
        }
        match overlay {
            Some(game) => {
                if let Some(client) = self.active.as_mut() {
                    client.session.hide();
                }
                self.overlay = Some(game);
                self.ticks.1 = 0;
            }
            None => {
                if let Some(client) = self.active.as_mut() {
                    client.session.show();
                }
            }
        }
        self.window.request_redraw();
    }

    /// The session of the movie on the screen (a multiplayer game's over the client's), with the
    /// ticks a still movie slept through counted.
    pub fn session(&mut self) -> Option<&mut Session> {
        let session = &mut self.overlay.as_mut().or(self.active.as_mut())?.session;
        session.catch_up();
        Some(session)
    }

    /// The client's session (glacier's launcher, or a server's client), shown or not.
    pub fn client(&mut self) -> Option<&mut Session> {
        let session = &mut self.active.as_mut()?.session;
        session.catch_up();
        Some(session)
    }

    /// The multiplayer game's session, if one plays.
    pub fn game(&mut self) -> Option<&mut Session> {
        let session = &mut self.overlay.as_mut()?.session;
        session.catch_up();
        Some(session)
    }

    /// Data for movie `generation` arrived: it ticks soon even if still (the hidden client's
    /// too: its connection's data comes in through its wake-ups).
    pub fn wake(&mut self, generation: u64) {
        let movie = [&mut self.active, &mut self.overlay].into_iter().flatten().find(|a| a.generation == generation);
        if let Some(movie) = movie {
            movie.session.wake();
        }
    }

    pub fn resize(&mut self, _size: PhysicalSize<u32>) {
        if let Some(s) = self.session() {
            s.resized();
        }
        self.window.request_redraw();
    }

    /// Draws now; returns whether a frame was drawn.
    pub fn redraw(&mut self) -> bool {
        match self.session() {
            Some(s) => {
                s.redraw();
                true
            }
            None => false,
        }
    }

    /// Calls a function the client's movie (or a module) exposed; None if there is none.
    pub fn call(&mut self, name: &str, args: &[Value]) -> Option<Value> {
        let session = self.client()?;
        // What the call starts is ticked even if the movie was still.
        session.wake();
        session.player.call_callback(name, args)
    }

    /// The modules wanted now.
    fn wanted_modules(&self) -> Vec<&'static str> {
        crate::modules::ALL.iter().map(|(name, _)| *name).filter(|name| *name != "side_bar" || self.side_bar).collect()
    }

    /// Loads the modules wanted and not loaded, takes away the others; test builds load anew one
    /// whose file changed. Not until the game's movie has run its first frame.
    fn update_modules(&mut self) {
        let wanted = self.wanted_modules();
        let Some(active) = self.active.as_mut() else { return };
        active.session.catch_up();
        let player = &mut active.session.player;
        if player.ticks() == 0 {
            return;
        }
        active.modules.retain(|(name, _)| {
            let keep = wanted.contains(name);
            if !keep {
                player.call_callback(&format!("glacier_unload_{name}"), &[]);
                if let Some(id) = player.module_by_name(name) {
                    let _ = player.unload_module(id);
                }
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
                player.call_callback(&format!("glacier_unload_{name}"), &[]);
                if let Some(id) = player.module_by_name(name) {
                    let _ = player.unload_module(id);
                }
            }
            match player.load_module(name, &bytes, &ModuleOptions::default()) {
                Ok(_) => {
                    tracing::info!("module {name} loaded");
                    active.modules.retain(|(n, _)| *n != name);
                    active.modules.push((name, changed));
                }
                Err(e) => {
                    tracing::warn!("module {name}: {e}");
                    // Not tried again until its file changes.
                    active.modules.retain(|(n, _)| *n != name);
                    active.modules.push((name, changed));
                }
            }
        }
    }

    /// The Back button: a module may take it (the side bar closes its chat box); returns whether one did.
    #[cfg_attr(not(target_os = "android"), expect(dead_code, reason = "Back is a phone's"))]
    pub fn back(&mut self) -> bool {
        matches!(self.call("glacier_back", &[]), Some(Value::Bool(true)))
    }

    /// glacier's in-game UI goes on the stage once the movie has run its first frame.
    fn place_ui(&mut self) {
        let Some(active) = self.active.as_mut() else { return };
        if active.session.player.ticks() == 0 {
            return;
        }
        let Some(ui) = active.ui.take() else { return };
        if let Err(e) = active.session.player.load_module("ui", &ui, &ModuleOptions::default()) {
            tracing::error!("glacier's UI: {e}");
        }
    }

    /// Test builds: a new build of the UI (`GLACIER_UI`) swapped in as it is.
    #[cfg(feature = "devtools")]
    pub fn reload_ui(&mut self, bytes: &[u8]) {
        let Some(s) = self.session() else { return };
        match s.player.module_by_name("ui") {
            Some(id) => match s.player.reload_module(id, bytes) {
                Ok(r) => tracing::info!("ui reloaded: {}", r.summary()),
                Err(e) => tracing::warn!("ui reload refused: {e}"),
            },
            None => tracing::warn!("no ui to reload"),
        }
    }

    /// Advances the movies; returns when the next wants to be called.
    pub fn tick(&mut self) -> Option<Instant> {
        self.update_modules();
        // A pending move waits out its interval (the wake-up below comes back for it).
        let move_interval = self.move_interval();
        if self.last_move.elapsed() >= move_interval {
            self.flush_mouse();
        }
        let client = self.client()?;
        let mut next = client.advance();
        for line in client.player.take_traces() {
            tracing::debug!(target: "glacier::movie", "{line}");
        }
        self.ticks.0 += 1;
        // The client hidden under a game keeps going: its connection's data is read in its ticks.
        if let Some(game) = self.game() {
            let at = game.advance();
            for line in game.player.take_traces() {
                tracing::debug!(target: "glacier::game", "{line}");
            }
            self.ticks.1 += 1;
            next = match (next, at) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }
        // The keyboard follows the text field with the focus.
        #[cfg(target_os = "android")]
        if let Some(session) = self.session() {
            crate::android::text_focus(session);
        }
        self.place_ui();
        let now = Instant::now();
        self.next_frame = next.unwrap_or(now + Duration::from_secs(1));
        if self.mouse_moved {
            let at = self.last_move + move_interval;
            next = Some(next.map_or(at, |n| n.min(at)));
        }
        next
    }

    /// Puts the movie's pointer at window pixel (x, y), as a mouse there would (the move reaches
    /// the movie like a real one, at most every MOVE_INTERVAL or HOVER_INTERVAL).
    pub fn point(&mut self, x: f64, y: f64) {
        self.mouse = PhysicalPosition::new(x, y);
        self.mouse_moved = true;
    }

    /// The size of what the movie is drawn into, and how much larger than the window that is.
    pub fn drawn_size(&self) -> ((u32, u32), f64) {
        let window = self.window.inner_size();
        ((window.width, window.height), 1.0)
    }

    /// Window pixels to stage pixels.
    pub fn to_stage(&mut self, x: f64, y: f64) -> Option<(f32, f32)> {
        Some(self.session()?.window_to_stage(x, y))
    }

    /// Gives an event to the movie (moves first, so a click lands where the pointer is).
    pub fn send(&mut self, event: InputEvent) {
        if !matches!(event, InputEvent::MouseMove { .. }) {
            self.flush_mouse();
        }
        match event {
            InputEvent::MouseDown(_) => self.held = self.held.saturating_add(1),
            InputEvent::MouseUp(_) => self.held = self.held.saturating_sub(1),
            InputEvent::FocusLost => self.held = 0,
            _ => {}
        }
        if let Some(s) = self.session() {
            s.input(event);
        }
    }

    /// A button press or release at window pixel (x, y).
    pub fn button(&mut self, x: f64, y: f64, button: MouseButton, down: bool) {
        self.point(x, y);
        self.send(if down { InputEvent::MouseDown(button) } else { InputEvent::MouseUp(button) });
    }

    fn move_interval(&self) -> Duration {
        if self.held > 0 { MOVE_INTERVAL } else { self.hover_interval }
    }

    fn flush_mouse(&mut self) {
        if !std::mem::take(&mut self.mouse_moved) {
            return;
        }
        self.last_move = Instant::now();
        let (x, y) = (self.mouse.x, self.mouse.y);
        if let Some(s) = self.session() {
            let (x, y) = s.window_to_stage(x, y);
            s.input(InputEvent::MouseMove { x, y });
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
            WindowEvent::CursorLeft { .. } => self.send(InputEvent::MouseLeave),
            WindowEvent::Focused(false) => self.send(InputEvent::FocusLost),
            WindowEvent::MouseInput { button, state, .. } => {
                let (x, y) = (self.mouse.x, self.mouse.y);
                let left = button == WinitButton::Left;
                let button = match button {
                    WinitButton::Left => MouseButton::Left,
                    WinitButton::Right => MouseButton::Right,
                    WinitButton::Middle => MouseButton::Middle,
                    _ => return None,
                };
                match state {
                    ElementState::Pressed => self.button(x, y, button, true),
                    ElementState::Released if left => self.release(x, y, button),
                    ElementState::Released => self.button(x, y, button, false),
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, dy) => dy,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y / 20.0) as f32,
                };
                if lines != 0.0 {
                    self.send(InputEvent::Wheel(lines));
                }
            }
            WindowEvent::Touch(touch) => self.touch(touch),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers,
            WindowEvent::KeyboardInput { event, .. } => return self.key(event),
            WindowEvent::Ime(Ime::Commit(text)) => {
                for c in text.chars() {
                    self.send(InputEvent::Text(c));
                }
            }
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
            self.button(-10_000.0, -10_000.0, MouseButton::Left, false);
        }
        if touch.phase == TouchPhase::Moved
            && let ([(_, a), (_, b), ..], [(_, c), (_, d), ..]) = (&before[..], &self.fingers[..])
        {
            let apart = |a: &PhysicalPosition<f64>, b: &PhysicalPosition<f64>| (a.x - b.x).hypot(a.y - b.y).max(1.0);
            let middle = |a: &PhysicalPosition<f64>, b: &PhysicalPosition<f64>| (((a.x + b.x) / 2.0) as f32, ((a.y + b.y) / 2.0) as f32);
            let (factor, from, to) = ((apart(c, d) / apart(a, b)) as f32, middle(a, b), middle(c, d));
            if let Some(s) = self.session() {
                s.pinch(factor, from, to);
            }
        }
        true
    }

    /// Shows all of the movie again after a zoom.
    #[cfg_attr(not(target_os = "android"), expect(dead_code, reason = "a phone's"))]
    pub fn unzoom(&mut self) {
        if let Some(s) = self.session() {
            s.pinch(0.0, (0.0, 0.0), (0.0, 0.0));
        }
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
        match touch.phase {
            TouchPhase::Started => self.button(x, y, MouseButton::Left, true),
            TouchPhase::Moved => {}
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.finger = None;
                self.release(x, y, MouseButton::Left);
                #[cfg(target_os = "android")]
                if let Some(s) = self.session() {
                    crate::android::text_focus(s);
                }
                #[cfg(target_os = "android")]
                crate::android::tapped(y, 1.0);
            }
        }
    }

    /// The left button goes up at window pixel (x, y): modules hear of it (stage pixels) before the
    /// game does and after (the side bar's buttons toggle). Not under a multiplayer game.
    fn release(&mut self, x: f64, y: f64, button: MouseButton) {
        let modules = self.overlay.is_none();
        if modules && let Some((px, py)) = self.to_stage(x, y) {
            self.call("glacier_pointer_up", &[Value::Number(f64::from(px)), Value::Number(f64::from(py))]);
        }
        self.button(x, y, button, false);
        if modules {
            self.call("glacier_pointer_done", &[]);
        }
    }

    /// What the on-screen keyboard typed, after taking back `back` characters.
    #[cfg(target_os = "android")]
    pub fn typed(&mut self, back: usize, text: &str) {
        use seaweed_embed::core::input::key;
        for _ in 0..back {
            self.send(InputEvent::KeyDown { code: key::BACKSPACE, char: Some('\u{8}') });
            self.send(InputEvent::TextControl(TextControl::Backspace));
            self.send(InputEvent::KeyUp { code: key::BACKSPACE, char: Some('\u{8}') });
        }
        for c in text.chars() {
            let code = if c == '\n' { key::ENTER } else { key::from_char(c) };
            self.send(InputEvent::KeyDown { code, char: Some(c) });
            if c == '\n' {
                self.send(InputEvent::TextControl(TextControl::Enter));
            } else {
                self.send(InputEvent::Text(c));
            }
            self.send(InputEvent::KeyUp { code, char: Some(c) });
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
        let (code, char) = seaweed_embed::keys::flash_key(&event);
        if event.state == ElementState::Released {
            self.send(InputEvent::KeyUp { code, char });
            return None;
        }
        if !event.repeat || code != 0 {
            self.send(InputEvent::KeyDown { code, char });
        }
        let state = self.modifiers.state();
        let ctrl = state.control_key() || state.super_key();
        if let Some(control) = seaweed_embed::keys::text_control(code, ctrl, state.shift_key()) {
            // The system clipboard goes in before a paste.
            if control == TextControl::Paste
                && let Some(text) = crate::fonts::clipboard_text()
            {
                self.send(InputEvent::Clipboard(text));
            }
            self.send(InputEvent::TextControl(control));
            if matches!(control, TextControl::Copy | TextControl::Cut)
                && let Some(text) = self.session().map(|s| s.player.stage_ref().input.focus.clipboard.clone())
            {
                crate::fonts::set_clipboard_text(text);
            }
        } else if let Some(text) = &event.text
            && !ctrl
        {
            for c in text.chars().filter(|c| !c.is_control()) {
                self.send(InputEvent::Text(c));
            }
        }
        None
    }
}
