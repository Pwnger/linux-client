#!/bin/sh
# Builds the client and installs it for one user: program, launcher, icon, emoji.
#     install.sh            into ~/.local
#     PREFIX=/usr/local install.sh
# To remove it, delete the four files whose paths are printed at the end. The database and settings stay.
set -eu
prefix=${PREFIX:-$HOME/.local}
case $prefix in /*) ;; *) echo "PREFIX: must be an absolute path" >&2; exit 1 ;; esac
# These have a meaning of their own in the line that starts the program.
case $prefix in *[[:cntrl:]\"\\\`\$\|\&%]*) echo "PREFIX: \" \\ \` \$ | & % are not allowed" >&2; exit 1 ;; esac
cd "$(dirname "$0")"
cargo build --release --locked --target-dir target -p pwnger
name=com.pwnall.pwnger
bin=$prefix/bin/pwnger
desktop=$prefix/share/applications/$name.desktop
icon=$prefix/share/icons/hicolor/scalable/apps/$name.svg
emoji=$prefix/share/pwnger/PwngerEmoji.ttf
install -Dm755 target/release/pwnger "$bin"
install -Dm644 "crates/window/dist/$name.svg" "$icon"
install -Dm644 "crates/window/dist/$name.desktop" "$desktop"
install -Dm644 core/crates/emoji/font/PwngerEmoji.ttf "$emoji"
# Full path: ~/.local/bin is not in PATH on every desktop.
sed -i "s|^Exec=.*|Exec=\"$bin\"|" "$desktop"
printf '%s\n' "$bin" "$icon" "$desktop" "$emoji"
