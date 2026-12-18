//! Android's installer asks, installs the update and offers to open it. It takes only one signed
//! with the same key.

use std::path::Path;

pub fn file() -> Option<&'static str> {
    Some("glacier-seaweed-android.apk")
}

pub fn install(_: &Path) -> anyhow::Result<()> {
    crate::android::install_update();
    Ok(())
}

/// The installer closes this version.
pub fn restart() -> bool {
    false
}

pub fn clean_up() {
    _ = std::fs::remove_dir_all(crate::paths::cache().join("update"));
}
