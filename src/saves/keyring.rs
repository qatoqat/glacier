//! The saves' key in the desktop's keyring, reached with libsecret's `secret-tool`.

use chacha20poly1305::Key;
use chacha20poly1305::aead::Generate;
use std::io::Write;
use std::process::{Command, Stdio};

const ENTRY: [&str; 4] = ["application", "glacier", "use", "saves"];

/// The key, made if there is none; nothing without a keyring. `used`: there are files encrypted
/// with the key, so a new one would lose them.
pub fn key(used: bool) -> anyhow::Result<Option<[u8; 32]>> {
    let found = match Command::new("secret-tool").arg("lookup").args(ENTRY).stdin(Stdio::null()).output() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !used => return Ok(None),
        found => found?,
    };
    let error = String::from_utf8_lossy(&found.stderr);
    if error.contains("org.freedesktop.secrets") && !used {
        return Ok(None);
    }
    anyhow::ensure!(error.trim().is_empty(), "{}", error.trim());
    if let Some(key) = from_hex(String::from_utf8_lossy(&found.stdout).trim()) {
        return Ok(Some(key));
    }
    anyhow::ensure!(!used, "it doesn't have the key");
    let key = Key::generate();
    let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut store = Command::new("secret-tool").args(["store", "--label=Glacier saved games"]).args(ENTRY).stdin(Stdio::piped()).spawn()?;
    // Not an argument, which other programs could see.
    store.stdin.take().expect("piped stdin").write_all(hex.as_bytes())?;
    anyhow::ensure!(store.wait()?.success(), "it didn't take a key");
    Ok(Some(key.into()))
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
