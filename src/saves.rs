//! What the games save, encrypted: it includes the password of "Remember my password", which the
//! client only scrambles. The key is the system's to keep: in the desktop's keyring, or on Windows
//! and Android in a file only the system can decrypt. Without a keyring the saves are plain, as
//! Flash Player's were.

#[cfg_attr(any(windows, target_os = "android"), path = "saves/key_file.rs")]
mod keyring;

use chacha20poly1305::aead::{Aead, Generate, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use seaweed_embed::{DiskStorage, Storage};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// What an encrypted file starts with; then its nonce and the rest.
const MARK: &[u8] = b"GLACIER1";
const NONCE: usize = 12;

enum Keyring {
    Key(Box<ChaCha20Poly1305>),
    /// This system has none.
    Missing,
    /// It stayed locked, or lost the key of files there are: nothing is saved.
    Closed,
}

static KEYRING: OnceLock<Keyring> = OnceLock::new();

/// Gets the key, which may ask the user to unlock the keyring, and encrypts the files from before
/// there was one. Blocks; call it before the first `Saves`.
pub fn unlock() {
    KEYRING.get_or_init(|| {
        // The folder of older versions too: they left the same passwords there.
        let files: Vec<PathBuf> = ["saves", "sharedobjects"].iter().flat_map(|f| files(&crate::paths::data().join(f))).collect();
        let sealed = |path: &PathBuf| std::fs::read(path).is_ok_and(|data| data.starts_with(MARK));
        let keyring = match keyring::key(files.iter().any(sealed)) {
            Ok(Some(key)) => Keyring::Key(Box::new(ChaCha20Poly1305::new(&key.into()))),
            Ok(None) => Keyring::Missing,
            Err(e) => {
                tracing::warn!("The keyring can't be used, so games can't save: {e}");
                Keyring::Closed
            }
        };
        if let Keyring::Key(cipher) = &keyring {
            for path in files.iter().filter(|path| !sealed(path)) {
                if let Err(e) = seal_file(cipher, path) {
                    tracing::warn!("{} stays unencrypted: {e}", path.display());
                }
            }
        }
        keyring
    });
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .flat_map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => files(&entry.path()),
            Ok(kind) if kind.is_file() && entry.path().extension().is_some_and(|e| e == "sol") => vec![entry.path()],
            _ => Vec::new(),
        })
        .collect()
}

fn seal(cipher: &ChaCha20Poly1305, data: &[u8]) -> Option<Vec<u8>> {
    let nonce = Nonce::generate();
    let sealed = cipher.encrypt(&nonce, data).ok()?;
    Some([MARK, &nonce, &sealed].concat())
}

fn unseal(cipher: &ChaCha20Poly1305, data: &[u8]) -> Option<Vec<u8>> {
    let (nonce, sealed) = data.strip_prefix(MARK)?.split_first_chunk::<NONCE>()?;
    cipher.decrypt(&Nonce::from(*nonce), sealed).ok()
}

/// Replaced in one step: a crash leaves the old file or the new one.
fn seal_file(cipher: &ChaCha20Poly1305, path: &Path) -> anyhow::Result<()> {
    let sealed = seal(cipher, &std::fs::read(path)?).ok_or_else(|| anyhow::anyhow!("encryption failed"))?;
    let new = path.with_extension("new");
    std::fs::write(&new, sealed)?;
    Ok(std::fs::rename(new, path)?)
}

/// The saves of one server, in its folder: `<folder>/<host>/<path>/<name>.sol`, as Ruffle's
/// desktop player keeps them, so saves from glacier on Ruffle read back.
pub struct Saves {
    disk: DiskStorage,
    /// The server's media host, which glacier on Ruffle saved the client's
    /// `media*.clubpenguin.com` movies under (Ruffle named a movie by the URL it came from).
    media_host: Option<String>,
}

impl Saves {
    pub fn new(folder: PathBuf, media_host: Option<String>) -> Self {
        unlock();
        Self { disk: DiskStorage::new(folder), media_host }
    }

    /// seaweed's key ("host/path/name") with the client's media hosts as the server's.
    fn key(&self, name: &str) -> String {
        media_key(name, self.media_host.as_deref())
    }
}

fn media_key(name: &str, media_host: Option<&str>) -> String {
    let (host, rest) = name.split_once('/').unwrap_or((name, ""));
    let is_media = host
        .strip_suffix(".clubpenguin.com")
        .and_then(|sub| sub.strip_prefix("media"))
        .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
    match media_host {
        Some(media) if is_media => format!("{media}/{rest}"),
        _ => name.to_owned(),
    }
}

impl Storage for Saves {
    fn get(&mut self, name: &str) -> Option<Vec<u8>> {
        let data = self.disk.get(&self.key(name))?;
        match KEYRING.get()? {
            Keyring::Key(cipher) if data.starts_with(MARK) => unseal(cipher, &data),
            _ => Some(data).filter(|data| !data.starts_with(MARK)),
        }
    }

    fn put(&mut self, name: &str, value: &[u8]) -> bool {
        let key = self.key(name);
        match KEYRING.get() {
            Some(Keyring::Key(cipher)) => seal(cipher, value).is_some_and(|sealed| self.disk.put(&key, &sealed)),
            Some(Keyring::Missing) => self.disk.put(&key, value),
            _ => false,
        }
    }

    fn remove(&mut self, name: &str) {
        let key = self.key(name);
        self.disk.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_hosts_are_the_servers() {
        assert_eq!(media_key("media1.clubpenguin.com//SaveGame", Some("127.0.0.1")), "127.0.0.1//SaveGame");
        assert_eq!(media_key("play.cpzero.net/play/x.swf/so", Some("media.cpzero.net")), "play.cpzero.net/play/x.swf/so");
        assert_eq!(media_key("media1.clubpenguin.com/a", None), "media1.clubpenguin.com/a");
    }

    #[test]
    fn only_the_key_opens_it() {
        let cipher = |byte| ChaCha20Poly1305::new(&[byte; 32].into());
        let sealed = seal(&cipher(1), b"PassCode").unwrap();
        assert!(!sealed.windows(8).any(|w| w == b"PassCode"));
        assert_eq!(unseal(&cipher(1), &sealed).unwrap(), b"PassCode");
        assert!(unseal(&cipher(2), &sealed).is_none());
        assert!(unseal(&cipher(1), &sealed[..15]).is_none());
        assert_ne!(sealed, seal(&cipher(1), b"PassCode").unwrap());
    }
}
