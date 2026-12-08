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

/// A browser's command, with the desktop's activation token if there is one: what lets a browser
/// that is already running show the page in front of glacier's window.
fn command(program: impl AsRef<std::ffi::OsStr>, token: Option<String>) -> std::process::Command {
    let mut command = crate::command(program);
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", &token).env("DESKTOP_STARTUP_ID", token);
    }
    command
}

/// Opens `url` in an app-mode browser window if one is installed, else in the default browser.
/// Returns the name of whatever opened it. `token`: see [`command`].
pub fn open_app(url: &str, token: Option<String>) -> anyhow::Result<String> {
    if let Some((name, path)) = APP_BROWSERS.iter().find_map(|name| Some((*name, find(name)?))) {
        command(path, token).arg(format!("--app={url}")).spawn()?;
        return Ok(name.to_owned());
    }
    open(url, token)?;
    Ok("your browser".to_owned())
}

/// Opens `url` in the default browser.
pub fn open(url: &str, token: Option<String>) -> std::io::Result<()> {
    #[cfg(target_os = "android")]
    if cfg!(target_os = "android") {
        crate::android::open_link(url);
        return Ok(());
    }
    #[cfg(windows)]
    if cfg!(windows) {
        // Not a shell, which would read characters of the address as commands.
        return command("rundll32", token).arg("url.dll,FileProtocolHandler").arg(url).spawn().map(drop);
    }
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    command(opener, token).arg(url).spawn().map(drop)
}
