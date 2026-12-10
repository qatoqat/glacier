//! glacier's own folders: `glacier` in the platform's config, data and cache folders, or all
//! three under `GLACIER_HOME` (test runs that must leave the user's files alone without changing
//! the environment the browsers glacier opens inherit).

use std::path::PathBuf;

pub fn config() -> PathBuf {
    folder("config", dirs::config_dir())
}

pub fn data() -> PathBuf {
    folder("data", dirs::data_dir())
}

pub fn cache() -> PathBuf {
    folder("cache", dirs::cache_dir().or_else(|| Some(std::env::temp_dir())))
}

/// Whether `GLACIER_HOME` moved glacier's folders.
#[cfg_attr(target_os = "android", expect(dead_code, reason = "a phone app has its own folder"))]
pub fn isolated() -> bool {
    std::env::var_os("GLACIER_HOME").is_some()
}

#[cfg(target_os = "android")]
static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The app's own folder, which holds all three.
#[cfg(target_os = "android")]
pub fn set_home(folder: PathBuf) {
    let _ = HOME.set(folder);
}

fn folder(kind: &str, platform: Option<PathBuf>) -> PathBuf {
    #[cfg(target_os = "android")]
    if let Some(home) = HOME.get() {
        return home.join(kind);
    }
    match std::env::var_os("GLACIER_HOME") {
        Some(home) => PathBuf::from(home).join(kind),
        None => platform.unwrap_or_else(|| PathBuf::from(".")).join("glacier"),
    }
}
