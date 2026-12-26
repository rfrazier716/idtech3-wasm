#!/usr/bin/env python3
"""Build push-cube pk3s with the Rust game and cgame modules.

One command builds each module once (Rust guests through
tools/wasm2qvm with the generated syscall tables, C modules through
code/build-qvms.sh) and packages the four combinations as pk3
overlays in the layout build.sh produces:

  <out>/rust-rust/pak0.pk3   Rust qagame + Rust cgame
  <out>/c-rust/pak0.pk3      C qagame + Rust cgame (cross-check)
  <out>/rust-c/pak0.pk3      Rust qagame + C cgame (M3 shape)
  <out>/c-c/pak0.pk3         C baseline

The Rust UI scaffold guest is also built to <out>/ui.qvm as a
bindings compile proof. It is deliberately not packaged into any
pk3: it would replace the engine's menu UI with a blank screen.

Usage:
  python3 examples/push-cube/build-rust.py [--out DIR] [--stage-dist]
      [--variants rust-rust,c-rust,rust-c,c-c] [--skip-ui]

--out defaults to examples/push-cube/build-rust/. --stage-dist also
copies the rust-rust pk3 into dist/pushcube/ and registers the game
directory in dist/ioquake3-config.json, like build.sh.
verify-rust.py runs the variants in-engine.
"""
import argparse
import json
import pathlib
import subprocess
import sys
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent

VARIANTS = {
    "rust-rust": ("rust", "rust"),
    "c-rust": ("c", "rust"),
    "rust-c": ("rust", "c"),
    "c-c": ("c", "c"),
}


def run(cmd, cwd=ROOT):
    print("+", " ".join(str(c) for c in cmd))
    subprocess.run([str(c) for c in cmd], cwd=cwd, check=True)


def package(game_dir: pathlib.Path, pk3: pathlib.Path):
    with zipfile.ZipFile(pk3, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(game_dir / "maps/pushcube.bsp", "maps/pushcube.bsp")
        z.write(game_dir / "vm/qagame.qvm", "vm/qagame.qvm")
        z.write(game_dir / "vm/cgame.qvm", "vm/cgame.qvm")
    print(f"   {pk3} ({pk3.stat().st_size} bytes)")


def build_rust_guest(crate: str, family: str, out_qvm: pathlib.Path,
                     keep_dir: pathlib.Path, stem: str):
    run([sys.executable, ROOT / "tools/wasm2qvm/build_guest.py",
         ROOT / crate,
         "--out", out_qvm,
         "--syscalls",
         ROOT / f"harness/checks/qvm-traps/generated/{family}_syscalls.asm",
         "--keep-wasm", keep_dir / f"{stem}.wasm",
         "--keep-asm", keep_dir / f"{stem}.asm"])


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=pathlib.Path, default=HERE / "build-rust")
    ap.add_argument("--stage-dist", action="store_true")
    ap.add_argument("--variants", default=",".join(VARIANTS),
                    help="comma-separated subset of " + ",".join(VARIANTS))
    ap.add_argument("--skip-ui", action="store_true",
                    help="do not build the UI scaffold guest")
    args = ap.parse_args()
    variants = [v.strip() for v in args.variants.split(",") if v.strip()]
    unknown = [v for v in variants if v not in VARIANTS]
    if unknown:
        ap.error(f"unknown variants: {unknown}")
    out = args.out.resolve()
    modules = out / "modules"
    (modules / "maps").mkdir(parents=True, exist_ok=True)
    (modules / "vm").mkdir(parents=True, exist_ok=True)

    print("== map: map/pushcube.map -> maps/pushcube.bsp")
    run([sys.executable, HERE / "tools/map2bsp.py",
         HERE / "map/pushcube.map", modules / "maps/pushcube.bsp"])

    print("== C modules (baseline and cross-check halves)")
    c_dir = out / "c-baseline"
    run([HERE / "code/build-qvms.sh", c_dir])

    print("== Rust game module: guest/pushcube-game -> vm/qagame.qvm")
    build_rust_guest("guest/pushcube-game", "game",
                     modules / "vm/qagame-rust.qvm", out, "qagame")
    print("== Rust cgame module: guest/pushcube-cgame -> vm/cgame.qvm")
    build_rust_guest("guest/pushcube-cgame", "cgame",
                     modules / "vm/cgame-rust.qvm", out, "cgame")
    if not args.skip_ui:
        print("== Rust UI scaffold: guest/pushcube-ui -> ui.qvm "
              "(not packaged)")
        build_rust_guest("guest/pushcube-ui", "ui",
                         out / "ui.qvm", out, "ui")

    qagame = {"rust": modules / "vm/qagame-rust.qvm",
              "c": c_dir / "vm/qagame.qvm"}
    cgame = {"rust": modules / "vm/cgame-rust.qvm",
             "c": c_dir / "vm/cgame.qvm"}
    for variant in variants:
        game_kind, cgame_kind = VARIANTS[variant]
        print(f"== package pk3 ({variant}: {game_kind} qagame + "
              f"{cgame_kind} cgame)")
        game = out / variant
        (game / "maps").mkdir(parents=True, exist_ok=True)
        (game / "vm").mkdir(parents=True, exist_ok=True)
        (game / "maps/pushcube.bsp").write_bytes(
            (modules / "maps/pushcube.bsp").read_bytes())
        (game / "vm/qagame.qvm").write_bytes(
            qagame[game_kind].read_bytes())
        (game / "vm/cgame.qvm").write_bytes(
            cgame[cgame_kind].read_bytes())
        package(game, game / "pak0.pk3")

    if args.stage_dist:
        dist = ROOT / "dist"
        if (dist / "baseoa").is_dir() and "rust-rust" in variants:
            (dist / "pushcube").mkdir(exist_ok=True)
            (dist / "pushcube/pak0.pk3").write_bytes(
                (out / "rust-rust/pak0.pk3").read_bytes())
            cfg_path = dist / "ioquake3-config.json"
            cfg = json.loads(cfg_path.read_text()) if cfg_path.exists() else {}
            cfg["pushcube"] = {"files": [
                {"src": "pushcube/pak0.pk3", "dst": "/pushcube"}]}
            cfg_path.write_text(json.dumps(cfg))
            print("== staged: dist/pushcube/pak0.pk3 (+ config entry)")
        else:
            print("no dist/baseoa or no rust-rust variant; "
                  "skipping stage (build engine first)")

    print("run: python3 -m http.server -d dist 8000, then open "
          "http://localhost:8000/ioquake3.html?com_basegame=baseoa"
          "&fs_game=pushcube&args=%2bmap%20pushcube")
    return 0


if __name__ == "__main__":
    sys.exit(main())
