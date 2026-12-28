#!/usr/bin/env bash
# Build the host-web product crate for wasm32-unknown-unknown
# and round-trip it through the hand-written JS shell under the
# Node version pinned in .nvmrc (activated via nvm).
# Writes dist-host/host_web.wasm. Size is reported, never
# gated (Ryan, 2026-12-24); this script fails only on build
# or test failure.
# Usage: tools/build-host-web.sh
set -euo pipefail
cd "$(dirname "$0")/.."

. tools/node-env.sh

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
mkdir -p dist-host
root="$(pwd)"
# Linker map for the guardrails product retired-C check: every
# linked object must be a Rust codegen unit.
(cd rust && RUSTFLAGS="-C link-arg=-Map=$root/dist-host/host_web.map" cargo build -p idt3-host-web --target wasm32-unknown-unknown --release $features)

cp rust/target/wasm32-unknown-unknown/release/host_web.wasm dist-host/host_web.wasm
# Raw page: raw.html plus the
# hand-written shell, served from dist-host beside a
# baseoa/ pack directory (symlink or copy from dist/).
cp web/host.js web/raw.html dist-host/
bytes=$(wc -c < dist-host/host_web.wasm)
echo "host_web.wasm: $bytes bytes (report-only)"

IDT3_HOST_WASM="$PWD/dist-host/host_web.wasm" node --test web/host.test.mjs
