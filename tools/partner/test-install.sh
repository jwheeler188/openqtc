#!/usr/bin/env bash
# Tests installing, updating, going back and cleaning up, in a made-up home folder and with made-up releases. Nothing is compiled
# and nothing leaves this computer:  tools/partner/test-install.sh
set -u
P=$(cd "$(dirname "$0")/../.." && pwd); T=$(cd -P "$(mktemp -d)" && pwd); trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$T"' EXIT; bad=0
export HOME="$T/home dir" SHELL=/bin/zsh PATH="$T/path:/usr/bin:/bin:/usr/sbin:/sbin" OPENQTC_RELEASES="file://$T/list"; unset XDG_CONFIG_HOME
APP="$HOME/.local/share/OpenQTC"; CFG="$HOME/.config/OpenQTC"; OQ="$HOME/.local/bin/openqtc-station"; mkdir -p "$HOME/.cargo/bin" "$T/path"
is() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: '$2' instead of '$3'"; bad=1; fi; }
has() { is "$1" "$(grep -c -- "$2" "$T/out")" "${3:-1}"; }
sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
for c in rigctld rigctl pkg-config; do printf '#!/bin/sh\necho %s\n' $c >"$T/path/$c"; done
# a compiler that is quick, or fails on request
cat >"$HOME/.cargo/bin/cargo" <<'X'
#!/bin/sh
[ "$1" != --version ] || { echo "cargo 1.99.0"; exit; }
[ ! -e "$HOME/broken" ] || { echo "error: made-up"; exit 101; }
mkdir -p "$CARGO_TARGET_DIR/release"; for f in xara openqtc; do printf '#!/bin/sh\necho %s\n' $f >"$CARGO_TARGET_DIR/release/$f"; chmod +x "$CARGO_TARGET_DIR/release/$f"; done
X
chmod +x "$T/path"/* "$HOME/.cargo/bin/cargo"
# version, name: a package, first in the list
: >"$T/list"
release() {
    local d="$T/openqtc-$1" z="$T/openqtc-$1.zip"; mkdir -p "$d/source/openqtc/station"
    cp "$P/install.sh" "$P"/tools/partner/{openqtc-station,setup.sh,configure.sh,start.sh,example.conf,openqtc-rig-adapter.py,openqtc-share.py} "$d/"
    echo "OpenQTC $2, test version" >"$d/README.txt"; cp "$P/third_party/xara-0.1.4a-w5pl-20261231.tar.gz" "$d/source/"
    printf 'version = "%s"\n' "$1" >"$d/source/openqtc/station/Cargo.toml"; (cd "$T" && zip -qr "$z" "openqtc-$1"); rm -rf "$d"
    printf '{"tag_name": "v%s", "body": "say \\"digest\\": \\"no\\"", "assets": [{"digest": "sha256:%s", "browser_download_url": "file://%s"}]},\n' "$1" "${3:-$(sha "$z")}" "$z" >"$T/l"
    cat "$T/list" >>"$T/l"; mv "$T/l" "$T/list"
}
old() { mkdir -p "$HOME/openqtc-0.1.0-beta.$1/bin" "$HOME/openqtc-0.1.0-beta.$1/source"; : >"$HOME/openqtc-0.1.0-beta.$1/start.sh"; : >"$HOME/openqtc-0.1.0-beta.$1.zip"; }
run() { printf "$1" | "${@:2}" >"$T/out" 2>&1; }

for n in 3 18 19 20; do old $n; done; echo mine >"$HOME/openqtc-0.1.0-beta.3/my-station.conf"; : >"$HOME/openqtc-0.1.0-beta.18 (1).zip"; : >"$HOME/openqtc-0.1.0-beta.notes.txt"; mkdir "$HOME/openqtc"
mkdir -p "$CFG/data/station" "$HOME/Library/LaunchAgents" "$HOME/.config/systemd/user"; printf 'call = Q1AA\n' >"$CFG/my-station.conf"; echo old >"$CFG/data/station/saved"
echo "ExecStart=$HOME/openqtc-0.1.0-beta.19/start.sh" | tee "$HOME/Library/LaunchAgents/x.plist" >"$HOME/.config/systemd/user/x.service"
(cd "$HOME/openqtc-0.1.0-beta.20" && exec sleep 600) & running=$!; sleep 0.3

release 0.21.0 "0.21 beta"
run "" bash "$P/install.sh"; is "a first install" $? 0; [ $bad = 0 ] || { cat "$T/out"; exit 1; }
is "it says which one" "$("$OQ" version)" "OpenQTC 0.21 beta"
is "the settings stay" "$(cat "$CFG/my-station.conf")" "call = Q1AA"
is "without an answer nothing is deleted" "$(ls -d "$HOME"/openqtc-* | wc -l | tr -d ' ')" 10
is "only one folder of ours, nothing new in the home folder" "$(ls "$APP" | tr '\n' ' ')$(ls "$APP/versions")" "current versions openqtc-0.21.0"
is "and no line in the shell's settings" "$(ls "$HOME/.zshrc" 2>/dev/null)" ""

run 'y\n' "$OQ" clean; has "settings in an old folder keep it" "beta.3 stays: it holds something of yours (my-station.conf )"
has "one that starts automatically stays" "beta.19 stays: something"; has "a running one stays" "beta.20 stays: it is running"
is "the rest is deleted" "$(cd "$HOME" && ls -d openqtc* | tr '\n' ' ')" "openqtc openqtc-0.1.0-beta.19 openqtc-0.1.0-beta.20 openqtc-0.1.0-beta.3 openqtc-0.1.0-beta.notes.txt "
kill $running; wait $running 2>/dev/null; run 'n\n' "$OQ" clean; is "no means no" "$(ls -d "$HOME/openqtc-0.1.0-beta.20")" "$HOME/openqtc-0.1.0-beta.20"
rm "$HOME/Library/LaunchAgents/x.plist" "$HOME/.config/systemd/user/x.service"; run 'y\n' "$OQ" clean; is "later it goes" "$(cd "$HOME" && ls -d openqtc-*[0-9] | tr '\n' ' ')" "openqtc-0.1.0-beta.3 "

run '' "$OQ" update; has "nothing newer" "you have the newest: 0.21 beta"
is "no news either" "$("$APP/current/install.sh" --news)" ""
release 0.22.0 "0.22 beta"; release 0.21.1 "0.21.1 beta"
is "news, whatever the order of the list" "$("$APP/current/install.sh" --news)" "0.22 beta"
: >"$HOME/broken"; run '' "$OQ" update; is "a build that fails" "$? $("$OQ" version)" "1 OpenQTC 0.21 beta"; has "it says so" "0.21 beta is installed"; rm "$HOME/broken"
is "and leaves nothing behind" "$(ls "$APP" "$APP/versions" | grep -c new)" 0
run 'y\ny\n' "$OQ" update; is "an update" "$? $("$OQ" version)" "0 OpenQTC 0.22 beta"
is "the line for the terminal comes once" "$(grep -c OpenQTC "$HOME/.zshrc")" 1
is "the version before is kept" "$(ls "$APP/versions" | tr '\n' ' ')" "openqtc-0.21.0 openqtc-0.22.0 "

# what start.sh does at the first start of a version, and back
cp -Rp "$CFG" "$APP/before"; echo openqtc-0.22.0 >"$APP/before/.for"; echo openqtc-0.22.0 >"$APP/started"; echo new >"$CFG/data/station/saved"
run 'y\nn\n' "$OQ" back; is "back, with the present messages" "$("$OQ" version) $(cat "$CFG/data/station/saved")" "OpenQTC 0.21 beta new"
run 'y\n' "$OQ" back; is "and forward again" "$("$OQ" version)" "OpenQTC 0.22 beta"
run 'y\ny\n' "$OQ" back; is "back, with those from before" "$("$OQ" version) $(cat "$CFG/data/station/saved")" "OpenQTC 0.21 beta old"
run 'y\ny\n' "$OQ" back; is "nothing was lost by that" "$("$OQ" version) $(cat "$CFG/data/station/saved") $(ls -A "$CFG" | grep -c for)" "OpenQTC 0.22 beta new 0"

release 0.23.0 "0.23 beta" "$(printf '0%.0s' $(seq 64))"
run '' "$OQ" update; is "a damaged download is refused" "$? $("$OQ" version)" "1 OpenQTC 0.22 beta"; has "it says why" "checksum"
sed -i.b 1d "$T/list"; release 1.0.0-rc.1 "1.0 RC 1"; is "a release candidate" "$("$APP/current/install.sh" --news)" "1.0 RC 1"
(cd "$APP/versions/openqtc-0.21.0" && exec sleep 600) & running=$!; sleep 0.3
run '' "$OQ" update; is "of three versions the running one stays" "$(ls "$APP/versions" | tr '\n' ' ')" "openqtc-0.21.0 openqtc-0.22.0 openqtc-1.0.0-rc.1 "; kill $running
release 1.0.0 "1.0"; run '' "$OQ" update; is "the full release" "$("$OQ" version), $(ls "$APP/versions" | tr '\n' ' ')" "OpenQTC 1.0, openqtc-1.0.0 openqtc-1.0.0-rc.1 "
export OPENQTC_RELEASES="file://$T/nothing"; run '' "$OQ" update; is "no internet" $? 1; has "it says so" "Is the internet there"
exit $bad
