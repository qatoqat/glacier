//! A local control socket for driving glacier without the desktop's mouse or keyboard, for
//! testing and profiling in a real session. Off unless `GLACIER_CONTROL` names a socket path
//! (made owner-only). One command per line, one reply line each ("ok …" or "error: …"):
//!
//! - `move X Y`, `click X Y [right]`, `down X Y`, `up X Y` (window pixels), `wheel LINES`
//! - `key NAME`: F2 F3 F4 F11 F12 ctrl+l (glacier's hotkeys), Enter Tab Escape Backspace Delete Space
//!   Left Right Up Down, ctrl+a ctrl+c ctrl+v ctrl+x
//! - `type TEXT`: the text as typed characters
//! - `shot FILE.png`: the next frame drawn, from glacier's own renderer
//! - `stats`: the F3 lines (F3 must be on), `size`: the window's size, `wait MS`
//! - `lock on|off`: the input lock (the desktop's input kept from the movie; starts on)
//! - `set KEY VALUE`: a setting, as the settings window would (`set quality low`)
//! - with the `devtools` feature: `tree FILE [PATH] [DEPTH]` and `props FILE PATH [NAME,..]`
//!   write the display tree / an object's script properties to FILE (see `ruffle_core::inspect`);
//!   `trace PREFIX` / `trace-dump FILE`: record each draw of objects named PREFIX..., then save;
//!   `gc-pacing SLEEP WORK`: the garbage collector's pacing (see `Player::set_gc_pacing`);
//!   `marks TEXT|off`: on-screen dots where objects whose path has TEXT are drawn (green) and
//!   are (red); F9 toggles `.ballnormal` (snowballs);
//!   `gc`: frees everything unreachable now (before measuring memory);
//!   `find NAME`: the path of the first object so named and its number of children ("ok none");
//! - `cursor X Y`: moves the pointer there and answers the movie's cursor (arrow, hand, ibeam)
//! - `hovered`: the path of the object under the pointer, the one a click goes to
//! - `connect NAME`: plays the saved server of that name, as the server list would
//! - `joined`: "ok yes" once a quick join (`crate::quick_join`) is in a room, else "ok no"
//! - `mp-launch SESSION [SERVER] JSON`: a multiplayer game as the client's `launchMPGame` would
//!   start it (see `crate::mp`), its session from SESSION (an address, `-` for the server's own,
//!   or `token:TEXT`); `mp-return [COMMAND]`: the game's `returnToClubPenguin`; `mp-state`: which
//!   movie shows and how often each has ticked
//!
//! Input goes straight to the movie, so the desktop's pointer and focus are left alone.

use crate::app::UserEvent;
#[cfg(unix)]
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

#[cfg(unix)]
pub fn start(proxy: EventLoopProxy<UserEvent>) {
    let Some(path) = std::env::var_os("GLACIER_CONTROL").map(PathBuf::from) else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(e) => return tracing::warn!("control socket {}: {e}", path.display()),
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    tracing::info!("control socket at {}", path.display());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let proxy = proxy.clone();
            std::thread::spawn(move || serve(stream, &proxy));
        }
    });
}

/// Carries out one command line; None once the app is gone.
pub fn ask(proxy: &EventLoopProxy<UserEvent>, line: &str) -> Option<String> {
    if let Some(ms) = line.strip_prefix("wait ") {
        std::thread::sleep(Duration::from_millis(ms.trim().parse().unwrap_or(0)));
        return Some("ok".to_owned());
    }
    let (reply, answer) = mpsc::channel();
    proxy.send_event(UserEvent::Control(line.to_owned(), reply)).ok()?;
    Some(answer.recv_timeout(Duration::from_secs(30)).unwrap_or_else(|_| "error: no answer".into()))
}

#[cfg(unix)]
fn serve(stream: UnixStream, proxy: &EventLoopProxy<UserEvent>) {
    let Ok(mut out) = stream.try_clone() else { return };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(reply) = ask(proxy, line) else { return };
        if writeln!(out, "{reply}").is_err() {
            return;
        }
    }
}
