//! Tells Android how long the game's work for each frame takes against the time there is, so that
//! the processor runs fast enough (its performance hint API, Android 13 and later).

use std::ffi::{CStr, c_int, c_void};
use std::sync::OnceLock;
use std::time::Duration;

struct Api {
    session: usize,
    report: unsafe extern "C" fn(*mut c_void, i64) -> c_int,
}

fn symbol(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: looks a name up in the libraries loaded (libandroid is, by the activity).
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!found.is_null()).then_some(found)
}

/// For the calling thread, which must be the one that reports.
fn open(target: Duration) -> Option<Api> {
    let manager = symbol(c"APerformanceHint_getManager")?;
    let create = symbol(c"APerformanceHint_createSession")?;
    let report = symbol(c"APerformanceHint_reportActualWorkDuration")?;
    // SAFETY: the types are those of android/performance_hint.h; the session is never closed.
    unsafe {
        let manager: unsafe extern "C" fn() -> *mut c_void = std::mem::transmute(manager);
        let create: unsafe extern "C" fn(*mut c_void, *const i32, usize, i64) -> *mut c_void = std::mem::transmute(create);
        let manager = manager();
        if manager.is_null() {
            return None;
        }
        let thread = libc::gettid();
        let session = create(manager, &thread, 1, target.as_nanos() as i64);
        (!session.is_null()).then(|| Api { session: session as usize, report: std::mem::transmute(report) })
    }
}

/// How long the calling thread has run: without its waits for the screen.
pub fn cpu_time() -> Duration {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: fills in the struct it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// The game worked this long for a frame.
pub fn worked(time: Duration) {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    let target = Duration::from_secs_f64(1000.0 / f64::from(super::refresh_rate()));
    if let Some(api) = API.get_or_init(|| open(target)) {
        // SAFETY: an open session, and a positive time as it asks.
        unsafe { (api.report)(api.session as *mut c_void, (time.as_nanos() as i64).max(1)) };
    }
}

/// Logs how long frames took, every few seconds (at debug level).
pub fn log(time: Duration) {
    use std::cell::RefCell;
    use std::time::Instant;
    thread_local!(static TIMES: RefCell<(Instant, Vec<Duration>)> = RefCell::new((Instant::now(), Vec::new())));
    TIMES.with_borrow_mut(|(since, times)| {
        times.push(time);
        if since.elapsed() >= Duration::from_secs(5) {
            times.sort_unstable();
            let at = |part: usize| times[(times.len() - 1) * part / 100].as_secs_f64() * 1000.0;
            let busy = times.iter().sum::<Duration>().as_secs_f64() * 100.0 / since.elapsed().as_secs_f64();
            tracing::debug!(
                "frames {:.0}/s, work median {:.1} ms, 95% {:.1}, longest {:.1}, busy {busy:.0}%",
                times.len() as f64 / since.elapsed().as_secs_f64(), at(50), at(95), at(100)
            );
            times.clear();
            *since = Instant::now();
        }
    });
}
