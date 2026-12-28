#!/usr/bin/env bash
# One-time dev setup: Node via nvm (.nvmrc), pinned Rust, harness
# Python venv and Firefox. Emscripten is optional and only needed
# for differential checks that compile C reference arms with emcc
# and for building the frozen all-C reference from history:
#   ./tools/setup.sh --with-emsdk
# Works on a plain Linux/macOS checkout; the devcontainer calls this too.
set -euo pipefail
cd "$(dirname "$0")/.."

with_emsdk=0
for arg in "$@"; do
    case "$arg" in
        --with-emsdk) with_emsdk=1 ;;
        -h|--help)
            echo "usage: ./tools/setup.sh [--with-emsdk]"
            echo "  default: nvm Node (.nvmrc) + Rust + venv + Firefox"
            echo "  --with-emsdk: also install pinned emsdk for differential C arms"
            exit 0 ;;
        *) echo "unknown argument: $arg (try --help)" >&2; exit 1 ;;
    esac
done

# Preflight: fail early with the apt line instead of deep inside
# venv or Playwright (clean-room findings, 2026-12-20).
missing=""
for cmd in git curl python3 unzip; do
    command -v "$cmd" >/dev/null || missing="$missing $cmd"
done
if [ "$with_emsdk" = 1 ]; then
    for cmd in cmake cc xz; do
        command -v "$cmd" >/dev/null || missing="$missing $cmd"
    done
fi
python3 -c 'import venv, ensurepip' 2>/dev/null || missing="$missing python3-venv"
if [ -n "$missing" ]; then
    echo "missing prerequisites:$missing" >&2
    echo "Debian/Ubuntu/WSL: sudo apt install git curl cmake build-essential xz-utils python3 python3-venv unzip xvfb libgl1-mesa-dri" >&2
    exit 1
fi

# Node for the host shell tests, pinned in .nvmrc and managed by
# nvm. The product build does not use Emscripten, and emsdk_env.sh
# must not be the thing that puts Node on PATH.
NVM_VERSION="v0.42.0"
export NVM_DIR="${NVM_DIR:-$HOME/.nvm}"
if [ ! -s "$NVM_DIR/nvm.sh" ]; then
    git clone --depth 1 --branch "$NVM_VERSION" \
        https://github.com/nvm-sh/nvm.git "$NVM_DIR"
fi
# shellcheck disable=SC1091
. "$NVM_DIR/nvm.sh" --no-use
nvm install
nvm use

if [ "$with_emsdk" = 1 ]; then
    EMSDK_VERSION="6.0.12"   # pinned to match upstream ioquake3 CI
    EMSDK_DIR="${EMSDK_DIR:-$HOME/.emsdk}"
    if [ ! -d "$EMSDK_DIR" ]; then
        git clone --depth 1 https://github.com/emscripten-core/emsdk.git "$EMSDK_DIR"
    fi
    "$EMSDK_DIR/emsdk" install "$EMSDK_VERSION"
    "$EMSDK_DIR/emsdk" activate "$EMSDK_VERSION"
fi

# Rust for the product. The version is pinned in rust/rust-toolchain.toml.
command -v rustup >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
        sh -s -- -y --no-modify-path --profile minimal --default-toolchain none
fi
bash tools/install-rust.sh

python3 -m venv .venv
.venv/bin/pip install -q playwright pillow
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
echo "Setup done. Build scripts activate the pinned Node themselves;"
echo "for an interactive shell: nvm use"
if [ "$with_emsdk" = 1 ]; then
    echo "For differential C arms only: source \"${EMSDK_DIR:-$HOME/.emsdk}/emsdk_env.sh\""
fi
echo "Then: ./tools/build.sh && ./tools/fetch-assets.sh && python3 tools/make-harness-pack.py"
