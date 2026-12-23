#!/usr/bin/env bash
# Non-shipped preview build of the Rust WebGL2 renderer (Milestones 1-4).
# Writes into build/rust-render/ and harness/out/rust-dist/ without touching dist/.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v emcmake >/dev/null; then
    echo "emcmake not found. Source ~/.emsdk/emsdk_env.sh first." >&2
    exit 1
fi

IDT3_PRODUCT_BUILD=1 IDT3_BINDER_FEATURES=rust-renderer \
    binder/build.sh build/rust-render/rust

emcmake cmake -S engine -B build/rust-render -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER=emcc -DCMAKE_CXX_COMPILER=em++ \
    -DIDT3_RUST_RENDERER=ON \
    -DIDT3_RUST_LIB="$PWD/build/rust-render/rust/libidt3_binder.a" \
    -DCMAKE_EXE_LINKER_FLAGS="-Wl,-Map=$PWD/build/rust-render/ioquake3.map"
cmake --build build/rust-render -j"$(nproc)"

out="harness/out/rust-dist"
mkdir -p "$out/baseoa"
cp -r build/rust-render/Release/* "$out/" 2>/dev/null || cp -r build/rust-render/* "$out/"
cp web/ioquake3-config.json "$out/ioquake3-config.json"
cp web/index.html "$out/index.html"
cp web/rewrite-overlay.js "$out/rewrite-overlay.js"
if [ -f dist/baseoa/harness.pk3 ]; then
    ln -sf "$PWD/dist/baseoa/harness.pk3" "$out/baseoa/harness.pk3"
fi
echo "Built Rust renderer preview -> $out"
