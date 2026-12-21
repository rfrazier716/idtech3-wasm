#!/usr/bin/env python3
"""Sight oracle: Sight in rust/render against R_inPVS in tr_world.c.

The C side is R_PointInLeaf and R_inPVS cut out of the unchanged tr_world.c
and compiled natively with driver.c. The Rust side is probe.rs, built in a
copy of the workspace. Both get the same pairs of points on every map of the
pack: random ones in and around the world, points exactly on the planes of
the tree, points outside, and not-a-number. Clusters of both points and the
answer must be equal.

--negative-test also builds a do-nothing Sight and faults (mutations of
sight.rs, one at a time) and shows that each is caught.
"""
import argparse
import math
import os
import random
import re
import shutil
import struct
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SIGHT = Path("render") / "src" / "sight.rs"

# (name, text in sight.rs, replacement)
FAULTS = [
    ("does nothing", "pub fn cluster(&self, point: Vec3) -> i32 {",
     "pub fn cluster(&self, point: Vec3) -> i32 { #[allow(unreachable_code)] return { let _ = point; 0 };"),
    ("on a plane counts as in front", "split.dist > 0.0", "split.dist >= 0.0"),
    ("sides swapped", "usize::from(!in_front)", "usize::from(in_front)"),
    ("plane distance added", "dot(point, split.normal) - split.dist", "dot(point, split.normal) + split.dist"),
    ("bits in the wrong order", "1 << (cluster % 8)", "0x80 >> (cluster % 8)"),
    ("wrong byte of the row", "seen.get(cluster / 8)", "seen.get(cluster / 8 + 1)"),
    ("sees everything", "seen.get(cluster / 8).is_some_and(", "Some(&0xFFu8).is_some_and("),
    ("first leaf as root", "(false, _) => Step::Split(0),", "(false, _) => Step::Leaf(leaves.get(0).map_or(0, |l| l.cluster)),"),
]


def environment():
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def extract_maps(dist: Path, out: Path, everything: bool) -> list[Path]:
    packs = sorted((dist / "baseoa").glob("*.pk3"))
    if not everything:
        packs = [p for p in packs if p.name == "harness.pk3"] or packs
    maps = []
    for pack in packs:
        with zipfile.ZipFile(pack) as archive:
            for name in sorted(archive.namelist()):
                if name.lower().endswith(".bsp"):
                    maps.append(out / f"{pack.stem}-{Path(name).name}")
                    maps[-1].write_bytes(archive.read(name))
    return maps


def extract_c(out: Path) -> None:
    """R_PointInLeaf and R_inPVS, as written in tr_world.c."""
    text = (ROOT / "engine" / "code" / "renderergl2" / "tr_world.c").read_text()
    parts = []
    for head in (r"static mnode_t \*R_PointInLeaf\(", r"qboolean R_inPVS\("):
        match = re.search(head + r".*?\n}\n", text, re.S)
        if not match:
            sys.exit(f"sight: {head} not found in tr_world.c")
        parts.append(match.group(0))
    (out / "extracted.c").write_text("\n".join(parts))


def build_c(out: Path) -> Path:
    extract_c(out)
    exe = out / "driver"
    subprocess.run(["cc", "-O2", "-ffp-contract=off", "-w", "-I", str(out), str(HERE / "driver.c"),
                    "-o", str(exe)], check=True)
    return exe


def build_rust(out: Path, name: str, fault=None) -> Path:
    """probe.rs in a copy of rust/, optionally with one fault in sight.rs."""
    copy = out / f"rust-{name}"
    if copy.exists():
        shutil.rmtree(copy)
    shutil.copytree(ROOT / "rust", copy, symlinks=False, ignore=shutil.ignore_patterns("target"))
    (copy / "render" / "examples").mkdir(exist_ok=True)
    shutil.copy(HERE / "probe.rs", copy / "render" / "examples" / "sight_probe.rs")
    if fault:
        source = (copy / SIGHT).read_text()
        if fault[1] not in source:
            sys.exit(f"sight: fault '{fault[0]}' does not apply to sight.rs any more")
        (copy / SIGHT).write_text(source.replace(fault[1], fault[2], 1))
    # The copies share a target directory and cargo goes by modification
    # time, so each copy has to look newer than the last build.
    os.utime(copy / SIGHT)
    env = environment()
    env["CARGO_TARGET_DIR"] = str(out / "target")
    built = subprocess.run(["cargo", "build", "-q", "--release", "-p", "idt3-render", "--example", "sight_probe"],
                           cwd=copy, env=env, capture_output=True, text=True)
    if built.returncode:
        sys.exit(f"sight: building {name} failed:\n{built.stderr}")
    exe = out / f"probe-{name}"
    shutil.copy(out / "target" / "release" / "examples" / "sight_probe", exe)
    return exe


def generate(bsp: bytes, count: int, seed: int) -> bytes:
    """Pairs of points: random, on planes of the tree, outside, odd numbers."""
    rng = random.Random(seed)
    lump = lambda n: struct.unpack_from("<ii", bsp, 8 + n * 8)
    po, pl = lump(2)
    no, nl = lump(3)
    mo, _ = lump(7)
    mins = struct.unpack_from("<3f", bsp, mo)
    maxs = struct.unpack_from("<3f", bsp, mo + 12)
    planes = [struct.unpack_from("<4f", bsp, po + i * 16) for i in range(pl // 16)]
    lo, ll = lump(4)
    boxes = [struct.unpack_from("<ii6i", bsp, lo + i * 48) for i in range(ll // 48)]
    boxes = [b[2:] for b in boxes if b[0] >= 0] or [(*map(int, mins), *map(int, maxs))]
    used = [struct.unpack_from("<i", bsp, no + i * 36)[0] for i in range(nl // 36)] or [0]
    f32 = lambda x: struct.unpack("<f", struct.pack("<f", x))[0]

    def inside(margin=64.0):
        return [f32(rng.uniform(mins[i] - margin, maxs[i] + margin)) for i in range(3)]

    def in_cluster():
        box = rng.choice(boxes)
        return [f32(rng.uniform(box[i], box[i + 3])) for i in range(3)]

    def on_plane():
        p = inside()
        nx, ny, nz, d = planes[rng.choice(used)]
        n = (nx, ny, nz)
        axis = next((i for i in range(3) if n[i] in (1.0, -1.0)), None)
        if axis is not None:
            p[axis] = f32(d * n[axis])  # exactly on it
        else:
            h = sum(p[i] * n[i] for i in range(3)) - d
            p = [f32(p[i] - h * n[i]) for i in range(3)]
        return p

    def odd():
        return rng.choice([
            [math.nan, 0.0, 0.0], [0.0, math.inf, 0.0], [-math.inf] * 3,
            [f32(maxs[0] + 100000), 0.0, 0.0], [0.0, 0.0, 0.0], [-0.0, -0.0, -0.0],
        ])

    kinds = [in_cluster, in_cluster, in_cluster, inside, on_plane, odd]
    data = bytearray()
    for _ in range(count):
        a, b = rng.choice(kinds)(), rng.choice(kinds)()
        data += struct.pack("<6f", *a, *b)
    return bytes(data)


def answers(exe: Path, bsp: Path, points: Path) -> list[str]:
    run = subprocess.run([str(exe), str(bsp), str(points)], capture_output=True, text=True)
    if run.returncode:
        return [f"exit {run.returncode}: {run.stderr.strip()[:200]}"]
    return run.stdout.splitlines()


def compare(c: list[str], rust: list[str]) -> tuple[int, str]:
    """Differences, ignoring the answer where C reads outside the row."""
    if len(c) != len(rust):
        return max(len(c), len(rust)), f"{len(c)} lines from C, {len(rust)} from Rust"
    bad, first = 0, ""
    for i, (a, b) in enumerate(zip(c, rust)):
        ca, cb = a.split(), b.split()
        same = ca[:2] == cb[:2] and (ca[2] == "-" or ca[2] == cb[2]) if len(ca) == 3 == len(cb) else a == b
        if not same:
            bad += 1
            first = first or f"pair {i}: C '{a}', Rust '{b}'"
    return bad, first


def run(maps, cases, c_exe, rust_exe, out: Path, quiet=False):
    total = bad = 0
    first = ""
    for n, bsp in enumerate(maps):
        points = out / f"{bsp.stem}.points"
        points.write_bytes(generate(bsp.read_bytes(), cases, 1000 + n))
        c = answers(c_exe, bsp, points)
        r = answers(rust_exe, bsp, points)
        diff, where = compare(c, r)
        total += len(c)
        bad += diff
        if diff and not first:
            first = f"{bsp.name} {where}"
        if not quiet:
            plane = sum(1 for line in c if line.endswith("-"))
            print(f"  {bsp.name}: {len(c)} pairs, {diff} differences ({plane} with C reading outside the row)")
    return total, bad, first


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dist", type=Path, default=ROOT / "dist")
    parser.add_argument("--out", type=Path, default=ROOT / "harness" / "out" / "sight")
    parser.add_argument("--cases", type=int, default=20000)
    parser.add_argument("--all-packs", action="store_true")
    parser.add_argument("--negative-test", action="store_true")
    args = parser.parse_args()

    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    maps = extract_maps(args.dist.resolve(), out, args.all_packs)
    if not maps:
        print("sight: no maps found; fetch assets and build the pack first")
        return 1
    c_exe = build_c(out)
    rust_exe = build_rust(out, "real")
    print(f"sight: {len(maps)} maps, {args.cases} pairs each")
    total, bad, first = run(maps, args.cases, c_exe, rust_exe, out)
    if bad:
        print(f"FAIL: {bad} of {total} pairs differ; first: {first}")
        return 1
    print(f"PASS: {total} pairs, 0 differences")

    if args.negative_test:
        missed = []
        for i, fault in enumerate(FAULTS):
            exe = build_rust(out, f"fault{i}", fault)
            _, fbad, ffirst = run(maps, 2000, c_exe, exe, out, quiet=True)
            print(f"  fault '{fault[0]}': {'caught, ' + ffirst if fbad else 'MISSED'}")
            if not fbad:
                missed.append(fault[0])
            shutil.rmtree(out / f"rust-fault{i}", ignore_errors=True)
        if missed:
            print(f"FAIL: faults not caught: {', '.join(missed)}")
            return 1
        print(f"PASS: all {len(FAULTS)} faults caught")
    return 0


if __name__ == "__main__":
    sys.exit(main())
