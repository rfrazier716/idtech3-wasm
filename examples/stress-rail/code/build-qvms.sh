#!/usr/bin/env bash
# build-qvms.sh -- build the stress-rail C game/cgame QVM modules.
#
# Usage: ./build-qvms.sh [output-dir]   (default ../build)
# Writes <output-dir>/vm/qagame.qvm and <output-dir>/vm/cgame.qvm.
#
# Unlike push-cube, the C guests here are written against the
# generated header package (harness/checks/qvm-traps/generated/)
# plus generated/spec_constants.h, and link only their own source
# plus the generated syscall table: no bg_lib/q_shared/q_math.
# Host tools (lburg/q3rcc/q3cpp/q3lcc/q3asm) are built once from
# engine/code/tools into ../build/tools, same recipe as
# examples/push-cube/code/build-qvms.sh; delete ../build/tools to
# force a rebuild. Only host dependency is a C compiler.
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
EXAMPLE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
ENGINE_CODE="$REPO_ROOT/engine/code"
TOOLS_SRC="$ENGINE_CODE/tools"
TOOLS_DIR="$EXAMPLE_DIR/build/tools"
ASM_DIR="$EXAMPLE_DIR/build/qvm-asm"

OUTPUT_DIR="${1:-$EXAMPLE_DIR/build}"
mkdir -p "$OUTPUT_DIR/vm"
OUTPUT_DIR="$(cd "$OUTPUT_DIR" && pwd)"

CC="${CC:-cc}"
# Flags upstream applies to the tools (engine/cmake/tools/CMakeLists.txt),
# plus -w: this is 1990s C and the warnings are not actionable here.
HOST_CFLAGS="-O2 -fno-strict-aliasing -w"

echo "== stress-rail C QVM build =="
echo "repo:   $REPO_ROOT"
echo "output: $OUTPUT_DIR/vm"

# ---------------------------------------------------------------------------
# Step 1: host tools (only if missing)
# ---------------------------------------------------------------------------
if [ -x "$TOOLS_DIR/q3lcc" ] && [ -x "$TOOLS_DIR/q3rcc" ] && \
   [ -x "$TOOLS_DIR/q3cpp" ] && [ -x "$TOOLS_DIR/q3asm" ]; then
    echo "-- host tools already built in $TOOLS_DIR (skipping)"
else
    echo "-- building host tools into $TOOLS_DIR"
    mkdir -p "$TOOLS_DIR"

    echo "   lburg (generates dagcheck.c)"
    # shellcheck disable=SC2086
    "$CC" $HOST_CFLAGS -o "$TOOLS_DIR/lburg" \
        "$TOOLS_SRC/lcc/lburg/lburg.c" \
        "$TOOLS_SRC/lcc/lburg/gram.c"
    "$TOOLS_DIR/lburg" "$TOOLS_SRC/lcc/src/dagcheck.md" \
        "$TOOLS_DIR/dagcheck.c"

    echo "   q3rcc (bytecode compiler backend)"
    # shellcheck disable=SC2086
    "$CC" $HOST_CFLAGS -I"$TOOLS_SRC/lcc/src" -o "$TOOLS_DIR/q3rcc" \
        "$TOOLS_SRC/lcc/src/alloc.c" \
        "$TOOLS_SRC/lcc/src/bind.c" \
        "$TOOLS_SRC/lcc/src/bytecode.c" \
        "$TOOLS_SRC/lcc/src/dag.c" \
        "$TOOLS_SRC/lcc/src/decl.c" \
        "$TOOLS_SRC/lcc/src/enode.c" \
        "$TOOLS_SRC/lcc/src/error.c" \
        "$TOOLS_SRC/lcc/src/event.c" \
        "$TOOLS_SRC/lcc/src/expr.c" \
        "$TOOLS_SRC/lcc/src/gen.c" \
        "$TOOLS_SRC/lcc/src/init.c" \
        "$TOOLS_SRC/lcc/src/inits.c" \
        "$TOOLS_SRC/lcc/src/input.c" \
        "$TOOLS_SRC/lcc/src/lex.c" \
        "$TOOLS_SRC/lcc/src/list.c" \
        "$TOOLS_SRC/lcc/src/main.c" \
        "$TOOLS_SRC/lcc/src/null.c" \
        "$TOOLS_SRC/lcc/src/output.c" \
        "$TOOLS_SRC/lcc/src/prof.c" \
        "$TOOLS_SRC/lcc/src/profio.c" \
        "$TOOLS_SRC/lcc/src/simp.c" \
        "$TOOLS_SRC/lcc/src/stmt.c" \
        "$TOOLS_SRC/lcc/src/string.c" \
        "$TOOLS_SRC/lcc/src/sym.c" \
        "$TOOLS_SRC/lcc/src/symbolic.c" \
        "$TOOLS_SRC/lcc/src/trace.c" \
        "$TOOLS_SRC/lcc/src/tree.c" \
        "$TOOLS_SRC/lcc/src/types.c" \
        "$TOOLS_DIR/dagcheck.c"

    echo "   q3cpp (preprocessor)"
    # shellcheck disable=SC2086
    "$CC" $HOST_CFLAGS -o "$TOOLS_DIR/q3cpp" \
        "$TOOLS_SRC/lcc/cpp/cpp.c" \
        "$TOOLS_SRC/lcc/cpp/lex.c" \
        "$TOOLS_SRC/lcc/cpp/nlist.c" \
        "$TOOLS_SRC/lcc/cpp/tokens.c" \
        "$TOOLS_SRC/lcc/cpp/macro.c" \
        "$TOOLS_SRC/lcc/cpp/eval.c" \
        "$TOOLS_SRC/lcc/cpp/include.c" \
        "$TOOLS_SRC/lcc/cpp/hideset.c" \
        "$TOOLS_SRC/lcc/cpp/getopt.c" \
        "$TOOLS_SRC/lcc/cpp/unix.c"

    echo "   q3lcc (compiler driver)"
    # shellcheck disable=SC2086
    "$CC" $HOST_CFLAGS -o "$TOOLS_DIR/q3lcc" \
        "$TOOLS_SRC/lcc/etc/lcc.c" \
        "$TOOLS_SRC/lcc/etc/bytecode.c"

    echo "   q3asm (QVM assembler/linker)"
    # shellcheck disable=SC2086
    "$CC" $HOST_CFLAGS -o "$TOOLS_DIR/q3asm" \
        "$TOOLS_SRC/asm/q3asm.c" \
        "$TOOLS_SRC/asm/cmdlib.c"
fi

# ---------------------------------------------------------------------------
# Steps 2+3: compile and link one module
#   build_module <name> <define> <syscalls.asm> <source.c>...
# ---------------------------------------------------------------------------
build_module() {
    local name="$1" define="$2" syscalls="$3"
    shift 3
    local asm_files=()
    local src base asm

    echo "-- building $name.qvm (-D$define)"
    mkdir -p "$ASM_DIR/$name"
    for src in "$@"; do
        base="$(basename "$src" .c)"
        asm="$ASM_DIR/$name/$base.asm"
        echo "   q3lcc $src"
        "$TOOLS_DIR/q3lcc" "-D$define" -o "$asm" "$src"
        asm_files+=("$asm")
    done

    echo "   q3asm -> $OUTPUT_DIR/vm/$name.qvm"
    "$TOOLS_DIR/q3asm" -o "$OUTPUT_DIR/vm/$name.qvm" \
        "${asm_files[@]}" "$syscalls"
}

build_module qagame QAGAME \
    "$REPO_ROOT/harness/checks/qvm-traps/generated/game_syscalls.asm" \
    "$SCRIPT_DIR/game/stress_game.c"

build_module cgame CGAME \
    "$REPO_ROOT/harness/checks/qvm-traps/generated/cgame_syscalls.asm" \
    "$SCRIPT_DIR/cgame/stress_cgame.c"

# ---------------------------------------------------------------------------
# Verify: QVM header magic (engine/code/qcommon/qfiles.h), stored
# little-endian.  q3asm emits VM_MAGIC_VER2 (0x12721445, with jump
# table targets) by default; VM_MAGIC (0x12721444) is the original.
# The engine accepts both.
# ---------------------------------------------------------------------------
echo "-- verifying outputs"
for qvm in "$OUTPUT_DIR/vm/qagame.qvm" "$OUTPUT_DIR/vm/cgame.qvm"; do
    magic="$(od -An -tx1 -N4 "$qvm" | tr -d ' \n')"
    size="$(wc -c < "$qvm" | tr -d ' ')"
    case "$magic" in
        45147212) magic_name="0x12721445 (VM_MAGIC_VER2)" ;;
        44147212) magic_name="0x12721444 (VM_MAGIC)" ;;
        *)
            echo "ERROR: $qvm has bad QVM magic bytes: $magic" >&2
            exit 1
            ;;
    esac
    echo "   $qvm: $size bytes, magic $magic_name OK"
done

echo "== done =="
