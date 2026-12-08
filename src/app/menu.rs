//! The F2 menu (back to the server list, or another glacier window) and the window icon.

use super::App;
use crate::icons;
use crate::servers::Server;

impl App {
    /// glacier's icon on the launcher, the server's own once its client is up.
    pub(super) fn set_icon(&self, server: Option<&Server>) {
        if let Some(main) = &self.main {
            main.window.set_window_icon(icons::window_icon(server));
        }
    }

    /// A choice from the F2 menu in glacier's UI.
    pub(super) fn menu(&mut self, choice: &str) {
        match choice {
            "launcher" => self.launcher(None),
            "window" => {
                let spawned = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn());
                if let Err(e) = spawned {
                    tracing::error!("Couldn't open another window: {e}");
                }
            }
            _ => tracing::warn!("Unknown menu choice {choice}"),
        }
    }
}
