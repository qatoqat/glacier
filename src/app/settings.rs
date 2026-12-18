//! Glacier settings changed in game (F12 window) or by hotkey (F3).

use crate::settings::WindowSize;
use winit::dpi::LogicalSize;
use winit::window::Fullscreen;
use super::App;
use ruffle_core::external::Value;
use ruffle_render_wgpu::descriptors::Descriptors;

impl App {
    /// Remembers which adapter this run renders with, for the settings window.
    /// The kind of device only, not its name, so a screenshot doesn't tell what hardware it is.
    pub(super) fn note_adapter(&self, descriptors: &Descriptors) {
        let info = descriptors.adapter.get_info();
        let backend = match info.backend {
            wgpu::Backend::Vulkan => "Vulkan",
            wgpu::Backend::Gl => "OpenGL",
            other => other.to_str(),
        };
        let device = match info.device_type {
            wgpu::DeviceType::IntegratedGpu => "the integrated GPU",
            wgpu::DeviceType::DiscreteGpu => "the dedicated GPU",
            wgpu::DeviceType::VirtualGpu => "a virtual GPU",
            wgpu::DeviceType::Cpu => "the CPU (software)",
            wgpu::DeviceType::Other => "an unknown device",
        };
        let active = format!("{backend} on {device}");
        tracing::info!("Rendering with {active}");
        #[cfg(target_os = "android")]
        let version = crate::android::version();
        #[cfg(not(target_os = "android"))]
        let version = version();
        let mut settings = self.settings.lock().expect("settings lock");
        (settings.active, settings.version) = (active, version);
    }

    /// Shown by glacier's UI on the movie's stage, so nothing while a movie is still loading.
    pub(super) fn show_stats(&self, lines: &str) {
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
    fn apply_window_size(&self) {
        let chosen = self.settings.lock().expect("settings lock").new_window.take();
        let (Some(main), Some(chosen)) = (&self.main, chosen) else { return };
        match chosen.size() {
            Some((width, height)) => {
                main.window.set_fullscreen(None);
                main.window.set_maximized(false);
                if let Some(size) = main.window.request_inner_size(LogicalSize::new(width, height)) {
                    main.resize(size);
                }
            }
            None => main.window.set_fullscreen(Some(Fullscreen::Borderless(None))),
        }
    }

    /// Notes the window's size for the settings window.
    pub(super) fn note_window_size(&self) {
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

    /// The drawing quality and smooth motion settings, on the movie playing now.
    pub(super) fn apply_drawing(&mut self) {
        let settings = self.settings.lock().expect("settings lock").clone();
        let supersample = crate::lanczos::Supersample::from_setting(settings.supersample_scale, settings.supersample_filter);
        let Some(main) = &mut self.main else {
            return;
        };
        main.set_motion_fps(settings.motion_fps);
        main.set_hover_hz(settings.hover_hz);
        main.side_bar = settings.side_bar;
        main.set_supersample(supersample);
        if let Some(mut player) = main.player() {
            settings.apply_to(&mut player);
        }
    }

    /// Volume levels and mutes, silent in the background if so set. The client is silent under a
    /// multiplayer game, which plays at the master volume.
    pub(super) fn apply_sound(&self) {
        let (master, rules, effects) = self.settings.lock().expect("settings lock").sound(self.focused);
        let Some(main) = &self.main else { return };
        if let Some(mut player) = main.player() {
            player.set_volume(if main.overlay.is_some() { 0.0 } else { master });
            player.set_sound_levels(rules, effects);
        }
        if let Some(mut game) = main.game() {
            game.set_volume(master);
        }
    }

    /// When the next background draw is due (see `may_draw`).
    pub(super) fn background_due(&self) -> std::time::Instant {
        let fps = self.settings.lock().expect("settings lock").background_fps.max(1);
        self.background_frame + std::time::Duration::from_secs_f64(1.0 / f64::from(fps))
    }

    /// Whether a frame may be drawn now: always in front, at the background rate otherwise.
    pub(super) fn may_draw(&mut self) -> bool {
        let fps = self.settings.lock().expect("settings lock").background_fps;
        if self.focused || fps == 0 {
            return true;
        }
        let due = self.background_frame.elapsed().as_secs_f64() >= 1.0 / f64::from(fps);
        if due {
            self.background_frame = std::time::Instant::now();
        }
        due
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
