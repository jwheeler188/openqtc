#!/usr/bin/env bash
# start.sh - starts radio control (Hamlib), the modem (Xara) and the station, and stops all three together.
#
# People use it through the command openqtc-station, which has the list of what it does ("openqtc-station help").
#
# Nothing is ever transmitted until you press "Switch transmitting on" in the page.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
cd "$HERE" || exit 1
[ "$(uname -s)" != Darwin ] || PATH="$PATH:/opt/homebrew/bin:/usr/local/bin:$HOME/.local/share/OpenQTC/hamlib/bin"      # Homebrew's Hamlib
# Settings and messages: in ~/.config/OpenQTC, so that they outlive this folder. In this folder if only that has them.
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/OpenQTC/my-station.conf"
[ -f "$CONF" ] || [ ! -f "$HERE/my-station.conf" ] || CONF="$HERE/my-station.conf"
CONF="${OPENQTC_CONF:-$CONF}"
DATA="${OPENQTC_DATA:-$(dirname "$CONF")/data}"
PAGE="${OPENQTC_PORT:-8470}"
LISTEN=""
VARA="${XARA_PORT:-8300}"
KISS="${XARA_KISS:-8100}"
XPID=""; RPID=""; SPID=""; MPID=""
say() { echo "start: $*"; }
stop_all() {
    trap '' INT TERM HUP
    if [ -n "$MPID" ]; then kill "$MPID" 2>/dev/null; wait "$MPID" 2>/dev/null; MPID=""; fi      # sharing: tells the others we're gone
    # The station first: it switches transmitting off. Then the modem, which lets the radio go. Radio control last.
    if [ -n "$SPID" ]; then
        bin/openqtc stop --port "$PAGE" >/dev/null 2>&1
        kill "$SPID" 2>/dev/null; wait "$SPID" 2>/dev/null
    fi
    if [ -n "$XPID" ]; then
        kill "$XPID" 2>/dev/null
        for _ in 1 2 3 4 5 6 7 8 9 10; do kill -0 "$XPID" 2>/dev/null || break; sleep 0.5; done
        kill -9 "$XPID" 2>/dev/null; wait "$XPID" 2>/dev/null
        rig "T 0" 1 >/dev/null 2>&1       # receive, to be certain
    fi
    if [ -n "$RPID" ]; then kill "$RPID" 2>/dev/null; wait "$RPID" 2>/dev/null; fi
    XPID=""; RPID=""; SPID=""
}
die() { echo "start: $*" >&2; stop_all; exit 1; }
get() { sed -n -E "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*(.*)\$/\1/p" "$CONF" | sed -E 's/[[:space:]]+#.*$//; s/[[:space:]]+$//' | tail -n 1; }
used() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }
# asks radio control: command, number of lines to read
rig() {
    local l i=0
    exec 3<>"/dev/tcp/${RIGAT%:*}/${RIGAT##*:}" || return 1
    printf '%s\n' "$1" >&3
    while [ $i -lt "$2" ]; do IFS= read -r -t 4 l <&3 || { exec 3>&-; return 1; }; echo "$l"; i=$((i + 1)); done
    exec 3>&-
}

# Packs a fixed list of logs, so that anything else in the folder stays here: the sharing password (station/sharing.conf),
# messages, received files. Works while the station runs. Nothing is sent anywhere.
report() {
    local t n o f pw
    umask 077
    t=$(mktemp -d) || exit 1
    # shellcheck disable=SC2064
    trap "rm -rf '$t'" EXIT
    n="openqtc-report-$(date +%Y%m%d-%H%M%S)"; o="$HOME/$n.tar.gz"
    mkdir "$t/$n"
    pw=$(sed -n 's/^password[[:space:]]*=[[:space:]]*//p' "$DATA/station/sharing.conf" 2>/dev/null | head -n 1)
    for f in "$CONF" "$DATA"/{station.conf,check.txt,xara.log,xara-error.txt,rigctld.log,station-error.txt,sharing.log} "$DATA"/station/{radio.log,radio.log.old}; do
        [ -f "$f" ] || continue
        # the newest 4 MB; the home folder's name is often a person's
        tail -c 4000000 "$f" | HOME_DIR="$HOME" LC_ALL=C awk 'BEGIN { h = ENVIRON["HOME_DIR"] } { o = ""; while (h != "" && (i = index($0, h))) { o = o substr($0, 1, i - 1) "~"; $0 = substr($0, i + length(h)) } print o $0 }' >"$t/$n/$(basename "$f")"
        # it is in none of these files; should it ever get into one, that file stays here
        if [ -n "$pw" ] && LC_ALL=C grep -qF -- "$pw" "$t/$n/$(basename "$f")"; then rm "$t/$n/$(basename "$f")"; say "left out $(basename "$f"): your sharing password is in it"; fi
    done
    [ -n "$(ls "$t/$n")" ] || die "no logs yet in $DATA"
    { date -u '+%Y-%m-%d %H:%M:%SZ'; uname -srm; basename "$HERE"; rigctld --version 2>/dev/null | head -n 1; } >"$t/$n/about.txt"
    tar -czf "$o" -C "$t" "$n" || die "the report couldn't be written"
    say "made $o with:"
    (cd "$t/$n" && ls) | sed 's/^/    /'
    say "not in it: your sharing password, saved messages and received files. radio.log does hold the text of messages that went over the air, and my-station.conf your call sign and grid square"
}

CHECK=0
case "${1:-}" in
    --listen) [ $# -le 2 ] || die "listen takes an address and nothing else (it says: ${*:3}). A radio without CAT needs no command of its own: OpenQTC starts the adapter from the settings, see  openqtc-station setup" ;;
    ""|--check|--report|--stop) [ $# -le 1 ] || die "${1#--} takes nothing more (it says: ${*:2})" ;;
esac
case "${1:-}" in
    "") ;;
    --check) CHECK=1 ;;
    --listen) LISTEN="${2:-}"; [ -n "$LISTEN" ] || die "which address? For instance  openqtc-station listen 0.0.0.0:$PAGE" ;;
    --radios)
        command -v rigctld >/dev/null || die "Hamlib isn't installed: brew install hamlib on a Mac, sudo apt-get install libhamlib-utils on Linux"
        [ -n "${2:-}" ] || die "which radio? For instance  openqtc-station radios ft-991"
        rigctld -l 2>/dev/null | grep -i -- "$2" || echo "Not found. Try only the number, such as 991."; exit ;;
    --ports)
        if [ "$(uname -s)" = Darwin ]; then ls /dev/cu.* 2>/dev/null; else ls -d /dev/serial/by-id/* 2>/dev/null || echo "No USB serial port found. Is the radio plugged in and on?"; fi; exit ;;
    --sound)
        [ -x bin/xara ] || die "run  openqtc-station update"
        if [ "$(uname -s)" = Darwin ]; then bin/xara --list-devices --audio coreaudio
        else echo "For sound = pulse:"; bin/xara --list-devices --audio pulse; echo; echo "For sound = alsa:"; bin/xara --list-devices --audio alsa; fi; exit ;;
    --report) report; exit ;;
    --stop) [ ! -f "$CONF" ] || LISTEN=$(get listen); [ -z "$LISTEN" ] || PAGE="${LISTEN##*:}"; exec bin/openqtc stop --port "$PAGE" ;;
    *) die "there is no \"$1\". See  openqtc-station help" ;;
esac

# ---- settings
[ -n "$LISTEN" ] || [ ! -f "$CONF" ] || LISTEN=$(get listen)
if [ -n "$LISTEN" ]; then
    printf '%s' "$LISTEN" | grep -Eq '^[0-9]+(\.[0-9]+){3}:[0-9]+$' || die "listen needs an address and a port, such as 0.0.0.0:$PAGE (it says: $LISTEN)"
    PAGE="${LISTEN##*:}"
fi
[ -x bin/xara ] && [ -x bin/openqtc ] || die "run  openqtc-station update"
[ -f "$CONF" ] || die "$CONF is missing: run openqtc-station setup"
say "settings: $CONF"
[ "$CONF" = "$HERE/my-station.conf" ] || [ ! -f "$HERE/my-station.conf" ] || say "the my-station.conf in this folder isn't used"
call=$(get call); grid=$(get grid); bands=$(get bands); sound=$(get sound); in=$(get sound_in); out=$(get sound_out)
drive=$(get drive); mode=$(get mode); RIGAT=$(get rigctld); radio=$(get radio); port=$(get port); speed=$(get speed); ptt=$(get ptt); handshake=$(get handshake)
case "$call" in ""|N0CALL|n0call) die "no call sign yet: run openqtc-station setup, or fill in $CONF" ;; esac
case "$grid" in ""|AA00) die "put your grid square in my-station.conf" ;; esac
# only these two: the station itself reaches Xara at 127.0.0.1
XLISTEN=$(get xara_listen); XLISTEN="${XLISTEN:-127.0.0.1}"
case "$XLISTEN" in 127.0.0.1|0.0.0.0) ;; *) die "xara_listen is 0.0.0.0 to open Xara to your network, or leave the line out (it says: $XLISTEN)" ;; esac
case "$sound" in alsa|pulse|coreaudio) ;; *) die "sound is alsa, pulse or coreaudio (it says: $sound)" ;; esac
[ -n "$in" ] && [ -n "$out" ] || die "sound_in and sound_out are needed: openqtc-station sound shows the names"
printf '%s' "$drive" | grep -Eq '^(0|-[0-9]+(\.[0-9]+)?)$' || die "drive is 0 or less, such as -15 (it says: $drive)"
alone=$(get unattended); alone="${alone:-yes}"
case "$bands" in *fm*) kind="--fm narrow" ;; *) kind="--hf 500" ;; esac
mkdir -p "$DATA" || exit 1
# the names must be there as they are written: a wrong one is found now, not on the air
list=$(bin/xara --list-devices --audio "$sound" 2>&1) || die "the sound cards can't be listed: $list"
there() { printf '%s\n' "$list" | awk -v want="$1:" -v dev="$2" '/^[a-z]+ (capture|playback):/ { on = ($2 == want); next } on { s = $0; sub(/^ +/, "", s); sub(/  \(.*$/, "", s); if (s == dev) f = 1 } END { exit !f }'; }
there capture "$in" || { printf '%s\n' "$list"; die "sound_in \"$in\" isn't there: copy a name from the capture list above"; }
there playback "$out" || { printf '%s\n' "$list"; die "sound_out \"$out\" isn't there: copy a name from the playback list above"; }
for p in "$VARA" "$KISS" "$PAGE"; do used "$p" && die "port $p is in use: another Xara, VARA or OpenQTC is running. Close it first"; done

# ---- the station's own settings file
OWN=$RIGAT; RIGAT="${RIGAT:-127.0.0.1:${RIG_PORT:-4532}}"
cat >"$DATA/station.conf" <<X
# Written by start.sh from my-station.conf at every start. Change that one.
call = $call
grid = $grid
class = $(get class)
bands = $bands
$(grep -E '^[[:space:]]*[0-9a-z]+\.(home|channels|direct)[[:space:]]*=' "$CONF")
modem = 127.0.0.1
ports = $VARA $((VARA + 1)) $KISS
rig = $RIGAT
mode = $mode
tune = $(get tune)
relay = $(get relay)
give_up = $(get give_up)
give_up_relay = $(get give_up_relay)
away = $(get away)
test = $(get test)
unattended = $alone
folder = $DATA/station
$(grep -E '^[[:space:]]*(block|hourly|outside|bulletins)[[:space:]]*=' "$CONF")
X
# a second radio, for FM: its Xara and its rigctld are started by you, this script looks after the first radio only
if grep -Eq '^[[:space:]]*fm\.[a-z_]+[[:space:]]*=' "$CONF"; then
    grep -E '^[[:space:]]*(fm\.[a-z_]+|gateway|second_radio)[[:space:]]*=' "$CONF" >>"$DATA/station.conf"
    case "$(get second_radio)" in [nN]*) ;; *) say "a second radio for FM: start its Xara (--fm narrow) and its radio control yourself, this script doesn't" ;; esac
fi
home=$(bin/openqtc check "$DATA/station.conf" 2>"$DATA/check.txt") || { cat "$DATA/check.txt" >&2; die "my-station.conf needs a change, see above"; }
home=$(printf '%s' "$home" | sed -n 's/.* home \([0-9.]*\) kHz$/\1/p')

# ---- radio control
trap 'echo; say "stopping"; stop_all; exit 0' INT TERM HUP
# Without CAT openqtc-rig-adapter.py stands in for Hamlib. It is started here, unless it or another program answers already.
adapter=""; saved="${XDG_CONFIG_HOME:-$HOME/.config}/OpenQTC/openqtc-rig-adapter.json"
case "$OWN" in
    127.*|localhost:*) if ! used "${OWN##*:}"; then case "$(get tune)" in [nN]*) adapter=fixed ;; *) [ ! -f "$saved" ] || adapter=saved ;; esac; fi ;;
esac
if [ -n "$adapter" ]; then
    command -v python3 >/dev/null || die "python3 is needed for a radio without CAT"
    set -- --port "${OWN##*:}"
    if [ $adapter = fixed ]; then
        [ -n "$home" ] || die "the home frequency isn't known: run  openqtc-station update"
        [ -e "$port" ] || die "nothing answers at $OWN, and the port that keys the radio, $port, isn't there. openqtc-station ports shows yours: put it in the  port  line of $CONF"
        [ -r "$port" ] && [ -w "$port" ] || die "no permission for $port: run  sudo usermod -aG dialout $USER  then log out and in"
        set -- "$@" --fixed "$home" "$port"
        side="upper sideband"; case "$bands" in *fm*) side=FM ;; esac
        say "the computer can't tune this radio (tune = no): set it to $home kHz, $side, by hand, and leave the dial alone"
    fi
    set -m      # in a group of its own, as rigctld below
    python3 openqtc-rig-adapter.py "$@" >"$DATA/rigctld.log" 2>&1 &
    RPID=$!
    set +m
    for _ in 1 2 3 4 5 6 7 8 9 10; do used "${OWN##*:}" && break; kill -0 "$RPID" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$RPID" 2>/dev/null || { cat "$DATA/rigctld.log" >&2; die "the adapter for a radio without CAT didn't start, see above"; }
fi
low="" conf=""
if [ -z "$OWN" ]; then
    used "${RIGAT##*:}" && die "port ${RIGAT##*:} is in use, probably by your own rigctld: close it, or set  rigctld = $RIGAT"
    command -v rigctld >/dev/null || die "Hamlib isn't installed: brew install hamlib on a Mac, sudo apt-get install libhamlib-utils on Linux"
    case "$radio" in ""|0|*[!0-9]*) die "put your radio's number in my-station.conf: openqtc-station radios NAME" ;; esac
    set -- -m "$radio" -T 127.0.0.1 -t "${RIGAT##*:}"
    if [ "$radio" != 1 ]; then      # 1 is Hamlib's pretend radio, for trying this out
        [ -e "$port" ] || die "serial port $port isn't there: openqtc-station ports shows yours"
        [ -r "$port" ] && [ -w "$port" ] || die "no permission for $port: run  sudo usermod -aG dialout $USER  then log out and in"
        set -- "$@" -r "$port" -s "$speed"
        case "$handshake" in
            "") ;;
            None|Hardware|XONXOFF) conf="serial_handshake=$handshake" ;;
            *) die "handshake is None, Hardware or XONXOFF, or leave the line out (it says: $handshake)" ;;
        esac
        case "$ptt" in
            # Opening a port raises RTS and DTR, and an interface that keys by one of them would keep the radio transmitting.
            # RTS has work of its own with a CTS/RTS handshake.
            CAT) low="dtr_state=OFF"
                 case "${handshake:-$(rigctl -m "$radio" --dump-caps 2>/dev/null | grep -i '^Serial speed')}" in Hardware|*CTS/RTS*) ;; *) low="rts_state=OFF,$low" ;; esac ;;
            RTS|DTR) set -- "$@" -P "$ptt" -p "$port" ;;
            *) die "ptt is CAT, RTS or DTR (it says: $ptt)" ;;
        esac
    fi
    control() {
        set -m      # in a group of its own, so that Ctrl-C can't end radio control before the modem has let the radio go
        rigctld "$@" >"$DATA/rigctld.log" 2>&1 &
        RPID=$!
        set +m
        for _ in 1 2 3 4 5 6 7 8 9 10; do used "${RIGAT##*:}" && break; kill -0 "$RPID" 2>/dev/null || break; sleep 0.5; done
    }
    all="$conf"; [ -z "$low" ] || all="${conf:+$conf,}$low"
    control "$@" ${all:+-C "$all"}
fi
f=$(rig f 1 2>/dev/null) || f=""
# no answer: maybe the interface gets its power from RTS or DTR. Then they stay as the port has them.
case "$f" in ""|RPRT*|*[!0-9.]*) if [ -n "$low" ]; then
    kill "$RPID" 2>/dev/null; wait "$RPID" 2>/dev/null
    control "$@" ${conf:+-C "$conf"}
    f=$(rig f 1 2>/dev/null) || f=""
fi ;; esac
case "$f" in ""|RPRT*|*[!0-9.]*) tail -n 3 "$DATA/rigctld.log" 2>/dev/null; [ -z "$OWN" ] || [ -n "$RPID" ] || die "nothing answers at $OWN, the  rigctld  line in $CONF. Start that program first, or take the line out"; die "the radio doesn't answer. Is it on? Check radio, port and speed (the radio's own CAT speed)" ;; esac
say "the radio answers: it is on $f Hz, $(rig m 2 2>/dev/null | head -n 1)"

[ "$CHECK" = 0 ] || { say "all in order: $call, $grid, bands $bands. Start it:  openqtc-station"; stop_all; exit 0; }

# ---- the first start of a new version: keep the settings and messages as they are now, for "openqtc-station back"
APP="$HOME/.local/share/OpenQTC"; v=$(basename "$HERE")
if [ "$HERE" = "$(cd -P "$APP/current" 2>/dev/null && pwd)" ] && [ "$CONF" = "${XDG_CONFIG_HOME:-$HOME/.config}/OpenQTC/my-station.conf" ] && [ "$(cat "$APP/started" 2>/dev/null)" != "$v" ]; then
    rm -rf "$APP/before.new"
    if cp -Rp "$(dirname "$CONF")" "$APP/before.new" && echo "$v" >"$APP/before.new/.for"; then
        rm -rf "$APP/before"; mv "$APP/before.new" "$APP/before" && echo "$v" >"$APP/started"
    else rm -rf "$APP/before.new"; die "your settings and messages can't be copied before the first start of this version. Is the disk full?"; fi
fi

# ---- modem, then station
log="$DATA/xara.log"
[ ! -f "$log" ] || [ "$(wc -c <"$log")" -lt 5000000 ] || mv "$log" "$log.old"
set -m
# shellcheck disable=SC2086
bin/xara --call "$call" $kind --audio "$sound" --capture "$in" --playback "$out" --radio --ptt "rigctld:$RIGAT" --drive-db "$drive" --tx-buffer-ms 100 --addr "$XLISTEN" --port "$VARA" --kiss-port "$KISS" --log "$log" >/dev/null 2>"$DATA/xara-error.txt" &
XPID=$!
set +m
for _ in $(seq 1 20); do used "$KISS" && break; kill -0 "$XPID" 2>/dev/null || break; sleep 0.5; done
used "$KISS" || { cat "$DATA/xara-error.txt" >&2; tail -n 5 "$log" 2>/dev/null; die "Xara didn't start, see above"; }
set -m
bin/openqtc radio --settings "$DATA/station.conf" --bands-in "$CONF" --listen "${LISTEN:-127.0.0.1:$PAGE}" >"$DATA/station-error.txt" 2>&1 &
SPID=$!
set +m
for _ in $(seq 1 20); do used "$PAGE" && break; kill -0 "$SPID" 2>/dev/null || break; sleep 0.5; done
used "$PAGE" || { cat "$DATA/station-error.txt" >&2; die "the station didn't start, see above"; }
# Sharing over the internet: does nothing until a login is put in. The station runs the same without it.
if command -v python3 >/dev/null && [ -f openqtc-share.py ]; then
    set -m
    python3 openqtc-share.py --folder "$DATA/station" --page "$PAGE" >"$DATA/sharing.log" 2>&1 &
    MPID=$!
    set +m
fi
say "running, transmitting is OFF. Open  http://127.0.0.1:$PAGE  in a browser on this computer. Ctrl-C stops everything"
case "$alone" in
    [yY]*) say "after $(get away) minutes without you at the page it goes on alone: 500 Hz only, at most 10 minutes of transmitting an hour. To have it stop instead:  unattended = no  in $CONF" ;;
    *) say "after $(get away) minutes without you at the page transmitting goes off (unattended = no)" ;;
esac
case "$LISTEN" in ""|127.*) ;; *) say "the page is open to your network too, at this computer's address, port $PAGE. No password: anyone there can transmit" ;; esac
[ "$XLISTEN" = 127.0.0.1 ] || say "Xara is open to your network too, port $KISS (xara_listen). No password: programs there can transmit, and OpenQTC's limits don't count for them"
# one small request to GitHub a start, which says nothing about you. Not with  update_check = no
case "$(get update_check)" in [nN]*) ;; *) [ ! -x install.sh ] || (n=$(./install.sh --news </dev/null 2>/dev/null); [ -z "$n" ] || say "OpenQTC $n is out. To get it:  openqtc-station update") & ;; esac
while :; do
    sleep 1 & wait $!
    kill -0 "$SPID" 2>/dev/null || { tail -n 3 "$DATA/station-error.txt"; die "the station stopped by itself; everything is stopped"; }
    kill -0 "$XPID" 2>/dev/null || { tail -n 3 "$log"; die "Xara stopped by itself; everything is stopped. If the radio transmits, switch it off"; }
    [ -z "$RPID" ] || kill -0 "$RPID" 2>/dev/null || die "radio control stopped by itself; everything is stopped. If the radio transmits, switch it off"
done
