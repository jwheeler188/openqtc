#!/usr/bin/env bash
# Makes the package people download:  tools/partner/make.sh   ->  openqtc-VERSION.zip next to the project folder
set -euo pipefail
P=$(cd "$(dirname "$0")/../.." && pwd); D=openqtc-$(sed -n 's/^version = "\(.*\)"/\1/p' "$P/station/Cargo.toml")${1:-}
X="$P/third_party/xara-0.1.4a-w5pl-20261227.tar.gz"
Z="$P/../$D.zip"; [ ! -e "$Z" ] || { echo "$Z exists: give a letter, such as  make.sh b"; exit 1; }
T=$(mktemp -d); O="$T/$D"; S="$O/source/openqtc"; mkdir -p "$S"
[ -s "$P/MANUAL.pdf" ] && [ ! "$P/docs/manual/manual.html" -nt "$P/MANUAL.pdf" ] || { echo "the manual changed: run docs/manual/make.sh first"; exit 1; }
cp "$P/install.sh" "$P"/tools/partner/{openqtc-station,setup.sh,configure.sh,start.sh,example.conf,README.txt,openqtc-rig-adapter.py,openqtc-share.py} "$P/MANUAL.pdf" "$O/"
cp "$X" "$O/source/"
# The testers' shared login for the map goes into the package, but stays out of the repository: "login = .." and "password = .."
L="$P/../openqtc-testers-login.txt"
if [ "${NO_LOGIN:-}" = 1 ]; then echo "note: without the testers' login"
elif grep -q '^login = .' "$L" 2>/dev/null && grep -q '^password = .' "$L"; then
    { echo "# The testers' shared login for the map, on a server only for tests. setup.sh and configure.sh use it."; grep -E '^(login|password) = ' "$L"; } >"$O/testers.conf"
else echo "no testers' login in $L (NO_LOGIN=1 makes the package without)"; exit 1; fi
cp "$P"/{Cargo.toml,Cargo.lock,LICENSE,README.md,DESIGN.md,RESULTS.md} "$S/"
cp "$P/install.sh" "$S/"
for c in core modem station sim docs; do cp -R "$P/$c" "$S/"; done
mkdir "$S/tools"; cp -R "$P/tools/partner" "$S/tools/"; mkdir -p "$S/tools/text/src"; cp "$P"/tools/text/{README.md,Cargo.toml,crawl.py,ham.txt} "$S/tools/text/"; cp "$P"/tools/text/src/main.rs "$S/tools/text/src/"
find "$O" \( -name .DS_Store -o -name target -o -name __pycache__ \) -prune -exec rm -rf {} +
# no private details: one search pattern a line in this file, which stays out of the repository
W="$P/../openqtc-private-words.txt"; [ -s "$W" ] || { echo "note: no $W, so private details aren't searched for"; W=/dev/null; }
if grep -rnEf "$W" "$O" | grep -v 'Reticulum\|jwheeler188/'; then echo "private details found: nothing made"; exit 1; fi
(cd "$T" && zip -qrX "$Z" "$D"); rm -rf "$T"
ls -l "$Z"; shasum -a 256 "$Z"
