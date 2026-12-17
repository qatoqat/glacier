//! Multiplayer games the client starts (see `crate::mp`): their session, their movie over the
//! client's, and back to the client.

use super::{App, UserEvent};
use crate::player::{self, Movie};
use crate::prefetch::Prefetched;
use crate::server::{Mp, Server};
use ruffle_core::external::Value;
use std::collections::BTreeMap;
use url::Url;

/// A multiplayer game asked for, waiting for its session.
pub(super) struct Launch {
    id: u64,
    server: Server,
    mp: Mp,
    details: BTreeMap<String, Value>,
}

impl App {
    /// The client asks for a multiplayer game with the `given` details: as the server's page, asks
    /// its site for a session, then plays the game over the client. `session` stands in for the
    /// site's address (tests): another address, or `token:TEXT` for that session without asking.
    /// Without a way to play it the client hears at once that the game is over.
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
        self.game = Some(Launch { id, server, mp, details });
        let proxy = self.proxy.clone();
        if let Some(token) = address.strip_prefix("token:") {
            let _ = proxy.send_event(UserEvent::MpSession(id, Ok(token.to_owned())));
            return;
        }
        tokio::spawn(async move {
            let session = match Url::parse(&address) {
                Ok(url) => crate::mp::request_session(url, page, form, crate::mp::SESSION_TIMEOUT).await,
                Err(e) => Err(format!("{address}: {e}")),
            };
            let _ = proxy.send_event(UserEvent::MpSession(id, session));
        });
    }

    /// Launch `id` got its session (or not): its movie plays over the client's.
    pub(super) fn game_session(&mut self, id: u64, session: Result<String, String>) {
        // A launch given up, for another movie.
        if self.game.as_ref().is_none_or(|launch| launch.id != id) {
            return;
        }
        let Some(launch) = self.game.take() else { return };
        let session = match session {
            Ok(session) => session,
            Err(e) => {
                tracing::warn!("No multiplayer game session: {e}");
                return self.return_to_client(None);
            }
        };
        let page_url = launch.server.page_url().ok();
        let movie = Url::parse(&launch.mp.client).map(|url| Movie {
            url,
            flashvars: crate::mp::flashvars(&launch.mp, &launch.details, &session),
            media_root: launch.server.media_root().ok(),
            page_url: page_url.clone(),
            sockets: launch.server.sockets.clone(),
            prefetched: Prefetched { fonts: crate::prefetch::cached_fonts(), ..Default::default() },
            ui: false,
            game: true,
        });
        let (Some(main), Some(descriptors)) = (&mut self.main, &self.descriptors) else { return };
        let bridge = Box::new(crate::mp::Bridge::new(self.proxy.clone(), page_url));
        let started = movie
            .map_err(anyhow::Error::from)
            .and_then(|movie| player::start(movie, bridge, &main.window, &main.surface, descriptors, &self.proxy, Vec::new()));
        match started {
            Ok(game) => {
                tracing::info!("Multiplayer game started: {}", launch.mp.client);
                main.set_overlay(Some(game));
                self.apply_sound();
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
        let Some(main) = &mut self.main else { return };
        if main.overlay.is_some() {
            tracing::info!("Multiplayer game over ({command:?})");
            main.set_overlay(None);
        }
        self.apply_sound();
        let command = command.map_or(Value::Undefined, Value::String);
        let answer = self.main.as_ref().and_then(|main| main.player()).and_then(|mut client| client.call_if_exposed("handleMPInstanceClose", [command]));
        if answer.is_none() {
            tracing::debug!("The movie has no handleMPInstanceClose");
        }
    }
}
