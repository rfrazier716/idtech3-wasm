#!/usr/bin/env bash
# Build the host-web product crate for wasm32-unknown-unknown
# beside the Emscripten product (Emscripten removal E1) and
# round-trip it through the hand-written JS shell under Node.
# Writes dist-host/host_web.wasm. Size is reported, never
# gated (Ryan, 2026-12-24); this script fails only on build
# or test failure.
# Usage: tools/build-host-web.sh
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v node >/dev/null; then
    echo "node not found. The host shell test needs Node; install it and retry." >&2
    exit 1
fi

export PATH="$HOME/.cargo/bin:$PATH"
# Cbot, the client-side bot test instrument, is excluded from
# distribution builds: a shipped client must not be able to
# turn it on. IDT3_CBOT=1 opts in for local profiling and
# harness runs only; even then cl_cbot defaults off. Never
# set it for a build anyone else receives.
features=""
case "${IDT3_CBOT:-}" in
    ""|0) ;;
    1)
        features="--features cbot"
        echo "IDT3_CBOT=1: profiling build with the cbot instrument; do not distribute" >&2
        ;;
    *)
        echo "IDT3_CBOT must be unset, 0, or 1 (got '${IDT3_CBOT}')" >&2
        exit 1
        ;;
esac
# Single-binary SDK app build: the Tier 3 app crate is
# the composition root, native modules linked in, asset
# packs served beside the page (baseoa/ plus the app
# overlay, e.g. pushcube/pak0.pk3 from
# examples/push-cube/build-sdk-assets.py). The app
# artifact takes the host_web.wasm name the shell loads.
package="idt3-host-web"
artifact="host_web.wasm"
case "${IDT3_SDK_APP:-}" in
    "") ;;
    pushcube)
        package="idt3-pushcube-app"
        artifact="pushcube_app.wasm"
        features="$features --lib --no-default-features"
        echo "IDT3_SDK_APP=pushcube: native push-cube SDK app build" >&2
        ;;
    range)
        # Same app crate, range composition at the wasm entry;
        # packs: baseoa/ plus range/pak0.pk3 from
        # examples/target-range/build-assets.py.
        package="idt3-pushcube-app"
        artifact="pushcube_app.wasm"
        features="$features --lib --no-default-features --features range"
        echo "IDT3_SDK_APP=range: native target-range SDK app build" >&2
        ;;
    *)
        echo "IDT3_SDK_APP must be unset, pushcube, or range (got '${IDT3_SDK_APP}')" >&2
        exit 1
        ;;
esac
mkdir -p dist-host
root="$(pwd)"
# Linker map for the guardrails product retired-C check: every
# linked object must be a Rust codegen unit.
(cd rust && RUSTFLAGS="-C link-arg=-Map=$root/dist-host/host_web.map" cargo build -p "$package" --target wasm32-unknown-unknown --release $features)

cp "rust/target/wasm32-unknown-unknown/release/$artifact" dist-host/host_web.wasm
# Flip page beside the Emscripten page: raw.html plus the
# hand-written shell, served from dist-host beside a
# baseoa/ pack directory (symlink or copy from dist/).
cp web/host.js web/raw.html dist-host/
bytes=$(wc -c < dist-host/host_web.wasm)
echo "host_web.wasm: $bytes bytes (report-only)"

IDT3_HOST_WASM="$PWD/dist-host/host_web.wasm" node --test web/host.test.mjs
