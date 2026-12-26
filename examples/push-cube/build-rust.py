#!/usr/bin/env python3
"""Build the push-cube pk3 with the Rust game module (M3 proof).

One command: Rust guest (guest/pushcube-game) -> wasm intermediate ->
tools/wasm2qvm translation -> q3asm with the generated game syscall
table -> vm/qagame.qvm, packaged with the C cgame (code/build-qvms.sh)
and the map BSP in the same overlay layout build.sh produces.

Usage:
  python3 examples/push-cube/build-rust.py [--out DIR] [--stage-dist]

--out defaults to examples/push-cube/build-rust/. The C qagame built
alongside (for baseline comparison) lands in <out>/c-baseline/vm/.
--stage-dist also copies the pk3 into dist/pushcube/ and registers
the game directory in dist/ioquake3-config.json, like build.sh.
"""
import argparse
import json
import pathlib
import subprocess
import sys
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent


def run(cmd, cwd=ROOT):
    print("+", " ".join(str(c) for c in cmd))
    subprocess.run([str(c) for c in cmd], cwd=cwd, check=True)


def package(game_dir: pathlib.Path, pk3: pathlib.Path):
    with zipfile.ZipFile(pk3, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(game_dir / "maps/pushcube.bsp", "maps/pushcube.bsp")
        z.write(game_dir / "vm/qagame.qvm", "vm/qagame.qvm")
        z.write(game_dir / "vm/cgame.qvm", "vm/cgame.qvm")
    print(f"   {pk3} ({pk3.stat().st_size} bytes)")


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=pathlib.Path, default=HERE / "build-rust")
    ap.add_argument("--stage-dist", action="store_true")
    args = ap.parse_args()
    out = args.out.resolve()
    game = out / "pushcube"
    (game / "maps").mkdir(parents=True, exist_ok=True)
    (game / "vm").mkdir(parents=True, exist_ok=True)

    print("== map: map/pushcube.map -> maps/pushcube.bsp")
    run([sys.executable, HERE / "tools/map2bsp.py",
         HERE / "map/pushcube.map", game / "maps/pushcube.bsp"])

    print("== C modules (cgame for the pk3, qagame as baseline)")
    c_dir = out / "c-baseline"
    run([HERE / "code/build-qvms.sh", c_dir])
    (game / "vm/cgame.qvm").write_bytes(
        (c_dir / "vm/cgame.qvm").read_bytes())

    print("== Rust game module: guest/pushcube-game -> vm/qagame.qvm")
    run([sys.executable, ROOT / "tools/wasm2qvm/build_guest.py",
         ROOT / "guest/pushcube-game",
         "--out", game / "vm/qagame.qvm",
         "--syscalls",
         ROOT / "harness/checks/qvm-traps/generated/game_syscalls.asm",
         "--keep-wasm", out / "qagame.wasm",
         "--keep-asm", out / "qagame.asm"])

    print("== package pk3 (Rust qagame + C cgame)")
    package(game, game / "pak0.pk3")
    print("== package pk3 (C baseline)")
    c_game = out / "pushcube-c"
    (c_game / "maps").mkdir(parents=True, exist_ok=True)
    (c_game / "vm").mkdir(parents=True, exist_ok=True)
    (c_game / "maps/pushcube.bsp").write_bytes(
        (game / "maps/pushcube.bsp").read_bytes())
    (c_game / "vm/qagame.qvm").write_bytes(
        (c_dir / "vm/qagame.qvm").read_bytes())
    (c_game / "vm/cgame.qvm").write_bytes(
        (c_dir / "vm/cgame.qvm").read_bytes())
    package(c_game, c_game / "pak0.pk3")

    if args.stage_dist:
        dist = ROOT / "dist"
        if (dist / "baseoa").is_dir():
            (dist / "pushcube").mkdir(exist_ok=True)
            (dist / "pushcube/pak0.pk3").write_bytes(
                (game / "pak0.pk3").read_bytes())
            cfg_path = dist / "ioquake3-config.json"
            cfg = json.loads(cfg_path.read_text()) if cfg_path.exists() else {}
            cfg["pushcube"] = {"files": [
                {"src": "pushcube/pak0.pk3", "dst": "/pushcube"}]}
            cfg_path.write_text(json.dumps(cfg))
            print("== staged: dist/pushcube/pak0.pk3 (+ config entry)")
        else:
            print("no dist/baseoa; skipping stage (build engine first)")

    print("run: python3 -m http.server -d dist 8000, then open "
          "http://localhost:8000/ioquake3.html?com_basegame=baseoa"
          "&fs_game=pushcube&args=%2bmap%20pushcube")
    return 0


if __name__ == "__main__":
    sys.exit(main())
