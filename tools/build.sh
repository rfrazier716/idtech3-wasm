#!/usr/bin/env bash
# Product build since the entry flip (2026-12-26): raw
# wasm32-unknown-unknown host-web module plus the hand-written
# JS shell, assembled into dist/ as the default entry.
# No Emscripten, no SDL, no binder, no retained C shims in the
# product artifact. Node for the host shell tests comes from
# nvm and .nvmrc (tools/node-env.sh), never from emsdk.
# Assets are user-supplied or fetched separately into
# dist/baseoa by tools/fetch-assets.sh and preserved here.
set -euo pipefail
cd "$(dirname "$0")/.."

./tools/build-host-web.sh

mkdir -p dist
cp dist-host/host_web.wasm dist/host_web.wasm
mkdir -p build
cp dist-host/host_web.map build/host_web.map
cp web/host.js dist/host.js
cp web/raw.html dist/raw.html
cp web/index.html dist/index.html
# The flipped artifact must not carry the old entry beside it.
rm -f dist/ioquake3.html dist/ioquake3.js dist/ioquake3.wasm \
      dist/ioquake3-config.json dist/rewrite-overlay.js
bytes=$(wc -c < dist/host_web.wasm)
echo "host_web.wasm: $bytes bytes (report-only)"
echo "Built. Serve with: python3 -m http.server -d dist 8000"
