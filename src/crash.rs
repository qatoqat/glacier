//! Why glacier stopped, when it wasn't asked to: panics and errors go to `crash.log` in the cache
//! folder, since a launcher throws away what a program prints.

use std::fs::OpenOptions;
use std::io::Write;

/// The log starts over past this size.
const MAX_BYTES: u64 = 256 * 1024;

pub fn install() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let thread = std::thread::current();
        let trace = std::backtrace::Backtrace::force_capture();
        log(&format!("thread {:?}: {info}\n{trace}", thread.name().unwrap_or("?")));
    }));
}

/// Appends `text` with the time.
pub fn log(text: &str) {
    let path = crate::paths::cache().join("crash.log");
    let full = std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES);
    let Ok(mut file) = OpenOptions::new().create(true).write(true).append(!full).truncate(full).open(path) else {
        return;
    };
    let _ = writeln!(file, "--- {} s since 1970 (pid {})\n{text}", unix_seconds(), std::process::id());
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
