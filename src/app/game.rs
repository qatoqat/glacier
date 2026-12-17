//! Multiplayer games the client starts (see `crate::mp`): their session, their movie in the
//! client's place, and back to the client.

use super::{App, UserEvent};
use crate::engine::{SwfBytes, Value};
use crate::player::{self, Movie};
use crate::prefetch::Prefetched;
use crate::server::{Mp, Server};
use std::collections::BTreeMap;
use url::Url;

/// A multiplayer game asked for, waiting for its session and its movie.
pub(super) struct Launch {
    id: u64,
    server: Server,
    mp: Mp,
    details: BTreeMap<String, Value>,
}

/// What a launch got: the game's session and its movie's bytes.
pub struct Ready {
    session: String,
    client: SwfBytes,
}

impl App {
    /// The client asks for a multiplayer game with the `given` details: as the server's page, asks
    /// its site for a session, then plays the game in the client's place. `session` stands in for
    /// the site's address (tests): another address, or `token:TEXT` for that session without
    /// asking. Without a way to play it the client hears at once that the game is over.
    pub(super) fn launch_game(&mut self, given: &Value, server: Option<&Server>, session: Option<&str>) {
        if self.game.is_some() || self.main.as_ref().is_some_and(|main| main.overlay.is_some()) {
            tracing::warn!("A multiplayer game was asked for while one is on: ignored");
            return;
        }
        let Some((server, mp)) = server.and_then(|server| Some((server.clone(), server.mp()?))) else {
            tracing::warn!("A multiplayer game was asked for, but this server has no settings for one");
            return self.return_to_client(None);
        };
        let Some(main) = &self.main else { return };
        let height = main.window.inner_size().to_logical::<f64>(main.window.scale_factor()).height;
        let Some(details) = crate::mp::details(given, &mp.product, height) else {
            tracing::warn!("A multiplayer game was asked for with odd details: {given:?}");
            return self.return_to_client(None);
        };
        tracing::info!("Multiplayer game {} asked for: {:?}", mp.product, details.get("worldName"));
        self.game_launches += 1;
        let id = self.game_launches;
        let form = crate::mp::form(&details);
        let page = server.page_url().ok();
        let address = session.unwrap_or(&mp.session).to_owned();
        let client = Url::parse(&mp.client);
        self.game = Some(Launch { id, server, mp, details });
        let proxy = self.proxy.clone();
        tokio::spawn(async move {
            let ready = async {
                let session = match address.strip_prefix("token:") {
                    Some(token) => token.to_owned(),
                    None => {
                        let url = Url::parse(&address).map_err(|e| format!("{address}: {e}"))?;
                        crate::mp::request_session(url, page, form).await?
                    }
                };
                let client = crate::mp::fetch_client(client.map_err(|e| e.to_string())?).await?;
                Ok(Box::new(Ready { session, client }))
            };
            let _ = proxy.send_event(UserEvent::MpReady(id, ready.await));
        });
    }

    /// Launch `id` got its session and movie (or not): the game plays in the client's place.
    pub(super) fn game_ready(&mut self, id: u64, ready: Result<Box<Ready>, String>) {
        // A launch given up, for another movie.
        if self.game.as_ref().is_none_or(|launch| launch.id != id) {
            return;
        }
        let Some(launch) = self.game.take() else { return };
        let ready = match ready {
            Ok(ready) => ready,
            Err(e) => {
                tracing::warn!("No multiplayer game: {e}");
                return self.return_to_client(None);
            }
        };
        let page_url = launch.server.page_url().ok();
        let movie = Url::parse(&launch.mp.client).map(|url| {
            let mut prefetched = Prefetched { fonts: crate::prefetch::cached_fonts(), ..Default::default() };
            prefetched.files.insert(url.to_string(), ready.client);
            Movie {
                url,
                flashvars: crate::mp::flashvars(&launch.mp, &launch.details, &ready.session),
                media_root: launch.server.media_root().ok(),
                page_url: page_url.clone(),
                sockets: launch.server.sockets.clone(),
                prefetched,
                ui: false,
                game: true,
            }
        });
        let settings = self.settings.lock().expect("settings lock").clone();
        let Some(main) = &mut self.main else { return };
        // Only one session can hold the window's surface: the client lets go of it first.
        let Some(client) = main.client() else { return };
        client.hide();
        let bridge = crate::mp::Bridge::new(self.proxy.clone(), page_url, launch.id);
        let started = movie
            .map_err(anyhow::Error::from)
            .and_then(|movie| player::start(movie, bridge, &main.window, &self.proxy, Vec::new(), &settings));
        match started {
            Ok(game) => {
                tracing::info!("Multiplayer game started: {}", launch.mp.client);
                main.set_overlay(Some(game));
                self.playing = Some(launch.id);
                self.apply_sound();
                self.apply_drawing();
            }
            Err(e) => {
                tracing::warn!("Couldn't start the multiplayer game: {e}");
                self.return_to_client(None);
            }
        }
    }

    /// The game is over (or never started): the client shows again and hears it with the game's
    /// command (`handleMPInstanceClose`), as the page's `returnToClient` does.
    pub(super) fn return_to_client(&mut self, command: Option<String>) {
        self.game = None;
        self.playing = None;
        let Some(main) = &mut self.main else { return };
        if main.overlay.is_some() {
            tracing::info!("Multiplayer game over ({command:?})");
        }
        // Also a client hidden for a game that didn't start.
        main.set_overlay(None);
        self.apply_sound();
        let command = command.map_or(Value::Undefined, Value::String);
        let answer = self.main.as_mut().and_then(|main| main.call("handleMPInstanceClose", &[command]));
        if answer.is_none() {
            tracing::debug!("The movie has no handleMPInstanceClose");
        }
    }
}
