#!/usr/bin/env bash
# setup.sh - builds Xara and OpenQTC on this computer. Run it once, inside this folder:  ./setup.sh
#
# Linux (64-bit, Raspberry Pi or PC) or macOS. Everything it builds stays in this folder (bin/).
# Your settings and messages go to ~/.config/OpenQTC, where the next version finds them too.
# It asks before it installs anything:
#   - build tools, sound libraries and Hamlib, with sudo apt-get (Debian, Ubuntu, Raspberry Pi OS); on a Mac Hamlib with brew
#   - Rust, in your home folder, if you don't have it (about 250 MB, from static.rust-lang.org)
set -euo pipefail
XARA=xara-0.1.4a-w5pl-a0984c5
SHA=64205ae753c5dfe0556c522a07425a5183fab5e9883d5476e9aa0fe181b4e9b5
MINOR=99      # Rust 1.x that this was tested with
HERE=$(cd "$(dirname "$0")" && pwd)
say() { echo "setup: $*"; }
die() { echo "setup: $*" >&2; exit 1; }
ask() { local a=""; read -r -p "$1 [y/N] " a || true; case "$a" in [yY]*) ;; *) return 1 ;; esac; }
case "${1:-}" in "") ;; *) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit ;; esac

[ "$(id -u)" != 0 ] || die "run it as your normal user, without sudo (it asks for sudo itself if it needs it)"
OS=$(uname -s)
case "$OS $(uname -m)" in
    "Linux aarch64"|"Linux arm64") T=aarch64-unknown-linux-gnu ;;
    "Linux x86_64") T=x86_64-unknown-linux-gnu ;;
    "Darwin arm64") T=aarch64-apple-darwin ;;
    "Darwin x86_64") T=x86_64-apple-darwin ;;
    *) die "this needs 64-bit Linux or a Mac (this is $OS $(uname -m)). On Windows it doesn't run yet." ;;
esac
[ "$(getconf LONG_BIT)" = 64 ] || die "this is a 32-bit system. On a Raspberry Pi use the 64-bit Raspberry Pi OS"
sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
[ "$(sha "$HERE/source/$XARA.tar.gz")" = "$SHA" ] || die "source/$XARA.tar.gz is damaged: unpack the package again"
free=$(df -Pm "$HERE" | awk 'NR==2 {print $4}')
[ "$free" -ge 1500 ] || die "only $free MB free here; building needs about 1500 MB for a while"

# ---- tools
if [ "$OS" = Linux ]; then
    missing=""
    command -v cc >/dev/null || missing="$missing gcc"
    command -v curl >/dev/null || missing="$missing curl"
    command -v pkg-config >/dev/null || missing="$missing pkg-config"
    [ -e /usr/include/alsa/asoundlib.h ] || missing="$missing libasound2-dev"
    [ -e /usr/include/pulse/pulseaudio.h ] || missing="$missing libpulse-dev"
    command -v rigctld >/dev/null || missing="$missing libhamlib-utils"
    if [ -n "$missing" ]; then
        command -v apt-get >/dev/null || die "these are needed first (Debian names):$missing. Fedora: gcc curl pkgconf alsa-lib-devel pulseaudio-libs-devel hamlib. Arch: base-devel curl alsa-lib libpulse hamlib"
        ask "Needed:$missing. Install with sudo apt-get?" || die "stopped. To do it yourself: sudo apt-get install$missing"
        sudo apt-get update -q
        # shellcheck disable=SC2086
        sudo apt-get install -y -q $missing
    fi
else
    xcode-select -p >/dev/null 2>&1 || die "Apple's command line tools are needed. Run  xcode-select --install  and then this again"
    if ! command -v rigctld >/dev/null; then
        command -v brew >/dev/null || die "Hamlib is needed for radio control. Install Homebrew (https://brew.sh), run  brew install hamlib  and then this again"
        ask "Hamlib is needed for radio control. Install it with brew?" || die "stopped. To do it yourself: brew install hamlib"
        brew install hamlib
    fi
fi

# ---- Rust
CARGO=""
for c in "$HOME/.cargo/bin/cargo" "$(command -v cargo || true)"; do
    [ -x "$c" ] || continue
    v=$("$c" --version 2>/dev/null | awk '{print $2}') || continue
    mi=$(echo "$v" | cut -d. -f2)
    if [ "$(echo "$v" | cut -d. -f1)" -gt 1 ] || [ "$mi" -ge "$MINOR" ]; then CARGO=$c; break; fi
done
if [ -z "$CARGO" ] && [ -x "$HOME/.cargo/bin/rustup" ]; then
    ask "Your Rust is older than 1.$MINOR. Update it (rustup update stable)?" || die "stopped"
    "$HOME/.cargo/bin/rustup" update stable
    CARGO="$HOME/.cargo/bin/cargo"
elif [ -z "$CARGO" ]; then
    ask "Rust 1.$MINOR or newer is needed. Install it in $HOME/.cargo (about 250 MB, no sudo)?" || die "stopped. Rust is at https://rustup.rs"
    tmp=$(mktemp -d); u="https://static.rust-lang.org/rustup/dist/$T/rustup-init"
    curl -sSfL -o "$tmp/rustup-init" "$u"; curl -sSfL -o "$tmp/sum" "$u.sha256"
    [ "$(sha "$tmp/rustup-init")" = "$(cut -d' ' -f1 "$tmp/sum")" ] || die "the Rust installer's checksum doesn't match"
    chmod +x "$tmp/rustup-init"
    "$tmp/rustup-init" -y --profile minimal --default-toolchain stable --no-modify-path
    rm -rf "$tmp"; CARGO="$HOME/.cargo/bin/cargo"
fi
PATH="$(dirname "$CARGO"):$PATH"; export PATH
say "using $("$CARGO" --version)"

# ---- build, one job at a time with little memory
if [ "$OS" = Linux ]; then mem=$(awk '/^MemTotal/ {print int($2/1024)}' /proc/meminfo); jobs=$(nproc)
else mem=$(($(sysctl -n hw.memsize) / 1048576)); jobs=$(sysctl -n hw.ncpu); fi
[ "$mem" -ge 3000 ] || jobs=1
B="$HERE/build"; rm -rf "$B"; mkdir -p "$B" "$HERE/bin"
tar -xzf "$HERE/source/$XARA.tar.gz" -C "$B"
say "building Xara ($jobs at a time); this can take several minutes on a small board"
(cd "$B/$XARA" && CARGO_TARGET_DIR="$B/x" "$CARGO" build --release --offline --frozen -j "$jobs" -p xara)
say "building OpenQTC"
(cd "$HERE/source/openqtc" && CARGO_TARGET_DIR="$B/r" "$CARGO" build --release --offline --locked -j "$jobs" -p openqtc)
install -m 755 "$B/x/release/xara" "$B/r/release/openqtc" "$HERE/bin/"
rm -rf "$B"
C="${XDG_CONFIG_HOME:-$HOME/.config}/OpenQTC"
if [ -f "$C/my-station.conf" ]; then say "done. Your settings are kept: $C/my-station.conf. Next:  ./start.sh --check"
elif [ -f "$HERE/my-station.conf" ]; then say "done. Your settings are in this folder: my-station.conf. Next:  ./start.sh --check"
else
    mkdir -p "$C"; cp "$HERE/example.conf" "$C/my-station.conf"
    say "done. Next: fill in $C/my-station.conf, then  ./start.sh --check"
fi
