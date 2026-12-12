# Glacier on seaweed

Branch `seaweed-swap` moves Glacier from its Ruffle fork (`../ruffle`) to seaweed
(`seaweed-core` and `seaweed-embed`, path dependencies on a seaweed checkout). This file is
the inventory of what Glacier took from Ruffle, what seaweed has for each, what this branch
uses, what is missing, and how to test it.

The seaweed side is on seaweed's branch `worktree-agent-a909d8ba7b2f2fd5e` (worktree
`../seaweed/.claude/worktrees/agent-a909d8ba7b2f2fd5e`). `Cargo.toml` points there; once that
branch is merged into seaweed's `main`, change the two paths to `../seaweed/crates/core` and
`../seaweed/crates/embed`.

Status words: **done** (seaweed has it and this branch uses it), **partial**, **missing**
(seaweed has nothing yet), **drop** (Ruffle-fork tuning not carried over).

## The player and its backends

| Ruffle (Glacier's fork) | Used in | seaweed | Status |
|---|---|---|---|
| `PlayerBuilder` (navigator, renderer, storage, ui, video, external interface, letterbox, quality), `Player` in `Arc<Mutex<_>>` | player.rs | `seaweed_embed::Session::new(window, swf, SessionOptions)`; the session owns the `Player` (one thread, no mutex), set up with `set_embedder`, `set_storage`, `set_fetcher`, `set_socket_host`, `set_movie_url`, `set_flashvars` | done |
| `fetch_root_movie(url, flashvars)` | player.rs | Glacier has the root SWF (prefetched, or its own file) and starts the session with it | done |
| `tick(dt)`, `time_til_next_frame`, `needs_render`, `render`, `set_is_playing` | pane.rs, app.rs | `Session::advance()` (due ticks; returns the next wake-up), `Session::redraw()` on `RedrawRequested`; a suspended app does not call `advance` | done |
| `set_viewport_dimensions`, `stage_to_viewport`, `movie_width`, `Letterbox::On`, `set_letterbox_color`, `set_background_color` | player.rs, pane.rs, app/control.rs | `Session::resized`, `stage_to_window`, `window_to_stage`, `set_letterbox(Some(rgba))` (bars drawn as shapes after the frame) | done |
| `set_stage_crop` (game border off) | settings.rs | `Session::set_crop` | done |
| `pinch_stage` | pane.rs, app.rs | `Session::pinch` | done (the stretched last frame while pinching is not; it redraws) |
| `handle_event(PlayerEvent::…)`, `set_mouse_in_stage`, key descriptors | pane.rs, keys.rs, app/control.rs | `Session::input(InputEvent::…)` in stage pixels; `seaweed_embed::keys::{flash_key, text_control}` | done |
| `WgpuRenderBackend`, `Descriptors`, the shared window surface (`surface.rs`), MSAA (`set_max_sample_count`) | player.rs, surface.rs, app.rs | `seaweed_embed::Renderer` (`RenderMode::{Cpu, Gpu, Auto}`): cpu-fast through softbuffer, seaweed-render-gpu on a wgpu surface, `Auto` moving between them by frame cost. Settings' renderer: software → Cpu, vulkan/opengl → Gpu (`WGPU_BACKEND=gl` for opengl), auto → Auto | done |
| Lanczos/tent supersampling (`lanczos.rs`, `*.wgsl`) | surface.rs | none (seaweed draws at window size; cpu-fast is analytically anti-aliased) | drop (setting ignored) |
| `ruffle_render_wgpu::damage` (stats, flashing redraws for F4, `SKIP_HIDDEN`, `SKIP_TINY_MOVES`) | stats.rs, detail.rs, settings.rs | seaweed's damage tracking is always on; F3's second level shows `Session::last_second()` (frames, share redrawn, draw and tick ms, CPU or GPU); F4 (and the settings window's switch) tints each area drawn again for a few frames (`Session::set_flash_redraws`) | done |
| `CpalAudioBackend`, `set_volume` | player.rs, app/settings.rs | seaweed-embed feature `audio` (seaweed-audio's `CpalOutput`), `Session::set_volume` | done |
| `set_sound_levels(rules, effects)` (music, ambience, effects levels) | app/settings.rs | `Player::set_sound_levels`: by the URL of the movie a sound plays in, as on Ruffle (`/music/` music, `/rooms/` ambience, the rest effects) | done (checked live: music, room sounds and interface sounds each silent at 0) |
| `SoftwareVideoBackend` | player.rs | seaweed-core's `video` feature | done |
| `set_quality` | settings.rs | `Session::set_quality` | done |
| `StorageBackend`: `DiskStorageBackend` wrapped by the encrypted `Saves`, `MemoryStorageBackend` | saves.rs, player.rs | `seaweed_core::external::Storage` (`.sol` bytes by Flash's host/path/name key, both VMs; AS2 data as AMF0 like Ruffle); `DiskStorage` is Ruffle's `<folder>/<key>.sol`, so existing saves read back; `Saves` seals it as before; `flush_shared_objects` when a movie goes | done (round trip covered by seaweed's tests; not yet seen with a real login) |

## ExternalInterface, modules and the AVM1 bridge

| Ruffle | Used in | seaweed | Status |
|---|---|---|---|
| `ExternalInterfaceProvider::call_method`, `external::Value` | external.rs, friends.rs, app.rs | `Embedder::external_call(cx, name, args)`, `ExtValue` (same variants) | done |
| `ExternalInterface::called_only_by(context, swf)` | external.rs | `ExternalCx::caller`: the module whose code called (by AVM2 domain or AS2 module root) and the movie URL; Glacier accepts its modules (ui, side_bar) and the root while it is the launcher | done |
| `on_callback_available`, `get_id` | external.rs | `Embedder::callback_added`, `object_id` | done |
| `call_internal_interface`, `call_if_exposed` | app.rs, pane.rs | `Player::call_callback` (AS3 closures; AS2 instance and method) | done |
| `load_stage_overlay(ui.swf)`, `reload_stage_overlay` | pane.rs, app.rs | `Player::load_module("ui", …)` once the movie ran a frame (AS3 layer over an AS2 movie, or the stage's top child); test builds `reload_module` | done |
| `load_module`, `unload_module` | pane.rs | `load_module`, `module_by_name`, `unload_module` (its callbacks, listeners and timers go with it) | done |
| `avm1_bridge::call` (`glacier_avm1`: find, children, info, set, call, copy, clear_copies, lift, focus, focused, view) | external.rs, modules/SideBar.as | `ExternalCx::avm1_view` (seaweed-core avm1_view.rs, same paths and answers); lifted objects drawn over the letterbox (`Player::render_lifted`, after the bars) | done (lifted objects are not picked before what is under them) |

## Navigation, loads and sockets

| Ruffle | Used in | seaweed | Status |
|---|---|---|---|
| `NavigatorBackend` (`ExternalNavigatorBackend` + `Rewriting`: media host rewrite, preloaded bodies, media cache, skipped modules, start screen reloads) | navigator.rs, player.rs | `Fetcher` through `seaweed_embed::net::HostFetcher`; `Routes` does the same on glacier's tokio runtime and replies from any thread | done |
| `navigate_to_url` (leaving the page reloads the client; links open in the browser) | navigator.rs | `Embedder::navigate` | done |
| `FutureSpawner`, `OwnedFuture`, `SuccessResponse`, `SwfBytes` (memory-mapped bodies) | player.rs, prefetch.rs, media_cache.rs | tokio tasks; bodies are `Vec<u8>` (`engine::SwfBytes` keeps the map until the engine copies it) | partial (seaweed holds a copy of each SWF) |
| `connect_socket`, `SocketAction`, `ConnectionState` | navigator.rs, websocket.rs | `SocketHost` through `seaweed_embed::net::HostSockets`: tokio TCP or the server's WebSocket proxy per `host:port` | done |
| `set_tls_roots`, `with_tls_roots` | android.rs, media_cache.rs | Glacier's reqwest with the phone's certificate authorities (`android::certificates`, `tls_certs_only`) | done |

## Fonts, text, clipboard, cursor

| Ruffle | seaweed | Status |
|---|---|---|
| `UiBackend::load_device_font` from the servers' font libraries (`FontUi`) | `seaweed_core::text::add_device_font_library(swf)`: a SWF's fonts stand for device fonts of their names (`_cpBurbankSmall` answers `cpBurbankSmall`), parsed when first asked | done |
| Clipboard (arboard) | Ctrl+V sends the system clipboard in (`InputEvent::Clipboard`), Ctrl+C/X copy the field's selection out | done |
| `MouseCursor` (arrow, hand, ibeam, grab) | arrow, hand (buttons, button-mode sprites, links) and I-beam (selectable text), in both VMs, and AS3 `Mouse.cursor`'s named cursors; Ruffle never shows grab either | done |
| `set_sharp_text` | `Session::set_sharp_text` (off by default in seaweed; Glacier's setting is on by default); a gliding text moves by whole pixels as one picture | done |

## Glacier's engine tuning in the Ruffle fork

| Ruffle fork | Status |
|---|---|
| `inexact` rows (partial redraw, skip hidden, skip tiny moves, lazy pipelines, no MSAA when supersampled) | drop: seaweed's own fast paths are always on (exact mode for testing). Settings > Misc keeps two rows that are glacier's own: releasing cached files' and code pages (`engine::inexact`) |
| Smooth motion (`set_smooth_motion`, `_hop`, `in_motion`, `set_smooth_frames`), eased puffles (`set_eased`), `set_young_glides`, `set_still_dancers`, `set_dance_frame`, `set_hide_new(_except)` | done, simplified: `Session::set_smooth_motion` with seaweed-core's motion.rs (app/settings.rs; not on the web yet). Not ported: a thrown snowball's first step waiting for its second, layers snapping together when a sibling jumps, a load's content hidden until it is placed |
| `set_gc_pacing`, `collect_all`, `gc_object_count` | drop |
| `alloc_hint` (Glacier's `small_alloc`), `background_tessellation::stats` | drop (`small_alloc.rs` is no longer built) |
| Memory work: NEAR_BITMAP_CACHE, freeing cacheAsBitmap textures, dropping meshes, freeing unreachable movie libraries | drop (seaweed's own memory model) |
| `inspect::{tree, props, search, hovered, walk, movies, orphan_classes, marks, trace}` | done except marks and orphan_classes: control `tree`, `props`, `find`, `hovered` (path of the object under the mouse), `walk FILE` (the display tree, one object a line), `movies FILE` (loaded movies, JSON), `trace-dump FILE` (the last frame's draw commands), `gc` (collects both VMs), `whyalive`; `seaweed mcp` and seaweed-embed's `headless` example cover the rest |

## Engine fixes the client needed (in seaweed)

Found by running the vanilla client offline with seaweed-embed's `headless` example:

- String methods converted and copied the whole string per call: as3corelib's JSON parser
  over the 5 MB of game configs took 48 s (the client then timed out and fell back to 30
  separate requests). Now under a second.
- `new EventDispatcher(target)` did not call its listeners (robotlegs contexts: the start
  module never started).
- An AVM1 movie loaded by an AS3 Loader did not get its URL's query string as root
  variables (load.swf's `connectionID`: the AS2/AS3 LocalConnection bridge never met).
- `Class[xmlList]` (an object as a property name) did not name the property by its string
  (the client's Enum lists were empty).

## Shells

| Glacier | Status |
|---|---|
| Desktop (Linux) | done: built (debug and release) and run offline (below). Windows: not built on this branch |
| Web (`web/`) | done: seaweed's web player (seaweed-web's `host`) with the launcher, in-game UI, settings, F3 stats, saves and WebSocket sockets; built and run offline in a headless browser (below) |
| Android (`android/`) | built: the desktop program on seaweed-embed in a NativeActivity, app id `com.qatoqat.glacier.seaweed` (beside Glacier on Ruffle); runs on the phone (below) |

## The 25 files that used Ruffle

| File | Change |
|---|---|
| Cargo.toml | Ruffle crates, wgpu and the `[patch]` sections replaced by seaweed-core and seaweed-embed (features `audio`); `inexact` and `devtools` no longer forward to Ruffle |
| main.rs | engine.rs added; keys, lanczos, surface, small_alloc out; log filter names seaweed_core |
| player.rs | one `Session` per movie with fetcher, sockets, embedder, storage, URL, flashvars, font libraries, traces collected |
| pane.rs | drives the session: advance, redraw, mouse coalescing, touch and pinch, release callbacks for modules, the UI and modules through `load_module`, hotkeys, clipboard |
| surface.rs, lanczos.rs, keys.rs, *.wgsl | removed |
| external.rs | `Embedder`; caller checks by module; `glacier_avm1` by `cx.avm1_view`; navigation |
| navigator.rs | `Routes`: `HostFetcher` and `HostSockets` callbacks (rewrite, preloaded, media cache, skips, TCP or WebSocket) |
| websocket.rs | reports `SocketEvent`s through a `Link` |
| saves.rs | `Storage` over `DiskStorage`, same sealing |
| fonts.rs | clipboard and cursor names only |
| engine.rs (new) | `Value` (seaweed's `ExtValue`), `SwfBytes`, glacier's own `inexact` rows |
| prefetch.rs, media_cache.rs, loader.rs | engine types; `swf` crate directly |
| app.rs, app/settings.rs, app/control.rs, app/buddies.rs, settings.rs, stats.rs, detail.rs, friends.rs | `Value`, the session instead of the player, renderer modes, stats from the session, control commands on seaweed input |
| small_alloc.rs | not built (small_alloc needs Ruffle's hints) |
| android.rs, android/ | the Android app on seaweed (below) |
| web/ | the web page on seaweed (below) |
| memprof.rs | feature `memprof`: samples around glibc's allocator (small_alloc's page split dropped) |

## Testing offline

`tools/seaweed-offline/`: `fake_cp.py` serves a vanilla media folder on 127.0.0.1:39080
(`servers.xml` pointing at itself, the play page's `services` and Friends files) and answers
the XMLSocket handshake on 39001/39002 (policy file, verChk, rndK; a login gets Houdini's
error 101, or with `FAKE_CP_ACCEPT=1` a guess at Houdini's answers up to joining Town).
`run.sh MEDIA_DIR` starts it and glacier with its own `GLACIER_HOME`, a control socket and
HTTP(S) outside 127.0.0.1 sent to a dead proxy; `ctl.py` sends control commands.

Seen working that way (release build, screenshots from the control socket's `shot`): the
launcher with the server's comic font, the settings window, F3 stats, the F2 menu in the
client's own window frame, the client's loading and login screens, typing, the login
handshake and the client's error dialog; with `FAKE_CP_ACCEPT=1` the server list, Town with
the player's penguin walking (the walk sent to the server), the side bar module moving the
dock beside the game in a wide window (lifted panels over the letterbox), "Remember me"
written encrypted under the same host and path as glacier on Ruffle and read back (the next
start shows the remembered penguin). Room SWFs also render standalone (`seaweed render`),
matching Glacier-on-Ruffle captures in content.

Measured there: login screen ~25 fps, ~4% CPU; Town ~20-27 fps, ~10% CPU. Town resident
(RSS, release `--features devtools`, 25 s in the room): before seaweed's memory work 340 MB
on the CPU, 342 MB on the GPU (Vulkan), 410 MB in auto mode (which moves to the GPU in Town);
after it 247, 243 and ~252 MB (Glacier on Ruffle measured ~240 MB in Town). The control
socket's `mem` (glibc's counters), `heap` (seaweed's object tables) and, with the `memprof`
feature, `memprof PATH` (the sampled live heap by call stack, for
glacier-testkit/memprof-report.py) and `heapwalk PATH` show where it goes.

Not seen offline: chat, the buddy panel, games, a real server's world packets.

More of fake_cp.py (2026-12-11): `FAKE_CP_CROWD=N` puts N penguins (outfits from the
media's paper items) in every room, each walking somewhere new every few seconds; the
mobile UI's catalogue configs and pictures are served from the media's `play/mobile` (the
clothing catalogue never opened offline without them); `FAKE_CP_HTTP_SLOW=SECONDS` answers
one HTTP request at a time, as the local CPPS's Python media server does. The control socket's
`damage` line gives tick and draw ms, `key ctrl+l` goes back to the launcher, and
`whyalive FILE PATTERN` (devtools) writes the reference chains keeping AS3 objects of a class
alive.

Memory (2026-12-11, live on the local server, release build, RSS after 20-25 s in the room):

| | before | after | Glacier on Ruffle |
|---|---|---|---|
| Town | 351 MB | 257 MB | 99 MB |
| Gift Shop | 339 MB | 258 MB | 108 MB |

The 80-90 MB saved were copies of font glyphs: every loaded movie had its own copy of the
fonts registered with `Font.registerFont` (the client's FontLibrary); seaweed's fonts now share
their glyphs. What is left in the Gift Shop (memprof, ~212 MB live): both VMs' heaps ~65 MB,
decoded AVM1 code ~16 MB, AS3 classes and bytecode ~25 MB, the loaded SWFs' bytes ~21 MB (kept
for their lazily read shapes; Glacier on Ruffle maps the media cache's files instead),
libraries and timelines ~30 MB, command lists and renderer ~25 MB. Releasing AS3 movies
mid-session would free little: their classes live in the main application domain and stay
reachable by name, and the CP modules that are done (start screen, logo, intro) hold ~2 MB
of SWF between them.

Also fixed in seaweed while testing: the client's room music was silent (`_level0` in an AVM1
movie inside the AS3 client named nothing, so the music SWFs' `attachSound` found no sound),
and CPZero's start screen showed no text (text fields made by a loaded movie's code did not
find that movie's embedded fonts).

"Remember me" (2026-12-11, live, real clicks): ticking it (and "Remember my password"),
logging in and going back with Ctrl+L writes `data/saves/<host>/.../SaveGame.sol`; the next
connect shows the penguin's card, and its saved password logs in.

Frame cost and memory (2026-12-11, seaweed's frame work; numbers in seaweed's DESIGN.md):

| | before | after |
|---|---|---|
| Town idle, local server, user's settings (CPU of a core, 30 s) | 7.5% | 4.2% (Glacier on Ruffle 4.6%) |
| Town idle offline, GPU (user instructions/s) | 304 M | 145 M |
| Town with 30 walking penguins offline, GPU | 20% of a core, 5.3 ms a frame drawing | 11%, 1.5-1.9 ms |
| Clothing catalogue, slow one-at-a-time media server, 20 penguins | not open after 40 s | 9.6 s (the server's queue) |
| Clothing catalogue, local server | 0.5-2.6 s | 0.5-2.6 s |
| Back at the launcher after rooms (live, user's settings) | | 302 MB -> 45 MB within a second (fresh launcher 40 MB) |
| 4 x 22 room changes on the GPU (offline) | | 370 -> 407 -> 462 -> 462 -> 473 MB |

The catalogue keeps ~100 MB per visit after it closes: the client's own (a global signal's
listener holds the closed catalogue's mediator; `whyalive` shows the chain); Glacier on Ruffle
grows the same ~110 MB per visit.

## Web (`web/`)

`web/page` is the page's Rust, as on Ruffle, now on seaweed-web's `host` module (seaweed's web
player with an application's page around it; seaweed-web goes by the name `seaweed_embed` there,
so the shared `settings.rs`, `detail.rs`, `friends.rs`, `logs.rs` and `server.rs` compile as
they are). `cd web && cargo run` builds it into `web/dist` (with seaweed's fallback fonts in
`dist/fonts`) and serves it on 127.0.0.1:8890.

| Ruffle web (`ruffle_web::glacier`) | seaweed-web | Status |
|---|---|---|
| `Page` (frame, call, callback_available, key, skips, socket, navigate) | `host::Page` (frame gets the `Session`; `route` rewrites media hosts and skips modules) | done |
| `play(Movie)`, `set_up`, `download`, `show`, `open_tab`, fullscreen | the same in `host` | done |
| ExternalInterface: `called_only_by` the launcher or UI | `cx.caller` (a module, or the launcher while it is the root); actions only during the user's input (`host::in_input`) | done |
| `load_stage_overlay(ui.swf)` | `load_module("ui")` once the movie ran a frame | done |
| socket proxies (`socketProxy`) | `WebSockets`: one WebSocket per connection, binary messages | done (fake_cp's bridges) |
| saves: encrypted with a key kept in IndexedDB, in localStorage | the same file (`Saves` is a seaweed `Storage`); AS2 shared objects are written every 5 s and when the page is hidden or left (Flash writes them when a movie goes) | done: "Remember me" read back after a reload |
| font libraries (`fontSources`) | `add_device_font_library`, then seaweed's Liberation fonts | done |
| WebGPU/WebGL renderer, supersampling, GPU timer | seaweed's renderer: auto (CPU, the GPU when frames get expensive), cpu, gpu (WebGPU, else WebGL2); no supersampling or GPU timing | partial |
| volume, music/ambience/effects levels | master volume only | partial |
| smooth motion | `Session::set_smooth_motion` as on the desktop, frames on `requestAnimationFrame` while something glides (Settings > Smooth motion) | done |
| F4 flashing redraws, `fps=24` | none | missing |
| captcha | as before: says the web version can't | same |

Offline test (tools/seaweed-offline): `fake_cp.py` now also answers on WebSocket bridges (39011,
39012 for the game server's 39001, 39002) and sends CORS headers on everything;
`FAKE_CP_BASE=49000` moves all its ports (49080, ...). The page's `?server=offline` (this
computer only; `offline_base=49000` for a moved fake_cp) plays it. Driven headless over the
DevTools protocol (Vivaldi with `--disable-vivaldi`, a profile of its own, every host but
127.0.0.1 unreachable): the launcher, the client's login screen, login over the WebSocket bridge,
the server list, Town, F2 menu, F3 stats, F12 settings, "Remember me" read back after a reload,
Switch server back to the launcher, and a server that can't be reached reported in the launcher.

Measured (2026-12-11, release `dist` profile, headless on this machine): the page's wasm is
9.17 MB (3.47 MB gzip, 2.43 MB brotli; the Ruffle build's was 12.7 MB, 4.58 MB gzip); served
locally it is fetched in ~70 ms and the launcher's canvas is up 0.2 s after navigation; the
client's first file to its login screen 8 s; Town idle 6-9% of the page's main thread, 7-14
frames drawn a second, 295 MiB of wasm memory.

## Android (`android/`)

The desktop program on seaweed-embed (winit's NativeActivity, softbuffer or wgpu on Vulkan, cpal's
AAudio), as the Ruffle build was the desktop program on Ruffle. `android/build.sh` makes
`target-android/apk/glacier-seaweed.apk`, app id `com.qatoqat.glacier.seaweed` (label "Glacier
(seaweed)", its own provider authority), so it installs beside Glacier on Ruffle; its classes
keep their package (`com.qatoqat.glacier`), so the JNI names are the same.

What changed: `android.rs` takes the focused text field from seaweed (`text_focus`: its bounds
in window pixels and `EditText::is_password`, after each tap and frame) in place of Ruffle's focus
tracker, and gives media_cache's HTTP client the phone's certificate authorities in place of
`set_tls_roots`. 14.8 MB APK (the Ruffle release: 19.9 MB).

Runs on a Pixel 8 since 2026-12-11. Club Penguin offline, Town, the 2400 x 1080 screen at 120 Hz:

| | fps | CPU | PSS |
|---|---|---|---|
| 20 penguins walking, as first built (no GPU: the window was the CPU's for good) | 46 | 2.5 cores | 380 MB |
| the same on OpenGL ES | 116-120 | 1.0-1.3 GHz, 1.1 cores | 550-570 MB |
| the same on Vulkan | 111-118 | 1.0-1.1 GHz, 0.9 cores | 600-630 MB |
| alone, standing / walking (OpenGL ES) | 120 | 0.60 / 0.85 GHz | 475 MB |

About 115 MB of each PSS are libraries shared with all apps, 240-290 graphics. The Ruffle build
needed about 0.35 GHz when walking.

In the background the session lets go of the window and the GPU (`Session::suspend`, `resume`).
The frame rate "display" is the phone's own, which winit does not know (`android::refresh_rate`).

To test: with user 10 in front,
`adb reverse tcp:49080 tcp:49080` (and 49001, 49002), fake_cp with `FAKE_CP_BASE=49000`,
`am start --user 10 -n com.qatoqat.glacier.seaweed/com.qatoqat.glacier.Main`, then add
`127.0.0.1:49080` in the launcher.

## Live test (when the CPPS testing allows)

1. `cd ~/Code/rust/glacier-seaweed && CARGO_TARGET_DIR=$PWD/target cargo build --release`
   (or `--features devtools` for the control socket's `tree`/`props`/`find`).
2. Run it isolated first: `GLACIER_HOME=/tmp/glacier-sw target/release/glacier`, add the
   local server (`127.0.0.1:8888` or its play page) and log in with a test account.
3. Check: the start and login screens, a room (Town), walking, chat, the buddy panel (the
   client's buddy button), F12 settings, F3 stats, a second room (memory after a few rooms),
   Settings > General > Game bar: Sides (the side bar moves the dock beside the game; resize
   the window wider than the game), "Remember me" then log out and back in (saves read back:
   `GLACIER_HOME/data/saves/...`), Ctrl+L back to the launcher.
4. Then with the user's own config (no `GLACIER_HOME`): existing saves from Glacier on Ruffle
   must read back (same keyring key, same `.sol` paths).
5. CPZero (WebSocket proxies, Turnstile captcha) after that.
