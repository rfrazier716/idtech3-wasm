#!/usr/bin/env bash
# Build the Rust side for linking into ioquake3.wasm.
# Usage: binder/build.sh OUT_DIR [--profile]
# Writes OUT_DIR/libidt3_binder.a. Needs emsdk and rustup; the compiler
# version comes from rust-toolchain.toml next to this script.
#
# --profile adds the LLVM counters that tools/profile.py reads. rustc
# cannot do it: its emscripten target ships no profiler runtime. So rustc
# emits LLVM IR and emsdk's clang instruments it, with the same compiler,
# and therefore the same record layout, as the C code.
set -euo pipefail
mkdir -p "$1"
out="$(cd "$1" && pwd)"
profile="${2:-}"
cd "$(dirname "$0")"   # rustup reads rust-toolchain.toml from here

command -v cargo >/dev/null || PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null; then
    echo "cargo not found. Install rustup: https://rustup.rs" >&2
    exit 1
fi
# A cargo that is not rustup's would ignore the pin.
want="$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)"
have="$(rustc --version | cut -d' ' -f2)"
if [ "$have" != "$want" ]; then
    echo "rustc $have found, $want required (binder/rust-toolchain.toml)" >&2
    exit 1
fi

target=wasm32-unknown-emscripten
# Shared across attempts/lanes when the loop sets it (cache reuse);
# per-tree otherwise.
target_dir="${CARGO_TARGET_DIR:-$out/target}"
build=(cargo rustc --release --locked --target "$target" --target-dir "$target_dir")
features="${IDT3_BINDER_FEATURES:-}"
# Stand-alone drivers (harness/checks) still compare renderer slices with
# their C through the pre-cutover seams; the product never carries them.
if [ -z "${IDT3_PRODUCT_BUILD:-}" ]; then
    features="${features:+$features,}legacy-renderer"
fi
if [ -n "$features" ]; then
    build+=(--features "$features")
fi
lib="$out/libidt3_binder.a"

if [ "$profile" != "--profile" ]; then
    "${build[@]}"
    cp "$target_dir/$target/release/libidt3_binder.a" "$lib"
    # rustc bundles its own memcpy, rintf, sqrtf, ... and the linker would
    # pick them for the C engine too, changing the C reference. Without
    # them, both languages use Emscripten's.
    emar t "$lib" | grep '^compiler_builtins-' | xargs emar d "$lib"
    # Stand-alone drivers (harness/checks) have no counters: give them no-op
    # ones. The product (tools/build.sh sets IDT3_PRODUCT_BUILD) defines the
    # real ones in common.c and must not carry these.
    if [ -z "${IDT3_PRODUCT_BUILD:-}" ]; then
        emcc -O2 -c fallback/stats_fallback.c -o "$out/stats_fallback.o"
        emar r "$lib" "$out/stats_fallback.o"
    fi
    if emar t "$lib" | grep -v -e '^idt3_binder-' -e '^stats_fallback.o$'; then
        echo "unexpected objects in $lib (listed above)" >&2
        exit 1
    fi
    exit 0
fi

"${build[@]}" -- --emit="link,llvm-ir=$out/binder.ll"
# Private functions would be recorded as "<unit>;name", which
# tools/profile.py does not recognize, so their cost would read as 0.
# Give them external linkage; mangled names are unique in this module.
sed -i 's/^define internal /define hidden /' "$out/binder.ll"
# LLVM 24 rejects the alias scopes that rustc's LLVM 23 prints. They are only
# optimization hints, so drop them.
sed -i -E -e 's/, !(alias\.scope|noalias) ![0-9]+//g' \
    -e '/^ *(tail )?call void @llvm\.experimental\.noalias\.scope\.decl/d' "$out/binder.ll"
# pgo-instrument-entry: the first counter must be the entry count.
# disable-vp: no value profiling, which the C side does not use either.
emcc -O2 -fprofile-generate -mllvm -pgo-instrument-entry=true \
    -mllvm -disable-vp=true -c "$out/binder.ll" -o "$out/binder.o"
rm -f "$lib"
emar rcs "$lib" "$out/binder.o"
