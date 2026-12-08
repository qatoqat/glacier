//! What the games save, encrypted: it includes the password of "Remember my password", which the
//! client only scrambles. The key is in the desktop's keyring, reached with libsecret's
//! `secret-tool`. Without a keyring the files are plain, as Flash Player's were.

use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ruffle_core::backend::storage::StorageBackend;
use ruffle_frontend_utils::backends::storage::DiskStorageBackend;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// What an encrypted file starts with; then its nonce and the rest.
const MARK: &[u8] = b"GLACIER1";
const NONCE: usize = 12;
const ENTRY: [&str; 4] = ["application", "glacier", "use", "saves"];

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
        let keyring = open(files.iter().any(sealed)).unwrap_or_else(|e| {
            tracing::warn!("The keyring can't be used, so games can't save: {e}");
            Keyring::Closed
        });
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

/// `used`: there are files encrypted with the key, so a new one would lose them.
fn open(used: bool) -> anyhow::Result<Keyring> {
    let found = match Command::new("secret-tool").arg("lookup").args(ENTRY).stdin(Stdio::null()).output() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !used => return Ok(Keyring::Missing),
        found => found?,
    };
    let error = String::from_utf8_lossy(&found.stderr);
    if error.contains("org.freedesktop.secrets") && !used {
        return Ok(Keyring::Missing);
    }
    anyhow::ensure!(error.trim().is_empty(), "{}", error.trim());
    if let Some(key) = from_hex(String::from_utf8_lossy(&found.stdout).trim()) {
        return Ok(Keyring::Key(Box::new(ChaCha20Poly1305::new(Key::from_slice(&key)))));
    }
    anyhow::ensure!(!used, "it doesn't have the key");
    let key = ChaCha20Poly1305::generate_key(&mut OsRng);
    let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut store = Command::new("secret-tool").args(["store", "--label=Glacier saved games"]).args(ENTRY).stdin(Stdio::piped()).spawn()?;
    // Not an argument, which other programs could see.
    store.stdin.take().expect("piped stdin").write_all(hex.as_bytes())?;
    anyhow::ensure!(store.wait()?.success(), "it didn't take a key");
    Ok(Keyring::Key(Box::new(ChaCha20Poly1305::new(&key))))
}

fn from_hex(hex: &str) -> Option<[u8; 32]> {
    let mut key = [0; 32];
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(key)
}

fn seal(cipher: &ChaCha20Poly1305, data: &[u8]) -> Option<Vec<u8>> {
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let sealed = cipher.encrypt(&nonce, data).ok()?;
    Some([MARK, &nonce, &sealed].concat())
}

fn unseal(cipher: &ChaCha20Poly1305, data: &[u8]) -> Option<Vec<u8>> {
    let (nonce, sealed) = data.strip_prefix(MARK)?.split_at_checked(NONCE)?;
    cipher.decrypt(Nonce::from_slice(nonce), sealed).ok()
}

/// Replaced in one step: a crash leaves the old file or the new one.
fn seal_file(cipher: &ChaCha20Poly1305, path: &Path) -> anyhow::Result<()> {
    let sealed = seal(cipher, &std::fs::read(path)?).ok_or_else(|| anyhow::anyhow!("encryption failed"))?;
    let new = path.with_extension("new");
    std::fs::write(&new, sealed)?;
    Ok(std::fs::rename(new, path)?)
}

/// The saves of one server, in its folder.
pub struct Saves(DiskStorageBackend);

impl Saves {
    pub fn new(folder: PathBuf) -> Self {
        unlock();
        Self(DiskStorageBackend::new(folder))
    }
}

impl StorageBackend for Saves {
    fn get(&self, name: &str) -> Option<Vec<u8>> {
        let data = self.0.get(name)?;
        match KEYRING.get()? {
            Keyring::Key(cipher) if data.starts_with(MARK) => unseal(cipher, &data),
            _ => Some(data).filter(|data| !data.starts_with(MARK)),
        }
    }

    fn put(&mut self, name: &str, value: &[u8]) -> bool {
        match KEYRING.get() {
            Some(Keyring::Key(cipher)) => seal(cipher, value).is_some_and(|sealed| self.0.put(name, &sealed)),
            Some(Keyring::Missing) => self.0.put(name, value),
            _ => false,
        }
    }

    fn remove_key(&mut self, name: &str) {
        self.0.remove_key(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_key_opens_it() {
        let cipher = |byte| ChaCha20Poly1305::new(Key::from_slice(&[byte; 32]));
        let sealed = seal(&cipher(1), b"PassCode").unwrap();
        assert!(!sealed.windows(8).any(|w| w == b"PassCode"));
        assert_eq!(unseal(&cipher(1), &sealed).unwrap(), b"PassCode");
        assert!(unseal(&cipher(2), &sealed).is_none());
        assert!(unseal(&cipher(1), &sealed[..15]).is_none());
        assert_ne!(sealed, seal(&cipher(1), b"PassCode").unwrap());
    }
}
