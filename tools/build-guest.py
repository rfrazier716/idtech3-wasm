#!/usr/bin/env python3
"""One-command Rust guest build and pk3 packaging.

Builds one or more guest modules (Rust crates through
tools/wasm2qvm/build_guest.py with the generated syscall tables, or
prebuilt .qvm files) and packages them, plus any extra files, into a
pk3 overlay:

  python3 tools/build-guest.py --kind game --crate guest/template \
      --out build/mygame/pak0.pk3

  python3 tools/build-guest.py \
      --module game=guest/pushcube-game \
      --module cgame=guest/pushcube-cgame \
      --include examples/push-cube/build-rust/modules/maps/pushcube.bsp=maps/pushcube.bsp \
      --out build/pushcube/pak0.pk3

Module kinds map to pk3 paths the way the engine looks for them:
game -> vm/qagame.qvm, cgame -> vm/cgame.qvm, ui -> vm/ui.qvm.
--module-qvm kind=path packages an already-built module (the C
baseline halves of the push-cube variants). --manifest path
validates an entity manifest (tools/entity_manifest.py) and
packages it at entities.json so map editors can find the declared
classnames next to the module that implements them. --module-out
dir also copies each built .qvm to dir/<kind>.qvm for inspection.

The single-module form (--kind with --crate or --qvm) is the common
case for a new game author; examples/push-cube/build-rust.py is a
caller that builds its four variants through this tool.
"""
import argparse
import pathlib
import subprocess
import sys
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))

KIND_PATHS = {
    "game": "vm/qagame.qvm",
    "cgame": "vm/cgame.qvm",
    "ui": "vm/ui.qvm",
}
GENERATED = ROOT / "harness/checks/qvm-traps/generated"


def run(cmd):
    print("+", " ".join(str(c) for c in cmd))
    subprocess.run([str(c) for c in cmd], cwd=ROOT, check=True)


def build_rust_module(kind, crate, work):
    """Build one Rust guest crate; returns the .qvm path."""
    out_qvm = work / f"{kind}.qvm"
    run([sys.executable, ROOT / "tools/wasm2qvm/build_guest.py",
         crate, "--out", out_qvm,
         "--syscalls", GENERATED / f"{kind}_syscalls.asm",
         "--keep-wasm", work / f"{kind}.wasm",
         "--keep-asm", work / f"{kind}.asm"])
    return out_qvm


def parse_kind_value(text, what):
    kind, sep, value = text.partition("=")
    if not sep or kind not in KIND_PATHS or not value:
        raise argparse.ArgumentTypeError(
            f"{what} must be kind=value with kind in {sorted(KIND_PATHS)}: "
            f"{text!r}")
    return kind, value


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--kind", choices=sorted(KIND_PATHS),
                    help="single-module form: module kind")
    ap.add_argument("--crate", type=pathlib.Path,
                    help="single-module form: Rust guest crate directory")
    ap.add_argument("--qvm", type=pathlib.Path,
                    help="single-module form: prebuilt .qvm")
    ap.add_argument("--module", action="append", default=[],
                    metavar="KIND=CRATE",
                    help="Rust guest crate for a module kind (repeatable)")
    ap.add_argument("--module-qvm", action="append", default=[],
                    metavar="KIND=PATH",
                    help="prebuilt .qvm for a module kind (repeatable)")
    ap.add_argument("--include", action="append", default=[],
                    metavar="SRC=ARCNAME",
                    help="extra file to package (repeatable)")
    ap.add_argument("--manifest", type=pathlib.Path,
                    help="entity manifest to validate and package "
                         "at entities.json")
    ap.add_argument("--module-out", type=pathlib.Path,
                    help="also copy built modules to DIR/<kind>.qvm")
    ap.add_argument("--out", type=pathlib.Path, required=True,
                    help="output pk3 path")
    args = ap.parse_args()

    modules = {}  # kind -> ("crate", Path) or ("qvm", Path)
    if args.kind:
        if bool(args.crate) == bool(args.qvm):
            ap.error("--kind needs exactly one of --crate or --qvm")
        modules[args.kind] = ("crate", args.crate) if args.crate \
            else ("qvm", args.qvm)
    elif args.crate or args.qvm:
        ap.error("--crate/--qvm need --kind")
    for text in args.module:
        kind, crate = parse_kind_value(text, "--module")
        if kind in modules:
            ap.error(f"duplicate module kind: {kind}")
        modules[kind] = ("crate", pathlib.Path(crate))
    for text in args.module_qvm:
        kind, qvm = parse_kind_value(text, "--module-qvm")
        if kind in modules:
            ap.error(f"duplicate module kind: {kind}")
        modules[kind] = ("qvm", pathlib.Path(qvm))
    if not modules:
        ap.error("no modules: pass --kind/--crate or --module")

    includes = []
    for text in args.include:
        src, sep, arcname = text.partition("=")
        if not sep or not src or not arcname:
            ap.error(f"--include must be SRC=ARCNAME: {text!r}")
        includes.append((pathlib.Path(src), arcname))

    if args.manifest:
        from entity_manifest import ManifestError, load_manifest
        try:
            manifest = load_manifest(args.manifest)
        except ManifestError as error:
            ap.error(f"entity manifest invalid: {error}")
        names = ", ".join(e["classname"] for e in manifest["entities"])
        print(f"entity manifest ok: {names}")

    out = args.out.resolve()
    work = out.parent / (out.stem + "-modules")
    work.mkdir(parents=True, exist_ok=True)

    entries = []  # (source path, arcname)
    for kind in sorted(modules):
        form, source = modules[kind]
        source = source if source.is_absolute() else ROOT / source
        if form == "crate":
            print(f"== Rust {kind} module: {source} -> {KIND_PATHS[kind]}")
            qvm = build_rust_module(kind, source, work)
        else:
            print(f"== prebuilt {kind} module: {source} -> {KIND_PATHS[kind]}")
            qvm = source
            if not qvm.is_file():
                ap.error(f"prebuilt module not found: {qvm}")
        entries.append((qvm, KIND_PATHS[kind]))
        if args.module_out:
            args.module_out.mkdir(parents=True, exist_ok=True)
            dest = args.module_out / f"{kind}.qvm"
            dest.write_bytes(qvm.read_bytes())
            print(f"   module copy: {dest} ({dest.stat().st_size} bytes)")
    for src, arcname in includes:
        src = src if src.is_absolute() else ROOT / src
        if not src.is_file():
            ap.error(f"include not found: {src}")
        entries.append((src, arcname))
    if args.manifest:
        manifest_path = args.manifest if args.manifest.is_absolute() \
            else ROOT / args.manifest
        entries.append((manifest_path, "entities.json"))

    out.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for src, arcname in entries:
            z.write(src, arcname)
            print(f"   {arcname} ({src.stat().st_size} bytes)")
    print(f"wrote {out}: {out.stat().st_size} bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main())
