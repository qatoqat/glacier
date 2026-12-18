//! Newer releases of glacier: a downloaded one asks GitHub when it starts, the launcher offers what
//! there is, and a click on that downloads, checks and installs it.

#[cfg_attr(windows, path = "update/windows.rs")]
#[cfg_attr(target_os = "android", path = "update/android.rs")]
#[cfg_attr(not(any(windows, target_os = "android")), path = "update/linux.rs")]
mod system;

use crate::app::UserEvent;
use anyhow::Context;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::PathBuf;
use winit::event_loop::EventLoopProxy;

pub use system::{clean_up, restart};

const RELEASES: &str = "https://api.github.com/repos/qatoqat/glacier/releases?per_page=30";
const DOWNLOADS: &str = "https://github.com/qatoqat/glacier/releases/download/";
/// More than any release has been by far.
const MAX_BYTES: u64 = 200 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    url: String,
    /// The file's SHA-256, in hex.
    digest: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

/// Whether this is a downloaded release (release/build.sh and the Windows workflow say so when they
/// build one); what someone builds is theirs to update.
pub fn is_release() -> bool {
    option_env!("GLACIER_RELEASE").is_some() || test_server().is_some()
}

/// Test builds: `GLACIER_UPDATES=http://127.0.0.1:PORT/` has `releases.json` and the files.
fn test_server() -> Option<String> {
    if cfg!(feature = "devtools") { std::env::var("GLACIER_UPDATES").ok() } else { None }
}

/// Looks for a newer release, announced with `UserEvent::Update`.
pub fn check(proxy: EventLoopProxy<UserEvent>) {
    let Some(file) = system::file().filter(|_| is_release()) else { return };
    tokio::spawn(async move {
        match newer(file).await {
            Ok(Some(update)) => _ = proxy.send_event(UserEvent::Update(update)),
            Ok(None) => {}
            Err(e) => tracing::info!("Couldn't look for updates: {e:#}"),
        }
    });
}

async fn get(url: &str) -> anyhow::Result<reqwest::Response> {
    // GitHub answers only programs that name themselves.
    Ok(crate::media_cache::client().get(url).header("User-Agent", "glacier").send().await?.error_for_status()?)
}

async fn newer(file: &str) -> anyhow::Result<Option<Update>> {
    let test = test_server();
    let list = test.as_ref().map_or(RELEASES.to_owned(), |server| format!("{server}releases.json"));
    let releases = serde_json::from_slice(&get(&list).await?.bytes().await?)?;
    Ok(pick(releases, file, env!("CARGO_PKG_VERSION"), test.as_deref().unwrap_or(DOWNLOADS)))
}

/// `v1.2.3`, also with `-windows` after it.
fn version(tag: &str) -> Option<[u32; 3]> {
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    let parts: Option<Vec<u32>> = tag.strip_suffix("-windows").unwrap_or(tag).split('.').map(|part| part.parse().ok()).collect();
    parts?.try_into().ok()
}

/// The newest release after `current` that has `file`, whose address starts with `from`.
fn pick(releases: Vec<Release>, file: &str, current: &str, from: &str) -> Option<Update> {
    let found = releases.into_iter().filter(|release| !release.draft && !release.prerelease).filter_map(|release| {
        let number = version(&release.tag_name)?;
        let asset = release.assets.into_iter().find(|asset| asset.name == file)?;
        let digest = asset.digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
        let update = Update { version: number.map(|n| n.to_string()).join("."), url: asset.browser_download_url, digest };
        update.url.starts_with(from).then_some((number, update))
    });
    let (number, update) = found.max_by_key(|(number, _)| *number)?;
    (number > version(current)?).then_some(update)
}

/// Downloads and installs it; how far that is comes as `UserEvent::Updating`, its end as `Updated`.
pub fn install(update: Update, proxy: EventLoopProxy<UserEvent>) {
    tokio::spawn(async move {
        let result = async {
            let file = download(&update, &proxy).await?;
            _ = proxy.send_event(UserEvent::Updating("Installing…".into()));
            let installed = tokio::task::spawn_blocking(move || system::install(&file)).await;
            installed.context("installing")?
        };
        let result = result.await.map_err(|e: anyhow::Error| format!("{e:#}"));
        _ = proxy.send_event(UserEvent::Updated(result));
    });
}

async fn download(update: &Update, proxy: &EventLoopProxy<UserEvent>) -> anyhow::Result<PathBuf> {
    let folder = crate::paths::cache().join("update");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(system::file().context("no release for this system")?);
    let mut file = std::fs::File::create(&path)?;
    let mut response = get(&update.url).await?;
    let total = response.content_length();
    let (mut hash, mut done, mut shown) = (Sha256::new(), 0, None);
    while let Some(part) = response.chunk().await? {
        done += part.len() as u64;
        anyhow::ensure!(done <= MAX_BYTES, "the download is too large");
        hash.update(&part);
        file.write_all(&part)?;
        let percent = total.map(|total| done * 100 / total.max(1));
        if percent != shown {
            shown = percent;
            _ = proxy.send_event(UserEvent::Updating(format!("Downloading {}%", percent.unwrap_or(0))));
        }
    }
    file.sync_all()?;
    let digest: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if digest != update.digest {
        _ = std::fs::remove_file(&path);
        anyhow::bail!("the download is damaged");
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, file: &str) -> Release {
        let asset = Asset { name: file.into(), browser_download_url: format!("{DOWNLOADS}{tag}/{file}"), digest: Some("sha256:AB".into()) };
        Release { tag_name: tag.into(), draft: false, prerelease: false, assets: vec![asset] }
    }

    #[test]
    fn newest_release_with_the_file() {
        let pick = |current| {
            let mut unsure = release("v0.3.0", "a.zip");
            unsure.assets[0].digest = None;
            let mut elsewhere = release("v0.4.0", "a.zip");
            elsewhere.assets[0].browser_download_url = "https://example.com/a.zip".into();
            let draft = Release { draft: true, ..release("v0.5.0", "a.zip") };
            let all = vec![release("v0.2.9-windows", "a.zip"), release("v0.2.10-windows", "a.zip"), release("v0.2.11", "b.deb"), release("test", "a.zip"), unsure, elsewhere, draft];
            super::pick(all, "a.zip", current, DOWNLOADS)
        };
        let update = pick("0.2.9").unwrap();
        assert_eq!((update.version.as_str(), update.digest.as_str()), ("0.2.10", "ab"));
        assert!(update.url.ends_with("/v0.2.10-windows/a.zip"));
        assert_eq!(pick("0.2.10"), None);
        assert_eq!(pick("1.0.0"), None);
    }

    #[test]
    fn seaweed_takes_its_own_file_from_a_shared_release() {
        let mut both = release("v0.2.0", "glacier-debian-ubuntu.deb");
        both.assets.extend(release("v0.2.0", "glacier-seaweed-debian-ubuntu.deb").assets);
        let update = super::pick(vec![both], "glacier-seaweed-debian-ubuntu.deb", "0.1.0", DOWNLOADS).unwrap();
        assert!(update.url.ends_with("/v0.2.0/glacier-seaweed-debian-ubuntu.deb"));
    }
}
