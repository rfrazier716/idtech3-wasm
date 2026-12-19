#!/usr/bin/env bash
# One-time dev setup: pinned Emscripten + harness Python venv.
# Works on a plain Linux/macOS checkout; the devcontainer calls this too.
set -euo pipefail
cd "$(dirname "$0")/.."

EMSDK_VERSION="6.0.12"   # pinned to match upstream ioquake3 CI
EMSDK_DIR="${EMSDK_DIR:-$HOME/.emsdk}"

if [ ! -d "$EMSDK_DIR" ]; then
    git clone --depth 1 https://github.com/emscripten-core/emsdk.git "$EMSDK_DIR"
fi
"$EMSDK_DIR/emsdk" install "$EMSDK_VERSION"
"$EMSDK_DIR/emsdk" activate "$EMSDK_VERSION"

python3 -m venv .venv
.venv/bin/pip install -q playwright pillow
# Headless Chromium for the harness. If the download dies mid-way,
# re-run; or fetch the zip with curl -C - and point
# CHROME_HEADLESS_SHELL at the extracted binary.
.venv/bin/playwright install chromium-headless-shell || \
    echo "playwright browser download failed; see harness/README.md" >&2

echo
echo "Setup done. In each new shell:"
echo "  source \"$EMSDK_DIR/emsdk_env.sh\""
echo "Then: ./tools/build.sh && ./tools/fetch-assets.sh && python3 tools/make-harness-pack.py"
