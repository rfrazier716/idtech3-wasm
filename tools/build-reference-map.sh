#!/usr/bin/env bash
# Build the frozen all-C reference (loop/reference.json) and keep its linker
# map, so that tools/check-rust-guardrails.py can show that a retired C
# symbol really was there before. Needs emsdk and the reference commit.
# Usage: tools/build-reference-map.sh   (writes build/reference.map)
set -euo pipefail
cd "$(dirname "$0")/.."
commit="$(python3 -c 'import json; print(json.load(open("loop/reference.json"))["commit"])')"
if ! git cat-file -e "$commit^{commit}" 2>/dev/null; then
    git fetch --depth 1 origin "$commit"   # shallow CI checkout
fi
out="$PWD/build/reference.map"
src="$PWD/build/reference-src"
rm -rf "$src" "$out"
mkdir -p "$src"
git archive "$commit" | tar -x -C "$src"
# That commit's own build script, unmodified: CMake takes LDFLAGS from the
# environment when it configures a new build directory.
LDFLAGS="-Wl,-Map=$out" "$src/tools/build.sh"
test -s "$out"
rm -rf "$src"
echo "Reference map for $commit: $out"
