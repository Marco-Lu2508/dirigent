#!/usr/bin/env bash
# Checks the Status column of docs/FEATURES.md. A feature whose status starts with "Done" must name the test that
# proves it, as `Done (test: <name>)`, and that test must exist as a Rust function under crates/.
# Usage: scripts/check-feature-status.sh [FEATURES.md] [crates-dir]   Exit 0 when clean, 1 on a finding.
set -euo pipefail

file=${1:-docs/FEATURES.md}
crates=${2:-crates}
if [ ! -f "$file" ]; then
    echo "$file: no such file" >&2
    exit 2
fi

status=0
while IFS= read -r line; do
    # Split on '|': a feature row with a Status column has 7 fields (leading empty, ID, 4 columns, status).
    IFS='|' read -r -a cells <<< "$line"
    [ "${#cells[@]}" -ge 7 ] || continue
    id=$(printf '%s' "${cells[1]}" | tr -d ' ')
    [[ "$id" =~ ^[A-Z]+-[0-9]+$ ]] || continue
    state=$(printf '%s' "${cells[6]}" | sed -E 's/^ +//; s/ +$//')
    case "$state" in
        Done*) ;;
        *) continue ;;
    esac
    name=$(printf '%s' "$state" | sed -nE 's/.*\(test: *([A-Za-z0-9_]+)\).*/\1/p')
    if [ -z "$name" ]; then
        echo "$file: $id is Done without a test name (expected: Done (test: <name>))" >&2
        status=1
    elif ! grep -rqE "fn ${name}[ (<]" "$crates"; then
        echo "$file: $id names test '$name', which is not defined under $crates" >&2
        status=1
    fi
done < "$file"

if [ "$status" -eq 0 ]; then
    echo "check-feature-status: $file clean"
fi
exit "$status"
