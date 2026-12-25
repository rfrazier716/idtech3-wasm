#!/usr/bin/env bash
# Comparison baseline only: the engine with the C renderer (renderergl2) the
# Rust renderer replaced, for renderer-scenes --baseline-dist and the
# harness UI. Never the product. Writes build/c-renderer/ and
# harness/out/c-dist/ without touching build/ or dist/.
# Usage: source ~/.emsdk/emsdk_env.sh && tools/build-c-renderer.sh
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v emcmake >/dev/null; then
    echo "emcmake not found. Source ~/.emsdk/emsdk_env.sh first." >&2
    exit 1
fi

# The C renderer reaches rust/render through the pre-cutover seams.
IDT3_PRODUCT_BUILD=1 IDT3_BINDER_FEATURES=legacy-renderer \
    binder/build.sh build/c-renderer/rust

emcmake cmake -S engine -B build/c-renderer -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER=emcc -DCMAKE_CXX_COMPILER=em++ \
    -DIDT3_C_RENDERER=ON \
    -DIDT3_CBOT=OFF \
    -DIDT3_RUST_LIB="$PWD/build/c-renderer/rust/libidt3_binder.a"
cmake --build build/c-renderer -j"$(nproc)"

out="harness/out/c-dist"
mkdir -p "$out/baseoa"
cp -r build/c-renderer/Release/* "$out/" 2>/dev/null || cp -r build/c-renderer/* "$out/"
cp web/ioquake3-config.json web/index.html web/rewrite-overlay.js "$out/"
if [ -f dist/baseoa/harness.pk3 ]; then
    ln -sf "$PWD/dist/baseoa/harness.pk3" "$out/baseoa/harness.pk3"
fi
echo "Built C-renderer baseline -> $out"
