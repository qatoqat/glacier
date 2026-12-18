# Changelog

Downloads for each version are on its [release page](https://github.com/qatoqat/glacier/releases).

## 0.1.6 (2026-12-19)

- **Glacier Seaweed**, Glacier on the seaweed SWF engine, is on each release too (the glacier-seaweed files) and installs beside Glacier: Linux package and program glacier-seaweed, Android app "Glacier Seaweed", Windows folder "Glacier Seaweed". It updates itself from its own files.
- **Web: Switch player.** The button right of Settings (F12) moves between the Ruffle and seaweed pages, and the page remembers the choice. Servers and settings are shared.
- **Connect over** Auto, IPv4 or IPv6 in Settings > General, for networks where one of them is broken.
- **Detailed stats** (F3 twice) show the game server's round trip and how much the game sends and receives each second.
- A game connection that breaks while sending now shows as lost instead of staying "connected".

## 0.1.5 (2026-12-18)

- **Club Penguin Zero logins work again.** The server gained an internet address (IPv6) that never answers, and Glacier waited on it until it timed out. It now tries the addresses side by side and uses the first that answers.
- **Card-Jitsu Snow plays.** Join from the Snow Dojo as on CPZero's own page; the game opens over Club Penguin and returns you to the dojo when it ends. Not on the web version.
- **Clear downloaded game files** in Settings > General, for when a server's update shows wrong or old pictures.
- The Glacier menu (F2) shows when the version was built.
- Linux: the program is installed in /usr/bin.

## 0.1.4 (2026-12-09)

- **Game bar beside the game.** On phones held sideways, the game's buttons sit in a column on each side instead of along the bottom, and the chat box shows when you tap the send arrow (Back hides it). On a computer, turn it on in Settings > General > Game bar when the window is wider than the game. "Bar ends" there chooses rounded or open panel ends.
- **Cooler phones.** Fixed several leaks that kept the phone busy and warm over time, and rain is drawn more cheaply.
- **Two-finger zoom and pan** on phones.
- The Glacier menu shows the version.

## 0.1.3 (2026-12-08)

- Glacier looks for a newer version when it starts and offers it at the top right of the server list. Updating takes one click; Settings > General turns the check off.

## 0.1.2 (2026-12-08, Windows only)

- Windows: a message tells why Glacier stopped, also after a crash.

## 0.1.1 (2026-12-08)

- Saved logins are encrypted on Android and Windows too. Ones saved before are encrypted the next time you connect to a server.

## 0.1.0 (2026-12-08)

- First release: Linux, Android, Windows and the web.
