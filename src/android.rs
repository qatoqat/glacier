//! glacier as an Android app (see android/): what the system gives it before `run`.

use std::sync::OnceLock;
use winit::platform::android::activity::AndroidApp;

static APP: OnceLock<AndroidApp> = OnceLock::new();

pub fn app() -> AndroidApp {
    APP.get().expect("started by android_main").clone()
}

/// Called by NativeActivity's glue on a thread of its own.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Some(folder) = app.internal_data_path() {
        crate::paths::set_home(folder);
    }
    // The activity can be made anew in the same process; the event loop can't.
    if APP.set(app).is_err() {
        std::process::exit(0);
    }
    if rustls::crypto::ring::default_provider().install_default().is_err() {
        tracing::warn!("TLS was set up already");
    }
    ruffle_frontend_utils::backends::navigator::set_tls_roots(certificates());
    if let Err(error) = crate::start() {
        eprintln!("glacier stopped: {error:?}");
    }
    // What is left (the movie's sockets, audio) goes with the process.
    std::process::exit(0);
}

/// The certificate authorities the phone trusts.
fn certificates() -> Vec<reqwest::Certificate> {
    let folders = ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"];
    let read = |folder: &str| -> Vec<_> {
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
        files.filter_map(|file| reqwest::Certificate::from_pem(&std::fs::read(file.path()).ok()?).ok()).collect()
    };
    folders.into_iter().map(read).find(|found| !found.is_empty()).unwrap_or_default()
}
