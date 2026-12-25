#!/usr/bin/env bash
# Profile build for deterministic executed-instruction measurement.
# Separate build dir + dist-profile/; never the shipped build.
# -fprofile-instr-generate: LLVM PGO entry/edge counters (hook in
# harness/profile_hook.c). Inlined functions are invisible and
# attribute to their callers; -fno-inline hangs the VM interpreter
# (stack), so we accept caller attribution and document it.
# --profiling-funcs: keep function names in the wasm name section
# so counters map back to source names (tools/profile.py).
# --no-demangle: the name section must match the mangled names in the
# counter records, or Rust functions would be counted as size 0.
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

emcc -O2 -c harness/profile_hook.c -o build-profile-hook.o
FLAGS="-fprofile-instr-generate"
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
IDT3_PRODUCT_BUILD=1 IDT3_BINDER_FEATURES="$binder_features" binder/build.sh build-profile/rust --profile
# Scoped emcc/em++: cmake 4.2.3 fails compiler detection via emcmake alone,
# and a global CC=emcc would poison host tools (lburg). After a failed
# configure, rm -rf build-profile before retrying.
emcmake cmake -S engine -B build-profile -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER=emcc -DCMAKE_CXX_COMPILER=em++ \
    -DIDT3_RUST_LIB="$PWD/build-profile/rust/libidt3_binder.a" \
    -DIDT3_CBOT="$cbot_cmake" \
    -DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY -DCMAKE_C_FLAGS="$FLAGS" -DCMAKE_CXX_FLAGS="$FLAGS" \
    -DCMAKE_EXE_LINKER_FLAGS="$PWD/build-profile-hook.o --profiling-funcs -Wl,--no-demangle"
rm -f build-profile/Release/ioquake3.wasm build-profile/Release/ioquake3.js
cmake --build build-profile -j"$(nproc)"

mkdir -p dist-profile/baseoa
cp -r build-profile/Release/* dist-profile/ 2>/dev/null || cp -r build-profile/* dist-profile/
cp web/ioquake3-config.json dist-profile/ioquake3-config.json
# Share the harness pack (content identical; engine binary differs).
if [ -f dist/baseoa/harness.pk3 ]; then
    ln -sf "$PWD/dist/baseoa/harness.pk3" dist-profile/baseoa/harness.pk3
fi
echo "Profile build in dist-profile/. Measure: .venv/bin/python tools/profile.py run"
