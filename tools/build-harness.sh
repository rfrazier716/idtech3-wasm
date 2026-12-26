#!/usr/bin/env bash
# Harness/reference build: ioquake3 -> Wasm via Emscripten/CMake,
# assemble dist-harness/. Since the entry flip (2026-12-26) this
# is not the product: tools/build.sh builds the raw host product.
# The harness build keeps the retained C shims, SDL, files/common/vm
# and the binder so corpus and differential checks keep their
# reference; those files are deleted from the product build,
# source retained, and listed in binder/retired.toml.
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

# Cbot, the client-side bot test instrument, is excluded from
# distribution builds: a shipped client must not be able to turn it
# on, so the default build compiles none of it (no cl_cbot, no shim,
# no binder/runtime host). IDT3_CBOT=1 opts in for local profiling
# and harness runs only; even then cl_cbot defaults off. Never set
# it for a build anyone else receives.
cbot_cmake=OFF
binder_features="${IDT3_BINDER_FEATURES:-}"
case "${IDT3_CBOT:-}" in
    ""|0) ;;
    1)
        cbot_cmake=ON
        binder_features="${binder_features:+$binder_features,}cbot"
        echo "IDT3_CBOT=1: profiling build with the cbot instrument; do not distribute" >&2
        ;;
    *)
        echo "IDT3_CBOT must be unset, 0, or 1 (got '${IDT3_CBOT}')" >&2
        exit 1
        ;;
esac
# M5 flip verdict (Ryan, 2026-12-25): Rust PC parser and Rust
# botlib are the product default. IDT3_RUST_PC=0 / IDT3_RUST_BOTLIB=0
# remain as explicit C escape hatches until the deletion commit.
pc_cmake=ON
case "${IDT3_RUST_PC:-}" in
    ""|1)
        binder_features="${binder_features:+$binder_features,}rust-pc"
        ;;
    0)
        pc_cmake=OFF
        echo "IDT3_RUST_PC=0: PC parser served by C (escape hatch)" >&2
        ;;
    *) echo "IDT3_RUST_PC must be unset, 0, or 1 (got '${IDT3_RUST_PC}')" >&2; exit 1 ;;
esac
botlib_cmake=ON
case "${IDT3_RUST_BOTLIB:-}" in
    ""|1)
        binder_features="${binder_features:+$binder_features,}rust-botlib"
        ;;
    0)
        botlib_cmake=OFF
        echo "IDT3_RUST_BOTLIB=0: C botlib deleted 2026-12-26, no escape hatch" >&2; exit 1
        ;;
    *) echo "IDT3_RUST_BOTLIB must be unset, 0, or 1 (got '${IDT3_RUST_BOTLIB}')" >&2; exit 1 ;;
esac
IDT3_PRODUCT_BUILD=1 IDT3_BINDER_FEATURES="$binder_features" binder/build.sh build/rust
# The linker map names every linked function and the object it came from;
# the product itself has no names. tools/check-rust-guardrails.py reads it.
# Scoped emcc/em++: cmake 4.2.3 fails compiler detection via emcmake alone,
# and a global CC=emcc would poison host tools (lburg). After a failed
# configure, rm -rf build before retrying.
emcmake cmake -S engine -B build -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER=emcc -DCMAKE_CXX_COMPILER=em++ \
    -DIDT3_RUST_LIB="$PWD/build/rust/libidt3_binder.a" \
    -DIDT3_CBOT="$cbot_cmake" \
    -DIDT3_RUST_PC="$pc_cmake" \
    -DIDT3_RUST_BOTLIB="$botlib_cmake" \
    -DCMAKE_EXE_LINKER_FLAGS="-Wl,-Map=$PWD/build/ioquake3.map"
cmake --build build -j"$(nproc)"

mkdir -p dist-harness
cp -r build/Release/* dist-harness/ 2>/dev/null || cp -r build/* dist-harness/
# Our content-pack config (OpenArena baseoa) replaces upstream's.
# Packs live in dist/ (fetch-assets); link them in for smoke.
for d in baseoa baseq3 missionpack; do
  [ -d "dist/$d" ] && ln -sfn "../dist/$d" "dist-harness/$d"
done
cp web/ioquake3-config.json dist-harness/ioquake3-config.json
cp web/rewrite-overlay.js dist-harness/rewrite-overlay.js
echo "Built harness. Smoke: harness/smoke.py --dist dist-harness"
