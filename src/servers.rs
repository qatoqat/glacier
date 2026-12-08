//! The servers in the launcher's list, kept in `servers.toml`.

use crate::server;
pub use crate::server::Server;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Serialize, Deserialize)]
struct Config {
    #[serde(default, rename = "server")]
    servers: Vec<Server>,
}

fn config_path() -> PathBuf {
    crate::paths::config().join("servers.toml")
}

fn defaults() -> Vec<Server> {
    let web = Some("https://newcp.net/play/".to_owned());
    let newcp = Server { name: "New Club Penguin".into(), web, ..Default::default() };
    // The local one runs on a computer.
    let local = (!cfg!(target_os = "android")).then(server::local_wand);
    local.into_iter().chain([server::cpzero(), newcp]).collect()
}

pub fn load() -> Vec<Server> {
    let path = config_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            // (early builds listed the local one there too)
            Ok(mut config) if cfg!(target_os = "android") => {
                config.servers.retain(|s| !s.is(&server::local_wand()));
                config.servers
            }
            Ok(config) => config.servers,
            Err(e) => {
                tracing::error!("{}: {e}", path.display());
                defaults()
            }
        },
        Err(_) => {
            let servers = defaults();
            save(&servers);
            servers
        }
    }
}

pub fn save(servers: &[Server]) {
    let path = config_path();
    let config = Config { servers: servers.to_vec() };
    let result = toml::to_string_pretty(&config)
        .map_err(anyhow::Error::from)
        .and_then(|text| {
            std::fs::create_dir_all(path.parent().expect("config path has a parent"))?;
            Ok(std::fs::write(&path, text)?)
        });
    if let Err(e) = result {
        tracing::warn!("Couldn't save {}: {e}", path.display());
    }
}

pub fn launcher_flashvars(servers: &[Server]) -> Vec<(String, String)> {
    server::launcher_flashvars(servers, "opens in a browser window", |s| crate::icons::cached(s).map(String::from))
}
