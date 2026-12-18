//! A desktop entry and icon under `~/.local/share`: glacier shows up in the app menu, and Wayland
//! desktops (which take a window's icon from the entry matching its app ID, `crate::APP`) show
//! glacier's icon on its windows. Rewritten only when missing or out of date.

use std::path::Path;

pub fn install() {
    if crate::paths::isolated() {
        return;
    }
    let Some(data) = dirs::data_dir() else { return };
    let Ok(exe) = std::env::current_exe() else { return };
    // A package brings its own.
    if exe.starts_with("/usr") {
        return;
    }
    let app = crate::APP;
    let icon = data.join(format!("icons/hicolor/64x64/apps/{app}.png"));
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Glacier Seaweed\nComment=Club Penguin private-server client\n\
         Exec=\"{}\"\nIcon={app}\nTerminal=false\nCategories=Game;\nStartupWMClass={app}\n",
        exe.display()
    );
    for (path, bytes) in [(icon.as_path(), crate::icons::DEFAULT), (&data.join(format!("applications/{app}.desktop")), entry.as_bytes())] {
        if let Err(e) = write_if_changed(path, bytes) {
            tracing::warn!("Couldn't write {}: {e}", path.display());
        }
    }
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)
}
