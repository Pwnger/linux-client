<div align="center">

<img src="docs/img/icon.svg" width="88" alt="">

# Pwnger для Linux

**Приватный мессенджер через Tor: окно и консоль.**

[![CI](https://github.com/Pwnger/linux-client/actions/workflows/ci.yml/badge.svg)](https://github.com/Pwnger/linux-client/actions/workflows/ci.yml)
[![GTK 4](https://img.shields.io/badge/GTK-4-3584e4)](https://www.gtk.org)
[![Rust](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2FPwnger%2Flinux-client%2Fmain%2Frust-toolchain.toml&query=%24.toolchain.channel&label=rust&color=b7410e)](rust-toolchain.toml)
[![AGPL-3.0](https://img.shields.io/badge/licence-AGPL--3.0-0e5a52)](LICENSE)

**Русский** | [English](README.md)

[Установка](#установка) · [Окно](docs/window.ru.md) · [Консоль](docs/console.ru.md) · [Ядро](https://github.com/Pwnger/core) · [Политика приватности](https://github.com/Pwnger/core/blob/main/PRIVACY.ru.md)

<img src="docs/img/window.ru.png" width="720" alt="Переписка в окне">
<br>
<img src="docs/img/chat.ru.png" width="236" alt="Фото и геопозиция"> <img src="docs/img/plus.ru.png" width="236" alt="Что предлагает +"> <img src="docs/img/settings.ru.png" width="236" alt="Настройки">

</div>

---

> [!IMPORTANT]
> Внешнего аудита безопасности не было. Не полагайтесь на Pwnger там, где ошибка может стоить кому-то безопасности.

## Что это

Две программы одного мессенджера: у `pwnger` есть окно для Wayland и X11, которое помещается и на телефоне, `pwnger-cli` работает в терминале. Без номера телефона, почты и серверов проекта. Протокол и шифрование лежат в [ядре](https://github.com/Pwnger/core), здесь — интерфейс.

## Установка

В [выпусках](https://github.com/Pwnger/linux-client/releases) лежат пакеты для x86_64 и aarch64. Им нужна glibc 2.39 или новее.

| Формат | Системы | Команда |
|---|---|---|
| `.deb` | Debian 13, Ubuntu 24.04 | `sudo apt install ./pwnger_*.deb` |
| `.rpm` | Fedora, openSUSE Tumbleweed | `sudo dnf install ./pwnger-*.rpm`, в openSUSE `sudo zypper install ./pwnger-*.rpm` |
| `.AppImage` | любые | `chmod +x pwnger-*.AppImage`, затем запустить |
| Flatpak | любые | [сборка из исходников](#flatpak-и-snap) |
| Snap | Ubuntu | [сборка из исходников](#flatpak-и-snap) |

Консоль лежит там же под именем `pwnger-cli`.

- Мосты с маскировкой: в AppImage, Flatpak и Snap помощник `lyrebird` уже внутри. С `.deb` и `.rpm` его роль играют `obfs4proxy` и `snowflake-client` из системы; в Fedora `snowflake-client` нет.
- AppImage берёт у системы OpenGL (`libgles2` в Debian, `libglvnd-gles` в Fedora) и ALSA.

## Сборка

Нужны rustup (он сам поставит нужный Rust), CMake, компилятор C, libclang, заголовки ALSA и D-Bus, GTK 4 и libadwaita.

```sh
git clone --recurse-submodules https://github.com/Pwnger/linux-client && cd linux-client
cargo run --release -p pwnger
cargo run --release -p pwnger-cli -- a.db
./install.sh          # окно со значком и ярлыком, в ~/.local
```

### Flatpak и Snap

Для консоли поставьте `console`, `com.pwnall.pwnger_cli` и `pwnger-cli` вместо `window`, `com.pwnall.pwnger` и, в `snap install`, `pwnger`; `snap connect` ей не нужен.

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
python3 core/tools/flatpak.py > crates/window/dist/cargo-sources.json   # нужен Python 3.11
flatpak-builder --user --install --install-deps-from=flathub --force-clean target/flatpak crates/window/dist/com.pwnall.pwnger.yml
```

```sh
cp -r crates/window/snap . && snapcraft pack
sudo snap install --dangerous ./pwnger_*.snap
for p in audio-record bluez camera login-session-observe; do sudo snap connect pwnger:$p; done
```

`snap connect` разрешает микрофон, Bluetooth, камеру и блокировку перед сном: сама система этого не делает. Flatpak просит доступ ко всем устройствам: иначе камера не прочтёт QR-код. Snap удаляет команда `sudo snap remove --purge pwnger`, и **вместе с ним пропадает база**: сначала сохраните резервную копию. Без `--purge` система ещё месяц хранит копию базы.

## Безопасность

Об уязвимости сообщите закрыто: [SECURITY.md](https://github.com/Pwnger/core/blob/main/SECURITY.md).

## Лицензия

[GNU AGPL 3.0](LICENSE).
