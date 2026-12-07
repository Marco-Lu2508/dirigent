#!/usr/bin/env bash
# Checks that every relative Markdown link in the given files or directories resolves to an existing path.
# Usage: scripts/check-links.sh <file-or-dir>...   Exit 0 when all links resolve, 1 on a broken link, 2 on bad usage.
# External links (http, https, mailto) and pure anchors (#...) are not checked.
set -euo pipefail

if [ "$#" -eq 0 ]; then
    echo "usage: $0 <file-or-dir>..." >&2
    exit 2
fi

files=()
for arg in "$@"; do
    if [ -d "$arg" ]; then
        while IFS= read -r found; do
            files+=("$found")
        done < <(find "$arg" -name '*.md' -type f | sort)
    elif [ -f "$arg" ]; then
        files+=("$arg")
    else
        echo "$arg: no such file or directory" >&2
        exit 2
    fi
done

status=0
for file in "${files[@]}"; do
    dir=$(dirname "$file")
    while IFS= read -r link; do
        case "$link" in
            http://* | https://* | mailto:* | '#'* | '') continue ;;
        esac
        target=${link%%#*}
        [ -z "$target" ] && continue
        if [ ! -e "$dir/$target" ]; then
            echo "$file: broken link: $link" >&2
            status=1
        fi
    done < <(grep -oE '\]\([^)]+\)' "$file" | sed -E 's/^\]\(//; s/\)$//' || true)
done

if [ "$status" -eq 0 ]; then
    echo "check-links: ${#files[@]} file(s), all links resolve"
fi
exit "$status"
