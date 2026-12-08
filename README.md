<p align="center"><a href="https://qatoqat.com/app/glacier/"><img src="docs/banner.png" alt="Glacier" width="100%"></a></p>

<p align="center">
  <a href="https://qatoqat.com/app/glacier/"><img src="https://img.shields.io/badge/play-in_your_browser-22a4f3?style=for-the-badge" alt="Play in your browser"></a>
  <a href="https://github.com/qatoqat/glacier/releases/latest"><img src="https://img.shields.io/github/v/release/qatoqat/glacier?style=for-the-badge&label=download&color=00529b" alt="Latest release"></a>
  <a href="https://github.com/qatoqat/glacier/releases"><img src="https://img.shields.io/github/downloads/qatoqat/glacier/total?style=for-the-badge&color=007ad2" alt="Downloads"></a>
  <a href="https://github.com/qatoqat/glacier/commits/main"><img src="https://img.shields.io/github/last-commit/qatoqat/glacier?style=for-the-badge&color=00325f" alt="Last commit"></a>
  <img src="https://img.shields.io/badge/made_with-Rust-b7410e?style=for-the-badge&logo=rust" alt="Made with Rust">
</p>

A client for Club Penguin private servers such as Club Penguin Zero. It works without Flash Player.

## Play

| | |
|---|---|
| **In your browser** | [**qatoqat.com/app/glacier**](https://qatoqat.com/app/glacier/), nothing to install |
| **Android** 12 or newer | [**Download the app**](https://github.com/qatoqat/glacier/releases/latest/download/glacier-android.apk), open it and allow your browser to install apps |
| **Debian 12+, Ubuntu 22.04+** | [**Download the .deb**](https://github.com/qatoqat/glacier/releases/latest/download/glacier-debian-ubuntu.deb), then `sudo apt install ./glacier-debian-ubuntu.deb` |
| **Arch Linux** | [**Download the package**](https://github.com/qatoqat/glacier/releases/latest/download/glacier-arch.pkg.tar.zst), then `sudo pacman -U glacier-arch.pkg.tar.zst` |
| **Windows** 10 or newer | [**Download the zip**](https://github.com/qatoqat/glacier/releases/download/v0.1.0-windows/glacier-windows.zip), unpack it and start `glacier.exe`. [Built by GitHub](https://github.com/qatoqat/glacier/actions/workflows/windows.yml) from this code |

Pick a server, or choose **Add new server** and type the address you play at. You need an account on
that server.

## Good to know

- **Menu and settings:** F2 and F12. On Android, the Back button.
- **Saved passwords:** on Linux with a keyring and in the browser, Glacier encrypts what games save. On
  Android they are in the app's private storage. On Windows they are not encrypted.
- **Something wrong?** [Tell me](https://github.com/qatoqat/glacier/issues), best with a screenshot.
- **For developers:** [how it works and how to build it](docs/DEVELOPING.md).

Glacier is unofficial: not affiliated with any organizations. It contains no game files; those come
from the server you play on. Made with [Ruffle](https://ruffle.rs).
