#!/usr/bin/env bash
# Tests what happens with a cable without CTS, with a pretended radio in a folder of its own:  tools/partner/test-handshake.sh
set -u
P=$(cd "$(dirname "$0")" && pwd); T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; bad=0
mkdir -p "$T/bin" "$T/path"; cp "$P/configure.sh" "$P/start.sh" "$P/example.conf" "$T/"; : >"$T/usb-port"
is() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: '$2' instead of '$3'"; bad=1; fi; }
printf '#!/bin/sh\nprintf "alsa capture:\\n  plughw:CARD=Device,DEV=0  (USB)\\nalsa playback:\\n  plughw:CARD=Device,DEV=0  (USB)\\n"\n' >"$T/bin/xara"
printf '#!/bin/sh\n' >"$T/bin/openqtc"
printf '#!/bin/sh\necho "%s"\n' "$T/usb-port" >"$T/path/ls"
printf '#!/bin/sh\nexec /bin/sleep 0.05\n' >"$T/path/sleep"      # configure.sh gives up on a silent radio sooner
# KIND: nocts = silent until the handshake is off, plain = answers, off = never answers and Hamlib doesn't use CTS
cat >"$T/path/rigctl" <<'X'
#!/bin/sh
case "$*" in
    *--dump-caps*) [ "$KIND" = nocts ] && c=CTS/RTS || c=NONE; echo "Serial speed: 4800..38400 baud, 8N2, ctrl=$c"; exit ;;
esac
echo "$*" >>"$LOG"
case "$KIND $*" in plain*|nocts*serial_handshake=None*) echo 7102750 ;; nocts*) exec /bin/sleep 20 ;; *) exit 1 ;; esac
X
cat >"$T/path/rigctld" <<'X'
#!/bin/sh
case "$*" in -l) printf ' Rig #  Mfg  Model\n  1027  Yaesu  FT-450  20241118.4  Stable  RIG_MODEL_FT450\n' ;; *) echo "$*" >>"$LOG" ;; esac
X
chmod +x "$T"/bin/* "$T"/path/*
export PATH="$T/path:$PATH" OPENQTC_CONF="$T/my.conf" OPENQTC_DATA="$T/data" LOG="$T/log" KIND
# spare ports, so that a running station doesn't matter
export XARA_PORT=28300 XARA_KISS=28100 OPENQTC_PORT=28470 RIG_PORT=24532
setup() { KIND=$1; rm -f "$T/my.conf" "$LOG"; printf "$2" | "$T/configure.sh" >"$T/out" 2>&1; }
v() { sed -n -E "s/^$1 *= *//p" "$T/my.conf"; }
# call, grid, HF or FM (as it is), radio, which, power down, port ...; then frequency right, CAT, sound in and out, page, alone, sharing
A='Q1AA\nFN31\n\nft-450\n1\ny\n1\n'; B='y\n1\n1\n1\nn\nn\nn\n'
setup nocts "$A$B"; is "no CTS: found without handshake" "$(v speed) $(v handshake)" "38400 None"
is "and radio control starts that way" "$(grep -c -- '-t 24532 .*serial_handshake=None' "$LOG")" 2
setup plain "$A$B"; is "a radio that answers: no handshake line" "$(v speed) $(v handshake)" "38400 "
is "and Hamlib is started as before" "$(grep -- '-t 24532' "$LOG" | grep -c handshake)" 0
setup off "${A}n\n38400\n1\n1\n1\nn\nn\nn\n"; is "no CTS in Hamlib: nothing else is tried" "$(grep -c handshake "$LOG")" 0
# the port's lines: off, so that an interface that keys by one of them doesn't transmit; RTS stays with a handshake
run() { rm -f "$LOG"; sed -i.x '/^handshake/d; /^ptt/d' "$T/my.conf"; printf "$2" >>"$T/my.conf"; KIND=$1 "$T/start.sh" --check >"$T/out" 2>&1; grep -- '-t 24532' "$LOG" | sed 's/.* -C //'; }
setup plain "$A$B"; is "the setup looks with both lines off" "$(grep -c 'dtr_state=OFF,rts_state=OFF f$' "$LOG")" 1
is "CAT: both lines off, then as the port has them" "$(run plain 'ptt = CAT\n' | sed 's/^-m.*/plain/' | tr '\n' ' ')" "rts_state=OFF,dtr_state=OFF plain "
is "with CTS: RTS is left alone" "$(run nocts 'ptt = CAT\n' | head -n 1)" "dtr_state=OFF"
is "CTS switched off: both" "$(run nocts 'ptt = CAT\nhandshake = None\n' | head -n 1)" "serial_handshake=None,rts_state=OFF,dtr_state=OFF"
sed 's/^radio .*/radio = 1/' "$T/my.conf" >"$T/one.conf"; rm -f "$LOG"; OPENQTC_CONF="$T/one.conf" "$T/start.sh" --check >"$T/out" 2>&1
is "Hamlib's pretend radio has no lines" "$(grep -- '-t 24532' "$LOG")" "-m 1 -T 127.0.0.1 -t 24532"
is "keyed by RTS: as before" "$(run plain 'ptt = RTS\n' | grep -c state)" 0
setup plain "$A$B"; echo 'handshake = maybe' >>"$T/my.conf"
is "a wrong word is refused" "$("$T/start.sh" --check 2>&1 | grep -c 'handshake is None, Hardware or XONXOFF')" 1

# the modem open to the network: a line in the settings, which a new version and the setup keep
sed -i.x '/^handshake/d' "$T/my.conf"; echo 'xara_listen = 10.0.0.5' >>"$T/my.conf"
is "only 0.0.0.0 opens the modem" "$("$T/start.sh" --check 2>&1 | grep -c 'xara_listen is 0.0.0.0')" 1
sed -i.x 's/^xara_listen.*/xara_listen = 0.0.0.0/' "$T/my.conf"
printf "$A$B" | "$T/configure.sh" >"$T/out" 2>&1; is "the setup keeps it" "$(v xara_listen)" "0.0.0.0"
is "sideband without a data mode" "$(v mode)" "USB"
sed -i.x 's/^bands.*/bands = 70cmfm/' "$T/my.conf"
printf "Q1AA\nFN31\n\n\nft-450\n1\ny\n1\n$B" | "$T/configure.sh" >"$T/out" 2>&1; is "FM bands: the setup keeps them and the mode fits" "$(v bands) $(v mode)" "70cmfm FM"
F='Q1AA\nFN31\n2\n'; R='ft-450\n1\ny\n1\n'
setup plain "${F}2\n$R$B"; is "a new station on FM" "$(v bands) $(v mode) $(v second_radio)" "70cmfm FM "
printf "Q1AA\nFN31\n\n\n$R$B" | "$T/configure.sh" >"$T/out" 2>&1; is "Enter keeps it" "$(v bands) $(v mode)" "70cmfm FM"
printf "Q1AA\nFN31\n1\n$R$B" | "$T/configure.sh" >"$T/out" 2>&1; is "from FM to HF" "$(v bands) $(v mode)" "40m USB"
# sound in and out, the FM radio: band, ports, one wrong, address, data mode, then page, alone, sharing
printf "Q1AA\nFN31\n3\n${R}y\n1\n1\n1\n1\n8320\n\n\nn\nn\nn\nn\n" | "$T/configure.sh" >"$T/out" 2>&1
is "both" "$(v bands), $(v second_radio) $(v fm.bands) $(v fm.ports) $(v fm.rig) $(v fm.mode)" "40m, yes 2mfm 8320 8321 8322 127.0.0.1:4538 FM"
printf "Q1AA\nFN31\n\n${R}y\n1\n1\n1\n\n\n\n\nn\nn\nn\n" | "$T/configure.sh" >"$T/out" 2>&1
is "Enter keeps both" "$(v bands), $(v second_radio) $(v fm.bands) $(v fm.ports) $(v fm.mode)" "40m, yes 2mfm 8320 8321 8322 FM"
printf "Q1AA\nFN31\n1\n$R$B" | "$T/configure.sh" >"$T/out" 2>&1; is "back to HF: the lines stay, switched off" "$(v bands), $(v second_radio) $(v fm.bands)" "40m, no 2mfm"
sed -i.x '/^fm\./d; /^second_radio/d' "$T/my.conf"
# what the page saves in the settings reaches the station at the next start
printf '%s\n' 'block = Q2BB Q3CC' 'hourly = 5' 'second_radio = no' 'fm.bands = 2mfm' 'fm.ports = 8320 8321 8322' 'fm.rig = 127.0.0.1:4538' >>"$T/my.conf"; "$T/start.sh" --check >"$T/out" 2>&1
is "blocked stations and limits stay" "$(grep -E '^(block|hourly)' "$T/data/station.conf" | tr '\n' ' ')" "block = Q2BB Q3CC hourly = 5 "
is "a second radio that is off stays off" "$(grep -c '^second_radio = no' "$T/data/station.conf") $(grep -c 'second radio' "$T/out")" "1 0"
sed -i.x 's/^second_radio.*/second_radio = yes/' "$T/my.conf"; "$T/start.sh" --check >"$T/out" 2>&1
is "one that is on is said" "$(grep -c '^second_radio = yes' "$T/data/station.conf") $(grep -c 'a second radio for FM' "$T/out")" "1 1"
exit $bad
