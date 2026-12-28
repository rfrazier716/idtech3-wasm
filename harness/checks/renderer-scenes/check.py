#!/usr/bin/env python3
"""Fixed-camera scenes, drawn by the product's renderer. See README.md.

  check.py                      draw all scenes twice, compare the two runs and
                                compare with golden.json
  check.py --negative-test      also: a run with a fault in many scenes; each
                                must be noticed, and nothing else
  check.py --write-golden       accept the current pictures as golden.json
  check.py --baseline-dist DIR  also draw with another build and compare the
                                pictures in full size
"""
import argparse
import hashlib
import base64
import io
import json
import os
import shutil
import socket
import subprocess
import sys
import time
import zipfile
import zlib
from pathlib import Path
from types import SimpleNamespace

from PIL import Image, ImageChops, ImageStat

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
sys.path.insert(0, str(ROOT / "harness"))

import genmap  # noqa: E402
import scenes  # noqa: E402
import smoke  # noqa: E402

GOLDEN = HERE / "golden.json"
SMALL = (64, 48)            # golden.json holds each picture in this size
# A picture passes if both hold. Colors are 0 to 255, worst channel of each pixel.
FULL = {"mean": 1.0, "off_by": 16, "share": 0.005}      # two pictures of 640x480
REDUCED = {"mean": 1.0, "off_by": 8, "share": 0.005}    # two of 64x48: 15 cells
BLANK = 2.0                 # standard deviation of a picture that shows nothing

# Read at startup. The engine takes 32 commands there.
STARTUP = {
    "r_mode": -1, "r_customwidth": scenes.SIZE[0], "r_customheight": scenes.SIZE[1],
    "r_postProcess": 0, "r_hdr": 0, "r_normalMapping": 0, "r_specularMapping": 0,
    "r_deluxeMapping": 0, "r_shadows": 0, "r_picmip": 0, "fixedtime": 50,
    "in_mouse": 0, "in_joystick": 0, "sv_pure": 0, "bot_enable": 0,
    "harness_seed": 1337, "cl_noprint": 1,
}


def write_pack(path: Path, pack, corpus, fault: bool):
    """The generated map, its materials and the scene files. With `fault`,
    every fault of genmap.py at once: each is in a room of its own."""
    faults = frozenset(scenes.PACK_FAULTS) if fault else frozenset()
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("maps/scenes.bsp", genmap.bsp(faults))
        z.writestr("scripts/scenes.shader", genmap.materials(faults))
        used = {name.lower() for s in corpus for op, name in s.names if op == scenes.SHADER}
        models = {name for s in corpus for op, name in s.names
                  if op == scenes.MODEL and name in pack.namelist()}
        for name in scenes.VIEWS:
            used |= genmap.materials_of(pack.read(f"maps/{name}.bsp"))
        for name, data in {**genmap.pictures(), **genmap.skins(),
                           **genmap.substitutes(pack, used, models)}.items():
            z.writestr(name, data)
        for s in corpus:
            z.writestr(f"scenes/{s.name}.bin", s.file())


def script(corpus) -> str:
    """The engine runs commands twice a frame, so `wait 2` is one frame."""
    lines, here, cvars = [], "", {}
    for s in corpus:
        if s.map != here:
            here = s.map
            # the old scene must not be drawn while the next map is loaded
            lines += ['set harness_scene ""', f"map {here}", "wait 60"]
        for k in {**cvars, **s.cvars}:
            lines.append(f"set {k} {s.cvars.get(k, 0)}")
        cvars = s.cvars
        lines += [f"set harness_scene scenes/{s.name}.bin", f"wait {2 * s.frames}",
                  f"screenshotJPEG {s.name}", "wait 2"]
    return "\n".join(lines + ["wait 4", "echo HARNESS_SCENES_DONE"]) + "\n"


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def pack_identity(path: Path) -> str:
    """File count and sha256 of the harness pack, so a stale
    pack names itself in the log instead of failing as seven
    texture scenes (M4.1: pre-expansion pack, 1148 files,
    against the current 1478)."""
    with zipfile.ZipFile(path) as pack:
        count = len(pack.namelist())
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    return f"{count} files, sha256 {digest}"


def image_warnings(console) -> int:
    """R_FindImageFile warnings: a pack missing cgame-named
    textures warns once per missing image (101 in M4.1)."""
    return sum("R_FindImageFile" in line for line in console)


def draw(run: str, dist: Path, out: Path, args, fault=False, startup=None) -> dict:
    """{scene: (picture, number of mark pieces)}"""
    started = time.time()
    folder = out / run
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    identity = pack_identity(dist / "baseoa/harness.pk3")
    print(f"{run}: harness pack {identity}", flush=True)
    with zipfile.ZipFile(dist / "baseoa/harness.pk3") as pack:
        corpus = scenes.corpus(pack, fault)
        if args.only:
            corpus = [s for s in corpus if any(x in s.name for x in args.only)]
        write_pack(folder / "scenes.pk3", pack, corpus, fault)
    (folder / "scenes.cfg").write_text(script(corpus))
    cmds = [f"+set {k} {v}" for k, v in {**STARTUP, **(startup or {})}.items()] + ["+exec scenes.cfg"]
    smoke.PORT = free_port()
    console, shots = smoke.run_engine(
        SimpleNamespace(browser="firefox", full=False, timeout=args.timeout), cmds, dist,
        extra_files=[(f, "/baseoa", str(folder / f)) for f in ("scenes.pk3", "scenes.cfg")],
        stop_when=lambda con, _: any("HARNESS_SCENES_DONE" in x for x in con[-5:]))
    (folder / "console.log").write_text("\n".join(console))
    warnings = image_warnings(console)
    print(f"{run}: {warnings} R_FindImageFile warnings", flush=True)
    if warnings and not fault:
        raise SystemExit(
            f"{run}: {warnings} R_FindImageFile warnings; the harness "
            f"pack ({identity}) is missing textures the scenes name, "
            f"see {folder}/console.log")
    marks = {}
    for line in console:
        if "HARNESS_SCENE scenes/" in line:
            name, count = line.split("scenes/")[1].split(".bin marks=")
            marks[name] = int(count)
    result = {}
    for s in corpus:
        data = shots.get(f"{s.name}.jpg")
        if data is None or s.name not in marks:
            raise SystemExit(f"{run}: no picture of {s.name}, see {folder}/console.log:\n"
                             + "\n".join(console[-10:]))
        (folder / f"{s.name}.jpg").write_bytes(data)
        result[s.name] = (Image.open(io.BytesIO(data)).convert("RGB"), marks[s.name])
    print(f"{run}: {len(result)} scenes, {time.time() - started:.0f}s", flush=True)
    return result


def reduced(picture):
    return picture.resize(SMALL, Image.Resampling.BOX)


def difference(a, b, limits) -> tuple[bool, str]:
    """(too different, numbers)"""
    if a.size != b.size:
        return True, f"size {a.size} and {b.size}"
    delta = ImageChops.difference(a, b)
    mean = max(ImageStat.Stat(delta).mean)
    r, g, b = delta.split()
    worst = ImageChops.lighter(ImageChops.lighter(r, g), b).histogram()
    share = sum(worst[limits["off_by"] + 1:]) / sum(worst)
    return (mean > limits["mean"] or share > limits["share"],
            f"mean {mean:.2f}, {share:.2%} off by more than {limits['off_by']}")


def compare(a: dict, b: dict, limits, shrink=False) -> dict[str, str]:
    """{scene: numbers} of those that differ."""
    out = {}
    for name in a:
        x, y = a[name][0], b[name][0]
        bad, text = difference(*((reduced(x), reduced(y)) if shrink else (x, y)), limits)
        if a[name][1] != b[name][1]:
            bad, text = True, f"{text}; mark pieces {a[name][1]} and {b[name][1]}"
        if bad:
            out[name] = text
    return out


def load_golden() -> dict:
    stored = json.loads(GOLDEN.read_text())["scenes"]
    return {name: (Image.frombytes("RGB", SMALL, zlib.decompress(base64.b85decode(s["picture"]))),
                   s["marks"]) for name, s in stored.items()}


def write_golden(result: dict):
    rows = ",\n".join(f"{json.dumps(name)}: " + json.dumps({
        "marks": marks, "picture": base64.b85encode(
            zlib.compress(reduced(picture).tobytes(), 9)).decode()})
        for name, (picture, marks) in result.items())
    GOLDEN.write_text(f'{{"size": {json.dumps(SMALL)}, "scenes": {{\n{rows}\n}}}}\n')


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--dist", default=str(ROOT / "dist-debug"))
    ap.add_argument("--baseline-dist")
    ap.add_argument("--out", default=str(ROOT / "harness/out/renderer-scenes"))
    ap.add_argument("--timeout", type=int, default=240)
    ap.add_argument("--only", action="append", help="scenes with this in their name")
    ap.add_argument("--once", action="store_true", help="draw once and stop (to look at)")
    ap.add_argument("--single-run", action="store_true",
                    help="per-attempt gate mode: skip the determinism re-run (the sweep runs it)")
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--noprint-negative", action="store_true",
                    help="also draw with cl_noprint 0: notify text must show, "
                         "so most scenes must differ from golden (the normal "
                         "cl_noprint 1 run must match)")
    ap.add_argument("--write-golden", action="store_true")
    ap.add_argument("--golden-dir", type=Path, default=HERE,
                    help="directory holding the golden file(s) "
                         "(default: this check's own directory; the "
                         "corpus passes its t0 golden dir)")
    args = ap.parse_args()
    if (not os.environ.get("DISPLAY") and not os.environ.get("HARNESS_XVFB")
            and shutil.which("xvfb-run")):
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24", sys.executable,
             str(Path(__file__).resolve()), *sys.argv[1:]],
            env={**os.environ, "HARNESS_XVFB": "1"})
    dist, out = Path(args.dist).resolve(), Path(args.out).resolve()
    global GOLDEN
    GOLDEN = args.golden_dir.resolve() / "golden.json"
    if args.write_golden:
        GOLDEN.parent.mkdir(parents=True, exist_ok=True)
    errors = []

    first = draw("run1", dist, out, args)
    if args.once:
        return 0
    blank = [n for n, (p, _) in first.items() if max(ImageStat.Stat(p).stddev) < BLANK]
    errors += [f"{n}: the picture shows nothing" for n in blank]
    if not args.single_run:
        second = draw("run2", dist, out, args)
        same = sum(first[n][0].tobytes() == second[n][0].tobytes() for n in first)
        print(f"drawn twice: {same} of {len(first)} identical to the bit")
        errors += [f"not deterministic, {n}: {t}"
                   for n, t in compare(first, second, FULL).items()]

    if args.write_golden:
        if errors:
            print("\n".join(errors), "\nnot writing golden.json")
            return 1
        write_golden(first)
        print(f"wrote {GOLDEN}, {GOLDEN.stat().st_size:,} bytes")
    golden = load_golden()
    if not args.only and set(golden) != set(first):
        errors.append(f"golden.json has other scenes: {sorted(set(golden) ^ set(first))}")
    golden = {n: golden[n] for n in first if n in golden}
    bad = compare(golden, first, REDUCED, shrink=True)
    print(f"golden pictures: {len(golden) - len(bad)} of {len(golden)} match")
    errors += [f"not the golden picture, {n}: {t}" for n, t in bad.items()]

    if args.baseline_dist:
        base = draw("baseline", Path(args.baseline_dist).resolve(), out, args)
        bad = compare(base, first, FULL)
        print(f"baseline build: {len(base) - len(bad)} of {len(base)} match")
        errors += [f"differs from the baseline build, {n}: {t}" for n, t in bad.items()]

    if args.negative_test:
        spoiled = draw("faults", dist, out, args, fault=True)
        # compared with golden.json, because that is what judges a new renderer
        noticed = compare(golden, spoiled, REDUCED, shrink=True)
        expected = [({n}, what) for n, what in scenes.FAULTS.items()]
        expected += scenes.PACK_FAULTS.values()
        for names, what in expected:
            names = names & set(first)
            hit = names & set(noticed)
            for n in sorted(hit):
                print(f"  noticed: {what} ({n}: {noticed[n]})")
            if names and not hit:
                n = min(names)
                text = difference(golden[n][0], reduced(spoiled[n][0]), REDUCED)[1]
                errors.append(f"negative test: not noticed: {what} ({n}: {text})")
        extra = set(noticed) - set().union(*(n for n, _ in expected))
        errors += [f"negative test: {n} has no fault but differs: {noticed[n]}"
                   for n in sorted(extra)]

    if args.noprint_negative:
        shown = draw("noprint-off", dist, out, args, startup={"cl_noprint": 0})
        differ = compare(golden, shown, REDUCED, shrink=True)
        print(f"cl_noprint 0 negative: {len(differ)} of {len(golden)} scenes "
              f"differ from golden (notify text shown)")
        if len(differ) < len(golden) // 2:
            errors.append("cl_noprint negative: notify text did not show "
                          "with cl_noprint 0")

    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print("RENDERER SCENES CHECK:", "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
