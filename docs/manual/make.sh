#!/usr/bin/env bash
# Prints manual.html to ../../MANUAL.pdf with Chrome:  docs/manual/make.sh
set -euo pipefail
D=$(cd "$(dirname "$0")" && pwd); C="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"
O="$D/../../MANUAL.pdf"; rm -f "$O"; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
"$C" --headless=new --user-data-dir="$T" --no-first-run --no-pdf-header-footer --print-to-pdf="$O" "file://$(printf %s "$D" | sed 's/ /%20/g')/manual.html" 2>/dev/null || true   # it can complain and still print
[ -s "$O" ] || { echo "no PDF was made"; exit 1; }
ls -l "$O"
