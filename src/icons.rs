//! Server favicons for the launcher's rows, fetched in the background from each server's site
//! and cached as 64px PNGs in `~/.cache/glacier/icons`.

use crate::app::UserEvent;
use crate::server::{icon_href, icon_site as site};
use crate::servers::Server;
use std::path::PathBuf;
use url::Url;
use winit::event_loop::EventLoopProxy;

const SIZE: u32 = 64;
/// For servers whose site gives no icon (or not yet): glacier's own.
pub const DEFAULT: &[u8] = include_bytes!("../assets/default-server-icon.png");

/// The cached icon of a server's site, else the default one.
pub fn cached(server: &Server) -> Option<Url> {
    let own = site(server).and_then(|site| path(&site)).filter(|p| p.exists());
    let path = match own {
        Some(path) => path,
        None => {
            let path = dir().join("default.png");
            if !path.exists() {
                std::fs::create_dir_all(dir()).and_then(|()| std::fs::write(&path, DEFAULT)).ok()?;
            }
            path
        }
    };
    Url::from_file_path(path).ok()
}

/// The window icon for a server (its own once cached), or glacier's default one. Shown by
/// X11 and Windows; Wayland takes window icons from the desktop entry instead.
pub fn window_icon(server: Option<&Server>) -> Option<winit::window::Icon> {
    let own = server.and_then(|s| site(s)).and_then(|site| path(&site)).and_then(|p| std::fs::read(p).ok());
    let image = image::load_from_memory(own.as_deref().unwrap_or(DEFAULT)).ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    winit::window::Icon::from_rgba(image.into_raw(), width, height).ok()
}

/// Fetches the icons not cached yet; each one that arrives is announced with `UserEvent::Icon`.
pub fn fetch_missing(servers: &[Server], proxy: EventLoopProxy<UserEvent>) {
    for (index, server) in servers.iter().enumerate() {
        let Some(site) = site(server) else { continue };
        let Some(path) = path(&site) else { continue };
        if path.exists() {
            continue;
        }
        let proxy = proxy.clone();
        tokio::spawn(async move {
            match fetch(&site).await {
                Ok(png) => {
                    let saved = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, png));
                    match saved.ok().and_then(|()| Url::from_file_path(&path).ok()) {
                        Some(url) => _ = proxy.send_event(UserEvent::Icon(index, url)),
                        None => tracing::warn!("Couldn't save {}", path.display()),
                    }
                }
                Err(e) => tracing::debug!("No icon for {site}: {e}"),
            }
        });
    }
}

fn path(site: &Url) -> Option<PathBuf> {
    Some(dir().join(format!("{}_{}.png", site.host_str()?, site.port_or_known_default()?)))
}

fn dir() -> PathBuf {
    crate::paths::cache().join("icons")
}

async fn fetch(site: &Url) -> anyhow::Result<Vec<u8>> {
    let page = get(site.as_str()).await.ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    let declared = page.as_deref().and_then(icon_href).and_then(|href| site.join(&href).ok());
    let mut last = anyhow::anyhow!("no icon");
    for url in declared.into_iter().chain(site.join("/favicon.ico").ok()) {
        match get(url.as_str()).await.and_then(|bytes| to_png(&bytes)) {
            Ok(png) => return Ok(png),
            Err(e) => last = e,
        }
    }
    Err(last)
}

async fn get(url: &str) -> anyhow::Result<Vec<u8>> {
    Ok(crate::media_cache::client().get(url).send().await?.error_for_status()?.bytes().await?.to_vec())
}

/// Any image format the `image` crate knows (ICO included), as a 64px PNG.
fn to_png(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let image = image::load_from_memory(bytes)?.resize(SIZE, SIZE, image::imageops::FilterType::Lanczos3);
    let mut png = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}
