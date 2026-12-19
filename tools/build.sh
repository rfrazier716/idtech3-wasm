#!/usr/bin/env bash
# Phase 0 build: ioquake3 -> Wasm via Emscripten/CMake, assemble dist/.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v emcmake >/dev/null; then
    echo "emcmake not found. Install emsdk 6.0.12 and source emsdk_env.sh" >&2
    exit 1
fi

emcmake cmake -S engine -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build -j"$(nproc)"

mkdir -p dist
cp -r build/Release/* dist/ 2>/dev/null || cp -r build/* dist/
echo "Built. Serve with: python3 -m http.server -d dist 8000"
