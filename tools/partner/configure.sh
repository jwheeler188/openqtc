#!/usr/bin/env bash
# configure.sh - asks about your station, finds the radio and the sound card, and saves the settings:  openqtc-station setup
# It reads the radio's frequency to test the connection. It never transmits. Run it again whenever something changes.
set -u
HERE=$(cd "$(dirname "$0")" && pwd); cd "$HERE" || exit 1
OS=$(uname -s); [ "$OS" != Darwin ] || PATH="$PATH:/opt/homebrew/bin:/usr/local/bin:$HOME/.local/share/OpenQTC/hamlib/bin"
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/OpenQTC/my-station.conf"
[ -f "$CONF" ] || [ ! -f "$HERE/my-station.conf" ] || CONF="$HERE/my-station.conf"
CONF="${OPENQTC_CONF:-$CONF}"
TAB=$(printf '\t'); T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; trap 'echo; echo "Stopped. Nothing was saved."; exit 1' INT TERM
die() { echo "configure: $*" >&2; exit 1; }
[ -x bin/xara ] || die "run  openqtc-station update"
command -v rigctl >/dev/null || die "Hamlib isn't installed: brew install hamlib on a Mac, sudo apt-get install libhamlib-utils on Linux"
[ -f "$CONF" ] || { mkdir -p "$(dirname "$CONF")" && cp example.conf "$CONF"; } || exit 1
cp "$CONF" "$T/new"
get() { sed -n -E "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*(.*)\$/\1/p" "$CONF" | sed -E 's/[[:space:]]+#.*$//; s/[[:space:]]+$//' | tail -n 1; }
# puts a value in its line; an empty value makes the line a remark
put() {
    K="$1" V="$2" awk 'BEGIN { k = ENVIRON["K"]; v = ENVIRON["V"]; p = "^[ \t]*(# )?" k "[ \t]*=" }
        !done && $0 ~ p { done = 1; if (v != "") printf "%-9s = %s\n", k, v; else print ($0 ~ /^[ \t]*#/ ? "" : "# ") $0; next }
        { print } END { if (!done && v != "") printf "%-9s = %s\n", k, v }' "$T/new" >"$T/n2" && mv "$T/n2" "$T/new"
}
# question, default -> A
ask() { local d=""; [ -z "$2" ] || d=" [$2]"; read -r -p "$1$d: " A || { echo; echo "Stopped. Nothing was saved."; exit 1; }; A="${A:-$2}"; }
yes() { while :; do ask "$1 (y/n)" "$2"; case "$A" in [yY]*) return 0 ;; [nN]*) return 1 ;; esac; done; }
# title, file with one choice a line, default number -> A is the number
pick() {
    local n; n=$(wc -l <"$2" | tr -d ' ')
    awk '{ printf "   %2d  %s\n", NR, $0 }' "$2"
    while :; do ask "   $1" "$3"; case "$A" in ""|*[!0-9]*) ;; *) [ "$A" -ge 1 ] && [ "$A" -le "$n" ] && return ;; esac; echo "   A number from 1 to $n, please."; done
}
line() { sed -n "$1p" "$2"; }

# Sharing between testers. The package brings their shared login in testers.conf; without that file it is asked for.
SERVER=u9409243.aka.us-east-1.emqxsl.com      # the testers' own; station/src/share.rs has its name too
SH="${OPENQTC_DATA:-$(dirname "$CONF")/data}/station/sharing.conf"; share=""
from() { sed -n "s/^$1 = //p" "$2" 2>/dev/null | head -n 1; }
use() { share="mode = $4${TAB}server = $1${TAB}login = $2${TAB}password = $3${TAB}schedule = ${5:-yes}${TAB}waiting = ${6:-yes}${TAB}log = ${7:-no}"; }
sharing() {
    local server login pw have tl tp mode; have=$(from server "$SH"); login=$(from login "$SH")
    tl=$(from login testers.conf); tp=$(from password testers.conf); [ -n "$tp" ] || tl=""
    # the testers' login is saved already: a new password for it comes with the package, everything else stays
    if [ -n "$tl" ] && [ "$login" = "$tl" ] && [ "$have" = "$SERVER" ]; then
        [ "$(from password "$SH")" = "$tp" ] || use "$SERVER" "$tl" "$tp" "$(from mode "$SH")" "$(from schedule "$SH")" "$(from waiting "$SH")" "$(from log "$SH")"
        [ "${1:-}" ] || return 0
    fi
    # an update asks only those who were never asked
    if [ -z "${1:-}" ]; then [ -n "$tl" ] && [ -z "$login" ] && [ "$(from mode "$SH")" != off ] || return 0; echo; fi
    echo "${1:+$1. }Sharing with the other testers over the internet"
    echo "   It shows them your call sign, grid square, frequency, next beacon, whom you hear, and for whom messages wait here."
    echo "   Messages themselves only go by radio, and nothing from the internet can make your station transmit."
    if [ -n "$login" ] && yes "   It is set up with $have. Leave it as it is?" y; then :
    elif [ -n "$tl" ]; then
        if yes "   Take part? You can switch it off under Settings in the page" y; then use "$SERVER" "$tl" "$tp" both; else share="mode = off"; fi
    elif yes "   Take part? You need a login for the test server" y; then
        ask "   Login (Enter = later, under Settings in the page)" ""
        if [ -n "$A" ]; then
            login=$A; ask "   Server" "${have:-$SERVER}"; server=$A
            while ! printf '%s' "$server" | grep -Eq '^[A-Za-z0-9.-]+(:[0-9]{1,5})?$'; do ask "   Only its name, such as mqtt.example.org, or name:port" ""; server=$A; done
            read -r -s -p "   Password (it isn't shown): " pw || exit 1; echo
            use "$server" "$login" "$pw" both
        fi
    else share="mode = off"; fi
}
save_sharing() {      # with the password in it: only for your own eyes
    [ -n "$share" ] || return 0
    (umask 077; mkdir -p "$(dirname "$SH")" && rm -f "$SH" && printf '%s\n' "$share" | tr '\t' '\n' >"$SH") || die "can't write $SH"
}
if [ "${1:-}" = --sharing ]; then sharing; save_sharing; exit 0; fi      # setup.sh, after an update

echo
echo "This sets up your station. Enter takes the answer in [brackets], Ctrl-C stops without saving."
echo
echo "1. You"
d=$(get call); case "$d" in N0CALL) d="" ;; esac
while :; do ask "   Your call sign" "$d"; call=$(printf '%s' "$A" | tr '[:lower:]' '[:upper:]'); printf '%s' "$call" | grep -Eq '^[A-Z0-9]{1,3}[0-9][A-Z0-9]*[A-Z](-[0-9]{1,2})?$' && break; echo "   That doesn't look like a call sign."; done
d=$(get grid); case "$d" in AA00) d="" ;; esac
while :; do ask "   Your grid square, such as FN31" "$d"; grid=$A; printf '%s' "$grid" | grep -Eiq '^[A-R]{2}[0-9]{2}([A-X]{2})?$' && break; echo "   Two letters and two digits, such as FN31."; done
put call "$call"; put grid "$(printf '%s' "$grid" | cut -c1-2 | tr '[:lower:]' '[:upper:]')$(printf '%s' "$grid" | cut -c3- | tr '[:upper:]' '[:lower:]')"

echo
echo "2. Your radio"
cat_=1; tune=yes; plain=USB; two=""; bands=$(get bands); near=$(get fm.bands); d=1
case "$bands" in *fm*) plain=FM; d=2 ;; *) if [ -n "$near" ]; then case "$(get second_radio)" in [nN]*) ;; *) d=3 ;; esac; fi ;; esac      # as it is now
printf '%s\n' "HF: 80 to 10 m, for stations far away" "FM: 2 m or 70 cm, for stations nearby" "both, with two radios: stations nearby on FM reach HF through yours" >"$T/w"
pick "HF, FM or both" "$T/w" "$d"; want=$A
fm_bands() {       # those there are now -> A
    printf '%s\n' "2 m" "70 cm" "2 m and 70 cm" >"$T/b"
    case "$1" in 70cmfm) d=2 ;; *70cmfm*) d=3 ;; *) d=1 ;; esac
    pick "FM band" "$T/b" "$d"; A=$(printf '2mfm\n70cmfm\n2mfm 70cmfm\n' | sed -n "${A}p")
}
case "$want" in
    # a new station starts on 40 m, where the others are; one that is set up keeps its bands
    1|3) if [ $plain = FM ] || [ "$(get call)" = N0CALL ]; then put bands 40m; fi; plain=USB ;;
    2) [ $plain = FM ] || bands=""; fm_bands "$bands"; put bands "$A"; plain=FM ;;
esac
if [ "$want" = 3 ]; then
    two=1; echo "   First the HF radio. The one on FM comes after it."
elif [ -n "$near" ]; then put second_radio no; fi
while :; do
    ask "   Its model, such as ft-991 or 7300 (none = a radio without CAT)" ""
    case "$A" in "") continue ;; none|NONE|None) cat_=0; break ;; esac
    rigctld -l 2>/dev/null | sed 1d | grep -iF -- "$A" | sed -E "s/^ *([0-9]+) +/\1$TAB/; s/ +[0-9]{8}[.][0-9]+.*//; s/ +(Stable|Beta|Alpha|Untested) .*//; s/  +/ /g" >"$T/r"
    [ -s "$T/r" ] || { echo "   Hamlib doesn't know that one. Try only the number, such as 991."; continue; }
    [ "$(wc -l <"$T/r")" -le 25 ] || { echo "   That fits many radios. A bit more of the name, please."; continue; }
    cut -f2 "$T/r" | sed 's/^ *//' >"$T/r2"; n=$(wc -l <"$T/r2" | tr -d ' '); echo "none of these, search again" >>"$T/r2"
    pick "Which one" "$T/r2" 1
    [ "$A" -le "$n" ] || continue
    radio=$(line "$A" "$T/r" | cut -f1); break
done

ports() {
    if [ "$OS" = Darwin ]; then
        ls /dev/cu.* 2>/dev/null | grep -iE 'usb|slab|wch|serial'
        ls /dev/cu.* 2>/dev/null | grep -viE 'usb|slab|wch|serial|bluetooth|debug|wlan'
    else
        ls -d /dev/serial/by-id/* 2>/dev/null || ls /dev/ttyUSB* /dev/ttyACM* 2>/dev/null
    fi
}
port=""
choose_port() {
    while :; do
        ports >"$T/p"; [ -s "$T/p" ] || echo "   No serial port found. Is the cable plugged in, and the radio on?"
        echo "look again" >>"$T/p"; echo "type it myself" >>"$T/p"
        d=""; if head -n 1 "$T/p" | grep -qiE "usb|slab|wch|serial|acm"; then d=1; fi
        pick "The radio's port" "$T/p" "$d"; port=$(line "$A" "$T/p")
        case "$port" in
            "look again") continue ;;
            "type it myself") ask "   Port" ""; port=$A ;;
        esac
        [ -e "$port" ] || { echo "   $port isn't there."; continue; }
        [ -r "$port" ] && [ -w "$port" ] || die "no permission for $port: run  sudo usermod -aG dialout $USER  then log out and in, and start this again"
        return
    done
}
# speed, handshake (empty = what Hamlib has for this radio) -> the radio's frequency on stdout
# $low: RTS and DTR are switched off, so that an interface that keys by one of them doesn't keep the radio transmitting
hear() {
    local c="${2:+serial_handshake=$2}"
    if [ "$low" ]; then
        c="${c:+$c,}dtr_state=OFF"
        case "$2" in Hardware) ;; "") [ "$cts" ] || c="$c,rts_state=OFF" ;; *) c="$c,rts_state=OFF" ;; esac
    fi
    rigctl -m "$radio" -r "$port" -s "$1" ${c:+-C "$c"} f >"$T/f" 2>/dev/null </dev/null & local p=$! i=0
    while kill -0 $p 2>/dev/null; do i=$((i + 1)); [ $i -le 35 ] || { kill -9 $p 2>/dev/null; break; }; sleep 0.2; done
    wait $p 2>/dev/null
    grep -Eq '^[0-9]{6,11}$' "$T/f" && head -n 1 "$T/f"
}
echo
echo "   Turn the power all the way down, or connect a dummy load: opening the port can key some cables for a moment."
yes "   Done?" y || die "come back when it is"
if [ $cat_ = 1 ]; then
    # Hamlib waits for CTS with these radios, and many USB cables don't have that wire: then try without, too
    cts=""; rigctl -m "$radio" --dump-caps 2>/dev/null | grep -i '^Serial speed' | grep -q 'CTS/RTS' && cts=1
    while :; do
        choose_port; speed=""; handshake=$(get handshake)
        have=$(get speed); case "$have" in ""|*[!0-9]*) have=38400 ;; esac
        for low in 1 ""; do
            [ "$low" ] || echo "   Once more with the port's RTS and DTR on: some interfaces get their power from them."
            for s in $have $(for x in 38400 9600 19200 4800 115200 57600; do [ $x = "$have" ] || echo $x; done); do
                printf '   Trying %s baud... ' "$s"
                if f=$(hear "$s" "$handshake"); then echo "the radio answers"; speed=$s; break 2; fi
                if [ "$cts" ] && [ -z "$handshake" ] && f=$(hear "$s" None); then echo "the radio answers, without RTS/CTS handshake"; speed=$s; handshake=None; break 2; fi
                echo "no"
            done
        done
        if [ -n "$speed" ]; then
            echo "   It is on $(awk -v f="$f" 'BEGIN { printf "%.2f", f / 1000 }') kHz."
            yes "   Does the radio show that too?" y && break
            echo "   Then this may be another radio or model."
        else
            echo "   No answer. Is the radio on? Look in its menu for the CAT speed, and that CAT (or CI-V over USB) is on."
            echo "   Some radios have two ports: try the other one."
        fi
        if yes "   Try again?" y; then continue; fi
        ask "   Save it anyway with this speed (Ctrl-C stops)" "$have"; speed=$A; break
    done
    echo
    echo "   How is the transmitter keyed?"
    printf '%s\n' "CAT: a command to the radio (most radios with their own USB)" "RTS: a line of that port (a Digirig, many interfaces)" "DTR: the other line" >"$T/k"
    case "$(get ptt)" in RTS) d=2 ;; DTR) d=3 ;; *) d=1 ;; esac      # the saved choice
    pick "Number" "$T/k" "$d"; ptt=$(printf 'CAT\nRTS\nDTR\n' | sed -n "${A}p")
    if rigctl -m "$radio" --dump-caps 2>/dev/null | grep -i '^Mode list' | grep -Eqw "PKT$plain|$plain-D"; then mode=PKT$plain; else mode=$plain; fi
    echo "   The radio's mode will be $mode$([ $mode = $plain ] || echo ', its data mode')."
    put radio "$radio"; put port "$port"; put speed "$speed"; put handshake "$handshake"; put ptt "$ptt"; put mode "$mode"; put rigctld ""
else
    echo "   The port that keys it, such as a Digirig:"
    choose_port; put port "$port"; put rigctld "127.0.0.1:4532"; put mode $plain; put ptt RTS      # the adapter keys by RTS
    echo
    echo "   Can the computer change the radio's frequency, with text commands or through a menu? If it only keys the radio, say"
    echo "   no: it then stays on one frequency, with messages up to 150 characters, and without bulletins and direct links."
    have=$(get tune); d=y; case "$have" in [nN]*) d=n ;; esac
    if yes "   Can it?" "$d"; then tune=yes; else tune=no; fi
fi
put tune "$tune"

echo
echo "3. The sound card between radio and computer"
if [ "$OS" = Darwin ]; then S=coreaudio
elif bin/xara --list-devices --audio pulse >"$T/s" 2>/dev/null && grep -q '^    *[^ ]\|^  [^ ]' "$T/s"; then S=pulse
else S=alsa; fi
bin/xara --list-devices --audio "$S" >"$T/s" 2>&1 || { cat "$T/s"; die "the sound cards can't be listed"; }
# capture or playback -> names in $T/n, what people see in $T/v
cards() {
    awk -v want="$1:" '/^[a-z]+ (capture|playback):/ { on = ($2 == want); next } on && /^  / { sub(/^ +/, ""); print }' "$T/s" >"$T/v"
    [ "$S" != alsa ] || { grep '^plughw:' "$T/v" >"$T/v2" && mv "$T/v2" "$T/v"; }
    sed -E 's/  \(.*$//' "$T/v" >"$T/n"
    if [ "$S" = coreaudio ]; then sed -E 's/^.*  \((.*)\)$/\1/' "$T/v" >"$T/v2"; mv "$T/v2" "$T/v"; fi
    # the likely one: a USB sound card
    U=$(grep -niE 'usb|codec|digirig|signalink|c-media' "$T/v" | head -n 1 | cut -d: -f1)
    [ -s "$T/n" ] || die "no sound card found. Is it plugged in?"
}
echo "   From the radio:"; cards capture; pick "Number" "$T/v" "$U"; in=$(line "$A" "$T/n"); seen=$(line "$A" "$T/v")
echo "   To the radio:"; cards playback
same=$(grep -nxF -- "$seen" "$T/v" | head -n 1 | cut -d: -f1); pick "Number" "$T/v" "${same:-$U}"; out=$(line "$A" "$T/n")
put sound "$S"; put sound_in "$in"; put sound_out "$out"

if [ "$two" ]; then
    echo
    echo "   The FM radio. It needs a modem and radio control of its own. OpenQTC doesn't start those two yet: you do, and"
    echo "   docs/TWO-RADIOS.md on the project's page has the commands. Until they run, HF works alone."
    fm_bands "$near"; near=$A
    d=$(get fm.ports); while :; do ask "   Its modem's ports: command, data and KISS" "${d:-8320 8321 8322}"; printf '%s' "$A" | grep -Eq '^[0-9]{2,5} [0-9]{2,5} [0-9]{2,5}$' && break; echo "   Three numbers, such as 8320 8321 8322."; done; fmports=$A
    d=$(get fm.rig); while :; do ask "   Its radio control: address and port" "${d:-127.0.0.1:4538}"; printf '%s' "$A" | grep -Eq '^[A-Za-z0-9.-]+:[0-9]{1,5}$' && break; echo "   Such as 127.0.0.1:4538."; done; fmrig=$A
    d=y; case "$(get fm.mode)" in FM) d=n ;; esac
    if yes "   Does it have a data mode, for sound through its data socket?" "$d"; then fmmode=PKTFM; else fmmode=FM; fi
    put second_radio yes; put fm.bands "$near"; put fm.ports "$fmports"; put fm.rig "$fmrig"; put fm.mode "$fmmode"
fi

echo
echo "4. The page you work it from"
echo "   It has no password: anyone who can open it can transmit with your station. Say no on a shared or public network."
have=$(get listen); d=y; case "$have" in ""|127.*) d=n ;; esac
if yes "   Open it to other devices on your home network, such as your phone?" "$d"; then
    [ $d = y ] || have=0.0.0.0:8470
    put listen "$have"
    if [ "$OS" = Darwin ]; then ip=$(ipconfig getifaddr "$(route -n get default 2>/dev/null | awk '/interface:/ { print $2 }')" 2>/dev/null); else ip=$(hostname -I 2>/dev/null | awk '{ print $1 }'); fi
    echo "   From there open http://${ip:-this computer\'s address}:${have##*:}"
else put listen ""; fi

echo
echo "5. When you walk away"
echo "   After a while without you at the page the station can go on alone: beacons, answers and messages, 500 Hz wide only,"
echo "   in the parts of the bands for automatic stations, at most 10 minutes of transmitting an hour. You stay responsible"
echo "   for what it sends. Say no and transmitting goes off instead."
have=$(get unattended); d=y; case "$have" in [nN]*) d=n ;; esac
if yes "   Let it go on alone?" "$d"; then put unattended yes; else put unattended no; fi
echo
sharing 6
bands=$(sed -n -E 's/^bands[[:space:]]*=[[:space:]]*([^#]*).*/\1/p' "$T/new" | tail -n 1); band=${bands%% *}
if [ $tune = no ] && [ "$bands" != "$band" ]; then put bands "$band"; echo; echo "Only $band stays switched on: the radio can't be changed to another band."; fi

[ ! -f "$CONF" ] || cp "$CONF" "$CONF.before"
cp "$T/new" "$CONF" || die "can't write $CONF"
echo; echo "Saved in $CONF"
save_sharing
if [ $cat_ = 0 ] && [ $tune = yes ] && [ ! -f "$(dirname "$CONF")/openqtc-rig-adapter.json" ]; then
    echo "Now the commands your radio understands. Again later:  openqtc-station adapter --setup"
    python3 openqtc-rig-adapter.py --setup || exit 1
fi
echo "Checking it all:"; ./start.sh --check || exit 1
echo
echo "Ready. Start it with:   openqtc-station"
have=$(get listen); echo "then open http://127.0.0.1:$(P="${have##*:}"; echo "${P:-8470}") . Transmitting stays off until you switch it on there."
[ "$OS" != Darwin ] || echo "If your Mac asks to let Terminal use the microphone, allow it: that is how it hears the radio."
echo "Bands, and test mode (test = yes: a beacon every 15 minutes instead of every hour), are in $CONF"
echo "Before the first transmission set the level into a dummy load: $HERE/README.txt, \"The first test, step by step\"."
