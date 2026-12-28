#!/usr/bin/env python3
"""JPEG check: rust/formats (formats::image::jpeg, driven natively
through drive.rs, never the binder; E5 re-root) against R_LoadJPG in
tr_image_jpg.c with libjpeg 9f.

Builds the C arm with emcc as before; the Rust arm is a native binary
over the same corpus list, mirroring driver.c lines and the reporting
of tr_image_rust.c. Loads the pack's JPEG files and files that
libjpeg's own encoder writes in every coding it has (gen.c), each also
damaged, and compares messages, sizes and pixels line by line.
--negative-test also shows that a library that does nothing (fault 11,
stub.c semantics) is caught, and each fault 1-10 (faults.c semantics
in drive.rs). No case or fault removed.
"""
import argparse
import os
import random
import re
import shutil
import subprocess
import sys
import zipfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
COMMON = CODE / "renderercommon"
JPEG = CODE / "thirdparty" / "jpeg-9f"
FAULTS = range(1, 11)
# Rust refuses jpeg-9's block sizes other than 8 ("SmartScale"), which C
# decodes; libjpeg itself writes such files only when asked. A damaged scan
# header can ask for it too, and such lines are counted, not compared.
SMART_SCALE = re.compile(r"Error: Unsupported JPEG block size \d+x\d+")
SIDES = (1, 2, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 100, 127)
SAMPLING = (11, 21, 12, 22, 41, 14, 42, 24, 44, 31, 13, 33, 32, 23)


def spec(r, name):
    """A line for gen.c."""
    space = r.choices(range(7), (4, 20, 6, 3, 3, 1, 1))[0]
    sampling = [r.choice(SAMPLING) if r.randrange(3) else 11] + [
        11 if r.randrange(4) else r.choice(SAMPLING) for _ in range(3)]
    if r.randrange(3) == 0:
        sampling[0] = 11
    scans = r.choices((0, 1, 2), (5, 4, 2))[0]
    restart = 0 if r.randrange(3) else r.randrange(1, 6)
    fields = [
        name,
        r.choice(SIDES) if r.randrange(2) else r.randrange(1, 300),
        r.choice(SIDES) if r.randrange(2) else r.randrange(1, 300),
        r.randrange(5), r.randrange(1 << 30),
        r.choice((5, 25, 50, 75, 90, 100, r.randrange(1, 101))), r.randrange(2),
        space, *sampling, scans, int(r.randrange(4) == 0), restart, r.randrange(2),
        r.randrange(2), int(space in (2, 4) and r.randrange(2) == 0),
        r.randrange(2), r.randrange(2), 0 if r.randrange(4) else 50,
    ]
    return " ".join(map(str, fields))


def segments(data):
    """(marker, start, end) of each marker segment before the first scan's
    data, and where entropy-coded data starts."""
    found, at = [], 2
    while at + 4 <= len(data) and data[at] == 0xFF:
        marker = data[at + 1]
        length = data[at + 2] << 8 | data[at + 3]
        found.append((marker, at, at + 2 + length))
        at += 2 + length
        if marker == 0xDA:
            break
    return found, at


def oversized(data):
    """A valid header claiming 30000x30000: both decoders start, then the
    wrapper refuses the pixel count (the "too large" outcome)."""
    data = bytearray(data)
    for marker, start, end in segments(data)[0]:
        if marker in (0xC0, 0xC1, 0xC2):
            data[start + 5:start + 9] = (30000).to_bytes(2, "big") * 2
            return bytes(data)
    raise AssertionError("no SOF segment to patch")


def damaged(r, data):
    data = bytearray(data)
    headers, scan = segments(data)
    kind = r.randrange(12)
    if kind == 0 or len(data) < 8:
        del data[r.randrange(2, max(3, len(data))):]
    elif kind == 1:
        # Cut inside the entropy-coded data, where progressive files smooth.
        del data[r.randrange(min(scan, len(data) - 1), len(data)):]
    elif kind == 2:
        at = r.randrange(min(scan, len(data) - 1), len(data))
        data[at] ^= 1 << r.randrange(8)
    elif kind == 3:
        data[r.randrange(len(data))] = r.randrange(256)
    elif kind == 4 and headers:
        _, start, end = r.choice(headers)
        at = r.randrange(start + 2, max(start + 3, min(end, len(data))))
        data[min(at, len(data) - 1)] = r.choice((0, 1, 0xFF, r.randrange(256)))
    elif kind == 5:
        # A marker or stray bytes in the middle of the data.
        at = r.randrange(min(scan, len(data) - 1), len(data))
        data[at:at] = r.choice((bytes([0xFF, r.randrange(0xD0, 0xD8)]), bytes([0xFF, r.randrange(256)]),
                                r.randbytes(r.randrange(1, 9))))
    elif kind == 6:
        del data[-2:]
    elif kind == 7:
        data += r.randbytes(r.randrange(1, 64)) + bytes((0xFF, 0xD9))
    elif kind == 8 and headers:
        # A segment dropped or repeated.
        _, start, end = r.choice(headers)
        part = bytes(data[start:end])
        data[start:end] = part * r.randrange(3)
    elif kind == 9 and headers:
        sof = [h for h in headers if 0xC0 <= h[0] <= 0xCF and h[0] not in (0xC4, 0xC8, 0xCC)]
        if sof:
            # Height or width 0, or large on one side only.
            at = sof[0][1] + 5 + 2 * r.randrange(2)
            data[at:at + 2] = r.choice((0, 1, 4000, 65500, 65535, r.randrange(65536))).to_bytes(2, "big")
    elif kind == 10:
        # Several restart markers removed or swapped.
        spots = [i for i in range(scan, len(data) - 1) if data[i] == 0xFF and 0xD0 <= data[i + 1] <= 0xD7]
        if spots:
            at = r.choice(spots)
            data[at + 1] = 0xD0 + (data[at + 1] + r.randrange(1, 8)) % 8 if r.randrange(2) else 0
    else:
        data = data[:r.randrange(1, 40)]
    return bytes(data)


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten",
             Path.home() / ".emsdk", Path.home() / ".emsdk" / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def emcc(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-I", str(JPEG), "-sUSE_SDL=2",
         *map(str, sources), *flags, "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def build(out, name, sources, env, flags=()):
    common = [HERE / "driver.c", CODE / "qcommon" / "q_shared.c", CODE / "qcommon" / "q_math.c"]
    return emcc(out, name, [*common, *sources], env, flags)


def build_rust(out: Path, env) -> Path:
    package = out / "drive"
    package.mkdir(exist_ok=True)
    (package / "Cargo.toml").write_text(f"""
[package]
name = "drive"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "drive"
path = "{HERE / 'drive.rs'}"
[dependencies]
formats = {{ package = "idt3-formats", path = "{ROOT / 'rust' / 'formats'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, files: Path, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(files)],
                       capture_output=True, text=True, errors="replace")
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def extract(dist: Path, out: Path, everything: bool) -> list[tuple[str, bytes]]:
    """JPEG files of the harness pack, or of all packs."""
    packs = sorted((dist / "baseoa").glob("*.pk3"))
    if not everything:
        packs = [p for p in packs if p.name == "harness.pk3"] or packs
    files = []
    for pack in packs:
        with zipfile.ZipFile(pack) as archive:
            for entry in archive.infolist():
                if entry.filename.lower().endswith((".jpg", ".jpeg")):
                    files.append((f"pack/{len(files)}.jpg", archive.read(entry)))
    return files


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/image-jpeg")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--count", type=int, default=1500, help="generated files, each also damaged")
    ap.add_argument("--full", action="store_true", help="all packs, not only the harness pack")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    files = out / "files"
    shutil.rmtree(files, ignore_errors=True)
    for part in ("pack", "made", "damaged"):
        (files / part).mkdir(parents=True)
    r = random.Random(args.seed)

    jpeg_sources = sorted(JPEG.glob("j*.c"))
    with ThreadPoolExecutor(3) as pool:
        gen = pool.submit(emcc, out, "gen", [HERE / "gen.c", *jpeg_sources], env)
        c = pool.submit(build, out, "c", [COMMON / "tr_image_jpg.c", *jpeg_sources], env,
                        ["-DUSE_INTERNAL_JPEG", "-DIDT3_C_JPEG_DECODER"])
        rust = pool.submit(build_rust, out, env)
        gen, c, rust = gen.result(), c.result(), rust.result()
        stub = rust  # fault 11: does-nothing library

        specs = files / "specs.txt"
        specs.write_text("".join(spec(r, f"{i}.jpg") + "\n" for i in range(args.count)))
        made = subprocess.run(["node", str(gen), str(specs), str(files / "made")],
                              capture_output=True, text=True, check=True).stdout.splitlines()
        assert made[-1] == "done", made[-5:]
        skipped = len(made) - 1
        whole = extract(args.dist, files, args.full)
        whole += [(f"made/{p.name}", p.read_bytes())
                  for p in sorted((files / "made").iterdir(), key=lambda p: int(p.stem))]
        whole.append(("oversized.jpg", oversized(whole[-1][1])))
        names = []
        for i, (name, data) in enumerate(whole):
            (files / name).write_bytes(data)
            (files / "damaged" / f"{i}.jpg").write_bytes(damaged(r, data))
            names += [name, f"damaged/{i}.jpg"]
        names.append("missing.jpg")
        listing = files / "all.txt"
        listing.write_text("".join(f"{name}\n" for name in names))

        expected, got = pool.map(lambda module: run(module, listing), (c, rust))
        (out / "expected.txt").write_text("\n".join(expected))
        (out / "got.txt").write_text("\n".join(got))
        found, smart = [], 0
        for a, b in zip(expected, got):
            if SMART_SCALE.search(b) and not SMART_SCALE.search(a):
                smart += 1
            elif a != b:
                found.append(f"{a}\n    {b}")
        if len(expected) != len(got):
            found.append(f"{len(expected)} lines\n    {len(got)} lines")
        pack = sum(name.startswith("pack/") for name in names)
        print(f"{len(names)} JPEG files ({pack} from the packs, {len(whole) - pack} made, "
              f"{skipped} settings the encoder refused), {len(found)} differences, "
              f"{smart} block sizes Rust refuses")
        print("".join(f"  {line}\n" for line in found[:10]), end="")

        def outcome(line):
            line = line.partition(": ")[2]
            picture = re.search(r"\d+x\d+ [0-9a-f]{16}$", line)
            if "error 1 LoadJPG" in line:
                return "too large"
            if "Error: " in line:
                return "error, picture" if picture else "error"
            if line.startswith("["):
                return "warning, picture" if picture else "?"
            return "picture" if picture else "no picture"
        outcomes = Counter(map(outcome, expected[:-1]))
        messages = Counter(re.sub(r"\d+", "N", m) for line in expected for m in re.findall(r"\[0 (?:Error: )?([^\]]*)", line)
                           if not m.startswith(", loading"))
        print("outcomes:", dict(outcomes))
        print(f"{len(messages)} different messages:", ", ".join(f"{m} ({n})" for m, n in messages.most_common()))
        ok = not found
        wanted = ("picture", "no picture", "error", "error, picture", "warning, picture", "too large")
        if not all(outcomes[kind] for kind in wanted) or len(messages) < 20:
            print("not enough was tested")
            ok = False

        if args.negative_test:
            nothing = run(stub, listing, 11)
            ok &= nothing != expected
            print("negative test, library that does nothing:", "caught" if nothing != expected else "MISSED")
            results = pool.map(lambda fault: run(rust, listing, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == got]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("JPEG CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
