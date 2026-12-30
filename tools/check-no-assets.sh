#!/usr/bin/env bash
# Guard: repository stays code. No game assets, archives, or large
# files outside engine/ (upstream subtree carries its own binaries).
# Usage: tools/check-no-assets.sh [--staged]
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "${1:-}" = "--staged" ]; then
    files=$(git diff --cached --name-only --diff-filter=ACM)
else
    files=$(git ls-files)
fi

fail=0
while IFS= read -r f; do
    [ -z "$f" ] && continue
    case "$f" in
        engine/*) continue ;;
    esac
    case "$f" in
        docs/images/*.jpg|docs/images/*.png|harness/e2e/games/*/goldens/*.jpg)
            # Narrow exception: small documentation screenshots and
            # end-to-end golden pictures only.
            if [ -f "$f" ]; then
                size=$(stat -c%s "$f" 2>/dev/null || stat -f%z "$f")
                if [ "$size" -gt 262144 ]; then
                    echo "screenshot over 256KB: $f ($size bytes)" >&2
                    fail=1
                fi
            fi
            ;;
        *.pk3|*.zip|*.data|*.wasm|*.7z|*.tar|*.tar.gz|*.jpg|*.png|*.tga|*.wav|*.ogg|*.mp3)
            echo "asset/archive file not allowed in repo: $f" >&2
            fail=1
            ;;
    esac
    if [ -f "$f" ]; then
        size=$(stat -c%s "$f" 2>/dev/null || stat -f%z "$f")
        if [ "$size" -gt 1048576 ]; then
            echo "file over 1MB outside engine/: $f ($size bytes)" >&2
            fail=1
        fi
    fi
done <<< "$files"

if [ "$fail" -ne 0 ]; then
    echo "Assets are fetched, not committed. See README 'Assets'." >&2
    exit 1
fi
echo "check-no-assets: ok"
