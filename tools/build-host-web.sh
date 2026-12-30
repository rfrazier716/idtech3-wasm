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
# Harness instrumentation (ledger, transcripts, virtual clock,
# network schedule, scenes, fault injection) is excluded from
# the product: IDT3_HARNESS=1 builds the debug variant only
# (tools/build.sh --debug).
case "${IDT3_HARNESS:-}" in
    ""|0) ;;
    1)
        features="${features:+$features,harness}"
        features="${features:---features harness}"
        echo "IDT3_HARNESS=1: debug build with the harness instrumentation; do not distribute" >&2
        ;;
    *)
        echo "IDT3_HARNESS must be unset, 0, or 1 (got '${IDT3_HARNESS}')" >&2
        exit 1
        ;;
esac
# Native proof game (S4, #203): IDT3_PUSH_CUBE=1 composes
# push-cube instead of QVM OpenArena (tools/build.sh --push-cube).
# Off by default: the product build is unchanged.
case "${IDT3_PUSH_CUBE:-}" in
    ""|0) ;;
    1)
        features="${features:+$features,push-cube}"
        features="${features:---features push-cube}"
        echo "IDT3_PUSH_CUBE=1: native push-cube build; not the OpenArena product" >&2
        ;;
    *)
        echo "IDT3_PUSH_CUBE must be unset, 0, or 1 (got '${IDT3_PUSH_CUBE}')" >&2
        exit 1
        ;;
esac
mkdir -p dist-host
root="$(pwd)"
# Linker map for the guardrails product retired-C check: every
# linked object must be a Rust codegen unit.
(cd rust && RUSTFLAGS="-C link-arg=-Map=$root/dist-host/host_web.map" cargo build -p idt3-host-web --target wasm32-unknown-unknown --release $features)

cp rust/target/wasm32-unknown-unknown/release/host_web.wasm dist-host/host_web.wasm
cp web/host.js dist-host/
bytes=$(wc -c < dist-host/host_web.wasm)
echo "host_web.wasm: $bytes bytes (report-only)"

IDT3_HOST_WASM="$PWD/dist-host/host_web.wasm" node --test web/host.test.mjs
