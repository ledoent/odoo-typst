#!/usr/bin/env bash
# Render the requests saved by all_reports.py with the local build, and compare the PDFs with
# wkhtmltopdf's.
#   run.sh REQUEST_DIR REFERENCE_DIR NEW_OUT_DIR [NAME...]
# The files hold real company data: keep all three folders out of the repository.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
binary="$here/../target/${PROFILE:-release}/odoo-typst"
requests="$1" references="$2" out="$3"
shift 3
[ -x "$binary" ] || { echo "$binary is missing: cargo build --profile ${PROFILE:-release}" >&2; exit 1; }
# Not into an old folder: a report that fails would leave its last PDF there.
mkdir "$out"
if [ $# -eq 0 ]; then
    for file in "$requests"/*.json; do
        [ -e "$file" ] || { echo "no requests in $requests" >&2; exit 1; }
        name=${file##*/}
        set -- "$@" "${name%.json}"
    done
fi
one() { # binary, compare.py, requests, references, out, name
    RUST_LOG=warn "$1" render "$3/$6.json" "$5/$6.pdf" && python3 "$2" "$4/$6.pdf" "$5/$6.pdf" "$5/$6"
}
export -f one
failed=0
printf '%s\0' "$@" | xargs -0 -P "$(getconf _NPROCESSORS_ONLN)" -I '{}' bash -c \
    'one "${@:1:6}" >"$5/$6.txt" 2>&1' _ "$binary" "$here/compare.py" "$requests" "$references" "$out" '{}' ||
    failed=1
for name in "$@"; do echo "=== $name"; cat "$out/$name.txt"; done
[ $failed = 0 ] || { echo "some reports failed" >&2; exit 1; }
