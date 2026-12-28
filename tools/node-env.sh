#!/usr/bin/env bash
# Activate the Node version pinned in .nvmrc. Source this file; do
# not execute it. nvm is preferred when installed, so a Node that
# happens to be on PATH from emsdk or the OS cannot silently become
# the build Node. A matching system Node is accepted for CI, where
# actions/setup-node reads the same .nvmrc pin.
#
# This file never installs anything and never sources emsdk_env.sh.
# Run ./tools/setup.sh to install nvm and the pinned Node.

_idt3_node_major() {
    local version
    version="$(node --version 2>/dev/null)" || return 1
    version="${version#v}"
    printf '%s\n' "${version%%.*}"
}

idt3_activate_node() {
    local root pinned nvm_dir
    root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
    pinned="$(tr -d '[:space:]v' < "$root/.nvmrc")"
    nvm_dir="${NVM_DIR:-$HOME/.nvm}"

    if [ -s "$nvm_dir/nvm.sh" ]; then
        # shellcheck disable=SC1091
        . "$nvm_dir/nvm.sh" --no-use
        if nvm use --silent "$pinned" >/dev/null 2>&1; then
            return 0
        fi
        # nvm exists but the pin is not installed in it (CI runners
        # ship an empty ~/.nvm). A matching Node already on PATH,
        # such as actions/setup-node installed, still satisfies
        # the pin; fall through to that check.
    fi

    if command -v node >/dev/null && [ "$(_idt3_node_major)" = "$pinned" ]; then
        return 0
    fi

    echo "Node $pinned (from .nvmrc) is required for the host shell tests." >&2
    echo "Run ./tools/setup.sh to install nvm and the pinned Node." >&2
    echo "The product build does not use Emscripten; do not source emsdk_env.sh for Node." >&2
    return 1
}

idt3_activate_node
