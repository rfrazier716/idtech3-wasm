#!/usr/bin/env bash
# Phase 0 build: ioquake3 -> Wasm via Emscripten/CMake, assemble dist/.
set -euo pipefail
cd "$(dirname "$0")/.."

for cmd in cmake cc; do
    if ! command -v "$cmd" >/dev/null; then
        echo "$cmd not found. Debian/Ubuntu/WSL: sudo apt install cmake build-essential" >&2
        exit 1
    fi
done
if ! command -v emcmake >/dev/null; then
    echo "emcmake not found. Install emsdk 6.0.12 and source emsdk_env.sh" >&2
    exit 1
fi

IDT3_PRODUCT_BUILD=1 binder/build.sh build/rust
# The linker map names every linked function and the object it came from;
# the product itself has no names. tools/check-rust-guardrails.py reads it.
# Scoped emcc/em++: cmake 4.2.3 fails compiler detection via emcmake alone,
# and a global CC=emcc would poison host tools (lburg). After a failed
# configure, rm -rf build before retrying.
# idtech3-wasm: Rust server host default since M3.12; IDT3_RUST_SERVER=0 builds C server.
RUST_SERVER_FLAG=ON
if [ "${IDT3_RUST_SERVER:-1}" = "0" ]; then
    RUST_SERVER_FLAG=OFF
fi
emcmake cmake -S engine -B build -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER=emcc -DCMAKE_CXX_COMPILER=em++ \
    -DIDT3_RUST_SERVER="$RUST_SERVER_FLAG" \
    -DIDT3_RUST_LIB="$PWD/build/rust/libidt3_binder.a" \
    -DCMAKE_EXE_LINKER_FLAGS="-Wl,-Map=$PWD/build/ioquake3.map"
cmake --build build -j"$(nproc)"

mkdir -p dist
cp -r build/Release/* dist/ 2>/dev/null || cp -r build/* dist/
# Our content-pack config (OpenArena baseoa) replaces upstream's.
cp web/ioquake3-config.json dist/ioquake3-config.json
cp web/index.html dist/index.html
cp web/rewrite-overlay.js dist/rewrite-overlay.js
echo "Built. Serve with: python3 -m http.server -d dist 8000"
