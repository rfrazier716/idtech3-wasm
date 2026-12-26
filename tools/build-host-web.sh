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
(cd rust && cargo build -p idt3-host-web --target wasm32-unknown-unknown --release)

mkdir -p dist-host
cp rust/target/wasm32-unknown-unknown/release/host_web.wasm dist-host/host_web.wasm
# Flip page beside the Emscripten page: raw.html plus the
# hand-written shell, served from dist-host beside a
# baseoa/ pack directory (symlink or copy from dist/).
cp web/host.js web/raw.html dist-host/
bytes=$(wc -c < dist-host/host_web.wasm)
echo "host_web.wasm: $bytes bytes (report-only)"

IDT3_HOST_WASM="$PWD/dist-host/host_web.wasm" node --test web/host.test.mjs
