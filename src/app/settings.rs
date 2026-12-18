//! Glacier settings changed in game (F12 window) or by hotkey (F3).

use crate::settings::WindowSize;
use winit::dpi::LogicalSize;
use winit::window::Fullscreen;
use super::App;
use crate::engine::Value;

impl App {
    /// Remembers how this run renders, for the settings window.
    pub(super) fn note_adapter(&self) {
        let mode = self.settings.lock().expect("settings lock").renderer.mode();
        let active = match mode {
            seaweed_embed::RenderMode::Cpu => "seaweed, on the CPU",
            seaweed_embed::RenderMode::Gpu => "seaweed, on the GPU (OpenGL ES)",
            seaweed_embed::RenderMode::Vulkan => "seaweed, on the GPU (Vulkan)",
            seaweed_embed::RenderMode::Auto => "seaweed, CPU or GPU as frames need",
        }
        .to_owned();
        tracing::info!("Rendering with {active}");
        #[cfg(target_os = "android")]
        let version = crate::android::version();
        #[cfg(not(target_os = "android"))]
        let version = version();
        let mut settings = self.settings.lock().expect("settings lock");
        (settings.active, settings.version) = (active, version);
    }

    /// Shown by glacier's UI on the movie's stage, so nothing while a movie is still loading.
    pub(super) fn show_stats(&mut self, lines: &str) {
        if self.ui_ready {
            self.game_call("glacier_stats", vec![Value::String(lines.to_owned())]);
        }
    }

    pub(super) fn toggle_stats(&mut self) {
        let mut settings = self.settings.lock().expect("settings lock");
        let next = settings.next_stats();
        settings.set("stats_level", &next);
        drop(settings);
        self.apply_settings();
    }

    /// Brings the running app in line with the settings; the renderer applies on restart,
    /// skipped modules on the next server load.
    pub(super) fn apply_settings(&mut self) {
        let (stats, more, active) = {
            let settings = self.settings.lock().expect("settings lock");
            (settings.stats, settings.stats_more, settings.active.clone())
        };
        #[cfg(target_os = "android")]
        {
            let settings = self.settings.lock().expect("settings lock");
            crate::android::arrange(&settings.orientation, settings.keyboard_always);
        }
        self.stats.more = more.then_some(active);
        if self.stats.set_enabled(stats) && !stats {
            self.show_stats("");
        }
        self.apply_sound();
        self.apply_drawing();
        self.apply_window_size();
    }

    /// Gives the window the size chosen in the settings window, if one was.
    fn apply_window_size(&mut self) {
        let chosen = self.settings.lock().expect("settings lock").new_window.take();
        let (Some(main), Some(chosen)) = (&mut self.main, chosen) else { return };
        self.size_after = None;
        match chosen.size() {
            Some((width, height)) => {
                let size = LogicalSize::new(width, height);
                // Asked to leave fullscreen when it isn't, the desktop still answers with the
                // size from before it last was, undoing the one chosen here.
                if main.window.fullscreen().is_some() || main.window.is_maximized() {
                    self.size_after = Some(size);
                    main.window.set_fullscreen(None);
                    main.window.set_maximized(false);
                } else if let Some(size) = main.window.request_inner_size(size) {
                    main.resize(size);
                }
            }
            None => main.window.set_fullscreen(Some(Fullscreen::Borderless(None))),
        }
    }

    /// Gives the window the size waiting for it to leave fullscreen, once it has.
    pub(super) fn apply_size_after(&mut self) {
        let Some(main) = &mut self.main else { return };
        if main.window.fullscreen().is_some() || main.window.is_maximized() {
            return;
        }
        if let Some(size) = self.size_after.take()
            && let Some(size) = main.window.request_inner_size(size)
        {
            main.resize(size);
        }
    }

    /// Notes the window's size for the settings window.
    pub(super) fn note_window_size(&mut self) {
        let Some(main) = &self.main else { return };
        let size = main.window.inner_size().to_logical::<f64>(main.window.scale_factor());
        let now = match main.window.fullscreen() {
            Some(_) => Some(WindowSize::Fullscreen),
            None => WindowSize::of(size.width, size.height),
        };
        let before = std::mem::replace(&mut self.settings.lock().expect("settings lock").window, now);
        // The settings window, if it is up, shows the size chosen there already, but not F11's.
        if before != now && self.ui_ready {
            self.game_call("glacier_refresh", Vec::new());
        }
    }

    /// The drawing quality and smooth motion settings, on the movies playing now.
    pub(super) fn apply_drawing(&mut self) {
        let settings = self.settings.lock().expect("settings lock").clone();
        let Some(main) = &mut self.main else {
            return;
        };
        main.set_hover_hz(settings.hover_hz);
        main.side_bar = settings.side_bar;
        // A multiplayer game gets the quality and the colour around it; cropping and smooth
        // motion are made for the client's movie.
        if let Some(game) = main.game() {
            game.set_quality(settings.stage_quality());
            game.set_letterbox(Some(crate::player::letterbox(settings.side_color())));
            if game.flash_redraws() != crate::settings::redraws() {
                game.set_flash_redraws(crate::settings::redraws());
            }
        }
        if let Some(session) = main.client() {
            settings.apply_to(session);
            let fps = match settings.motion_fps {
                // winit does not know a phone's rate.
                #[cfg(target_os = "android")]
                crate::settings::VSYNC => crate::android::refresh_rate() as f32 / 1000.0,
                crate::settings::VSYNC => 0.0,
                fps => f32::from(fps),
            };
            session.set_smooth_motion(settings.motion(), fps);
            if session.flash_redraws() != crate::settings::redraws() {
                session.set_flash_redraws(crate::settings::redraws());
            }
        }
    }

    /// Volume levels and mutes, silent in the background if so set. The client is silent under a
    /// multiplayer game, which plays at the master volume.
    pub(super) fn apply_sound(&mut self) {
        let (master, rules, effects) = self.settings.lock().expect("settings lock").sound(self.focused);
        let Some(main) = self.main.as_mut() else { return };
        let under_game = main.overlay.is_some();
        if let Some(session) = main.client() {
            session.set_volume(if under_game { 0.0 } else { master });
            session.player.set_sound_levels(rules, effects);
        }
        if let Some(session) = main.game() {
            session.set_volume(master);
        }
    }

    /// The time between frames drawn in the background (none: as in front).
    pub(super) fn background_period(&self) -> std::time::Duration {
        match self.settings.lock().expect("settings lock").background_fps {
            0 => std::time::Duration::ZERO,
            fps => std::time::Duration::from_secs_f64(1.0 / f64::from(fps)),
        }
    }

}

/// For the menu: the version's number, and when it was built: a release's build sets GLACIER_BUILT
/// (seconds since 1970, UTC), any other build is as old as the program's own file.
#[cfg(not(target_os = "android"))]
fn version() -> String {
    let number = env!("CARGO_PKG_VERSION");
    let built = match option_env!("GLACIER_BUILT").and_then(|seconds| seconds.trim().parse::<i64>().ok()) {
        Some(seconds) => chrono::DateTime::from_timestamp(seconds, 0).map(|time| time.with_timezone(&chrono::Local)),
        None => std::env::current_exe()
            .and_then(|exe| exe.metadata()?.modified())
            .ok()
            .filter(|_| !crate::update::is_release())
            .map(chrono::DateTime::<chrono::Local>::from),
    };
    match built {
        Some(time) => format!("{number} ({})", time.format("%y%m%d%H%M%S")),
        None => number.to_owned(),
    }
}

