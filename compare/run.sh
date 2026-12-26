#!/usr/bin/env bash
# Render saved requests and compare them with wkhtmltopdf's PDFs.
#   run.sh REQUEST_DIR REFERENCE_DIR OUT_DIR [NAME...]
# The files hold real company data: keep all three folders out of the repository.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
requests="$1" references="$2" out="$3"
shift 3
[ $# -gt 0 ] || set -- $(cd "$requests" && ls ./*.json | sed 's|./||; s|.json$||')
mkdir -p "$out"
for name in "$@"; do
    {
        RUST_LOG=warn "$here/../target/${PROFILE:-release}/odoo-typst" render "$requests/$name.json" "$out/$name.pdf" 2>&1 &&
            python3 "$here/compare.py" "$references/$name.pdf" "$out/$name.pdf" "$out/$name"
    } >"$out/$name.txt" 2>&1 &
done
wait
for name in "$@"; do echo "=== $name"; cat "$out/$name.txt"; done
