//! The server's own loading screen for the launcher. The client SWF carries Club Penguin's
//! `LoadingScreenView` (spinner and progress bar); glacier keeps a copy of each client with
//! its document class unlinked, so the launcher can load it as a plain asset library without
//! starting the game, and show that loader from the first frame of the next connect.

use ruffle_core::swf;
use std::path::PathBuf;
use url::Url;

fn path(client: &Url) -> PathBuf {
    let name: String = client.as_str().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    crate::paths::cache().join("loaders").join(format!("{name}.swf"))
}

/// The cached asset library for `client`, if one was stored by an earlier connect.
pub fn cached(client: &Url) -> Option<Url> {
    let path = path(client);
    path.is_file().then(|| Url::from_file_path(&path).ok()).flatten()
}

/// Caches `bytes` (the downloaded client) as an asset library, returning it when it is new.
pub fn store(client: &Url, bytes: &[u8]) -> Option<Url> {
    let path = path(client);
    // The client the stored library was made from, so an unchanged client skips the rewrite.
    let sidecar = path.with_extension("hash");
    let hash = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        bytes.hash(&mut hasher);
        hasher.finish().to_string()
    };
    if path.is_file() && std::fs::read_to_string(&sidecar).is_ok_and(|old| old == hash) {
        return None;
    }
    let library = unlink_document_class(bytes)?;
    if std::fs::read(&path).is_ok_and(|old| old == library) {
        let _ = std::fs::write(&sidecar, &hash);
        return None;
    }
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(&path, library).map_err(|e| tracing::warn!("{}: {e}", path.display())).ok()?;
    let _ = std::fs::write(&sidecar, &hash);
    Url::from_file_path(&path).ok()
}

const SYMBOL_CLASS: u16 = 76;

/// `bytes` as an uncompressed SWF whose root timeline is a plain MovieClip.
fn unlink_document_class(bytes: &[u8]) -> Option<Vec<u8>> {
    let swf = swf::decompress_swf(bytes).ok()?;
    let data = &swf.data;
    let (mut at, mut tags) = (0, Vec::with_capacity(data.len()));
    while at < data.len() {
        let header = u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?);
        let (code, mut len, mut body_at) = (header >> 6, (header & 0x3f) as usize, at + 2);
        if len == 0x3f {
            len = u32::from_le_bytes(data.get(body_at..body_at + 4)?.try_into().ok()?) as usize;
            body_at += 4;
        }
        let body = data.get(body_at..body_at + len)?;
        if code == SYMBOL_CLASS {
            write_tag(&mut tags, code, &without_root(body)?);
        } else {
            tags.extend_from_slice(&data[at..body_at + len]);
        }
        at = body_at + len;
    }
    let mut header = swf.header.swf_header().clone();
    header.compression = swf::Compression::None;
    let mut out = Vec::with_capacity(tags.len() + 32);
    swf::write::write_swf_raw_tags(&header, &tags, &mut out).ok()?;
    Some(out)
}

/// A SymbolClass body without its character-0 (document class) entry.
fn without_root(body: &[u8]) -> Option<Vec<u8>> {
    let count = u16::from_le_bytes(body.get(..2)?.try_into().ok()?);
    let (mut kept, mut entries, mut at) = (0u16, Vec::new(), 2);
    for _ in 0..count {
        let id = u16::from_le_bytes(body.get(at..at + 2)?.try_into().ok()?);
        let end = at + 2 + body.get(at + 2..)?.iter().position(|&b| b == 0)? + 1;
        if id != 0 {
            entries.extend_from_slice(&body[at..end]);
            kept += 1;
        }
        at = end;
    }
    let mut out = kept.to_le_bytes().to_vec();
    out.extend_from_slice(&entries);
    Some(out)
}

fn write_tag(out: &mut Vec<u8>, code: u16, body: &[u8]) {
    out.extend_from_slice(&((code << 6) | 0x3f).to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
}
