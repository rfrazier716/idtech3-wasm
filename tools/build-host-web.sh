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
# Feature assembly. Legacy QVM support (S5, #213) is a default
# feature of the host crate; IDT3_LEGACY_QVM=0 builds without
# the QVM interpreter or adapters (--no-default-features), for
# the native push-cube variant and the no-game boot check.
# The other switches add opt-in features on top.
feature_list=""
no_default=""
case "${IDT3_LEGACY_QVM:-}" in
    ""|1) ;;
    0)
        no_default="--no-default-features"
        echo "IDT3_LEGACY_QVM=0: build without legacy QVM support" >&2
        ;;
    *)
        echo "IDT3_LEGACY_QVM must be unset, 0, or 1 (got '${IDT3_LEGACY_QVM}')" >&2
        exit 1
        ;;
esac
# Cbot, the client-side bot test instrument, is excluded from
# distribution builds: a shipped client must not be able to
# turn it on. IDT3_CBOT=1 opts in for local profiling and
# harness runs only; even then cl_cbot defaults off. Never
# set it for a build anyone else receives. cbot drives the
# QVM client, so it implies legacy-qvm in the crate graph.
case "${IDT3_CBOT:-}" in
    ""|0) ;;
    1)
        feature_list="${feature_list:+$feature_list,}cbot"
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
        feature_list="${feature_list:+$feature_list,}harness"
        echo "IDT3_HARNESS=1: debug build with the harness instrumentation; do not distribute" >&2
        ;;
    *)
        echo "IDT3_HARNESS must be unset, 0, or 1 (got '${IDT3_HARNESS}')" >&2
        exit 1
        ;;
esac
# Native proof game (S4, #203): IDT3_PUSH_CUBE=1 composes
# push-cube instead of QVM OpenArena (tools/build.sh
# --push-cube, which also turns legacy off, S5 #213).
# Off by default: the product build is unchanged.
case "${IDT3_PUSH_CUBE:-}" in
    ""|0) ;;
    1)
        feature_list="${feature_list:+$feature_list,}push-cube"
        echo "IDT3_PUSH_CUBE=1: native push-cube build; not the OpenArena product" >&2
        ;;
    *)
        echo "IDT3_PUSH_CUBE must be unset, 0, or 1 (got '${IDT3_PUSH_CUBE}')" >&2
        exit 1
        ;;
esac
# Sandbox game (guide phase 1, S1 #260): IDT3_SANDBOX=1 composes
# the native game in sandbox/ instead of QVM OpenArena (tools/build.sh
# --sandbox, which also turns legacy off). Off by default.
case "${IDT3_SANDBOX:-}" in
    ""|0) ;;
    1)
        feature_list="${feature_list:+$feature_list,}sandbox"
        echo "IDT3_SANDBOX=1: native sandbox build; not the OpenArena product" >&2
        ;;
    *)
        echo "IDT3_SANDBOX must be unset, 0, or 1 (got '${IDT3_SANDBOX}')" >&2
        exit 1
        ;;
esac
features=""
if [ -n "$feature_list" ]; then
    features="--features $feature_list"
fi
mkdir -p dist-host
root="$(pwd)"
# Linker map for the guardrails product retired-C check: every
# linked object must be a Rust codegen unit.
(cd rust && RUSTFLAGS="-C link-arg=-Map=$root/dist-host/host_web.map" cargo build -p idt3-host-web --target wasm32-unknown-unknown --release $no_default $features)

cp rust/target/wasm32-unknown-unknown/release/host_web.wasm dist-host/host_web.wasm
cp web/host.js dist-host/
bytes=$(wc -c < dist-host/host_web.wasm)
echo "host_web.wasm: $bytes bytes (report-only)"

IDT3_HOST_WASM="$PWD/dist-host/host_web.wasm" node --test web/host.test.mjs
node --test web/jank.test.mjs web/capture.test.mjs
