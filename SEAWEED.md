# Glacier on seaweed

Branch `seaweed-swap` moves Glacier from its Ruffle fork (`../ruffle`) to seaweed
(`seaweed-core` and `seaweed-embed`, path dependencies on a seaweed checkout). This file is
the inventory of what Glacier takes from Ruffle, what seaweed has for each, and what is left.

Status words: **done** (seaweed has it and the port uses it), **port** (seaweed has it, the
Glacier side is not switched yet), **partial**, **missing** (seaweed has nothing yet),
**drop** (Glacier-only Ruffle tuning with no seaweed counterpart needed, or replaced by a
seaweed mechanism).

## The player and its backends

| Ruffle (Glacier's fork) | Used in | seaweed | Status |
|---|---|---|---|
| `PlayerBuilder` (navigator, renderer, storage, ui, video, external interface, autoplay, letterbox, quality, load behavior), `Player` behind `Arc<Mutex<_>>` | player.rs | `seaweed_embed::Session::new(window, swf, SessionOptions)`; the `Player` is owned by the session (no mutex: one thread) and set up with `set_embedder`, `set_storage`, `set_fetcher`, `set_socket_host`, `set_movie_url`, `set_flashvars` | done |
| `Player::fetch_root_movie(url, flashvars)` | player.rs | Glacier fetches the root SWF itself (it had it prefetched or on disk), then `Session::new` + `set_movie_url` + `set_flashvars` | done |
| `Player::tick(dt)`, `time_til_next_frame`, `needs_render`, `render`, `set_is_playing` | pane.rs | `Session::advance()` (ticks due frames, returns the next wake-up), `Session::redraw()`, `Session::needs_redraw()`; pausing = not calling `advance` | done |
| `set_viewport_dimensions`, `stage_to_viewport`, `movie_width`, `Letterbox::On`, `set_letterbox_color`, `set_background_color` | player.rs, pane.rs, app/control.rs | `Session::resized`, `stage_to_window`, `window_to_stage`, `SessionOptions::letterbox` / `set_letterbox(Some(rgba))`; the stage colour is the movie's | done (the background colour override before the client's first frame is not needed: the frame is not shown before it) |
| `set_stage_crop` (Glacier: game border off) | settings.rs | `Session::set_crop(share)` (`Viewport::crop`) | done |
| `pinch_stage(factor, from, to)` | pane.rs, app.rs (Android) | `Session::pinch` (`Viewport::pinch`) | done |
| `handle_event(PlayerEvent::{MouseMove, MouseDown, MouseUp, MouseWheel, KeyDown, KeyUp, TextInput, TextControl, FocusGained/Lost, MouseLeave, Ime})`, `set_mouse_in_stage` | pane.rs, keys.rs, app/control.rs | `Session::input(InputEvent::…)` (stage pixels; Flash key codes) and `Session::window_input(&WindowEvent)`; `seaweed_embed::keys::{flash_key, text_control}` replace Ruffle's key descriptors | done |
| Ruffle's `WgpuRenderBackend`, `Descriptors`, `create_wgpu_instance`, `request_adapter_and_device`, Glacier's shared surface (`surface.rs`), MSAA control (`set_max_sample_count`) | player.rs, surface.rs, app.rs, app/settings.rs | `seaweed_embed::Renderer` (`RenderMode::{Cpu, Gpu, Auto}`): cpu-fast through softbuffer, or seaweed-render-gpu on a wgpu surface of the window; `Auto` moves between them | done (the renderer setting maps vulkan/opengl/auto to Gpu/Auto, software to Cpu) |
| Supersampling with a Lanczos/tent filter (`lanczos.rs`, `*.wgsl`), stretch of the last frame while pinching (`stretch.wgsl`) | surface.rs, lanczos.rs, pane.rs | none (seaweed draws at window resolution; cpu-fast is analytically anti-aliased) | drop for now (setting kept, ignored) |
| `ruffle_render_wgpu::damage` (partial redraw statistics: `stats`, `skipped`, `why_whole`, `hidden`, flashing redraws for F4, `SKIP_HIDDEN`, `SKIP_TINY_MOVES`) | stats.rs, detail.rs, lanczos.rs, settings.rs, app.rs | seaweed's damage tracking is built in (`SessionOptions::damage`); per-second figures from `Session::last_second()` (`redrawn`, frames, render time, longest frame). Flashing redraw areas (F4) not available | partial |
| `LAZY_PIPELINES`, `NO_MSAA_SUPERSAMPLED` | app.rs, settings.rs | n/a | drop |
| `CpalAudioBackend` | player.rs | `seaweed-embed` feature `audio` (seaweed-audio's `CpalOutput`, opened only while sound plays) | done |
| `set_volume` | app/settings.rs | `Session::set_volume` | done |
| `set_sound_levels(rules, effects)` (per-sound volume rules: music, effects) | app/settings.rs, settings.rs | none | missing |
| `SoftwareVideoBackend` | player.rs | built into seaweed-core (`video` feature) | done |
| `set_quality(StageQuality)` | settings.rs | `Session::set_quality(Quality)` | done |
| `StorageBackend` (`DiskStorageBackend` wrapped by Glacier's encrypted `Saves`, `MemoryStorageBackend`) | saves.rs, player.rs | `seaweed_core::external::Storage` (get/put/remove of `.sol` bytes under Flash's host/path/name keys, both VMs; AS2 data written as AMF0 like Ruffle); `DiskStorage` is Ruffle's `<folder>/<key>.sol` layout, so existing saves read back; `Saves` wraps it with the same ChaCha20-Poly1305 sealing | done |
| `Player::flush_shared_objects` on exit | (Ruffle drops) | `Player::flush_shared_objects` | done |

## ExternalInterface, modules and the AVM1 bridge

| Ruffle | Used in | seaweed | Status |
|---|---|---|---|
| `ExternalInterfaceProvider::call_method(context, name, args)`, `external::Value` | external.rs, friends.rs, app.rs | `seaweed_core::external::Embedder::external_call(cx, name, args)` with `ExtValue` (same shape: Undefined, Null, Bool, Number, String, List, Object) | done |
| `ExternalInterface::called_only_by(context, movie_bytes)` (Glacier's own SWFs only may call `glacier_*`) | external.rs | `ExternalCx::caller`: the module whose code called (by AVM2 domain or AS2 module root) and the movie URL; Glacier accepts calls from its modules (ui, side_bar) and from the root movie while it is the launcher | done |
| `on_callback_available(name)` | external.rs | `Embedder::callback_added(name)` | done |
| `Player::call_internal_interface(name, args)`, `call_if_exposed` | app.rs, pane.rs | `Player::call_callback(name, args) -> Option<ExtValue>` (AS3 closures and AS2 `addCallback(name, instance, method)`) | done |
| `get_id` | external.rs | `Embedder::object_id` | done |
| `Player::load_stage_overlay(ui.swf)`, `reload_stage_overlay` | pane.rs, app.rs | `Player::load_module("ui", bytes, ModuleOptions::default())` (`Place::Overlay`: above an AS3 movie, or in an AS3 layer over an AS2 one); `reload_module` for test builds | done |
| `Player::load_module(name, bytes)`, `unload_module(name)` | pane.rs | `Player::load_module`, `module_by_name`, `unload_module` (listeners, timers, callbacks of the module go with it) | done |
| `ruffle_core::avm1_bridge::call(context, op, args)` (`glacier_avm1`: find, children, info, set, call, copy, clear_copies, lift, focus, focused, view) | external.rs, modules/SideBar.as | `ExternalCx::avm1_view(op, args)` (seaweed-core `avm1_view.rs`, same operations and paths); lifted objects drawn over the letterbox by `Player::render_lifted`, which `Session` puts after the bars | done (picking lifted objects first, before what is under them, is not done) |
| Stage lifted objects / copies (`Stage::set_lifted`, `add_copy`) | ruffle core | `External::lifted`, `copies` in seaweed-core | done |
| `isRuffle` answer | external.rs | Glacier still answers it (the client asks) | done |

## Navigation, loads and sockets

| Ruffle | Used in | seaweed | Status |
|---|---|---|---|
| `NavigatorBackend` (`ExternalNavigatorBackend` + Glacier's `Rewriting`: media host rewrite, preloaded bodies, disk media cache, skipped modules, start screen detection) | navigator.rs, player.rs | `seaweed_core::loader::Fetcher` through `seaweed_embed::net::HostFetcher`: Glacier's fetch code runs per request on its tokio runtime and replies from any thread; rewrite, preloaded bodies, media cache and skips are kept as they were | done |
| `navigate_to_url` (page reload → Glacier reloads the client; links open in the browser) | navigator.rs | `Embedder::navigate(url, target, post)` | done |
| `NavigatorInterface` (`navigate_to_website`, `open_file`, `confirm_socket`) | navigator.rs | `Embedder::navigate`; local files are fetched like other URLs (`file:`) | done |
| `FutureSpawner`, `OwnedFuture`, `SuccessResponse`, `ErrorResponse`, `loader::Error`, `SwfBytes` (memory-mapped SWF bodies) | player.rs, prefetch.rs, media_cache.rs | Glacier's own tokio tasks; bodies are `Vec<u8>` (`seaweed_core::loader::Response::Ok`) | partial (memory-mapped bodies, `RELEASE_MAPPED`, are not kept: seaweed copies a body into the engine) |
| `connect_socket(host, port, timeout, handle, receiver, sender)`, `SocketAction`, `ConnectionState` | navigator.rs, websocket.rs | `seaweed_core::socket::SocketHost` via `seaweed_embed::net::HostSockets`: Glacier opens TCP (tokio) or the server's WebSocket proxy per `host:port`, reports `SocketEvent::{Connected, Data, Closed, Error}` | done |
| `set_tls_roots`, `with_tls_roots` (Android certificates) | android.rs, media_cache.rs | not seaweed's (Glacier's reqwest setup) | port |

## Fonts, text, clipboard, cursor

| Ruffle | Used in | seaweed | Status |
|---|---|---|---|
| `UiBackend::load_device_font` from server font libraries (`FontUi`: DefineFont2/3/4 tags of `FontLibrary.swf`, parsed lazily) | fonts.rs | seaweed device fonts come from system fonts (fontdb) or `text::add_fallback_font(ttf)`; fonts embedded in a SWF are not offered as device fonts | missing (the client's own `Font.registerFont` of the libraries it loads works) |
| Clipboard (arboard) for text fields | fonts.rs | seaweed's text fields keep their own clipboard; `InputEvent::Clipboard(text)` hands the system's in before a paste | partial (Glacier sends the system clipboard on Ctrl+V; copying out is not wired) |
| `MouseCursor` (arrow, hand, ibeam, grab) | fonts.rs, app/control.rs | `Session` sets arrow/hand on the window | partial (no ibeam/grab) |
| `set_sharp_text` | settings.rs | none (seaweed's text quality work: docs/text-quality.md) | drop |

## Glacier's engine tuning (`inexact`, smooth motion, memory)

These are Ruffle-fork features behind Glacier's Settings > Misc and Engine rows.

| Ruffle fork | seaweed | Status |
|---|---|---|
| `set_inexact(mask)`, `inexact::ALL` rows (partial redraw, skip hidden, skip tiny moves, release mapped, release code, lazy pipelines, no MSAA when supersampled) | seaweed has exact and fast modes (`SessionOptions::exact`); its own partial redraw and hidden-shape skipping are on by default | drop (the rows are hidden on this branch) |
| `set_smooth_motion`, `set_smooth_motion_hop`, `in_motion`, `set_smooth_frames`, `set_eased(names, ease, curve)` (puffles), `set_young_glides`, `set_still_dancers`, `set_dance_frame`, `set_hide_new`, `set_hide_new_except` | none: seaweed draws the frames the movie makes (DESIGN: interpolation in the scheduler is planned) | missing |
| `set_gc_pacing`, `collect_all`, `gc_object_count` | seaweed collects at frame ends by allocation count | drop (`gc` control command maps to nothing) |
| `alloc_hint` buckets (Glacier's `small_alloc` on Linux), `background_tessellation::stats` | none | drop (`small_alloc` stays off on this branch) |
| `NEAR_BITMAP_CACHE`, cacheAsBitmap texture freeing, library shapes dropping meshes, freeing unreachable movie libraries | seaweed's own memory model (arenas, layer caches); no equivalent switches | drop |
| `inspect::{tree, props, search, hovered, walk, movies, orphan_classes, marks, trace_start, trace_take}` (devtools control commands) | `seaweed-debug` / `Player::display_tree`, `inspect`, breakpoints; `seaweed mcp` serves them to agents | partial (control commands `tree` and `props` map to `display_tree`/`inspect`; `marks`, `trace`, `hovered`, `orphans` are not there) |

## Shells

| Glacier | seaweed | Status |
|---|---|---|
| Desktop (winit + wgpu, Linux/Windows) | `seaweed-embed` (winit 0.30, softbuffer, wgpu 31) | done (Linux built and run offline; Windows not built) |
| Web (`web/`: Ruffle's web player in a page, sockets through WebSocket proxies, encrypted saves in the browser) | `crates/seaweed-web` (canvas 2D or WebGPU/WebGL2, Web Audio, fetch) | missing: seaweed-web has no ExternalInterface/Storage/socket bridge to the page yet; the embedding API is the same `Player`, so the page needs an `Embedder` over JS calls |
| Android (`android/`, branch `android`: NativeActivity, on-screen keyboard, Back, refresh rate hints) | seaweed's Android shell is in progress | missing |

## Glacier files and what changed on this branch

The 25 files that used Ruffle, and the state of each:

| File | Change |
|---|---|
| Cargo.toml | Ruffle crates and the `[patch]` to `../ruffle` replaced by `seaweed-core` and `seaweed-embed` (path deps to the seaweed checkout); wgpu, vendored wgpu-core/hal patches and Ruffle features dropped |
| main.rs | unchanged apart from modules dropped (lanczos, small_alloc on this branch) |
| player.rs | builds a `Session` per movie: fetcher, sockets, embedder (Bridge), storage (Saves), URL, flashvars |
| pane.rs | drives the `Session` (advance, redraw, input with Glacier's mouse coalescing and touch/pinch, modules and the UI overlay through `load_module`) |
| surface.rs, lanczos.rs, *.wgsl | removed (seaweed-embed presents frames) |
| external.rs | `Embedder` impl; the caller check uses `ExternalCx::caller`; `glacier_avm1` answered by `cx.avm1_view` |
| navigator.rs | `HostFetcher` start function (rewrite, preloaded, media cache, skips) and `HostSockets` connect function (TCP or WebSocket proxy); `navigate` in the embedder |
| websocket.rs | WebSocket bridge reports `SocketEvent`s through a `Link` |
| saves.rs | `Storage` impl over `DiskStorage`, same sealing |
| keys.rs | replaced by `seaweed_embed::keys` (pane.rs maps hotkeys itself) |
| fonts.rs | clipboard and cursor name kept; device fonts from server libraries not available (see above) |
| prefetch.rs, media_cache.rs | bodies as `Vec<u8>` instead of `SwfBytes`; `inexact` checks removed |
| loader.rs | `swf` crate directly (it was Ruffle's re-export) |
| app.rs, app/settings.rs, app/control.rs, settings.rs, stats.rs, detail.rs, friends.rs | `ExtValue` instead of Ruffle's `Value`; engine rows without a seaweed counterpart do nothing; stats from `Session::last_second` |
| small_alloc.rs | off (needs Ruffle's alloc hints) |
| android.rs | not ported (Android build not attempted on this branch) |

## Verification offline (no Club Penguin server, no CPPS stack)

See the "Live test" section of the final report and `tools/seaweed-offline.md` for the
offline checks: the launcher and UI, the client's room SWFs from vanilla-media served by a
local static server on a 39000+ port, sockets against a fake XMLSocket server, saves
written and read back.
