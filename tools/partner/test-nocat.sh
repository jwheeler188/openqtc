#!/usr/bin/env bash
# Tests a radio without CAT: OpenQTC starts the adapter from the settings. With a pretended port, in a folder of its own, and
# the station program that is installed, or another:  OPENQTC=target/release/openqtc tools/partner/test-nocat.sh
set -u
P=$(cd "$(dirname "$0")" && pwd); T=$(cd -P "$(mktemp -d)" && pwd); bad=0; other=""
trap '[ -z "$other" ] || kill $other 2>/dev/null; rm -rf "$T"' EXIT
Q="${OPENQTC:-$HOME/.local/share/OpenQTC/current/bin/openqtc}"; [ -x "$Q" ] || { echo "no program at $Q"; exit 1; }
is() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: '$2' instead of '$3'"; sed 's/^/        /' "$T/out"; bad=1; fi; }
has() { is "$1" "$(grep -c -- "$2" "$T/out")" "${3:-1}"; }
mkdir -p "$T/bin" "$T/path" "$T/config/OpenQTC"; cp "$P"/{configure.sh,start.sh,example.conf} "$T/"; cp "$P/openqtc-rig-adapter.py" "$T/real.py"; cp "$Q" "$T/bin/openqtc"; : >"$T/usb-port"
printf '#!/bin/sh\nprintf "alsa capture:\\n  plughw:CARD=Device,DEV=0  (USB)\\nalsa playback:\\n  plughw:CARD=Device,DEV=0  (USB)\\n"\n' >"$T/bin/xara"
printf '#!/bin/sh\necho "%s"\n' "$T/usb-port" >"$T/path/ls"; printf '#!/bin/sh\necho "$*" >>"%s/hamlib"\n' "$T" | tee "$T/path/rigctl" >"$T/path/rigctld"
chmod +x "$T"/bin/* "$T"/path/*
# the real adapter, but a pretended radio instead of the port; it writes down how it was started
cat >"$T/openqtc-rig-adapter.py" <<'X'
import json, os, sys
d = os.path.dirname(os.path.abspath(__file__)); a = sys.argv[1:]
with open(d + "/started", "a") as f: f.write(" ".join(a).replace(d + "/", "") + "\n")
if "--setup" in a: json.dump({}, open(d + "/config/OpenQTC/openqtc-rig-adapter.json", "w")); sys.exit()
a = ["--pretend" if x.endswith("/usb-port") else x for x in a]
if "--pretend" not in a: a.append("--pretend")       # the commands saved by --setup need a radio
os.execv(sys.executable, [sys.executable, d + "/real.py"] + a)
X
export PATH="$T/path:$PATH" XDG_CONFIG_HOME="$T/config" XARA_PORT=28300 XARA_KISS=28100 OPENQTC_PORT=28470 RIG_PORT=24532; C="$T/config/OpenQTC/my-station.conf"
unset OPENQTC_CONF OPENQTC_DATA
v() { sed -n -E "s/^$1 *= *//p" "$C"; }
put() { grep -v "^$1 *=" "$C" >"$T/c"; echo "$1 = $2" >>"$T/c"; cp "$T/c" "$C"; }
check() { rm -f "$T/started"; "$T/start.sh" --check >"$T/out" 2>&1; }
busy() { (exec 3<>"/dev/tcp/127.0.0.1/24532") 2>/dev/null; }

# the settings a tester with a radio that is only keyed had before, with two programs to start: nothing to change in them
sed -E 's/^call .*/call = Q1AA/;s/^grid .*/grid = FN31/;s/^bands .*/bands = 40m/;s/^tune .*/tune = no/;s/^mode .*/mode = USB/' "$P/example.conf" >"$C"
put port "$T/usb-port"; put rigctld 127.0.0.1:24532
check; is "settings from before work" $? 0; is "the adapter is started, on the usual frequency" "$(cat "$T/started")" "--port 24532 --fixed 7102.75 usb-port"
has "it says where to put the radio" "set it to 7102.75 kHz, upper sideband, by hand"; busy; is "and it is stopped again" $? 1
put 40m.home 7093.0; check; is "a home frequency of one's own" "$(cat "$T/started")" "--port 24532 --fixed 7093 usb-port"
grep -v 40m.home "$C" >"$T/c"; cp "$T/c" "$C"; put bands 2mfm; put mode FM; check; is "FM" "$(cat "$T/started") $(grep -c 'kHz, FM, by hand' "$T/out")" "--port 24532 --fixed 145570 usb-port 1"
put bands 40m; put mode USB; put port /dev/serial/by-id/usb-XXXX; check; is "without its port it stops" $? 1; has "and says what to do" "isn't there. openqtc-station ports"; put port "$T/usb-port"

# an adapter in a terminal of its own, as before
python3 "$T/real.py" --port 24532 --fixed 7102.75 --pretend >/dev/null 2>&1 & other=$!; for _ in 1 2 3 4 5 6 7 8 9 10; do busy && break; /bin/sleep 0.3; done
check; is "one that runs already is used" "$? $(ls "$T/started" >/dev/null; [ -e "$T/started" ] || echo none)" "0 none"; busy; is "and left running" $? 0
kill $other; wait $other 2>/dev/null; other=""

# commands of its own
put tune yes; check; is "neither CAT nor commands" $? 1; has "it says what is missing" "nothing answers at 127.0.0.1:24532"
echo '{}' >"$T/config/OpenQTC/openqtc-rig-adapter.json"; check; is "with saved commands" "$? $(cat "$T/started")" "0 --port 24532"

# words that don't belong there
"$T/start.sh" --listen 0.0.0.0:28470 adapter --fixed 7102.75 x >"$T/out" 2>&1; is "two commands in one are refused" $? 1; has "it says why" "it says: adapter --fixed 7102.75 x"
"$T/start.sh" --check now >"$T/out" 2>&1; is "so is a word too many" $? 1

# the setup, from nothing: call, grid, HF, none, power down, port, can it tune: no, sound in and out, page, alone, sharing
rm "$C" "$T/config/OpenQTC/openqtc-rig-adapter.json" "$T/started"
printf 'Q1AA\nFN31\n\nnone\ny\n1\nn\n1\n1\nn\nn\nn\n' | "$T/configure.sh" >"$T/out" 2>&1; is "the setup" "$? $(v tune) $(v bands)" "0 no 40m"
has "ends with everything in order" "all in order: Q1AA"; has "and one command to start" "Start it with:   openqtc-station"
is "it started the adapter itself" "$(cat "$T/started" 2>/dev/null)" "--port 4532 --fixed 7102.75 usb-port"
is "Hamlib was never used" "$(cat "$T/hamlib" 2>/dev/null)" ""
exit $bad
