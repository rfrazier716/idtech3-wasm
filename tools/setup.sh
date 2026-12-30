#!/usr/bin/env bash
# One-time dev setup: pinned Emscripten, pinned Rust, harness Python venv.
# Works on a plain Linux/macOS checkout; the devcontainer calls this too.
set -euo pipefail
cd "$(dirname "$0")/.."

# Preflight: fail early with the apt line instead of deep inside emsdk,
# venv, or Playwright (clean-room findings, 2026-12-20).
missing=""
for cmd in git curl cmake cc xz python3 unzip; do
    command -v "$cmd" >/dev/null || missing="$missing $cmd"
done
python3 -c 'import venv, ensurepip' 2>/dev/null || missing="$missing python3-venv"
if [ -n "$missing" ]; then
    echo "missing prerequisites:$missing" >&2
    echo "Debian/Ubuntu/WSL: sudo apt install git curl cmake build-essential xz-utils python3 python3-venv unzip xvfb libgl1-mesa-dri" >&2
    exit 1
fi

EMSDK_VERSION="6.0.12"   # pinned to match upstream ioquake3 CI
EMSDK_DIR="${EMSDK_DIR:-$HOME/.emsdk}"

if [ ! -d "$EMSDK_DIR" ]; then
    git clone --depth 1 https://github.com/emscripten-core/emsdk.git "$EMSDK_DIR"
fi
"$EMSDK_DIR/emsdk" install "$EMSDK_VERSION"
"$EMSDK_DIR/emsdk" activate "$EMSDK_VERSION"

# Rust for the product. The version is pinned in rust/rust-toolchain.toml.
command -v rustup >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
        sh -s -- -y --no-modify-path --profile minimal --default-toolchain none
fi
bash tools/install-rust.sh

python3 -m venv .venv
.venv/bin/pip install -q playwright pillow
.venv/bin/pip install -q -e harness/e2e
# Firefox for the harness (Mesa llvmpipe WebGL; Chromium SwiftShader
# segfaults on this engine, see harness/README.md). Needs xvfb +
# mesa llvmpipe on the system: apt install xvfb libgl1-mesa-dri
if ! .venv/bin/playwright install firefox; then
    echo "playwright Firefox install failed (missing system libraries?)" >&2
    echo "Debian/Ubuntu/WSL: sudo apt install xvfb libgl1-mesa-dri libatomic1" >&2
    echo "then rerun ./tools/setup.sh; see harness/README.md" >&2
    exit 1
fi

echo
echo "Setup done. In each new shell:"
echo "  source \"$EMSDK_DIR/emsdk_env.sh\""
echo "Then: ./tools/build.sh && ./tools/fetch-assets.sh && python3 tools/make-harness-pack.py"
