use std::path::PathBuf;

/// Chromium-family browsers, which can open a page as a bare app window with `--app=`.
const APP_BROWSERS: &[&str] = &[
    "chromium",
    "google-chrome-stable",
    "google-chrome",
    "brave",
    "brave-browser",
    "vivaldi-stable",
    "vivaldi",
    "microsoft-edge-stable",
];

fn find(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// Opens `url` in an app-mode browser window if one is installed, else in the default browser.
/// Returns the name of whatever opened it.
pub fn open_app(url: &str) -> anyhow::Result<String> {
    if let Some((name, path)) = APP_BROWSERS.iter().find_map(|name| Some((*name, find(name)?))) {
        crate::command(path).arg(format!("--app={url}")).spawn()?;
        return Ok(name.to_owned());
    }
    open(url)?;
    Ok("your browser".to_owned())
}

/// Opens `url` in the default browser.
pub fn open(url: &str) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    crate::command(opener).arg(url).spawn().map(drop)
}
