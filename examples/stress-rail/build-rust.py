#!/usr/bin/env python3
"""Build all four stress-rail variant pk3s.

Variants are <game>-<cgame> over the same map and spec:
c-c, c-rust, rust-c, rust-rust. C modules build once through
code/build-qvms.sh, Rust modules once through tools/build-guest.py;
each variant pk3 is then assembled from prebuilt QVMs so the four
packages differ only in module provenance.

Outputs under examples/stress-rail/build-rust/:
  modules/{game,cgame}.qvm          Rust modules
  modules/c/{qagame,cgame}.qvm      C modules (vm/ layout)
  modules/stressrail.bsp
  <variant>/pak0.pk3

With --stage-dist, the rust-rust pk3 is copied into dist/stressrail/
and registered in dist/ioquake3-config.json (when dist/baseoa
exists), mirroring push-cube's build-rust.py.
"""
import argparse
import json
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent

VARIANTS = {
    "rust-rust": ("rust", "rust"),
    "c-rust": ("c", "rust"),
    "rust-c": ("rust", "c"),
    "c-c": ("c", "c"),
}


def run(cmd):
    print("+", " ".join(str(c) for c in cmd), flush=True)
    subprocess.run([str(c) for c in cmd], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=HERE / "build-rust")
    parser.add_argument(
        "--variants", default=",".join(VARIANTS),
        help="comma-separated subset of " + ",".join(VARIANTS))
    parser.add_argument("--stage-dist", action="store_true",
                        help="stage rust-rust into dist/stressrail/")
    args = parser.parse_args()
    variants = [v.strip() for v in args.variants.split(",") if v.strip()]
    for variant in variants:
        if variant not in VARIANTS:
            parser.error(f"unknown variant {variant!r}")
    out = args.out if args.out.is_absolute() else (Path.cwd() / args.out)
    modules = out / "modules"
    modules.mkdir(parents=True, exist_ok=True)

    run([sys.executable, HERE / "tools/gen_spec.py", "--check"])

    bsp = modules / "stressrail.bsp"
    run([sys.executable,
         REPO / "examples/push-cube/tools/map2bsp.py",
         HERE / "map/stressrail.map", bsp])

    c_dir = modules / "c"
    run([HERE / "code/build-qvms.sh", c_dir])
    c_qvms = {
        "game": c_dir / "vm/qagame.qvm",
        "cgame": c_dir / "vm/cgame.qvm",
    }

    run([sys.executable, REPO / "tools/build-guest.py",
         "--module", f"game={REPO / 'guest/stress-game'}",
         "--module", f"cgame={REPO / 'guest/stress-cgame'}",
         "--module-out", modules,
         "--out", modules / "rust-modules.pk3"])
    rust_qvms = {"game": modules / "game.qvm",
                 "cgame": modules / "cgame.qvm"}

    for kind in ("game", "cgame"):
        print(f"module sizes: c {kind} {c_qvms[kind].stat().st_size} bytes, "
              f"rust {kind} {rust_qvms[kind].stat().st_size} bytes")

    for variant in variants:
        game_src, cgame_src = VARIANTS[variant]
        game_qvm = c_qvms["game"] if game_src == "c" else rust_qvms["game"]
        cgame_qvm = (c_qvms["cgame"] if cgame_src == "c"
                     else rust_qvms["cgame"])
        pak = out / variant / "pak0.pk3"
        pak.parent.mkdir(parents=True, exist_ok=True)
        run([sys.executable, REPO / "tools/build-guest.py",
             "--module-qvm", f"game={game_qvm}",
             "--module-qvm", f"cgame={cgame_qvm}",
             "--include", f"{bsp}=maps/stressrail.bsp",
             "--include", f"{HERE / 'stress-verify.cfg'}="
                          "stress-verify.cfg",
             "--include", f"{HERE / 'scripts/stressrail.shader'}="
                          "scripts/stressrail.shader",
             "--manifest", HERE / "entities.json",
             "--out", pak])

    if args.stage_dist:
        dist = REPO / "dist"
        if not (dist / "baseoa").is_dir():
            print("no dist/baseoa; nothing staged")
            return 0
        dest = dist / "stressrail"
        dest.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(out / "rust-rust/pak0.pk3", dest / "pak0.pk3")
        print(f"staged {dest / 'pak0.pk3'}")
        config_path = dist / "ioquake3-config.json"
        config = (json.loads(config_path.read_text())
                  if config_path.exists() else {})
        games = config.setdefault("games", [])
        if "stressrail" not in games:
            games.append("stressrail")
        config_path.write_text(json.dumps(config, indent=2) + "\n")
        print("serve dist/ and open:")
        print("  http://localhost:8000/ioquake3.html?fs_game=stressrail"
              "&arg=+set&arg=sv_maxclients&arg=1&arg=+set&arg=sv_fps"
              "&arg=20&arg=+map&arg=stressrail")
    return 0


if __name__ == "__main__":
    sys.exit(main())
