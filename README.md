<div align="center">

<img src="docs/img/icon.svg" width="88" alt="">

# Pwnger for Linux

**A private messenger over Tor: a window and a console.**

[![CI](https://github.com/Pwnger/linux-client/actions/workflows/ci.yml/badge.svg)](https://github.com/Pwnger/linux-client/actions/workflows/ci.yml)
[![GTK 4](https://img.shields.io/badge/GTK-4-3584e4)](https://www.gtk.org)
[![Rust](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2FPwnger%2Flinux-client%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=rust&color=b7410e)](rust-toolchain.toml)
[![AGPL-3.0](https://img.shields.io/badge/licence-AGPL--3.0-0e5a52)](LICENSE)

**English** | [Русский](README.ru.md)

[Install](#install) · [Window](docs/window.md) · [Console](docs/console.md) · [Core](https://github.com/Pwnger/core) · [Privacy policy](https://github.com/Pwnger/core/blob/main/PRIVACY.md)

<img src="docs/img/window.png" width="720" alt="A conversation in the window">
<br>
<img src="docs/img/chat.png" width="236" alt="A photo and a location"> <img src="docs/img/plus.png" width="236" alt="What + offers"> <img src="docs/img/settings.png" width="236" alt="Settings">

</div>

---

> [!IMPORTANT]
> There has been no external security audit. Do not rely on Pwnger where a mistake can cost somebody their safety.

## What it is

Two programs for the same messenger: `pwnger` has a window for Wayland and X11 that also fits a phone, `pwnger-cli` works in a terminal. No phone number, no email, no servers of the project. The protocol and the encryption are in the [core](https://github.com/Pwnger/core), this repository holds the interface.

## Install

The [releases](https://github.com/Pwnger/linux-client/releases) hold packages for x86_64 and aarch64. They need glibc 2.39 or newer.

| Format | Systems | Command |
|---|---|---|
| `.deb` | Debian 13, Ubuntu 24.04 | `sudo apt install ./pwnger_*.deb` |
| `.rpm` | Fedora, openSUSE Tumbleweed | `sudo dnf install ./pwnger-*.rpm`, on openSUSE `sudo zypper install ./pwnger-*.rpm` |
| `.AppImage` | any | `chmod +x pwnger-*.AppImage`, then start it |
| Flatpak | any | [built from the source](#flatpak-and-snap) |
| Snap | Ubuntu | [built from the source](#flatpak-and-snap) |

The console is in the same place under the name `pwnger-cli`.

- Hidden bridges: AppImage, Flatpak and Snap carry the helper `lyrebird`. With `.deb` and `.rpm` its part is played by `obfs4proxy` and `snowflake-client` of the system; Fedora has no `snowflake-client`.
- AppImage takes OpenGL (`libgles2` in Debian, `libglvnd-gles` in Fedora) and ALSA from the system.

## Build

Needs rustup (it installs the right Rust by itself), CMake, a C compiler, libclang, the ALSA and D-Bus headers, GTK 4 and libadwaita.

```sh
git clone --recurse-submodules https://github.com/Pwnger/linux-client && cd linux-client
cargo run --release -p pwnger
cargo run --release -p pwnger-cli -- a.db
./install.sh          # the window with an icon, into ~/.local
```

### Flatpak and Snap

For the console put `console`, `com.pwnall.pwnger_cli` and `pwnger-cli` in place of `window`, `com.pwnall.pwnger` and, in `snap install`, `pwnger`; it needs no `snap connect`.

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
python3 core/tools/flatpak.py > crates/window/dist/cargo-sources.json   # needs Python 3.11
flatpak-builder --user --install --install-deps-from=flathub --force-clean target/flatpak crates/window/dist/com.pwnall.pwnger.yml
```

```sh
cp -r crates/window/snap . && snapcraft pack
sudo snap install --dangerous ./pwnger_*.snap
for p in audio-record bluez camera login-session-observe; do sudo snap connect pwnger:$p; done
```

`snap connect` allows the microphone, Bluetooth, the camera and the lock before sleep: the system does not do that by itself. Flatpak asks for access to all devices: the camera cannot read a QR code otherwise. `sudo snap remove --purge pwnger` removes the Snap **together with the database**, so save a backup first; without `--purge` the system keeps a copy of it for a month.

## Security

Report a vulnerability in private: [SECURITY.md](https://github.com/Pwnger/core/blob/main/SECURITY.md).

## Licence

[GNU AGPL 3.0](LICENSE).
