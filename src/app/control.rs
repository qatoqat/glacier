//! Commands from the control socket (see `crate::control`), carried out on the main window.

use super::App;
use crate::pane::Hotkey;
use ruffle_core::external::Value;
use ruffle_core::PlayerEvent;
use ruffle_core::events::{
    KeyDescriptor, KeyLocation, LogicalKey, MouseButton, MouseWheelDelta, NamedKey, PhysicalKey, TextControlCode,
};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use winit::event::{ElementState, MouseButton as WinitButton, WindowEvent};
#[cfg(feature = "devtools")]
use winit::event::{DeviceId, Touch, TouchPhase};

impl App {
    /// Shows the padlock as the input lock stands (hidden without the control socket).
    pub(super) fn show_lock(&self) {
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
    fn over_lock(&self) -> bool {
        let (Some([x, y, w, h]), Some(main)) = (self.lock_area, &self.main) else { return false };
        if main.overlay.is_some() {
            return false;
        }
        let Some(mut player) = main.player() else { return false };
        let (left, top) = player.stage_to_viewport(x, y);
        let (right, bottom) = player.stage_to_viewport(x + w, y + h);
        let scale = main.surface.supersample().scale;
        let (px, py) = (self.pointer.0 * scale, self.pointer.1 * scale);
        (left..=right).contains(&px) && (top..=bottom).contains(&py)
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
                main.point(x, y);
                main.send(PlayerEvent::MouseDown { x, y, button, index: None });
                main.send(PlayerEvent::MouseUp { x, y, button });
                ok()
            }
            ("down", Some((x, y))) => {
                main.point(x, y);
                main.send(PlayerEvent::MouseDown { x, y, button, index: None });
                ok()
            }
            ("up", Some((x, y))) => {
                main.point(x, y);
                main.send(PlayerEvent::MouseUp { x, y, button });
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
                main.send(PlayerEvent::MouseWheel { delta: MouseWheelDelta::Lines(numbers[0]) });
                ok()
            }
            ("type", _) => {
                for c in rest.chars() {
                    let key = descriptor(PhysicalKey::Unknown, LogicalKey::Character(c));
                    main.send(PlayerEvent::KeyDown { key });
                    main.send(PlayerEvent::TextInput { codepoint: c });
                    main.send(PlayerEvent::KeyUp { key });
                }
                ok()
            }
            ("key", _) => return self.control_key(rest.trim(), reply),
            #[cfg(feature = "devtools")]
            ("record", _) => {
                // record DIR X Y W H SECONDS [FPS]: region of every frame drawn, as numbered PNGs.
                let a: Vec<&str> = rest.split_whitespace().collect();
                let num = |i: usize| a.get(i).and_then(|v| v.parse::<f64>().ok());
                match (a.first(), num(1), num(2), num(3), num(4), num(5)) {
                    (Some(dir), Some(x), Some(y), Some(w), Some(h), Some(secs)) => {
                        let dir = PathBuf::from(dir);
                        if let Err(e) = std::fs::create_dir_all(&dir) {
                            let _ = reply.send(format!("error: {e}"));
                            return;
                        }
                        main.surface.record(dir, (x as u32, y as u32, w as u32, h as u32), secs, num(6).unwrap_or(0.0), reply);
                        main.redraw();
                        return;
                    }
                    _ => "error: record DIR X Y W H SECONDS [FPS]".into(),
                }
            }
            ("shot", _) if !rest.trim().is_empty() => {
                // Answered by the renderer once the frame is drawn.
                main.surface.capture(PathBuf::from(rest.trim()), reply);
                main.redraw();
                return;
            }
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
                format!("ok {}", crate::fonts::cursor_name())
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
            #[cfg(feature = "devtools")]
            ("trace", _) if !rest.trim().is_empty() => {
                ruffle_core::inspect::trace_start(rest.trim());
                ok()
            }
            #[cfg(feature = "devtools")]
            ("trace-dump", _) if !rest.trim().is_empty() => {
                let lines = ruffle_core::inspect::trace_take();
                match std::fs::write(rest.trim(), lines.join("\n")) {
                    Ok(()) => format!("ok {} draws", lines.len()),
                    Err(e) => format!("error: {e}"),
                }
            }
            #[cfg(feature = "devtools")]
            ("gc-pacing", _) if numbers.len() == 2 => match main.player() {
                Some(mut player) => {
                    player.set_gc_pacing(numbers[0], numbers[1]);
                    ok()
                }
                None => "error: no movie".into(),
            },
            #[cfg(feature = "devtools")]
            ("marks", _) if !rest.trim().is_empty() => {
                let text = rest.trim();
                ruffle_core::inspect::marks((text != "off").then_some(text));
                ok()
            }
            // Where the heap goes: live GC objects, then glibc's view (bytes in use, free bytes it
            // still holds, mmapped chunks, arena size). All in KiB.
            #[cfg(feature = "devtools")]
            ("mem", _) => {
                let gc = main.player().map(|p| p.gc_object_count()).unwrap_or(0);
                #[cfg(target_os = "linux")]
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
                #[cfg(all(target_os = "linux", not(feature = "mimalloc")))]
                let malloc = {
                    let (used, resident) = crate::small_alloc::stats();
                    format!("{malloc} small_used={} small_resident={}", used >> 10, resident >> 10)
                };
                format!("ok gc_objects={gc}{malloc}")
            }
            // Size-class pages by class: size, live blocks, resident pages.
            #[cfg(all(feature = "devtools", target_os = "linux", not(feature = "mimalloc")))]
            ("small", _) => match crate::small_alloc::classes() {
                Some(classes) => {
                    let list: Vec<String> =
                        classes.iter().map(|(bucket, size, live, pages, fill)| format!("{bucket}.{size}:{live}/{pages}{fill:?}")).collect();
                    format!("ok {}", list.join(" "))
                }
                None => "error: not enabled".into(),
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
            #[cfg(all(feature = "memprof", target_os = "linux", not(feature = "mimalloc")))]
            ("heapwalk", _) if !rest.trim().is_empty() => match crate::memprof::heapwalk(rest.trim()) {
                Ok(summary) => format!("ok {summary}"),
                Err(e) => format!("error: {e}"),
            },
            #[cfg(feature = "memprof")]
            ("memprof", _) if !rest.trim().is_empty() => match crate::memprof::dump(rest.trim()) {
                Ok(summary) => format!("ok {summary}"),
                Err(e) => format!("error: {e}"),
            },
            #[cfg(feature = "devtools")]
            ("gc", _) => match main.player() {
                Some(mut player) => {
                    player.collect_all();
                    ok()
                }
                None => "error: no movie".into(),
            },
            #[cfg(feature = "devtools")]
            ("find", _) if !rest.trim().is_empty() => match main.shown() {
                Some(mut player) => match ruffle_core::inspect::search(&mut player, rest.trim()) {
                    Some((path, children)) => format!("ok {path} children={children}"),
                    None => "ok none".into(),
                },
                None => "error: no movie".into(),
            },
            #[cfg(feature = "devtools")]
            ("hovered", _) => match main.shown() {
                Some(mut player) => format!("ok {}", ruffle_core::inspect::hovered(&mut player).as_deref().unwrap_or("none")),
                None => "error: no movie".into(),
            },
            #[cfg(feature = "devtools")]
            ("walk", _) => match main.shown() {
                Some(mut player) => {
                    let mut args = rest.split_whitespace();
                    let file = args.next().unwrap_or("/dev/null").to_owned();
                    let depth = args.next().and_then(|d| d.parse().ok()).unwrap_or(99);
                    let (line, text) = ruffle_core::inspect::walk(&mut player, depth);
                    let _ = std::fs::write(&file, text);
                    format!("ok {line}")
                }
                None => "error: no movie".into(),
            },
            #[cfg(feature = "devtools")]
            ("tree", _) | ("props", _) => {
                let mut args = rest.split_whitespace();
                let file = args.next().unwrap_or_default().to_owned();
                let path = args.next().unwrap_or_default();
                let extra = args.next().unwrap_or_default();
                let Some(mut player) = main.shown() else {
                    let _ = reply.send("error: no movie".into());
                    return;
                };
                let text = if command == "tree" {
                    ruffle_core::inspect::tree(&mut player, path, extra.parse().unwrap_or(2))
                } else {
                    ruffle_core::inspect::props(&mut player, path, extra)
                };
                match text.and_then(|t| std::fs::write(&file, &t).map(|_| t.lines().count()).map_err(|e| e.to_string())) {
                    Ok(lines) => format!("ok {lines} lines"),
                    Err(e) => format!("error: {e}"),
                }
            }
            #[cfg(feature = "devtools")]
            ("send", _) if !rest.trim().is_empty() => {
                // A game packet, as the client would send it (a NUL ends it).
                let mut data = rest.trim().as_bytes().to_vec();
                data.push(0);
                match crate::navigator::INJECT.lock().expect("inject lock").as_ref() {
                    Some(sender) if sender.try_send(data).is_ok() => ok(),
                    _ => "error: no game socket".into(),
                }
            }
            #[cfg(feature = "devtools")]
            ("movies", _) if !rest.trim().is_empty() => match main.shown() {
                Some(mut player) => {
                    let text = ruffle_core::inspect::movies(&mut player);
                    match std::fs::write(rest.trim(), &text) {
                        Ok(()) => format!("ok {}", text.lines().next().unwrap_or_default()),
                        Err(e) => format!("error: {e}"),
                    }
                }
                None => "error: no movie".into(),
            },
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
            // mp-return [COMMAND]: the game's returnToClubPenguin.
            #[cfg(feature = "devtools")]
            ("mp-return", _) => {
                let command = Some(rest.trim().to_owned()).filter(|c| !c.is_empty());
                let _ = self.proxy.send_event(super::UserEvent::ReturnToCp(command));
                ok()
            }
            // Which movie shows, whether a launch waits for its session, and how often each movie
            // has been advanced.
            #[cfg(feature = "devtools")]
            ("mp-state", _) => format!(
                "ok shown={} launching={} client_ticks={} game_ticks={}",
                if main.overlay.is_some() { "game" } else { "client" },
                if self.game.is_some() { "yes" } else { "no" },
                main.ticks.0,
                main.ticks.1,
            ),
            ("maximize", _) => {
                main.window.set_maximized(true);
                ok()
            }
            // Resizes the window: "resize 950x423".
            ("resize", _) => match rest.trim().split_once('x').and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))) {
                Some((w, h)) => {
                    main.window.set_maximized(false);
                    // Some desktops take the size at once, with no Resized event.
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
            // Partial redraw since the start: frames whole, in part, skipped; parts' total share
            // of the frame in thousandths; frames a check (GLACIER_DAMAGE_VERIFY) found wrong;
            // then how many skipped frames were not shown at all (no present).
            ("damage", _) => format!(
                "ok {:?} unshown {}",
                ruffle_render_wgpu::damage::stats(),
                ruffle_render_wgpu::damage::skipped()
            ),
            // Shape meshes since the start (see ruffle_core::background_tessellation::stats).
            ("tess", _) => format!("ok {:?}", ruffle_core::background_tessellation::stats()),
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
            let (physical, code) = match letter {
                "a" => (PhysicalKey::KeyA, TextControlCode::SelectAll),
                "c" => (PhysicalKey::KeyC, TextControlCode::Copy),
                "v" => (PhysicalKey::KeyV, TextControlCode::Paste),
                "x" => (PhysicalKey::KeyX, TextControlCode::Cut),
                _ => {
                    let _ = reply.send(format!("error: no key {name:?}"));
                    return;
                }
            };
            let Some(main) = &mut self.main else { return };
            let ctrl = descriptor(PhysicalKey::ControlLeft, LogicalKey::Named(NamedKey::Control));
            let key = descriptor(physical, LogicalKey::Character(letter.chars().next().unwrap_or('a')));
            main.send(PlayerEvent::KeyDown { key: ctrl });
            main.send(PlayerEvent::KeyDown { key });
            main.send(PlayerEvent::TextControl { code });
            main.send(PlayerEvent::KeyUp { key });
            main.send(PlayerEvent::KeyUp { key: ctrl });
            let _ = reply.send(ok());
            return;
        }
        let (physical, named, text) = match name {
            "Enter" => (PhysicalKey::Enter, NamedKey::Enter, Some(TextControlCode::Enter)),
            "Tab" => (PhysicalKey::Tab, NamedKey::Tab, None),
            "Escape" => (PhysicalKey::Escape, NamedKey::Escape, None),
            "Backspace" => (PhysicalKey::Backspace, NamedKey::Backspace, Some(TextControlCode::Backspace)),
            "Delete" => (PhysicalKey::Delete, NamedKey::Delete, Some(TextControlCode::Delete)),
            "Left" => (PhysicalKey::ArrowLeft, NamedKey::ArrowLeft, Some(TextControlCode::MoveLeft)),
            "Right" => (PhysicalKey::ArrowRight, NamedKey::ArrowRight, Some(TextControlCode::MoveRight)),
            "Up" => (PhysicalKey::ArrowUp, NamedKey::ArrowUp, None),
            "Down" => (PhysicalKey::ArrowDown, NamedKey::ArrowDown, None),
            "Space" => {
                return self.control("type  ", reply);
            }
            _ => {
                let _ = reply.send(format!("error: no key {name:?}"));
                return;
            }
        };
        let Some(main) = &mut self.main else { return };
        let key = descriptor(physical, LogicalKey::Named(named));
        main.send(PlayerEvent::KeyDown { key });
        if let Some(code) = text {
            main.send(PlayerEvent::TextControl { code });
        }
        main.send(PlayerEvent::KeyUp { key });
        let _ = reply.send(ok());
    }
}

fn descriptor(physical_key: PhysicalKey, logical_key: LogicalKey) -> KeyDescriptor {
    KeyDescriptor { physical_key, logical_key, key_location: KeyLocation::Standard }
}

fn ok() -> String {
    "ok".into()
}
