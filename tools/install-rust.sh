#!/usr/bin/env bash
# Install the pinned Rust toolchain for rust/ (guest and check-shim
# crates symlink the same pin). Idempotent: rerunning on an installed toolchain only ensures
# the components and targets are present.
#
# The pin lives in rust/rust-toolchain.toml and is the single source: this
# script reads channel, profile, components and targets from it and passes
# them explicitly, because `rustup toolchain install` with no argument is
# rejected by some rustup versions.
set -euo pipefail
cd "$(dirname "$0")/.."

command -v rustup >/dev/null || {
    echo "rustup not found; install it first (https://rustup.rs)" >&2
    exit 1
}

# Print the install arguments derived from the pin, one per line.
pin_args() {
    python3 - rust/rust-toolchain.toml <<'PY'
import sys
if sys.version_info < (3, 11):
    sys.exit("install-rust.sh: needs Python 3.11+ (tomllib) to read the pin")
import tomllib

with open(sys.argv[1], "rb") as f:
    tc = tomllib.load(f)["toolchain"]
channel = tc["channel"]
print(channel)
print("--profile")
print(tc.get("profile", "default"))
for c in tc.get("components", []):
    print("-c")
    print(c)
for t in tc.get("targets", []):
    print("-t")
    print(t)
PY
}

mapfile -t args < <(pin_args)
channel="${args[0]}"
install_args=("${args[@]:1}")

echo "rust: ensuring pinned toolchain $channel"
rustup toolchain install "$channel" "${install_args[@]}"

# The pin must be the toolchain rust/ actually resolves to.
rustc_version="$(cd rust && rustup run "$channel" rustc --version)"
case "$rustc_version" in
    "rustc $channel "*) echo "rust: $rustc_version" ;;
    *) echo "rust: expected rustc $channel, got: $rustc_version" >&2; exit 1 ;;
esac
