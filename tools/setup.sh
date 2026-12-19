#!/usr/bin/env bash
# One-time dev setup: pinned Emscripten, pinned Rust, harness Python venv.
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

# Rust for binder/. The version is pinned in binder/rust-toolchain.toml.
command -v rustup >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
        sh -s -- -y --no-modify-path --profile minimal --default-toolchain none
fi
(cd binder && rustup toolchain install)

python3 -m venv .venv
.venv/bin/pip install -q playwright pillow
# Firefox for the harness (Mesa llvmpipe WebGL; Chromium SwiftShader
# segfaults on this engine, see harness/README.md). Needs xvfb +
# mesa llvmpipe on the system: apt install xvfb libgl1-mesa-dri
.venv/bin/playwright install firefox || \
    echo "playwright browser download failed; see harness/README.md" >&2

echo
echo "Setup done. In each new shell:"
echo "  source \"$EMSDK_DIR/emsdk_env.sh\""
echo "Then: ./tools/build.sh && ./tools/fetch-assets.sh && python3 tools/make-harness-pack.py"
