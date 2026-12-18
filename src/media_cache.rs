//! Server media (SWFs, sounds, images) kept on disk between runs, so rooms and outfits seen
//! before load without downloading them again. A copy is used as is while it is fresh (the
//! server's `max-age` or `Expires`, or the tenth of its age a browser takes when neither is
//! said); after that it is checked with the server before it is used, as a browser does, so an
//! update on the server shows at once. Only a server's own `stale-while-revalidate` lets a copy
//! be used first and checked after (`Use`). The check is a revalidation
//! (`If-None-Match` / `If-Modified-Since`, or fetched
//! again without a validator), a 304 keeping it and a 200 replacing it, and with the server
//! unreachable a stale copy still beats failing. zlib SWFs are stored inflated, done off the main thread once, so loading
//! them skips that too, and are memory-mapped rather than read: a movie uses the mapped file in
//! place, pages the system can drop and read again instead of a copy on the heap. Stored files
//! are only replaced by renaming over them or deleted, never rewritten, so a mapping stays
//! valid. Capped at `LIMIT`, dropping the least recently checked first.

use crate::paths;
use crate::prefetch::Body;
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
    /// The server wants to be asked each time (`no-cache`, `must-revalidate`).
    #[serde(default)]
    ask: bool,
    /// How long after its freshness the server lets a copy be used while it is checked
    /// (`stale-while-revalidate`).
    #[serde(default)]
    stale_ok: u64,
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

/// How a stored copy may be used now.
#[derive(Debug, PartialEq)]
enum Use {
    AsIs,
    /// Now, with the server asked later (`later`). A client loads some 230 files one after
    /// another up to its first room: asking about each first took a round trip each time, and
    /// its loading bar emptied in each.
    AskLater,
    AskFirst,
}

const DAY: u64 = 24 * 60 * 60;

impl Meta {
    fn usable(&self, now: u64) -> Use {
        let until = self.checked.saturating_add(self.max_age);
        if now < until {
            return Use::AsIs;
        }
        // Past its freshness a browser asks first (a room the server updated is shown at once),
        // unless the server itself allows using it while asking.
        if !self.ask && now - until < self.stale_ok { Use::AskLater } else { Use::AskFirst }
    }
}

/// When a file was last asked for (milliseconds of this run).
static ASKED: AtomicU64 = AtomicU64::new(0);

fn run_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// Asks the server about a copy already used: once a run, two at a time, and when nothing was
/// loaded for a few seconds. What it says counts from the file's next use.
fn later(url: &Url) {
    static SEEN: Mutex<std::collections::BTreeSet<u64>> = Mutex::new(std::collections::BTreeSet::new());
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    const QUIET: u64 = 4000;
    let key = key(url);
    if !SEEN.lock().expect("later lock").insert(key) {
        return;
    }
    let url = url.clone();
    tokio::spawn(async move {
        let wait = || (QUIET + 50).saturating_sub(run_ms().saturating_sub(ASKED.load(Ordering::Relaxed)));
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(wait())).await;
            if wait() > 50 {
                continue;
            }
            let Ok(_slot) = SLOTS.acquire().await else { return };
            if wait() > 50 {
                continue;
            }
            let cached = blocking(move || read(key)).await;
            if let Err(e) = fetch(&url, key, cached).await {
                tracing::debug!("cache: {url}: {e}");
            }
            return;
        }
    });
}

/// The body for `url` (from disk while that may be used) and the final URL.
pub async fn get(url: &Url) -> anyhow::Result<(Body, String)> {
    ASKED.store(run_ms(), Ordering::Relaxed);
    ahead::asked(url);
    let key = key(url);
    match blocking(move || read(key)).await {
        Some((meta, body)) => match meta.usable(now()) {
            Use::AskFirst => {
                // A check of it already on its way (`ahead`) answers for this ask too.
                if ahead::wait(key).await
                    && let Some((meta, body)) = blocking(move || read(key)).await
                {
                    if meta.usable(now()) != Use::AskFirst {
                        COUNTS.waited.fetch_add(1, Ordering::Relaxed);
                        return Ok((body.into_body(), meta.url));
                    }
                    return ahead::checked(key, fetch(url, key, Some((meta, body)))).await;
                }
                ahead::checked(key, fetch(url, key, Some((meta, body)))).await
            }
            usable => {
                if usable == Use::AskLater {
                    later(url);
                }
                COUNTS.fresh.fetch_add(1, Ordering::Relaxed);
                Ok((body.into_body(), meta.url))
            }
        },
        None => fetch(url, key, None).await,
    }
}

/// What the cache did this run (`counts`).
struct Counts {
    /// Requests to servers: checks and downloads.
    requests: AtomicU64,
    /// Of them, answered 304 (the stored copy is current).
    unchanged: AtomicU64,
    /// Bodies received, and their bytes.
    downloads: AtomicU64,
    bytes: AtomicU64,
    /// Checks made ahead of the client's asks (`ahead`).
    ahead: AtomicU64,
    /// Asks answered from disk while fresh, and after a check made ahead.
    fresh: AtomicU64,
    waited: AtomicU64,
}

static COUNTS: Counts = Counts {
    requests: AtomicU64::new(0),
    unchanged: AtomicU64::new(0),
    downloads: AtomicU64::new(0),
    bytes: AtomicU64::new(0),
    ahead: AtomicU64::new(0),
    fresh: AtomicU64::new(0),
    waited: AtomicU64::new(0),
};

/// This run's cache work, one line (the control socket's `cache`, the log).
pub fn counts() -> String {
    let c = &COUNTS;
    let n = |a: &AtomicU64| a.load(Ordering::Relaxed);
    format!(
        "requests={} unchanged={} downloads={} bytes={} ahead={} fresh={} waited={}",
        n(&c.requests),
        n(&c.unchanged),
        n(&c.downloads),
        n(&c.bytes),
        n(&c.ahead),
        n(&c.fresh),
        n(&c.waited)
    )
}

/// Checking stored copies with the server before the client asks for them. A client asks for
/// its files one after another (some 230 up to its first room), and a stored copy past its
/// freshness is checked before it is used: one round trip each, in a row. So when glacier
/// connects to a server (`begin`), the copies the last sessions there asked for are checked in
/// parallel, in the order they were asked, a few at a time, ahead of the client. An ask for a
/// file whose check is on its way waits for that check (`wait`) rather than asking again; one
/// that comes later finds the copy fresh. When the client asks for a file further down the
/// list (another room), the checks go on from there. Nothing is used unchecked.
pub mod ahead {
    use super::{COUNTS, Meta, Use, blocking, dir, fetch, key, now, read};
    use std::collections::{BTreeMap, HashSet};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use url::Url;

    /// Checks at once, by default (`GLACIER_AHEAD` sets another number; 0: none): 4 were as
    /// fast as 8 with a 250 ms server and are gentler on it.
    const AT_ONCE: usize = 4;
    /// Files remembered per server.
    const KEPT: usize = 3000;

    struct Session {
        id: u64,
        /// Scheme, host and port of the server's media.
        origin: String,
        /// The last sessions' files in the order asked, and their places.
        list: Vec<Url>,
        place: BTreeMap<u64, usize>,
        /// The next place to check.
        next: AtomicUsize,
        /// This session's asks in order (`save`).
        asked: Mutex<(Vec<String>, HashSet<u64>)>,
        dirty: AtomicBool,
        file: PathBuf,
    }

    static SESSION: Mutex<Option<Arc<Session>>> = Mutex::new(None);
    static SESSIONS: AtomicU64 = AtomicU64::new(0);
    /// Checks on their way, by key: asks for the same file wait for them.
    static CHECKS: Mutex<BTreeMap<u64, tokio::sync::watch::Receiver<bool>>> = Mutex::new(BTreeMap::new());

    fn origin(url: &Url) -> String {
        format!("{}://{}:{}", url.scheme(), url.host_str().unwrap_or_default(), url.port_or_known_default().unwrap_or(0))
    }

    fn at_once() -> usize {
        std::env::var("GLACIER_AHEAD").ok().and_then(|n| n.parse().ok()).unwrap_or(AT_ONCE)
    }

    /// A client of the server whose media is at `media` starts: its last sessions' stored files
    /// are checked from now on. Inside the async runtime.
    pub fn begin(media: &Url) {
        let origin = origin(media);
        let file = dir().join(format!("order-{:016x}.txt", super::hash(origin.as_bytes())));
        let id = SESSIONS.fetch_add(1, Ordering::Relaxed) + 1;
        tokio::spawn(async move {
            let path = file.clone();
            let lines = blocking(move || std::fs::read_to_string(path).unwrap_or_default()).await;
            let list: Vec<Url> = lines.lines().filter_map(|l| Url::parse(l).ok()).collect();
            let place = list.iter().enumerate().map(|(i, url)| (key(url), i)).collect();
            let session = Arc::new(Session {
                id,
                origin,
                list,
                place,
                next: AtomicUsize::new(0),
                asked: Mutex::new((Vec::new(), HashSet::new())),
                dirty: AtomicBool::new(false),
                file,
            });
            *SESSION.lock().expect("ahead lock") = Some(Arc::clone(&session));
            // The order is kept while the client runs: written each second while it changes.
            let saver = Arc::clone(&session);
            tokio::spawn(async move {
                while current(saver.id) {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    save(&saver).await;
                }
            });
            let started = std::time::Instant::now();
            let workers: Vec<_> = (0..at_once()).map(|_| tokio::spawn(work(Arc::clone(&session)))).collect();
            for w in workers {
                let _ = w.await;
            }
            tracing::info!(
                "cache: {} remembered files, checked ahead in {:.1} s ({})",
                session.list.len(),
                started.elapsed().as_secs_f64(),
                super::counts()
            );
        });
    }

    fn current(id: u64) -> bool {
        SESSION.lock().expect("ahead lock").as_ref().is_some_and(|s| s.id == id)
    }

    /// Checks the session's files from `next` on, one at a time, while the session lasts.
    async fn work(session: Arc<Session>) {
        loop {
            let i = session.next.fetch_add(1, Ordering::Relaxed);
            let Some(url) = session.list.get(i).cloned() else { return };
            if !current(session.id) {
                return;
            }
            let key = key(&url);
            let Some(tx) = claim(key) else { continue };
            let cached = blocking(move || read(key)).await;
            // Only stored copies past their freshness, and not those the server wants asked
            // about at each use.
            let due = |m: &Meta| m.usable(now()) == Use::AskFirst && !m.ask;
            if let Some((meta, body)) = cached.filter(|(m, _)| due(m)) {
                COUNTS.ahead.fetch_add(1, Ordering::Relaxed);
                if let Err(e) = fetch(&url, key, Some((meta, body))).await {
                    tracing::debug!("cache: checking {url} ahead: {e}");
                }
            }
            done(key, tx);
        }
    }

    /// Marks a check of `key` as on its way; None if one is.
    fn claim(key: u64) -> Option<tokio::sync::watch::Sender<bool>> {
        let mut checks = CHECKS.lock().expect("checks lock");
        if checks.contains_key(&key) {
            return None;
        }
        let (tx, rx) = tokio::sync::watch::channel(false);
        checks.insert(key, rx);
        Some(tx)
    }

    fn done(key: u64, tx: tokio::sync::watch::Sender<bool>) {
        CHECKS.lock().expect("checks lock").remove(&key);
        let _ = tx.send(true);
    }

    /// Waits for a check of `key` on its way; false if there is none.
    pub(super) async fn wait(key: u64) -> bool {
        let rx = CHECKS.lock().expect("checks lock").get(&key).cloned();
        let Some(mut rx) = rx else { return false };
        let _ = rx.wait_for(|done| *done).await;
        true
    }

    /// Runs the client's own check of `key`, so that checks ahead skip that file meanwhile.
    pub(super) async fn checked<T>(key: u64, check: impl std::future::Future<Output = T>) -> T {
        let tx = claim(key);
        let result = check.await;
        if let Some(tx) = tx {
            done(key, tx);
        }
        result
    }

    /// The client asked for `url`: remembered in order, and the checks go on from the file
    /// after it when it is further down the list.
    pub(super) fn asked(url: &Url) {
        let session = SESSION.lock().expect("ahead lock").clone();
        let Some(session) = session else { return };
        if origin(url) != session.origin {
            return;
        }
        let key = key(url);
        {
            let mut asked = session.asked.lock().expect("asked lock");
            if !asked.1.insert(key) {
                return;
            }
            asked.0.push(url.to_string());
        }
        session.dirty.store(true, Ordering::Relaxed);
        if let Some(&at) = session.place.get(&key) {
            session.next.fetch_max(at + 1, Ordering::Relaxed);
        }
    }

    /// Writes the order: this session's asks, then the last sessions' others.
    async fn save(session: &Arc<Session>) {
        if !session.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let (mut lines, seen) = {
            let asked = session.asked.lock().expect("asked lock");
            (asked.0.clone(), asked.1.clone())
        };
        lines.extend(session.list.iter().filter(|url| !seen.contains(&key(url))).map(Url::to_string));
        lines.truncate(KEPT);
        let file = session.file.clone();
        blocking(move || {
            let _ = std::fs::create_dir_all(dir());
            let _ = super::replace(&file, lines.join("\n").as_bytes());
        })
        .await;
    }
}

/// Asks the server for `url`, or whether the copy `cached` is current.
async fn fetch(url: &Url, key: u64, cached: Option<(Meta, Cached)>) -> anyhow::Result<(Body, String)> {
    let mut request = client().get(url.as_str());
    if let Some((meta, _)) = &cached {
        if let Some(etag) = &meta.etag {
            request = request.header("If-None-Match", etag);
        }
        if let Some(modified) = &meta.last_modified {
            request = request.header("If-Modified-Since", modified);
        }
    }
    COUNTS.requests.fetch_add(1, Ordering::Relaxed);
    let response = match request.send().await {
        Ok(response) => response,
        Err(e) => return stale(cached, e.into()),
    };
    if response.status() == reqwest::StatusCode::NOT_MODIFIED
        && let Some((mut meta, body)) = cached
    {
        COUNTS.unchanged.fetch_add(1, Ordering::Relaxed);
        meta.checked = now();
        // A 304 may leave out what did not change.
        let mut headers = response.headers().clone();
        let said = ["cache-control", "expires"].iter().any(|name| headers.contains_key(*name));
        if let Some(modified) = meta.last_modified.as_ref().and_then(|m| m.parse().ok()) {
            headers.entry("last-modified").or_insert(modified);
        }
        if said || meta.max_age == 0 {
            (meta.max_age, meta.ask, meta.stale_ok) = freshness(&headers);
        }
        blocking(move || write_meta(key, &meta)).await;
        tracing::debug!("cache: {url} not modified");
        return Ok((body.into_body(), url.to_string()));
    }
    if !response.status().is_success() {
        return stale(cached, anyhow::anyhow!("{} for {url}", response.status()));
    }
    COUNTS.downloads.fetch_add(1, Ordering::Relaxed);
    let final_url = response.url().to_string();
    let headers = response.headers().clone();
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let (etag, last_modified) = (header("etag"), header("last-modified"));
    let no_store = header("cache-control").is_some_and(|c| c.contains("no-store"));
    let (max_age, ask, stale_ok) = freshness(&headers);
    // Worth keeping if it may be reused for a while, or confirmed later with a validator.
    if no_store || (max_age == 0 && etag.is_none() && last_modified.is_none()) {
        return match response.bytes().await {
            Ok(bytes) => {
                COUNTS.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                Ok((Body::Owned(Vec::from(bytes)), final_url))
            }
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
            Ok(Some(chunk)) => {
                COUNTS.bytes.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                match &mut file {
                    Some(f) => {
                        if f.write_all(&chunk).is_err() {
                            file = None;
                            memory = std::fs::read(&raw).unwrap_or_default();
                            memory.extend_from_slice(&chunk);
                        }
                    }
                    None => memory.extend_from_slice(&chunk),
                }
            }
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
        let meta = Meta { url: url_text, etag, last_modified, max_age, ask, stale_ok, checked: now(), len, hash };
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
            Some(mapped) if mapped.len() == len => {
                mapped::keep(&mapped);
                Cached::Mapped(mapped).into_body()
            }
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
            Cached::Mapped(map) => Body::Shared(crate::engine::mapped(map)),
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
/// `crate::engine::inexact::RELEASE_MAPPED`, they're let go of after loading and every 20 s.
/// Code goes at the same times (`release_code`).
mod mapped {
    use std::sync::{Arc, Condvar, Mutex, Once, Weak};
    use std::time::Duration;

    static MAPS: Mutex<Vec<Weak<memmap2::Mmap>>> = Mutex::new(Vec::new());

    /// A file was mapped since the last look.
    static NEW: Mutex<bool> = Mutex::new(false);
    static MAPPED: Condvar = Condvar::new();

    /// Waits for the end of a burst of loading (the client's start, a room): 3 s without a new
    /// file. What it touched, the GPU driver's start among it, is mostly not needed again.
    /// Returns after 20 s without one too.
    fn wait() {
        let new = NEW.lock().expect("maps lock");
        let (mut new, _) = MAPPED.wait_timeout_while(new, Duration::from_secs(20), |new| !*new).expect("maps lock");
        for _ in 0..6 {
            if !std::mem::take(&mut *new) {
                return;
            }
            drop(new);
            std::thread::sleep(Duration::from_secs(3));
            new = NEW.lock().expect("maps lock");
        }
    }

    fn on() -> bool {
        crate::engine::inexact::on(crate::engine::inexact::RELEASE_MAPPED)
    }

    fn release(map: &memmap2::Mmap) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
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

    /// (Not let go of here: the movie is about to be read from these pages, and what is waited
    /// for longest is a loading screen's next file.)
    pub(super) fn keep(map: &Arc<memmap2::Mmap>) {
        MAPS.lock().expect("maps lock").push(Arc::downgrade(map));
        *NEW.lock().expect("maps lock") = true;
        MAPPED.notify_one();
        static SWEEP: Once = Once::new();
        SWEEP.call_once(|| {
            let _ = std::thread::Builder::new().name("release-mapped".into()).spawn(|| {
                loop {
                    // Files that come one by one do not have it run all the time.
                    std::thread::sleep(Duration::from_secs(4));
                    wait();
                    if crate::engine::inexact::on(crate::engine::inexact::RELEASE_CODE) {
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

pub fn map(file: &std::path::Path) -> Option<Arc<memmap2::Mmap>> {
    let file = std::fs::File::open(file).ok()?;
    // SAFETY: cache files are never written in place once stored, only replaced by a rename
    // (`replace`) or deleted, which leave an existing mapping's file as it was.
    unsafe { memmap2::Mmap::map(&file) }.ok().map(Arc::new)
}

/// Writes `bytes` to `file` by renaming a new file over it; the new file's name is this
/// write's own, as the same file can be stored twice at once.
pub fn replace(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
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
    let total = update(TOTAL.try_update(Ordering::Relaxed, Ordering::Relaxed, update).unwrap_or(0)).unwrap_or(0);
    if total > LIMIT {
        trim();
    }
}

/// Drops the least recently checked entries while the cache is over `LIMIT`.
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

/// For how many seconds an answer is fresh (RFC 9111, 4.2), and whether the server wants to be
/// asked each time after that.
fn freshness(headers: &reqwest::header::HeaderMap) -> (u64, bool, u64) {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let date = |name: &str| httpdate::parse_http_date(text(name)).ok();
    let control = text("cache-control").to_ascii_lowercase();
    let has = |directive: &str| control.split(',').any(|part| part.trim() == directive);
    if has("no-cache") || has("no-store") {
        return (0, true, 0);
    }
    let ask = has("must-revalidate");
    let number = |name: &str| {
        control.split(',').find_map(|part| part.trim().strip_prefix(name)?.trim_matches('"').parse::<u64>().ok())
    };
    let stale_ok = number("stale-while-revalidate=").unwrap_or(0);
    if let Some(age) = number("max-age=") {
        // "max-age=0" alone asks for it too.
        return (age, ask || age == 0, stale_ok);
    }
    let now = date("date").unwrap_or_else(SystemTime::now);
    if headers.contains_key("expires") {
        let left = date("expires").and_then(|at| at.duration_since(now).ok()).map_or(0, |left| left.as_secs());
        return (left, ask || left == 0, stale_ok);
    }
    // Nothing said: a tenth of the file's age, as browsers do (4.2.2), a week at most.
    let age = date("last-modified").and_then(|at| now.duration_since(at).ok()).map_or(0, |age| age.as_secs());
    ((age / 10).min(7 * DAY), ask, stale_ok)
}

/// Its name lookups keep the address family chosen in the settings (`crate::net::Resolver`).
pub fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        let builder = reqwest::Client::builder().dns_resolver(crate::net::Resolver);
        // The phone's certificate authorities: rustls has none of its own here.
        #[cfg(target_os = "android")]
        let builder = builder.tls_certs_only(crate::android::certificates());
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
    fn reads_freshness() {
        let of = |pairs: &[(&'static str, &str)]| {
            let mut headers = reqwest::header::HeaderMap::new();
            for (name, value) in pairs {
                headers.insert(*name, value.parse().unwrap());
            }
            freshness(&headers)
        };
        assert_eq!(of(&[("cache-control", "public, max-age=300")]), (300, false, 0));
        assert_eq!(of(&[("cache-control", "max-age=300, stale-while-revalidate=60")]), (300, false, 60));
        assert_eq!(of(&[("cache-control", "max-age=300, must-revalidate")]), (300, true, 0));
        assert_eq!(of(&[("cache-control", "no-cache")]), (0, true, 0));
        assert_eq!(of(&[("cache-control", "max-age=0")]), (0, true, 0));
        let date = ("date", "Fri, 11 Dec 2026 12:00:00 GMT");
        assert_eq!(of(&[date, ("expires", "Fri, 11 Dec 2026 13:00:00 GMT")]), (3600, false, 0));
        assert_eq!(of(&[date, ("expires", "0")]), (0, true, 0));
        assert_eq!(of(&[date, ("last-modified", "Fri, 11 Dec 2026 02:00:00 GMT")]), (3600, false, 0));
        assert_eq!(of(&[date, ("last-modified", "Sat, 11 Dec 2010 12:00:00 GMT")]), (7 * DAY, false, 0));
        assert_eq!(of(&[]), (0, false, 0));
    }

    #[test]
    fn says_how_a_copy_may_be_used() {
        let meta = |max_age, ask| Meta {
            url: String::new(),
            etag: None,
            last_modified: None,
            max_age,
            ask,
            stale_ok: 0,
            checked: 1000,
            len: 0,
            hash: 0,
        };
        assert_eq!(meta(300, false).usable(1299), Use::AsIs);
        // Past its freshness: asked first, even with a version in its address (the server may
        // update a file without changing it, as Club Penguin Zero does).
        assert_eq!(meta(300, false).usable(1300), Use::AskFirst);
        assert_eq!(meta(300, false).usable(1300), Use::AskFirst);
        assert_eq!(meta(300, true).usable(1300), Use::AskFirst);
        let lenient = Meta { stale_ok: 60, ..meta(300, false) };
        assert_eq!(lenient.usable(1359), Use::AskLater);
        assert_eq!(lenient.usable(1360), Use::AskFirst);
        assert_eq!(meta(0, true).usable(1000), Use::AskFirst);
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
