<p align="center"><a href="https://qatoqat.com/app/glacier/"><img src="docs/banner.png" alt="Glacier" width="100%"></a></p>

<p align="center">
  <a href="https://qatoqat.com/app/glacier/"><img src="https://img.shields.io/badge/play-on_the_web-22a4f3?style=flat" alt="Play on the web" height="27"></a>
  <a href="https://github.com/qatoqat/glacier/releases/latest"><img src="https://img.shields.io/github/v/release/qatoqat/glacier?style=flat&label=download&color=00529b" alt="Latest release" height="27"></a>
  <a href="https://github.com/qatoqat/glacier/releases"><img src="https://img.shields.io/github/downloads/qatoqat/glacier/total?style=flat&color=007ad2" alt="Downloads" height="27"></a>
  <a href="https://github.com/qatoqat/glacier/commits/main"><img src="https://img.shields.io/github/last-commit/qatoqat/glacier?style=flat&color=00325f" alt="Last commit" height="27"></a>
  <img src="https://img.shields.io/badge/made_with-Rust-b7410e?style=flat&logo=rust" alt="Made with Rust" height="27">
</p>

A client for Flash based Club Penguin Private Server (CPPS) on the web, desktops and mobile, using hard
forked and optimized Ruffle 0.8.0

## Play

| | |
|---|---|
| **On the web** | [**qatoqat.com/app/glacier**](https://qatoqat.com/app/glacier/), nothing to install |
| **Android** 12 or newer | [**Download the app**](https://github.com/qatoqat/glacier/releases/latest/download/glacier-android.apk), open it and allow your browser to install apps |
| **Debian 12+, Ubuntu 22.04+** | [**Download the .deb**](https://github.com/qatoqat/glacier/releases/latest/download/glacier-debian-ubuntu.deb), then `sudo apt install ./glacier-debian-ubuntu.deb` |
| **Arch Linux** | [**Download the package**](https://github.com/qatoqat/glacier/releases/latest/download/glacier-arch.pkg.tar.zst), then `sudo pacman -U glacier-arch.pkg.tar.zst` |
| **Windows** 10 or newer | [**Download the zip**](https://github.com/qatoqat/glacier/releases/download/v0.1.5-windows/glacier-windows.zip), unpack it and start `glacier.exe`. [Built by GitHub](https://github.com/qatoqat/glacier/actions/workflows/windows.yml) from this code |

**Glacier Seaweed** is the same client on the seaweed SWF engine in
place of Ruffle. It installs beside Glacier (its own app, program `glacier-seaweed` and Linux package)
and its files are on the same release: [Android](https://github.com/qatoqat/glacier/releases/latest/download/glacier-seaweed-android.apk),
[.deb](https://github.com/qatoqat/glacier/releases/latest/download/glacier-seaweed-debian-ubuntu.deb),
[Arch](https://github.com/qatoqat/glacier/releases/latest/download/glacier-seaweed-arch.pkg.tar.zst),
[Windows](https://github.com/qatoqat/glacier/releases/latest/download/glacier-seaweed-windows.zip)
(unpack it and start `glacier.exe` in `Glacier Seaweed`).

Pick a server, or choose **Add new server** and type the address you play at. You need an account on
that server.

What changed in each version: [CHANGELOG.md](CHANGELOG.md).

## How it works

A minimal Club Penguin private-server client. One launcher SWF (`launcher/Launcher.as`) lists
saved servers and takes a typed media address; the host then loads that server's AS3 client
(`v2/client/club_penguin.swf`, the 2017 "vanilla" client used by Wand/Houdini).

- **Desktop** (`src/`): native Rust on [Ruffle](https://github.com/ruffle-rs/ruffle) + winit + wgpu.
  No browser and no Flash plugin. Sockets are plain TCP, or go through a server's WebSocket
  proxies when it only offers those.
- **Web** (`web/`): the same engine, launcher and in-game UI in a browser page (`web/page`), as
  plain static files. Sockets go through each server's WebSocket proxies.
- **Android** (`android/`): the desktop source as a library in a small native app. `android/build.sh`
  builds it with the NDK, SDK build tools and a JDK in `~/Android`.

`release/build.sh linux android windows` builds the release files in a container.

## Build and run

glacier builds against glacier's own Ruffle fork (branch `main`), checked out next to it
and wired in through `[patch]` in `Cargo.toml`:

```sh
git clone https://github.com/qatoqat/ruffle ../ruffle
cargo build --release          # first build compiles Ruffle (no Java needed)
launcher/build.sh              # only after editing launcher/*.as; uses Ruffle's asc-rs (no Java)
target/release/glacier
```

The fork's patches on top of Ruffle:

- AVM2 resolves AMF0 references (AS2→AS3 bridge messages, e.g. puffle colours).
- A cached bitmap keeps its sub-pixel phase while only its contents change (shaking igloo items).
- Movie libraries are freed once nothing else reaches their movie (crowded rooms leaked every
  avatar item SWF).
- Embedded font glyphs and DefineShape tags are parsed on first use, not when loaded.
- `Player::load_stage_overlay` puts a frontend's own SWF on top of the stage (glacier's UI).
- `Player::set_letterbox_color` instead of black bars.
- Shape characters are kept as shared data (no template display object each), their parsed
  shape and tessellation cache made when first drawn.
- The per-frame mouse pick no longer walks every clip's descendants for bounds (AVM2) or
  allocates handler-name strings (AVM1): about 38% less main-thread time in a crowded room.
- Objects leaving the display list free their cacheAsBitmap textures at once instead of at the
  next collection (Dojo Exterior grew ~4 MB/s to over 1.8 GB).
- Library shapes not drawn for ~25 s drop their meshes.
- Movies can use shared SWF bytes in place: glacier hands over its cached SWFs memory-mapped,
  so their data is file pages the system can drop, not a heap copy (~20 MB at login).
- Removed AVM1 clips holding a loaded movie let go of it, keeping their script object: the
  client's room classes in `_global` held every room ever visited. Ten-room laps now level
  off ~190 MB lower (with the mesh change).

Keys: **F2** glacier's menu (switch server or open a new window, console logs, settings), **F12** settings
(stats, renderer, sound levels with mutes and muting in the background, and Misc: skipping
the client's new-player intro or puffle/mine HUDs to save memory), **F3** FPS / CPU / memory beside the news
and mail buttons, again for GPU use, redraws, the longest frame and the drawing size, **F4** shows what is
being redrawn (green, red for the whole picture, yellow for hidden changes it skips), **F11** fullscreen, **Ctrl+L** back to the launcher. Text fields take
Ctrl+A / C / X / V with the system clipboard.

**Saves.** Each server's game saves go to a folder of its own, encrypted (`src/saves.rs`): the
client's "Remember my password" only scrambles the password. On Linux the key is in the desktop's
keyring (through libsecret's `secret-tool`); without a keyring the saves are plain files. On Windows
and Android it is in a file that only the system can decrypt, for this Windows user (DPAPI) or this
app (Android's key store). The web version encrypts them too (`web/page/src/saves.rs`), with a key the browser keeps and doesn't hand out.

TODO: give the web version an address of its own (`glacier.qatoqat.com`). Browsers share storage
between all pages of a site, so any page on qatoqat.com, and any script from elsewhere that one
loads, could have the saves decrypted.

**Control socket.** `GLACIER_CONTROL=/path/to.sock` makes glacier take commands on a local,
owner-only socket, one per line (`click X Y`, `type TEXT`, `key F12`, `shot frame.png`,
`stats`, `wait MS`; see `src/control.rs`): input goes straight to the movie and frames come
from glacier's renderer, so tests run in a real session without the desktop's mouse.

**In-game UI.** `launcher/Ui.as` (`ui.swf`) is loaded onto the client's stage, so it scales with
the game. Its window frame and close button are the client's own, from the prompt library
`club_penguin.swf` embeds; text uses the server's font library like the client's windows.
Settings live in `~/.config/glacier/settings.toml`; a renderer choice (auto, vulkan, opengl,
software) applies on the next start, and `WGPU_BACKEND` still overrides it.

Web: `cargo run` in `web/` builds the page into `web/dist` and serves it on 127.0.0.1:8890; the
folder works from any static host and path. Media servers must send CORS headers. The server
list and settings are kept in the browser. `?public` tries the public page's behavior locally,
`?server=cpzero` skips the launcher.

## Servers

Desktop servers live in `~/.config/glacier/servers.toml` (typed addresses are appended).
Built-in entries:

```toml
[[server]]
name = "Club Penguin Zero"
media = "https://media.cpzero.net/play/"
page = "https://play.cpzero.net/"      # relative URLs and window.location resolve here
captcha = "https://play.cpzero.net/"   # page whose Turnstile widget produces login tokens
fonts = ["https://media.cpzero.net/play/v2/client/fonts/en/FontLibrary.swf"]

[server.sockets]                       # host:port the client dials -> WebSocket proxy
"server.cpzero.net:6112" = "wss://server.cpzero.net/login"
"server.cpzero.net:9875" = "wss://server.cpzero.net/sub_zero"
"server.cpzero.net:7002" = "wss://server.cpzero.net/snowflake"

[[server]]
name = "New Club Penguin"
web = "https://newcp.net/play/"        # its own HTML5 client: opened as a browser app window
```

One of your own, such as Wand on the same computer:

```toml
[[server]]
name = "Local Wand"
media = "http://127.0.0.1:8888/media/play/"   # the media play/ directory
# client = "v2/client/club_penguin.swf?clientVersion=21639"
# [server.flashvars]
# lang = "pt"
```

A typed address is the one players use (`play.cpzero.net`, or just `cpzero.net`): glacier reads the
game files, WebSockets and fonts from its play page (`server::from_play_page`). Without such a page
`host:port` means `http://host:port/play/`. The client gets the flashvars Disney's play
page gave it (`play`, `client`, `content`, `games`, …), hard-coded `media*.clubpenguin.com` URLs
are rewritten to the parent of `media`, and `window.location` lookups get `page`
(default `<media origin>/play/`).

When a client calls `triggerCaptcha`, glacier opens the `captcha` page in a small app window of
the installed Chromium-based browser (`glacier-captcha <url>`: Vivaldi, Chromium, Chrome or Brave,
or `GLACIER_BROWSER`; throwaway profile, DevTools protocol), lets the site's own Turnstile widget
run there, and passes the token back through `finishedCaptcha`. You complete any challenge yourself.

**Buddies.** The client's buddy list is the Disney Friends web panel: its `buddies.swf` forwards
the server's buddy packets to `Disney.Friends.…roster` and the client calls `Disney.Friends.API`
over ExternalInterface. glacier answers those calls natively (`src/friends.rs`) and shows the
roster in its in-game UI (`launcher/Buddies.as`, `BuddyPanel.as`, `Search.as`), opened by the
client's own buddy button: a window like the player card (draggable by its header) with a
2-wide grid of avatar tiles, requests first, and a name search that matches friends' names
first and otherwise asks the game (`findPlayer` → `foundPlayer`), offering Add as friend.
Tiles open player cards; best friends toggle when the server enables them.

**Updates.** A downloaded release asks GitHub for a newer one when it starts (`src/update.rs`; Settings >
General turns that off) and offers it at the top right of the server list. A click downloads it, checks
its SHA-256 and installs it: through apt or pacman on Linux (which asks for the password), Android's
installer, or by replacing its own files on Windows. Builds of your own don't look.

**Media cache.** SWFs, sounds and images from servers are kept in `~/.cache/glacier/media`
(`src/media_cache.rs`): used as is within the server's `max-age`, then revalidated with its
ETag or Last-Modified (304 keeps the copy) or fetched again, served stale if the server can't
be reached, zlib SWFs stored inflated, 1 GB at most (least recently checked go first).

**Leaving the page.** When a client navigates its page away (a reload, or "Learn More" after a
disconnect), glacier reloads that server's client instead, back at its start screen.

`web` entries open in the first Chromium-family browser found (`--app=` window), else the
default browser, and glacier then closes. A typed address with no Flash client but a web page
(CPJourney's HTML5 Yukon client) is saved as such an entry. On the web build, `web` entries open in
a new tab, and servers whose login needs a Turnstile token can't be logged in to.

## Credits

`src/keys.rs` is Ruffle's winit key mapping (MIT OR Apache-2.0, © Ruffle LLC and contributors).

**Desktop entry.** On Linux glacier keeps `~/.local/share/applications/glacier.desktop` and a
48px icon up to date (Exec is the running binary). Wayland desktops take window icons from the
entry matching the app ID `glacier`; X11 and Windows show the server's favicon on the window.

`GLACIER_HOME=<dir>` keeps glacier's config, data and cache under `<dir>` (for test runs),
without changing the environment of browsers glacier opens.

`cargo build --release --features system-alloc` keeps the system allocator instead of
mimalloc, for heap profilers that hook `malloc` (heaptrack).
