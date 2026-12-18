//! Server media (SWFs, sounds, images) kept on disk between runs, so rooms and outfits seen
//! before load without downloading them again. A copy is used as is within the server's
//! `max-age`; after that it is revalidated (`If-None-Match` / `If-Modified-Since`, or fetched
//! again without a validator), a 304 keeping it and a 200 replacing it, and with the server
//! unreachable a stale copy still beats failing. zlib SWFs are stored inflated, done off the main thread once, so loading
//! them skips that too, and are memory-mapped rather than read: a movie uses the mapped file in
//! place, pages the system can drop and read again instead of a copy on the heap. Stored files
//! are only replaced by renaming over them or deleted, never rewritten, so a mapping stays
//! valid. Capped at `LIMIT`, dropping the least recently checked first.

use crate::paths;
use crate::prefetch::Body;
use ruffle_core::tag_utils::SwfBytes;
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

const LIMIT: u64 = 1 << 30;
const MEDIA: &[&str] = &["swf", "mp3", "png", "jpg", "jpeg", "gif"];

#[derive(Serialize, Deserialize)]
struct Meta {
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    max_age: u64,
    /// When the server last confirmed this copy (unix seconds).
    checked: u64,
    len: usize,
    hash: u64,
}

/// Static media from a web server: worth keeping, and safe to revalidate.
pub fn cacheable(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.path().rsplit('.').next().is_some_and(|ext| MEDIA.contains(&ext.to_ascii_lowercase().as_str()))
}

/// The body for `url` (from disk when the server agrees it is current) and the final URL.
pub async fn get(url: &Url) -> anyhow::Result<(Body, String)> {
    let key = key(url);
    let cached = blocking(move || read(key)).await;
    if let Some((meta, body)) = &cached
        && now().saturating_sub(meta.checked) < meta.max_age
    {
        return Ok((body.clone().into_body(), meta.url.clone()));
    }
    let mut request = client().get(url.as_str());
    if let Some((meta, _)) = &cached {
        if let Some(etag) = &meta.etag {
            request = request.header("If-None-Match", etag);
        }
        if let Some(modified) = &meta.last_modified {
            request = request.header("If-Modified-Since", modified);
        }
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(e) => return stale(cached, e.into()),
    };
    if response.status() == reqwest::StatusCode::NOT_MODIFIED
        && let Some((mut meta, body)) = cached
    {
        meta.checked = now();
        meta.max_age = max_age(response.headers()).unwrap_or(meta.max_age);
        blocking(move || write_meta(key, &meta)).await;
        tracing::debug!("cache: {url} not modified");
        return Ok((body.into_body(), url.to_string()));
    }
    if !response.status().is_success() {
        return stale(cached, anyhow::anyhow!("{} for {url}", response.status()));
    }
    let final_url = response.url().to_string();
    let headers = response.headers().clone();
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let (etag, last_modified) = (header("etag"), header("last-modified"));
    let no_store = header("cache-control").is_some_and(|c| c.contains("no-store"));
    let max_age = max_age(&headers).unwrap_or(0);
    // Worth keeping if it may be reused for a while, or confirmed later with a validator.
    if no_store || (max_age == 0 && etag.is_none() && last_modified.is_none()) {
        return match response.bytes().await {
            Ok(bytes) => Ok((Body::Owned(Vec::from(bytes)), final_url)),
            Err(e) => stale(cached, e.into()),
        };
    }
    // Streamed into a file of this download's own, so the body is never whole on the heap;
    // in memory only if that file can't be written.
    let raw = temp(&path(key, "bin"));
    let mut file = std::fs::create_dir_all(dir()).and_then(|()| std::fs::File::create(&raw)).ok();
    let mut memory = Vec::new();
    let mut response = response;
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => match &mut file {
                Some(f) => {
                    if f.write_all(&chunk).is_err() {
                        file = None;
                        memory = std::fs::read(&raw).unwrap_or_default();
                        memory.extend_from_slice(&chunk);
                    }
                }
                None => memory.extend_from_slice(&chunk),
            },
            Ok(None) => break,
            Err(e) => {
                let _ = std::fs::remove_file(&raw);
                return stale(cached, e.into());
            }
        }
    }
    let Some(file) = file else {
        let _ = std::fs::remove_file(&raw);
        tracing::warn!("cache: couldn't store {final_url}");
        return Ok((Body::Owned(inflate_swf(memory)), final_url));
    };
    drop(file);
    let url_text = final_url.clone();
    let body = blocking(move || {
        let written = match inflate_file(&raw) {
            Some(inflated) => {
                let _ = std::fs::remove_file(&raw);
                inflated
            }
            None => raw,
        };
        let bin = path(key, "bin");
        let (len, hash) = match map(&written) {
            Some(mapped) => (mapped.len(), hash(&mapped)),
            None => std::fs::read(&written).map_or((0, hash(&[])), |b| (b.len(), hash(&b))),
        };
        let meta = Meta { url: url_text, etag, last_modified, max_age, checked: now(), len, hash };
        let old = std::fs::metadata(&bin).map_or(0, |m| m.len());
        if let Err(e) = std::fs::rename(&written, &bin) {
            tracing::warn!("cache: couldn't store {}: {e}", meta.url);
            let body = std::fs::read(&written).unwrap_or_default();
            let _ = std::fs::remove_file(&written);
            return Body::Owned(body);
        }
        write_meta(key, &meta);
        stored(old, len as u64);
        match map(&bin) {
            Some(mapped) if mapped.len() == len => Cached::Mapped(mapped).into_body(),
            _ => Body::Owned(std::fs::read(&bin).unwrap_or_default()),
        }
    })
    .await;
    tracing::debug!("cache: stored {url}");
    Ok((body, final_url))
}

fn stale(cached: Option<(Meta, Cached)>, error: anyhow::Error) -> anyhow::Result<(Body, String)> {
    match cached {
        Some((meta, body)) => {
            tracing::info!("cache: serving a stale {} ({error})", meta.url);
            Ok((body.into_body(), meta.url))
        }
        None => Err(error),
    }
}

/// A zlib-compressed SWF (CWS) rewritten as the same SWF uncompressed (FWS).
fn inflate_swf(body: Vec<u8>) -> Vec<u8> {
    if body.get(..3) != Some(b"CWS") || body.len() < 8 {
        return body;
    }
    let total = u32::from_le_bytes([body[4], body[5], body[6], body[7]]) as usize;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"FWS");
    out.extend_from_slice(&body[3..8]);
    match flate2::read::ZlibDecoder::new(&body[8..]).read_to_end(&mut out) {
        Ok(_) if out.len() == total => out,
        _ => body,
    }
}

/// The zlib SWF (CWS) in `raw` inflated to a new file (FWS), as `inflate_swf` does in memory.
fn inflate_file(raw: &std::path::Path) -> Option<PathBuf> {
    let body = map(raw)?;
    if body.get(..3) != Some(b"CWS") || body.len() < 8 {
        return None;
    }
    let total = u32::from_le_bytes([body[4], body[5], body[6], body[7]]) as u64;
    let out = temp(raw);
    let mut file = std::io::BufWriter::new(std::fs::File::create(&out).ok()?);
    let copied = file
        .write_all(b"FWS")
        .and_then(|()| file.write_all(&body[3..8]))
        .and_then(|()| std::io::copy(&mut flate2::read::ZlibDecoder::new(&body[8..]), &mut file))
        .and_then(|n| file.flush().map(|()| n));
    drop(file);
    if copied.is_ok_and(|n| n + 8 == total) {
        return Some(out);
    }
    let _ = std::fs::remove_file(&out);
    None
}

/// A stored body: an uncompressed SWF mapped, anything else read.
#[derive(Clone)]
enum Cached {
    Mapped(Arc<memmap2::Mmap>),
    Read(Vec<u8>),
}

impl Cached {
    fn bytes(&self) -> &[u8] {
        match self {
            Cached::Mapped(map) => map,
            Cached::Read(bytes) => bytes,
        }
    }

    fn into_body(self) -> Body {
        match self {
            Cached::Mapped(map) => Body::Shared(SwfBytes::new(map)),
            Cached::Read(bytes) => Body::Owned(bytes),
        }
    }
}

fn read(key: u64) -> Option<(Meta, Cached)> {
    let meta: Meta = serde_json::from_slice(&std::fs::read(path(key, "json")).ok()?).ok()?;
    let file = path(key, "bin");
    let body = match map(&file) {
        Some(map) if map.starts_with(b"FWS") => Cached::Mapped(map),
        _ => Cached::Read(std::fs::read(&file).ok()?),
    };
    // A truncated or damaged copy counts as none.
    let bytes = body.bytes();
    let valid = bytes.len() == meta.len && hash(bytes) == meta.hash;
    if valid && let Cached::Mapped(map) = &body {
        mapped::keep(map);
    }
    valid.then_some((meta, body))
}

/// Mapped files' pages, all read once by the hash check and again by parsing, count in the
/// process's memory although the kernel can always drop and re-read them: with
/// `ruffle_core::inexact::RELEASE_MAPPED`, they're let go of after loading and every 20 s.
mod mapped {
    use std::sync::{Arc, Mutex, Once, Weak};

    static MAPS: Mutex<Vec<Weak<memmap2::Mmap>>> = Mutex::new(Vec::new());

    fn on() -> bool {
        ruffle_core::inexact::on(ruffle_core::inexact::RELEASE_MAPPED)
    }

    fn release(map: &memmap2::Mmap) {
        #[cfg(target_os = "linux")]
        // SAFETY: advice on this mapping's own range; MADV_PAGEOUT only drops clean pages,
        // which are read back from the file when next touched.
        unsafe {
            libc::madvise(map.as_ptr() as *mut libc::c_void, map.len(), libc::MADV_PAGEOUT);
        }
    }

    /// Lets go of file mappings none of whose pages were written (code, read-only data): a
    /// graphics driver maps and touches far more than it runs again (radv: ~75 MB of libLLVM,
    /// all touched at load, while shaders compile with ACO).
    ///
    /// Read-only mappings with no private (copied-on-write) page are dropped with
    /// MADV_DONTNEED: only this process's page tables go, a page touched again faults straight
    /// back in from the file, and unlike MADV_PAGEOUT it also works for files this user cannot
    /// write (the kernel ignores PAGEOUT for those, e.g. everything in /usr/lib). Writable
    /// mappings could gain a private page between the check and the advice, so they only get
    /// MADV_PAGEOUT, and only while clean.
    fn release_code() {
        #[cfg(target_os = "linux")]
        {
            use std::io::BufRead;
            struct Map {
                start: usize,
                end: usize,
                file: bool,
                writable: bool,
                private_pages: bool,
                dirty: bool,
            }
            // Line by line: the whole file is ~10 MB of text.
            let Ok(file) = std::fs::File::open("/proc/self/smaps") else { return };
            let mut smaps = std::io::BufReader::with_capacity(64 << 10, file);
            let mut line = String::new();
            let mut current: Option<Map> = None;
            let flush = |m: Option<Map>| {
                let Some(m) = m else { return };
                if !m.file {
                    return;
                }
                let advice = if !m.writable && !m.private_pages {
                    libc::MADV_DONTNEED
                } else if !m.dirty {
                    libc::MADV_PAGEOUT
                } else {
                    return;
                };
                // SAFETY: advice on a file mapping of this process. DONTNEED only on read-only
                // mappings without private pages, whose every page reads back from the file
                // unchanged; PAGEOUT only drops clean pages.
                unsafe {
                    libc::madvise(m.start as *mut libc::c_void, m.end - m.start, advice);
                }
            };
            while smaps.read_line(&mut line).is_ok_and(|n| n > 0) {
                let mut fields = line.split_whitespace();
                let first = fields.next().unwrap_or_default();
                if let Some((start, end)) = first.split_once('-')
                    && let (Ok(start), Ok(end)) = (usize::from_str_radix(start, 16), usize::from_str_radix(end, 16))
                {
                    flush(current.take());
                    let perms = fields.next().unwrap_or_default();
                    // A mapped file: a path (not "[heap]" and the like) after the inode.
                    let path = fields.nth(3).unwrap_or_default();
                    current = Some(Map {
                        start,
                        end,
                        file: path.starts_with('/') && !path.starts_with("/dev/") && !path.starts_with("/memfd:"),
                        writable: perms.contains('w'),
                        private_pages: false,
                        dirty: false,
                    });
                } else if let Some(m) = current.as_mut() {
                    let nonzero = fields.next().is_some_and(|v| v != "0");
                    match first {
                        "Private_Dirty:" | "Shared_Dirty:" => m.dirty |= nonzero,
                        "Anonymous:" | "Swap:" => m.private_pages |= nonzero,
                        _ => {}
                    }
                }
                line.clear();
            }
            flush(current);
        }
    }

    pub(super) fn keep(map: &Arc<memmap2::Mmap>) {
        if on() {
            release(map);
        }
        MAPS.lock().expect("maps lock").push(Arc::downgrade(map));
        static SWEEP: Once = Once::new();
        SWEEP.call_once(|| {
            let _ = std::thread::Builder::new().name("release-mapped".into()).spawn(|| {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(20));
                    if ruffle_core::inexact::on(ruffle_core::inexact::RELEASE_CODE) {
                        release_code();
                    }
                    let on = on();
                    MAPS.lock().expect("maps lock").retain(|map| match map.upgrade() {
                        Some(map) => {
                            if on {
                                release(&map);
                            }
                            true
                        }
                        None => false,
                    });
                }
            });
        });
    }
}

fn map(file: &std::path::Path) -> Option<Arc<memmap2::Mmap>> {
    let file = std::fs::File::open(file).ok()?;
    // SAFETY: cache files are never written in place once stored, only replaced by a rename
    // (`replace`) or deleted, which leave an existing mapping's file as it was.
    unsafe { memmap2::Mmap::map(&file) }.ok().map(Arc::new)
}

/// Writes `bytes` to `file` by renaming a new file over it; the new file's name is this
/// write's own, as the same file can be stored twice at once.
fn replace(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = temp(file);
    std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, file))
}

/// A new file name next to `file`, of this write's own.
fn temp(file: &std::path::Path) -> PathBuf {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    file.with_extension(format!("tmp{}-{n}", std::process::id()))
}

fn write_meta(key: u64, meta: &Meta) {
    if let Ok(json) = serde_json::to_vec(meta) {
        let _ = replace(&path(key, "json"), &json);
    }
}

/// Bytes of `.bin` files in the cache, as of the last scan plus stores since.
static TOTAL: AtomicU64 = AtomicU64::new(0);

/// Counts a stored file (replacing one of `old` bytes), trimming only once over `LIMIT`.
fn stored(old: u64, new: u64) {
    static SCANNED: Once = Once::new();
    let mut scanned = false;
    SCANNED.call_once(|| {
        trim();
        scanned = true;
    });
    if scanned {
        return;
    }
    let update = |t: u64| Some(t.saturating_add(new).saturating_sub(old));
    let total = update(TOTAL.fetch_update(Ordering::Relaxed, Ordering::Relaxed, update).unwrap_or(0)).unwrap_or(0);
    if total > LIMIT {
        trim();
    }
}

/// Drops the least recently checked entries while the cache is over `LIMIT`.
/// Held while files are removed: by `trim` (which skips its turn if taken) and `clear`.
static TRIMMING: Mutex<()> = Mutex::new(());

fn trim() {
    let Ok(_trimming) = TRIMMING.try_lock() else { return };
    let Ok(entries) = std::fs::read_dir(dir()) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "bin"))
        .filter_map(|e| {
            let size = e.metadata().ok()?.len();
            let checked = std::fs::metadata(e.path().with_extension("json")).and_then(|m| m.modified()).ok()?;
            Some((checked, size, e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    files.sort();
    for (_, size, path) in files {
        if total <= LIMIT {
            break;
        }
        let _ = std::fs::remove_file(path.with_extension("json"));
        let _ = std::fs::remove_file(&path);
        total -= size;
    }
    TOTAL.store(total, Ordering::Relaxed);
}

/// Bytes the saved game files take on disk now.
pub fn size() -> u64 {
    let Ok(entries) = std::fs::read_dir(dir()) else { return 0 };
    entries.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

/// Removes every saved game file (the settings window's Clear); the game downloads what it needs
/// again. A file the game has open stays readable until it lets go of it. Returns the bytes freed.
pub fn clear() -> u64 {
    let _trimming = TRIMMING.lock().expect("trim lock");
    let Ok(entries) = std::fs::read_dir(dir()) else { return 0 };
    let mut freed = 0;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_file() && std::fs::remove_file(entry.path()).is_ok() {
            freed += meta.len();
        }
    }
    TOTAL.store(0, Ordering::Relaxed);
    tracing::info!("cache: cleared {freed} bytes");
    freed
}

fn max_age(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let control = headers.get("cache-control")?.to_str().ok()?;
    if control.contains("no-cache") {
        return Some(0);
    }
    control.split(',').find_map(|part| part.trim().strip_prefix("max-age=")?.parse().ok())
}

/// Its name lookups keep the address family chosen in the settings (`crate::net::Resolver`).
pub fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        let builder = reqwest::Client::builder().dns_resolver(crate::net::Resolver);
        #[cfg(target_os = "android")]
        let builder = ruffle_frontend_utils::backends::navigator::with_tls_roots(builder);
        builder.build().expect("HTTP client")
    })
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.expect("cache task")
}

fn key(url: &Url) -> u64 {
    hash(url.as_str().as_bytes())
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn dir() -> PathBuf {
    paths::cache().join("media")
}

fn path(key: u64, ext: &str) -> PathBuf {
    dir().join(format!("{key:016x}.{ext}"))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn inflates_zlib_swfs() {
        let fws = [b"FWS\x0a".as_slice(), &20u32.to_le_bytes(), b"twelve bytes"].concat();
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        zlib.write_all(&fws[8..]).unwrap();
        let cws = [b"CWS".as_slice(), &fws[3..8], &zlib.finish().unwrap()].concat();
        assert_eq!(inflate_swf(cws), fws);
        assert_eq!(inflate_swf(b"not a swf".to_vec()), b"not a swf");
    }

    #[test]
    fn reads_max_age() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("cache-control", "public, max-age=300".parse().unwrap());
        assert_eq!(max_age(&headers), Some(300));
        headers.insert("cache-control", "no-cache".parse().unwrap());
        assert_eq!(max_age(&headers), Some(0));
    }

    /// A server answering one request each: first the file with an ETag, then 304 to a
    /// request carrying that ETag; anything else fails the test.
    #[tokio::test]
    async fn revalidates_with_etag() {
        let home = std::env::temp_dir().join(format!("glacier-cache-test-{}", std::process::id()));
        // SAFETY: this test is the only one touching the environment.
        unsafe { std::env::set_var("GLACIER_HOME", &home) };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/room.swf", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in [
                "200 OK\r\nETag: \"v1\"\r\nCache-Control: max-age=0\r\nContent-Length: 7\r\n\r\nFWS-abc",
                "304 Not Modified\r\nETag: \"v1\"\r\n\r\n",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0u8; 2048];
                let n = stream.read(&mut request).unwrap();
                seen.push(String::from_utf8_lossy(&request[..n]).to_lowercase());
                stream.write_all(format!("HTTP/1.1 {reply}").as_bytes()).unwrap();
            }
            seen
        });
        assert_eq!(get(&url).await.unwrap().0.into_vec(), b"FWS-abc");
        assert_eq!(get(&url).await.unwrap().0.into_vec(), b"FWS-abc");
        let seen = server.join().unwrap();
        assert!(!seen[0].contains("if-none-match"));
        assert!(seen[1].contains("if-none-match: \"v1\""));
        let _ = std::fs::remove_dir_all(home);
    }
}
