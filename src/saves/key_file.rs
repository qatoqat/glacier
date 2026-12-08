//! The saves' key in a file that only the system can decrypt: Windows for this user (DPAPI), Android
//! for this app (its key store).

use chacha20poly1305::Key;
use chacha20poly1305::aead::Generate;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::Path;

/// The key, made if there is none. `used`: there are files encrypted with the key, so a new one
/// would lose them.
pub fn key(used: bool) -> anyhow::Result<Option<[u8; 32]>> {
    key_in(&crate::paths::data(), used).map(Some)
}

fn key_in(folder: &Path, used: bool) -> anyhow::Result<[u8; 32]> {
    std::fs::create_dir_all(folder)?;
    let mut file = File::options().read(true).write(true).create(true).truncate(false).open(folder.join("saves.key"))?;
    // Two windows started together agree on one key. (Android has one, and may not have locks.)
    #[cfg(windows)]
    file.lock()?;
    let mut kept = Vec::new();
    file.read_to_end(&mut kept)?;
    match open(&kept) {
        Ok(key) => return Ok(key),
        Err(e) if used => return Err(e),
        Err(_) => {}
    }
    let key: [u8; 32] = Key::generate().into();
    let kept = system::protect(&key)?;
    anyhow::ensure!(open(&kept)? == key, "the system gave back another key");
    file.set_len(0)?;
    file.rewind()?;
    file.write_all(&kept)?;
    // On the disk before anything is encrypted with it.
    file.sync_all()?;
    Ok(key)
}

fn open(kept: &[u8]) -> anyhow::Result<[u8; 32]> {
    anyhow::ensure!(!kept.is_empty(), "the key is gone");
    system::unprotect(kept)?.try_into().map_err(|_| anyhow::anyhow!("not a key"))
}

#[cfg(target_os = "android")]
use crate::android as system;

#[cfg(windows)]
mod system {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

    pub fn protect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
        convert(data, |input, output| {
            // SAFETY: both blobs are valid for the call; the other arguments may be null.
            unsafe { CryptProtectData(input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, output) }
        })
    }

    pub fn unprotect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
        convert(data, |input, output| {
            // SAFETY: as above.
            unsafe { CryptUnprotectData(input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, output) }
        })
    }

    fn convert(data: &[u8], call: impl FnOnce(&CRYPT_INTEGER_BLOB, &mut CRYPT_INTEGER_BLOB) -> i32) -> anyhow::Result<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len().try_into()?, pbData: data.as_ptr().cast_mut() };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        if call(&input, &mut output) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        anyhow::ensure!(!output.pbData.is_null(), "Windows gave nothing back");
        // SAFETY: the call succeeded, so `output` is that many bytes, ours to free with LocalFree.
        unsafe {
            let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData.cast());
            Ok(bytes)
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn the_key_stays_and_is_not_readable() {
        let folder = std::env::temp_dir().join(format!("glacier-key-{}", std::process::id()));
        let key = key_in(&folder, false).unwrap();
        let kept = std::fs::read(folder.join("saves.key")).unwrap();
        assert!(!kept.windows(32).any(|part| part == key));
        assert_eq!(key_in(&folder, true).unwrap(), key);
        // A key that can't be read is replaced only if nothing needs it.
        std::fs::write(folder.join("saves.key"), b"broken").unwrap();
        assert!(key_in(&folder, true).is_err());
        let new = key_in(&folder, false).unwrap();
        assert_ne!(new, key);
        assert_eq!(key_in(&folder, true).unwrap(), new);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
