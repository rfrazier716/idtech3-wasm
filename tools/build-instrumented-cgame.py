#!/usr/bin/env python3
"""Build the cbot-instrumented cgame QVM without the engine build.

The cbot correction leg (harness/checks/cbot-match --correction)
injects a vendored cgame carrying the CBOT_CORRECTION print
(engine/code/cgame/cg_predict.c, compiled only under IDT3_CBOT).
That guest used to fall out of the CMake harness build; with the
harness build retired, this builds it directly: host q3lcc/q3asm
from engine/cmake/tools, the basegame cgame source list from
engine/cmake/basegame.cmake, -DCGAME -DIDT3_CBOT.

Usage: build-instrumented-cgame.py --out PATH
The instrumented guest is a test instrument; it never enters dist/.
"""
import argparse
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CODE = ROOT / "engine" / "code"

# CGAME_SOURCES + GAME_MODULE_SHARED_SOURCES in
# engine/cmake/basegame.cmake, plus the QVM syscall asm.
SOURCES = [
    "cgame/cg_main.c", "game/bg_misc.c", "game/bg_pmove.c",
    "game/bg_slidemove.c", "game/bg_lib.c",
    "cgame/cg_consolecmds.c", "cgame/cg_draw.c",
    "cgame/cg_drawtools.c", "cgame/cg_effects.c", "cgame/cg_ents.c",
    "cgame/cg_event.c", "cgame/cg_info.c", "cgame/cg_localents.c",
    "cgame/cg_marks.c", "cgame/cg_particles.c", "cgame/cg_players.c",
    "cgame/cg_playerstate.c", "cgame/cg_predict.c",
    "cgame/cg_scoreboard.c", "cgame/cg_servercmds.c",
    "cgame/cg_snapshot.c", "cgame/cg_view.c", "cgame/cg_weapons.c",
    "qcommon/q_math.c", "qcommon/q_shared.c",
]
ASM = "cgame/cg_syscalls.asm"


def run(cmd, **kw):
    print("$", " ".join(map(str, cmd)), flush=True)
    subprocess.run(cmd, check=True, **kw)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--work", type=Path,
                    default=ROOT / "harness/out/instrumented-cgame")
    args = ap.parse_args()
    work = args.work
    tools = work / "tools"
    if not (tools / "q3lcc").exists():
        run(["cmake", "-S", str(ROOT / "engine/cmake/tools"),
             "-B", str(tools), f"-DSOURCE_DIR={CODE}",
             f"-DCMAKE_MODULE_PATH={ROOT / 'engine/cmake'}",
             "-DCMAKE_BUILD_TYPE=Release",
             "-DCMAKE_MINIMUM_REQUIRED_VERSION=3.25"])
        run(["cmake", "--build", str(tools), "-j"])
    q3lcc = next(tools.rglob("q3lcc"))
    q3asm = next(tools.rglob("q3asm"))
    asm_dir = work / "asm"
    asm_dir.mkdir(parents=True, exist_ok=True)
    asm_files = []
    for rel in SOURCES:
        out = asm_dir / (Path(rel).stem + ".asm")
        run([str(q3lcc), "-DCGAME", "-DIDT3_CBOT",
             "-o", str(out), str(CODE / rel)])
        asm_files.append(out)
    asm_files.append(CODE / ASM)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    run([str(q3asm), "-o", str(args.out), *map(str, asm_files)])
    if b"CBOT_CORRECTION" not in args.out.read_bytes():
        print(f"{args.out} lacks the CBOT_CORRECTION print",
              file=sys.stderr)
        return 1
    print(f"instrumented cgame -> {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
