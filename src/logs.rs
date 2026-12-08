//! The last log lines glacier printed, kept for the console window (F2 → Open console logs).
//! Shared with the web page (web/page).

use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

const KEEP: usize = 1000;

/// A logged event: its level, UTC time of day and text ("target: message fields").
#[derive(Clone)]
struct Entry {
    level: Level,
    time: String,
    text: String,
}

static LINES: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
/// Errors and warnings kept apart too, so a flood of other lines can't push them out.
static ERROR_LINES: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
static WARN_LINES: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
/// Errors and warnings logged since start, for the console's tab badges.
static ERRORS: AtomicUsize = AtomicUsize::new(0);
static WARNINGS: AtomicUsize = AtomicUsize::new(0);

/// A tracing layer that keeps what the console printed (the same filter applies).
pub struct Recent;

impl<S: Subscriber> Layer<S> for Recent {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        match *meta.level() {
            Level::ERROR => ERRORS.fetch_add(1, Ordering::Relaxed),
            Level::WARN => WARNINGS.fetch_add(1, Ordering::Relaxed),
            _ => 0,
        };
        let mut text = Text::default();
        event.record(&mut text);
        let entry = Entry {
            level: *meta.level(),
            time: utc_time(),
            text: format!("{}: {}{}", text.target.as_deref().unwrap_or(meta.target()), text.message, text.fields),
        };
        let own = match entry.level {
            Level::ERROR => Some(&ERROR_LINES),
            Level::WARN => Some(&WARN_LINES),
            _ => None,
        };
        if let Some(own) = own {
            keep(&mut own.lock().expect("log lock"), entry.clone());
        }
        keep(&mut LINES.lock().expect("log lock"), entry);
    }
}

/// Up to `limit` of the newest entries as [time, level, text]: everything, or only errors, or
/// only warnings.
pub fn recent(filter: &str, limit: usize) -> Vec<[String; 3]> {
    let lines = match filter {
        "error" => &ERROR_LINES,
        "warn" => &WARN_LINES,
        _ => &LINES,
    }
    .lock()
    .expect("log lock");
    let mut out: Vec<[String; 3]> = (lines.iter().rev())
        .take(limit)
        .map(|e| [e.time.clone(), e.level.to_string(), e.text.clone()])
        .collect();
    out.reverse();
    out
}

fn keep(lines: &mut VecDeque<Entry>, entry: Entry) {
    if lines.len() == KEEP {
        lines.pop_front();
    }
    lines.push_back(entry);
}

/// Errors and warnings logged since start.
pub fn counts() -> (usize, usize) {
    (ERRORS.load(Ordering::Relaxed), WARNINGS.load(Ordering::Relaxed))
}

#[derive(Default)]
struct Text {
    message: String,
    fields: String,
    /// The real target of a line from the `log` crate (tracing's own is "log").
    target: Option<String>,
}

impl Visit for Text {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        // Lines from the `log` crate carry where they came from as log.target, log.file and
        // so on: the target is shown in its place, the rest left out.
        if field.name() == "log.target" {
            self.target = Some(format!("{value:?}").trim_matches('"').to_owned());
            return;
        }
        if field.name().starts_with("log.") {
            return;
        }
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}

/// UTC time of day, HH:MM:SS, as the printed log's timestamps are UTC too.
fn utc_time() -> String {
    #[cfg(target_family = "wasm")]
    let secs = (js_sys::Date::now() / 1000.0) as u64;
    #[cfg(not(target_family = "wasm"))]
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("{:02}:{:02}:{:02}", secs / 3600 % 24, secs / 60 % 60, secs % 60)
}
