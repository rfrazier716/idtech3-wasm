#!/usr/bin/env bash
# build-qvms.sh -- build the push-cube game/cgame QVM modules.
#
# Usage:
#   ./build-qvms.sh [output-dir]
#
# output-dir defaults to ../build (relative to this script).  The
# modules are written to <output-dir>/vm/qagame.qvm and
# <output-dir>/vm/cgame.qvm, which is the layout the engine expects
# inside a game directory (e.g. baseoa/vm/ or pushcube/vm/).
#
# How a QVM is built, mirroring upstream ioquake3
# (engine/cmake/utils/qvm_tools.cmake + engine/cmake/basegame.cmake):
#
#   1. Host tools, built once from engine/code/tools into
#      ../build/tools (the engine tree itself is never modified):
#        lburg  -- generates dagcheck.c for the compiler backend
#        q3rcc  -- the lcc backend, retargeted to QVM bytecode
#        q3cpp  -- the lcc preprocessor
#        q3lcc  -- the compiler driver; finds q3cpp/q3rcc next to itself
#        q3asm  -- assembles/links .asm files into a .qvm
#      Delete ../build/tools to force a tool rebuild.
#
#   2. Each C source is compiled to QVM assembly with
#        q3lcc -DQAGAME|-DCGAME -o file.asm file.c
#      The -DQ3_VM define, -S and -Wf-target=bytecode equivalents are
#      baked into q3lcc itself (engine/code/tools/lcc/etc/bytecode.c
#      passes -DQ3_VM to q3cpp and -target=bytecode to q3rcc), so the
#      only flags we supply are the module define, exactly as upstream
#      add_qvm() does.
#
#   3. q3asm links the assembly files into the .qvm.  Alongside our own
#      source each module links:
#        game/bg_lib.c          -- libc replacements for the VM
#                                  (strcmp, atof, sscanf, sin, ...)
#        qcommon/q_shared.c     -- va(), Info_ValueForKey(), Q_strncpyz
#        qcommon/q_math.c       -- AngleVectors(), VectorNormalize(), ...
#        game/g_syscalls.asm    -- trap slots for the game module
#        cgame/cg_syscalls.asm  -- trap slots for the cgame module
#      Note the .asm syscall files: g_syscalls.c/cg_syscalls.c are the
#      native-DLL versions and #error out under Q3_VM.  In a QVM, a
#      trap is just a negative-numbered symbol the engine intercepts.
#      q_shared.c/q_math.c are upstream's GAME_MODULE_SHARED_SOURCES;
#      bg_lib.c alone does not link (it references Q_stricmpn from
#      q_shared.c), and q_shared.c in turn needs Com_Printf/Com_Error,
#      which our modules provide.
#
# The only host dependency is a C compiler (${CC:-cc}) for step 1.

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

echo "== push-cube QVM build =="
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

build_module qagame QAGAME "$ENGINE_CODE/game/g_syscalls.asm" \
    "$SCRIPT_DIR/game/pushcube_game.c" \
    "$ENGINE_CODE/game/bg_lib.c" \
    "$ENGINE_CODE/qcommon/q_shared.c" \
    "$ENGINE_CODE/qcommon/q_math.c"

build_module cgame CGAME "$ENGINE_CODE/cgame/cg_syscalls.asm" \
    "$SCRIPT_DIR/cgame/pushcube_cgame.c" \
    "$ENGINE_CODE/game/bg_lib.c" \
    "$ENGINE_CODE/qcommon/q_shared.c" \
    "$ENGINE_CODE/qcommon/q_math.c"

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
