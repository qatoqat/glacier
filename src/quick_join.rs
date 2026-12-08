//! Quick join, for testing: with `GLACIER_JOIN="NAME@SERVER"`, glacier plays the saved server
//! SERVER, logs NAME in (its password from the file `GLACIER_ACCOUNTS`, lines `name password`)
//! and picks the first world. Each step waits for the login screen itself, the movie's cursor
//! turning to a hand over the next control, instead of fixed delays. The
//! positions are the vanilla client's, in a 950x600 window (scaled to the real size); the room
//! counts as joined once the client's room clip (`load_mc`) holds it.

use crate::app::UserEvent;
use crate::control::ask;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

const NAME_FIELD: (f64, f64) = (521.0, 89.0);
const PASSWORD_FIELD: (f64, f64) = (521.0, 128.0);
const FIRST_WORLD: (f64, f64) = (396.0, 140.0);
/// The login button: a hand once the login screen takes input (the fields show a text cursor
/// only once focused).
const LOGIN_BUTTON: (f64, f64) = (477.0, 267.0);

static JOINED: AtomicBool = AtomicBool::new(false);

/// Whether the quick join has reached a room.
pub fn joined() -> bool {
    JOINED.load(Ordering::Relaxed)
}

pub fn start(proxy: EventLoopProxy<UserEvent>) {
    let Ok(join) = std::env::var("GLACIER_JOIN") else { return };
    let Some((name, server)) = join.split_once('@').map(|(n, s)| (n.to_owned(), s.to_owned())) else {
        return tracing::warn!("GLACIER_JOIN is NAME@SERVER");
    };
    let password = std::env::var("GLACIER_ACCOUNTS").ok().and_then(|file| {
        let text = std::fs::read_to_string(file).ok()?;
        text.lines().find_map(|l| l.split_once(' ').filter(|(n, _)| *n == name).map(|(_, p)| p.trim().to_owned()))
    });
    let Some(password) = password else {
        return tracing::warn!("quick join: no password for {name} in GLACIER_ACCOUNTS");
    };
    std::thread::spawn(move || match run(&proxy, &name, &server, &password) {
        Ok(seconds) => tracing::info!("quick join: {name} in a room on {server} after {seconds:.1} s"),
        Err(e) => tracing::warn!("quick join: {e}"),
    });
}

fn run(proxy: &EventLoopProxy<UserEvent>, name: &str, server: &str, password: &str) -> Result<f64, String> {
    let started = Instant::now();
    let send = |line: &str| ask(proxy, line).ok_or_else(|| "glacier closed".to_owned());
    let size = until(Duration::from_secs(30), || Ok(send("size")?.strip_prefix("ok ").map(str::to_owned)))?;
    let (w, h) = size.split_once('x').and_then(|(w, h)| Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?))).unwrap_or((950.0, 600.0));
    let at = |(x, y): (f64, f64)| format!("{} {}", (x * w / 950.0).round(), (y * h / 600.0).round());
    let check = |reply: String| if reply.starts_with("ok") { Ok(()) } else { Err(reply) };
    check(send(&format!("connect {server}"))?)?;
    // The pointer goes back and forth a pixel, so each look is a real move the movie picks again.
    let wiggle = std::cell::Cell::new(0.0);
    let wait_cursor = |(x, y): (f64, f64), cursor: &str, secs| {
        until(Duration::from_secs(secs), || {
            wiggle.set(1.0 - wiggle.get());
            Ok((send(&format!("cursor {}", at((x + wiggle.get(), y))))? == format!("ok {cursor}")).then_some(()))
        })
        .map_err(|_| format!("no {cursor} cursor at {:?} after {secs} s", (x, y)))?;
        tracing::info!("quick join: {cursor} at {:?} after {:.1} s", (x, y), started.elapsed().as_secs_f64());
        Ok::<(), String>(())
    };
    wait_cursor(LOGIN_BUTTON, "hand", 120)?;
    check(send(&format!("click {}", at(NAME_FIELD)))?)?;
    check(send(&format!("type {name}"))?)?;
    check(send(&format!("click {}", at(PASSWORD_FIELD)))?)?;
    check(send(&format!("type {password}"))?)?;
    check(send("key Enter")?)?;
    wait_cursor(FIRST_WORLD, "hand", 60)?;
    check(send(&format!("click {}", at(FIRST_WORLD)))?)?;
    // In a room once its clip holds the room and the penguins.
    until(Duration::from_secs(60), || {
        let reply = send("find load_mc")?;
        let children = reply.rsplit_once("children=").and_then(|(_, n)| n.trim().parse::<usize>().ok());
        Ok(children.filter(|n| *n >= 2).map(|_| ()))
    })
    .map_err(|_| "no room after 60 s".to_owned())?;
    JOINED.store(true, Ordering::Relaxed);
    Ok(started.elapsed().as_secs_f64())
}

/// Polls `step` every 100 ms until it gives a value, for at most `limit`.
fn until<T>(limit: Duration, mut step: impl FnMut() -> Result<Option<T>, String>) -> Result<T, String> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(value) = step()? {
            return Ok(value);
        }
        if Instant::now() > deadline {
            return Err("timed out".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
