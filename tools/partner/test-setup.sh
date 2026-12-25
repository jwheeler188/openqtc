#!/usr/bin/env bash
# Tests what configure.sh does with the testers' shared login, in a folder of its own:  tools/partner/test-setup.sh
set -u
P=$(cd "$(dirname "$0")" && pwd); T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; bad=0
mkdir -p "$T/bin" "$T/path"; printf '#!/bin/sh\n' | tee "$T/bin/xara" >"$T/path/rigctl"; chmod +x "$T/bin/xara" "$T/path/rigctl"
cp "$P/configure.sh" "$P/example.conf" "$T/"
export PATH="$T/path:$PATH" OPENQTC_CONF="$T/my.conf" OPENQTC_DATA="$T/data"; S="$T/data/station/sharing.conf"; mkdir -p "$T/data/station"
run() { printf "$1" | "$T/configure.sh" --sharing >"$T/out" 2>&1; }
is() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: '$2' instead of '$3'"; bad=1; fi; }
v() { sed -n "s/^$1 = //p" "$S" 2>/dev/null; }
have() { printf 'mode = %s\nserver = u9409243.aka.us-east-1.emqxsl.com\nlogin = %s\npassword = %s\nschedule = no\nwaiting = yes\n' "$1" "$2" "$3" >"$S"; }
run ''; is "without testers.conf an update asks nothing" "$(cat "$T/out")" ""
printf '# remark\nlogin = group\npassword = a=b #c\n' >"$T/testers.conf"
run '\n'; is "Enter takes part" "$(v mode) $(v login) $(v password)" "both group a=b #c"
is "only the owner reads it" "$(ls -l "$S" | cut -c1-10)" "-rw-------"
is "the password isn't shown" "$(grep -c 'a=b' "$T/out")" 0
run ''; is "it asks once" "$(cat "$T/out")" ""
rm "$S"; run 'n\n'; is "no means off" "$(v mode)$(v login)" "off"
run ''; is "and stays off without asking" "$(cat "$T/out")$(v mode)" "off"
have share group old; run ''; is "a new password comes with the package, the rest stays" "$(v mode) $(v password) $(v schedule)" "share a=b #c no"
have off group old; run ''; is "switched off stays off" "$(v mode)" "off"
have both Q1AA mine; run ''; is "a login of one's own stays" "$(v login) $(v password)" "Q1AA mine"
rm "$S"; run ''; is "stopped halfway saves nothing" "$(ls "$S" 2>/dev/null)" ""
exit $bad
