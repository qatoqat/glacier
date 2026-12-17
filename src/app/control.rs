//! Commands from the control socket (see `crate::control`), carried out on the main window.

use super::App;
use crate::pane::Hotkey;
use crate::engine::Value;
use seaweed_embed::core::input::key;
use seaweed_embed::core::text_input::TextControl;
use seaweed_embed::{InputEvent, MouseButton};
use std::sync::mpsc::Sender;
use winit::event::{ElementState, MouseButton as WinitButton, WindowEvent};
#[cfg(feature = "devtools")]
use winit::event::{DeviceId, Touch, TouchPhase};

impl App {
    /// Shows the padlock as the input lock stands (hidden without the control socket).
    pub(super) fn show_lock(&mut self) {
        let state = match self.input_lock {
            None => "off",
            Some(true) => "locked",
            Some(false) => "unlocked",
        };
        self.game_call("glacier_lock", vec![Value::String(state.into())]);
    }

    /// Whether the desktop's `event` is kept from the movie by the input lock: all its input,
    /// so the movie doesn't even see the pointer move. A click on the padlock unlocks, handled
    /// here as the movie never gets it.
    pub(super) fn locked_out(&mut self, event: &WindowEvent) -> bool {
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.pointer = (position.x, position.y);
        }
        if self.input_lock != Some(true) {
            return false;
        }
        match event {
            WindowEvent::MouseInput { state: ElementState::Released, button: WinitButton::Left, .. }
                if self.over_lock() =>
            {
                self.toggle_lock();
                true
            }
            WindowEvent::CursorMoved { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::CursorEntered { .. }
            | WindowEvent::CursorLeft { .. }
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::Ime(_) => true,
            _ => false,
        }
    }

    pub(super) fn toggle_lock(&mut self) {
        self.input_lock = self.input_lock.map(|locked| !locked);
        self.show_lock();
    }

    /// Whether the pointer is on the padlock, which a multiplayer game covers.
    fn over_lock(&mut self) -> bool {
        let Some([x, y, w, h]) = self.lock_area else { return false };
        if self.main.as_ref().is_some_and(|main| main.overlay.is_some()) {
            return false;
        }
        let pointer = self.pointer;
        let Some(session) = self.main.as_mut().and_then(|m| m.session()) else { return false };
        let (px, py) = session.window_to_stage(pointer.0, pointer.1);
        let (px, py) = (f64::from(px), f64::from(py));
        (x..=x + w).contains(&px) && (y..=y + h).contains(&py)
    }

    pub(super) fn control(&mut self, line: &str, reply: Sender<String>) {
        let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
        let numbers: Vec<f64> = rest.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        let point = match numbers[..] {
            [x, y, ..] => Some((x, y)),
            _ => None,
        };
        let button = if rest.ends_with("right") { MouseButton::Right } else { MouseButton::Left };
        let Some(main) = &mut self.main else {
            let _ = reply.send("error: no window".into());
            return;
        };
        let answer = match (command, point) {
            ("move", Some((x, y))) => {
                main.point(x, y);
                ok()
            }
            ("click", Some((x, y))) => {
                main.button(x, y, button, true);
                main.button(x, y, button, false);
                ok()
            }
            ("down", Some((x, y))) => {
                main.button(x, y, button, true);
                ok()
            }
            ("up", Some((x, y))) => {
                main.button(x, y, button, false);
                ok()
            }
            // touch X Y FINGER down|move|up
            #[cfg(feature = "devtools")]
            ("touch", Some((x, y))) => {
                let phase = match rest.rsplit(' ').next() {
                    Some("down") => TouchPhase::Started,
                    Some("move") => TouchPhase::Moved,
                    _ => TouchPhase::Ended,
                };
                let id = numbers.get(2).map_or(0, |id| *id as u64);
                main.input(WindowEvent::Touch(Touch { device_id: DeviceId::dummy(), phase, location: (x, y).into(), force: None, id }));
                ok()
            }
            ("wheel", _) if !numbers.is_empty() => {
                main.send(InputEvent::Wheel(numbers[0] as f32));
                ok()
            }
            ("type", _) => {
                for c in rest.chars() {
                    let code = key::from_char(c);
                    main.send(InputEvent::KeyDown { code, char: Some(c) });
                    main.send(InputEvent::Text(c));
                    main.send(InputEvent::KeyUp { code, char: Some(c) });
                }
                ok()
            }
            ("key", _) => return self.control_key(rest.trim(), reply),
            ("shot", _) if !rest.trim().is_empty() => match main.session() {
                Some(session) => {
                    let target = session.capture();
                    match save_png(&target, std::path::Path::new(rest.trim())) {
                        Ok(()) => format!("ok {}x{}", target.width, target.height),
                        Err(e) => format!("error: {e}"),
                    }
                }
                None => "error: no movie".into(),
            },
            ("set", _) if rest.contains(' ') => {
                let (key, value) = rest.trim().split_once(' ').unwrap_or_default();
                let value = value.parse::<f64>().map_or_else(|_| Value::String(value.to_owned()), Value::Number);
                let value = match value.clone() {
                    Value::String(v) if v == "true" || v == "false" => Value::Bool(v == "true"),
                    other => other,
                };
                if self.settings.lock().expect("settings lock").set(key, &value) {
                    self.apply_settings();
                    ok()
                } else {
                    format!("error: no setting {key:?} = {value:?}")
                }
            }
            ("lock", _) if matches!(rest.trim(), "on" | "off") => {
                let on = rest.trim() == "on";
                if self.input_lock.is_some_and(|locked| locked != on) {
                    self.toggle_lock();
                }
                ok()
            }
            #[cfg(feature = "devtools")]
            ("cursor", Some((x, y))) => {
                main.point(x, y);
                let _ = main.tick();
                match main.session() {
                    Some(s) => format!("ok {}", crate::fonts::cursor_name(s.player.stage_ref().input.cursor)),
                    None => "error: no movie".into(),
                }
            }
            #[cfg(feature = "devtools")]
            ("connect", _) => match self.servers.iter().position(|s| s.name == rest.trim()) {
                Some(i) => {
                    let _ = self.proxy.send_event(super::UserEvent::ConnectIndex(i));
                    ok()
                }
                None => format!("error: no server {:?}", rest.trim()),
            },
            #[cfg(feature = "devtools")]
            ("joined", _) => format!("ok {}", if crate::quick_join::joined() { "yes" } else { "no" }),
            // What the media cache did this run (requests, 304s, checks ahead).
            ("cache", _) => format!("ok {}", crate::media_cache::counts()),
            // Where the heap goes: glibc's view (bytes in use, free bytes it still holds,
            // mmapped chunks, arena size). All in KiB.
            #[cfg(feature = "devtools")]
            ("mem", _) => {
                #[cfg(target_os = "linux")]
                // SAFETY: mallinfo2 only reads the allocator's counters.
                let m = unsafe { libc::mallinfo2() };
                #[cfg(target_os = "linux")]
                let malloc = format!(
                    " malloc_used={} malloc_free={} mmapped={} arena={}",
                    (m.uordblks + m.hblkhd) >> 10,
                    m.fordblks >> 10,
                    m.hblkhd >> 10,
                    m.arena >> 10
                );
                #[cfg(not(target_os = "linux"))]
                let malloc = String::new();
                let (used, resident) = seaweed_alloc::stats();
                format!("ok{malloc} small_used={} small_resident={}", used >> 10, resident >> 10)
            }
            // The engine's heap numbers (objects of both VMs, display objects) as JSON.
            #[cfg(feature = "devtools")]
            ("heap", _) => match main.session() {
                Some(s) => format!("ok {}", s.player.heap_stats()),
                None => "error: no movie".into(),
            },
            // memprof PATH: the sampled live heap by call stack (glacier-testkit/memprof-report.py);
            // heapwalk PATH: where the main arena's free bytes are.
            #[cfg(all(feature = "memprof", not(feature = "mimalloc")))]
            ("memprof", _) | ("heapwalk", _) if !rest.trim().is_empty() => {
                let done = if command == "memprof" { crate::memprof::dump(rest.trim()) } else { crate::memprof::heapwalk(rest.trim()) };
                match done {
                    Ok(summary) => format!("ok {summary}"),
                    Err(e) => format!("error: {e}"),
                }
            }
            // glibc's per-arena report (XML: sizes of free chunks by bin, mmapped chunks) to a file.
            #[cfg(all(feature = "devtools", target_os = "linux", not(feature = "mimalloc")))]
            ("malloc-info", _) if !rest.trim().is_empty() => {
                let path = std::ffi::CString::new(rest.trim()).unwrap_or_default();
                // SAFETY: fopen/malloc_info/fclose on a file this call opens and closes.
                let done = unsafe {
                    let f = libc::fopen(path.as_ptr(), c"w".as_ptr());
                    !f.is_null() && libc::malloc_info(0, f) == 0 && libc::fclose(f) == 0
                };
                if done { ok() } else { "error: malloc_info failed".into() }
            }
            // malloc_trim now (the background one runs every 10 s).
            #[cfg(all(feature = "devtools", target_os = "linux", not(feature = "mimalloc")))]
            ("trim", _) => {
                // SAFETY: malloc_trim only releases free memory back to the system.
                let released = unsafe { libc::malloc_trim(0) };
                format!("ok released={released}")
            }
            // whyalive FILE PATTERN [MAX]: after an AS3 collection, the reference chains that
            // keep live objects whose class name contains PATTERN alive (leaks).
            #[cfg(feature = "devtools")]
            ("whyalive", _) => {
                let mut args = rest.split_whitespace();
                let (Some(file), Some(pattern)) = (args.next(), args.next()) else {
                    let _ = reply.send("error: whyalive FILE PATTERN [MAX]".into());
                    return;
                };
                let max = args.next().and_then(|m| m.parse().ok()).unwrap_or(20);
                match main.session() {
                    Some(s) => {
                        let chains = s.player.why_alive(pattern, max);
                        match std::fs::write(file, chains.join("\n")) {
                            Ok(()) => format!("ok {} chains", chains.len()),
                            Err(e) => format!("error: {e}"),
                        }
                    }
                    None => "error: no movie".into(),
                }
            }
            // Frees everything unreachable in both VMs now (before measuring memory).
            #[cfg(feature = "devtools")]
            ("gc", _) => match main.session() {
                Some(s) => {
                    s.player.collect_garbage();
                    ok()
                }
                None => "error: no movie".into(),
            },
            // The path of the object under the mouse that takes it ("ok none").
            #[cfg(feature = "devtools")]
            ("hovered", _) => match main.session() {
                Some(s) => match s.player.hovered_object() {
                    Some(id) => format!("ok {} #{id}", s.player.object_path(id)),
                    None => "ok none".into(),
                },
                None => "error: no movie".into(),
            },
            // walk FILE [DEPTH]: the whole display tree, one object a line (path, kind, class,
            // visibility, stage bounds, text); the reply counts objects and visible ones.
            #[cfg(feature = "devtools")]
            ("walk", _) => match main.session() {
                Some(s) => {
                    let mut args = rest.split_whitespace();
                    let file = args.next().unwrap_or("/dev/null").to_owned();
                    let depth = args.next().and_then(|d| d.parse().ok()).unwrap_or(99);
                    match s.player.display_tree(None, depth) {
                        Ok(tree) => {
                            let (mut lines, mut shown) = (Vec::new(), 0);
                            walk_lines(&tree, "", true, &mut lines, &mut shown);
                            let count = lines.len();
                            match std::fs::write(&file, lines.join("\n")) {
                                Ok(()) => format!("ok {count} objects, {shown} visible"),
                                Err(e) => format!("error: {e}"),
                            }
                        }
                        Err(e) => format!("error: {e}"),
                    }
                }
                None => "error: no movie".into(),
            },
            // movies FILE: the movies loaded by script (URL, AS3, released, bytes) as JSON.
            #[cfg(feature = "devtools")]
            ("movies", _) if !rest.trim().is_empty() => match main.session() {
                Some(s) => {
                    let movies = s.player.loaded_movies();
                    let (all, held) = match &movies {
                        serde_json::Value::Array(a) => (a.len(), a.iter().filter(|m| m["released"] == false).count()),
                        _ => (0, 0),
                    };
                    match std::fs::write(rest.trim(), movies.to_string()) {
                        Ok(()) => format!("ok {all} movies, {held} held"),
                        Err(e) => format!("error: {e}"),
                    }
                }
                None => "error: no movie".into(),
            },
            // trace-dump FILE: the draw commands of the frame shown last, one a line.
            #[cfg(feature = "devtools")]
            ("trace-dump", _) if !rest.trim().is_empty() => match main.session() {
                Some(s) => {
                    let lines: Vec<String> = s.shown_commands().iter().map(|c| format!("{c:?}")).collect();
                    match std::fs::write(rest.trim(), lines.join("\n")) {
                        Ok(()) => format!("ok {} draws", lines.len()),
                        Err(e) => format!("error: {e}"),
                    }
                }
                None => "error: no movie".into(),
            },
            #[cfg(feature = "devtools")]
            ("marks", _) | ("trace", _) => "error: not on seaweed (Ruffle's draw marks); see trace-dump".into(),
            // The path of the first display object so named (seaweed's avm1_view), and its
            // number of children.
            #[cfg(feature = "devtools")]
            ("find", _) if !rest.trim().is_empty() => match main.session() {
                Some(s) => match s.player.avm1_view("find", &["".into(), rest.trim().into()]) {
                    Value::String(path) => {
                        let children = match s.player.avm1_view("children", &[path.clone().into()]) {
                            Value::List(l) => l.len(),
                            _ => 0,
                        };
                        format!("ok {path} children={children}")
                    }
                    _ => "ok none".into(),
                },
                None => "error: no movie".into(),
            },
            // tree FILE [DEPTH]: the display tree as JSON (seaweed's debugger view);
            // props FILE PATH [DEPTH]: a script object (`root.a.b`, `_root.a`, a class name).
            #[cfg(feature = "devtools")]
            ("tree", _) | ("props", _) => {
                let mut args = rest.split_whitespace();
                let file = args.next().unwrap_or_default().to_owned();
                let Some(s) = main.session() else {
                    let _ = reply.send("error: no movie".into());
                    return;
                };
                let json = if command == "tree" {
                    let depth = args.next().and_then(|d| d.parse().ok()).unwrap_or(4);
                    s.player.display_tree(None, depth)
                } else {
                    let path = args.next().unwrap_or_default();
                    let depth = args.next().and_then(|d| d.parse().ok()).unwrap_or(2);
                    s.player.inspect(path, depth)
                };
                match json.map(|j| j.to_string()).and_then(|t| std::fs::write(&file, &t).map(|_| t.len()).map_err(|e| e.to_string())) {
                    Ok(bytes) => format!("ok {bytes} bytes"),
                    Err(e) => format!("error: {e}"),
                }
            }
            #[cfg(feature = "devtools")]
            ("send", _) if !rest.trim().is_empty() => {
                // A game packet, as the client would send it (a NUL ends it).
                let mut data = rest.trim().as_bytes().to_vec();
                data.push(0);
                match crate::navigator::INJECT.lock().expect("inject lock").as_ref() {
                    Some(sender) if sender.try_send(seaweed_embed::net::Outgoing::Data(data)).is_ok() => ok(),
                    _ => "error: no game socket".into(),
                }
            }
            // mp-launch SESSION [SERVER] JSON: the client's launchMPGame with the JSON details,
            // played with the saved SERVER's settings (else the current one's). SESSION is where
            // the session is asked for ("-": the server's own site), or token:TEXT for that one.
            #[cfg(feature = "devtools")]
            ("mp-launch", _) => {
                let (session, rest) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
                let (name, json) = rest.split_at(rest.find('{').unwrap_or(rest.len()));
                let server = match name.trim() {
                    "" => self.current.clone(),
                    name => self.servers.iter().find(|s| s.name == name).cloned(),
                };
                match (serde_json::from_str::<serde_json::Value>(json), server) {
                    (Ok(json), Some(server)) => {
                        let session = (session != "-").then_some(session);
                        self.launch_game(&crate::mp::from_json(&json), Some(&server), session);
                        ok()
                    }
                    (Err(e), _) => format!("error: details: {e}"),
                    (_, None) => format!("error: no server {:?}", name.trim()),
                }
            }
            // mp-return [COMMAND]: the game's returnToClubPenguin (nothing without a game).
            #[cfg(feature = "devtools")]
            ("mp-return", _) => {
                let command = Some(rest.trim().to_owned()).filter(|c| !c.is_empty());
                let _ = self.proxy.send_event(super::UserEvent::GameOver(self.playing.unwrap_or(0), command));
                ok()
            }
            // Which movie shows, whether a launch waits for its session, whether the client is
            // hidden, and how often each movie has been advanced (and run its frames).
            #[cfg(feature = "devtools")]
            ("mp-state", _) => {
                let launching = self.game.is_some();
                let Some(main) = &mut self.main else { return };
                let (shown, ticks) = (if main.overlay.is_some() { "game" } else { "client" }, main.ticks);
                let client = main.active.as_ref().map(|a| (a.session.hidden(), a.session.player.ticks()));
                let game_frames = main.overlay.as_ref().map_or(0, |a| a.session.player.ticks());
                let (hidden, client_frames) = client.unwrap_or_default();
                format!(
                    "ok shown={shown} launching={} client_hidden={hidden} client_ticks={} game_ticks={} client_frames={client_frames} game_frames={game_frames}",
                    if launching { "yes" } else { "no" },
                    ticks.0,
                    ticks.1,
                )
            }
            ("maximize", _) => {
                main.window.set_maximized(true);
                ok()
            }
            // Resizes the window: "resize 950x423".
            ("resize", _) => match rest.trim().split_once('x').and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))) {
                Some((w, h)) => {
                    main.window.set_maximized(false);
                    // Applied at once on some platforms, with no Resized event.
                    if let Some(size) = main.window.request_inner_size(winit::dpi::PhysicalSize::new(w, h)) {
                        main.resize(size);
                    }
                    ok()
                }
                None => "error: resize WIDTHxHEIGHT".into(),
            },
            ("size", _) => {
                let size = main.window.inner_size();
                format!("ok {}x{}", size.width, size.height)
            }
            ("stats", _) if self.stats.enabled => format!("ok {}", self.stats.last.replace('\n', " | ")),
            ("stats", _) => "error: stats are off (key F3)".into(),
            // The last full second of the session: ticks, frames, the share of the window drawn
            // again, CPU or GPU.
            ("damage", _) => match main.session() {
                Some(s) => {
                    let sec = s.last_second();
                    format!(
                        "ok ticks={} frames={} redrawn={:.3} gpu={} tick_ms={:.2} draw_ms={:.2}",
                        sec.ticks,
                        sec.frames,
                        sec.redrawn / f64::from(sec.frames.max(1)),
                        sec.on_gpu,
                        sec.tick_time.as_secs_f64() * 1000.0 / f64::from(sec.ticks.max(1)),
                        sec.render_time.as_secs_f64() * 1000.0 / f64::from(sec.frames.max(1))
                    )
                }
                None => "error: no movie".into(),
            },
            _ => format!("error: can't do {line:?}"),
        };
        let _ = reply.send(answer);
    }

    fn control_key(&mut self, name: &str, reply: Sender<String>) {
        let hotkey = match name {
            "F2" => Some(Hotkey::Menu),
            "F3" => Some(Hotkey::Stats),
            "F4" => Some(Hotkey::Redraws),
            #[cfg(feature = "devtools")]
            "F9" => Some(Hotkey::Marks),
            "F11" => Some(Hotkey::Fullscreen),
            "F12" => Some(Hotkey::Settings),
            "ctrl+l" => Some(Hotkey::Launcher),
            _ => None,
        };
        if let Some(hotkey) = hotkey {
            self.hotkey(hotkey);
            let _ = reply.send(ok());
            return;
        }
        if let Some(letter) = name.strip_prefix("ctrl+") {
            let control = match letter {
                "a" => TextControl::SelectAll,
                "c" => TextControl::Copy,
                "v" => TextControl::Paste,
                "x" => TextControl::Cut,
                _ => {
                    let _ = reply.send(format!("error: no key {name:?}"));
                    return;
                }
            };
            let Some(main) = &mut self.main else { return };
            let c = letter.chars().next().unwrap_or('a');
            let code = key::from_char(c.to_ascii_uppercase());
            main.send(InputEvent::KeyDown { code: key::CONTROL, char: None });
            main.send(InputEvent::KeyDown { code, char: Some(c) });
            main.send(InputEvent::TextControl(control));
            main.send(InputEvent::KeyUp { code, char: Some(c) });
            main.send(InputEvent::KeyUp { code: key::CONTROL, char: None });
            let _ = reply.send(ok());
            return;
        }
        let (code, char, text) = match name {
            "Enter" => (key::ENTER, Some('\r'), Some(TextControl::Enter)),
            "Tab" => (key::TAB, Some('\t'), None),
            "Escape" => (key::ESCAPE, Some('\u{1b}'), None),
            "Backspace" => (key::BACKSPACE, Some('\u{8}'), Some(TextControl::Backspace)),
            "Delete" => (key::DELETE, Some('\u{7f}'), Some(TextControl::Delete)),
            "Left" => (key::LEFT, None, Some(TextControl::MoveLeft)),
            "Right" => (key::RIGHT, None, Some(TextControl::MoveRight)),
            "Up" => (key::UP, None, None),
            "Down" => (key::DOWN, None, None),
            "Space" => {
                return self.control("type  ", reply);
            }
            // One printable key, pressed and let go without text input (the game's quick keys:
            // `key t` opens the snowball crosshair, `key d` dances).
            _ if name.chars().count() == 1 => {
                let c = name.chars().next().unwrap_or('a');
                (key::from_char(c), Some(c), None)
            }
            _ => {
                let _ = reply.send(format!("error: no key {name:?}"));
                return;
            }
        };
        let Some(main) = &mut self.main else { return };
        main.send(InputEvent::KeyDown { code, char });
        if let Some(control) = text {
            main.send(InputEvent::TextControl(control));
        }
        main.send(InputEvent::KeyUp { code, char });
        let _ = reply.send(ok());
    }
}

/// A frame (premultiplied RGBA over black) as an opaque PNG.
fn save_png(target: &seaweed_embed::Target, path: &std::path::Path) -> anyhow::Result<()> {
    let rgb: Vec<u8> = target.pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let image = image::RgbImage::from_raw(target.width, target.height, rgb).ok_or_else(|| anyhow::anyhow!("bad frame size"))?;
    image.save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}

fn ok() -> String {
    "ok".into()
}

/// `walk`: one line per display object of seaweed's display tree (path, kind, class, visible,
/// stage bounds, text), counting those shown (visible with all their parents).
#[cfg(feature = "devtools")]
fn walk_lines(nodes: &serde_json::Value, parent: &str, parent_shown: bool, lines: &mut Vec<String>, shown: &mut usize) {
    let Some(nodes) = nodes.as_array() else { return };
    for n in nodes {
        let id = n["id"].as_u64().unwrap_or_default();
        let name = n["name"].as_str().map_or_else(|| format!("#{id}"), str::to_owned);
        let path = if parent.is_empty() { name } else { format!("{parent}.{name}") };
        let visible = parent_shown && n["visible"].as_bool().unwrap_or(true);
        if visible {
            *shown += 1;
        }
        let bounds: Vec<String> = n["bounds"].as_array().map(|b| b.iter().map(|v| format!("{:.0}", v.as_f64().unwrap_or_default())).collect()).unwrap_or_default();
        let mut line = format!("{path} {} {} {} [{}]", n["kind"].as_str().unwrap_or("?"), n["class"].as_str().unwrap_or("-"), if visible { "shown" } else { "hidden" }, bounds.join(" "));
        if let Some(t) = n["text"].as_str() {
            line.push_str(&format!(" {:?}", t.chars().take(60).collect::<String>()));
        }
        lines.push(line);
        walk_lines(&n["children"], &path, visible, lines, shown);
    }
}
