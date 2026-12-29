#!/usr/bin/env bash
# install.sh - gets the newest OpenQTC release, checks it, and lets its setup.sh build and install it. The same for a first
# install and for an update:
#   /bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/jwheeler188/openqtc/main/install.sh)"
#   openqtc-station update       does the same with the copy that is installed
#   install.sh --news            only says which newer version there is, if any
# Everything goes to ~/.local/share/OpenQTC, settings and messages to ~/.config/OpenQTC. It never transmits.
set -u
APP="$HOME/.local/share/OpenQTC"; NEW=""
say() { echo "install: $*"; }
die() { echo "install: $*" >&2; exit 1; }
ask() { local a=""; read -r -p "$1 [y/N] " a || true; case "$a" in [yY]*) ;; *) return 1 ;; esac; }
sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
# 0.21.0 -> 0.21 beta, 0.21.1 -> 0.21.1 beta, 1.0.0-rc.1 -> 1.0 RC 1, 1.0.0 -> 1.0
name() { echo "$1" | awk -F'[.-]' '{ v = $1 "." $2 ($3 > 0 ? "." $3 : ""); print v (($4 == "rc") ? (" RC " $5) : (($1 == 0) ? " beta" : "")) }'; }
# the version as a number to compare; a release candidate comes before its release
rank() { echo "$1" | awk -F'[.-]' '{ printf "%d%04d%04d%04d\n", $1 + 1, $2, $3, ($4 == "rc" ? $5 : 9999) }'; }
have() { [ ! -x "$APP/current/bin/openqtc" ] || basename "$(cd -P "$APP/current" 2>/dev/null && pwd)" | sed -n 's/^openqtc-//p'; }

# the newest release: version, checksum and address, from GitHub's list. $1: seconds to wait
newest() {
    local list from=https://github.com/jwheeler188/openqtc/releases/download/ best=0 r v sum u
    [ -z "${OPENQTC_RELEASES:-}" ] || from=""       # only for tests: another list
    list=$(curl -fsSL -m "$1" "${OPENQTC_RELEASES:-https://api.github.com/repos/jwheeler188/openqtc/releases?per_page=20}") || return 1
    # GitHub writes each file's checksum before its address
    while IFS=' ' read -r v sum u; do
        r=$(rank "$v"); [ "$r" -gt "$best" ] || continue
        best=$r; VERSION=$v; SUM=$sum; URL=$u
    done <<X
$(printf '%s\n' "$list" | grep -oE '"(digest|browser_download_url)": *("[^"]*"|null)' | sed -E 's/^"([a-z_]+)": *"?([^"]*)"?$/\1 \2/' | FROM="$from" awk '
    $1 == "digest" { sum = $2; next }
    { u = $2; f = u; sub(/.*\//, "", f)
      if ((ENVIRON["FROM"] == "" || index(u, ENVIRON["FROM"]) == 1) && f ~ /^openqtc-[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?\.zip$/ && sum ~ /^sha256:[0-9a-f]+$/) {
          sub(/^openqtc-/, "", f); sub(/\.zip$/, "", f); sub(/^sha256:/, "", sum); print f, sum, u }
      sum = "" }')
X
    [ "$best" -gt 0 ]
}

main() {
    local old d z
    old=$(have)
    if [ "${1:-}" = --news ]; then
        [ -n "$old" ] && newest 10 2>/dev/null && [ "$(rank "$VERSION")" -gt "$(rank "$old")" ] && name "$VERSION"
        return 0
    fi
    [ $# = 0 ] || { say "it takes no options"; return 1; }
    [ "$(id -u)" != 0 ] || die "run it as your normal user, without sudo"
    if ! command -v unzip >/dev/null; then
        command -v apt-get >/dev/null || die "unzip is needed first"
        ask "unzip is needed. Install it with sudo apt-get?" || die "stopped. To do it yourself: sudo apt-get install unzip"
        sudo apt-get update -q && sudo apt-get install -y -q unzip || die "unzip wasn't installed, see above"
    fi
    newest 30 || die "GitHub doesn't give a version to install. Is the internet there? Nothing was changed"
    if [ -n "$old" ] && [ "$(rank "$VERSION")" -le "$(rank "$old")" ]; then say "you have the newest: $(name "$old")"; return 0; fi
    say "${old:+you have $(name "$old"); }getting OpenQTC $(name "$VERSION")"
    # not in /tmp, which is in memory on some systems: building needs 1500 MB
    mkdir -p "$APP" || die "can't write in $APP"
    find "$APP" -maxdepth 1 -name 'new.*' -mtime +1 -exec rm -rf {} + 2>/dev/null
    NEW=$(mktemp -d "$APP/new.XXXXXX") || die "can't write in $APP"
    trap 'rm -rf "$NEW"' EXIT; trap 'exit 1' INT TERM HUP
    z="$NEW/p.zip"; d="$NEW/openqtc-$VERSION"
    curl -fL -o "$z" "$URL" || die "the download failed. Nothing was changed"
    [ "$(sha "$z")" = "$SUM" ] || die "the download is damaged: its checksum doesn't match. Nothing was changed"
    unzip -q "$z" -d "$NEW" && [ -x "$d/setup.sh" ] || die "the package can't be unpacked. Nothing was changed"
    rm "$z"
    "$d/setup.sh" || die "not finished, see above.${old:+ $(name "$(have)") is installed}"
}
main "$@"      # last, so that half a download does nothing
