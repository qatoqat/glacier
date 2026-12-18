// No console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "android")]
mod android;
mod app;
mod modules;
mod mp;
mod browser;
mod captcha;
#[cfg(any(unix, feature = "devtools"))]
mod control;
mod crash;
#[cfg(target_os = "linux")]
mod desktop;
mod detail;
mod external;
mod fonts;
mod icons;
mod friends;
mod keys;
mod lanczos;
mod loader;
mod media_cache;
#[cfg(feature = "memprof")]
mod memprof;
mod logs;
mod navigator;
mod net;
mod pane;
mod paths;
mod ping;
mod player;
mod prefetch;
#[cfg(feature = "devtools")]
mod quick_join;
mod saves;
mod server;
mod servers;
mod settings;
#[cfg(all(target_os = "linux", not(feature = "mimalloc")))]
mod small_alloc;
mod stats;
mod surface;
mod traffic;
mod update;
mod websocket;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::prelude::*;

// The system allocator (with `malloc_trim` every 10 s, see `main`) by default: in Town it kept
// ~240 MB resident against mimalloc's ~338 MB (crowded, ~355 against ~470); re-measured 12-06
// with mimalloc v3, Town after GC 184 against 238 MiB. The `mimalloc` feature puts mimalloc back.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;
// The sampling heap profiler (see `memprof.rs`), around the allocator below.
#[cfg(all(feature = "memprof", not(feature = "mimalloc")))]
#[global_allocator]
static ALLOC: memprof::Profiler = memprof::Profiler;
// The main thread's small blocks in size-class pages (see `small_alloc.rs`), the rest from glibc.
#[cfg(all(target_os = "linux", not(feature = "memprof"), not(feature = "mimalloc")))]
#[global_allocator]
static ALLOC: small_alloc::SmallAlloc = small_alloc::SmallAlloc;
use url::Url;
use winit::event_loop::EventLoop;

const LAUNCHER: &[u8] = include_bytes!("../launcher/launcher.swf");
/// glacier's in-game UI (settings window), put on the client's stage.
const UI: &[u8] = include_bytes!("../launcher/ui.swf");

/// glacier's in-game UI: in test builds `GLACIER_UI=<file>` tries out another build of it, swapped in
/// as the file changes (see `App::swap_own_swfs`).
fn ui() -> std::borrow::Cow<'static, [u8]> {
    #[cfg(feature = "devtools")]
    if let Some(bytes) = std::env::var_os("GLACIER_UI").and_then(|path| std::fs::read(path).ok()) {
        return bytes.into();
    }
    UI.into()
}

/// Writes one of glacier's own SWFs to the cache dir, so Ruffle can load it by URL.
fn own_swf(name: &str, bytes: &[u8]) -> anyhow::Result<Url> {
    let dir = paths::cache();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    std::fs::write(&path, bytes)?;
    Url::from_file_path(&path).map_err(|()| anyhow::anyhow!("bad path {}", path.display()))
}

/// OpenSSL (native-tls, for HTTPS and WSS) parses the whole CA bundle file into every TLS
/// context, ~1.9 MB of heap in ~27k blocks for the shared HTTP client alone, held for good. When
/// the system also has the same CAs as a hashed directory (`c_rehash` names), point OpenSSL at that
/// only: it then reads just the CA a server's chain needs, when it's first needed. Same trust
/// anchors; left alone if the user set either variable or there's no hashed directory.
#[cfg(target_os = "linux")]
#[cfg_attr(feature = "mimalloc", allow(dead_code))]
mod lazy_ca {
    /// Set (to "1") in the environment when glacier chose the variables, so they can be kept
    /// from programs it starts.
    pub const MARK: &str = "GLACIER_LAZY_CA";
    const DIR: &str = "/etc/ssl/certs";

    fn hashed_dir() -> bool {
        let Ok(entries) = std::fs::read_dir(DIR) else { return false };
        let hashed = |name: &str| {
            name.split_once('.').is_some_and(|(hash, n)| {
                hash.len() == 8
                    && hash.bytes().all(|b| b.is_ascii_hexdigit())
                    && !n.is_empty()
                    && n.bytes().all(|b| b.is_ascii_digit())
            })
        };
        entries.filter_map(Result::ok).filter(|e| e.file_name().to_str().is_some_and(hashed)).take(20).count() == 20
    }

    pub fn set(command: &mut std::process::Command) {
        if std::env::var_os("SSL_CERT_FILE").is_some() || std::env::var_os("SSL_CERT_DIR").is_some() || !hashed_dir() {
            return;
        }
        // An empty file: OpenSSL's and native-tls's eager loads find no certificate and go on.
        command.env("SSL_CERT_FILE", "/dev/null").env("SSL_CERT_DIR", DIR).env(MARK, "1");
    }

    /// Keeps glacier's choice from a program it starts (a browser, the captcha helper).
    pub fn clear(command: &mut std::process::Command) {
        if std::env::var_os(MARK).is_some() {
            command.env_remove("SSL_CERT_FILE").env_remove("SSL_CERT_DIR").env_remove(MARK);
        }
    }
}

/// A command for another program, without environment glacier set only for itself.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut command = std::process::Command::new(program);
    #[cfg(target_os = "linux")]
    lazy_ca::clear(&mut command);
    command
}

#[cfg(not(target_os = "android"))]
fn main() -> anyhow::Result<()> {
    #[cfg(windows)]
    if crash::message::asked() {
        return Ok(());
    }
    start()
}

fn start() -> anyhow::Result<()> {
    // glibc's allocator: blocks of 64 KB and up get mappings of their own, returned as soon as
    // freed (by default the threshold climbs with use and they stay in the heap; Town ~9 MB).
    // Set as a tunable, read before anything is allocated (mallopt here came too late half the
    // time), so the program starts itself again once with it. Two arenas: fewer idle per-thread heaps.
    #[cfg(all(target_os = "linux", not(feature = "mimalloc")))]
    if std::env::var_os("GLIBC_TUNABLES").is_none() {
        use std::os::unix::process::CommandExt;
        if let Ok(exe) = std::env::current_exe() {
            let mut command = std::process::Command::new(exe);
            command
                .args(std::env::args_os().skip(1))
                .env("GLIBC_TUNABLES", "glibc.malloc.mmap_threshold=65536:glibc.malloc.arena_max=2");
            lazy_ca::set(&mut command);
            let error = command.exec();
            tracing::warn!("Couldn't restart with allocator settings: {error}");
        }
    }
    // It also keeps freed heap: handed back every 10 s.
    #[cfg(all(target_os = "linux", not(feature = "mimalloc")))]
    let _ = std::thread::Builder::new().name("malloc-trim".into()).spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(10));
        // SAFETY: malloc_trim only releases free memory back to the system.
        unsafe { libc::malloc_trim(0) };
    });
    // No transparent huge pages: with the kernel set to `always`, the heap was backed by 2 MB pages
    // that count in full however little of them is used (Town: ~225 of ~510 MB resident).
    #[cfg(target_os = "linux")]
    // SAFETY: prctl with PR_SET_THP_DISABLE only sets a flag on this process.
    unsafe {
        libc::prctl(libc::PR_SET_THP_DISABLE, 1, 0, 0, 0);
    }
    // This thread runs the player and the renderer: its small blocks go to size-class pages.
    #[cfg(all(target_os = "linux", not(feature = "mimalloc")))]
    small_alloc::enable();
    crash::install();
    let settings = settings::Settings::load();
    settings.renderer.apply_env();
    // Connections keep the address family chosen; Ruffle's own HTTP clients look names up as ours do.
    net::Family::named(&settings.network).choose();
    ruffle_frontend_utils::backends::navigator::set_dns_resolver(std::sync::Arc::new(net::Resolver));
    // Two workers: the runtime only waits on sockets, files and timers (the player and renderer run
    // on the main thread), and the default of one per CPU core starts a dozen idle threads, each
    // with its own stack and allocator cache, on a desktop.
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let result = runtime.block_on(run(settings));
    if let Err(error) = &result {
        crash::log(&format!("stopped by an error: {error:?}"));
        #[cfg(windows)]
        crash::message::show(&format!("{error:#}"));
    }
    // Background work (DNS lookups, sockets left by the movie) must not keep the process alive
    // once the window is gone; dropping the runtime would wait for it indefinitely.
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    result
}

async fn run(settings: settings::Settings) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,ruffle_core=error,glacier=info"));
    tracing_subscriber::registry().with(filter).with(tracing_subscriber::fmt::layer()).with(logs::Recent).init();
    #[cfg(target_os = "linux")]
    desktop::install();
    #[allow(unused_mut)]
    let mut event_loop = EventLoop::with_user_event();
    #[cfg(target_os = "android")]
    winit::platform::android::EventLoopBuilderExtAndroid::with_android_app(&mut event_loop, android::app());
    let event_loop = event_loop.build()?;
    #[cfg(target_os = "android")]
    android::listen(event_loop.create_proxy());
    #[cfg(unix)]
    control::start(event_loop.create_proxy());
    #[cfg(feature = "devtools")]
    quick_join::start(event_loop.create_proxy());
    let mut app = app::App::new(event_loop.create_proxy(), own_swf("launcher.swf", LAUNCHER)?, settings);
    tokio::task::block_in_place(|| event_loop.run_app(&mut app))?;
    drop(app);
    Ok(())
}
