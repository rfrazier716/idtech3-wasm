#!/usr/bin/env python3
"""Assembled client check (M6.6): full Rust client hosts (one local,
four remote) plus bots against the Rust server host, over in-memory
and UDP transports, virtual clock, impairment, reconnect, pure and
packet-external refusal, demo record/playback, faults and stub.
Optional --assets DIR adds real QVM/demo evidence from pack pk3s.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent

REQUIRED_LEGS = [
    "local-four-remote",
    "bots",
    "impairment",
    "reconnect",
    "pure-refusal",
    "packet-external-paks",
    "demo-playback",
    "in-memory-transport",
    "udp-transport",
    "qvm-guests",
    "sequencing",
]

# Clean-run case-volume floors, set from the first clean run and only
# ever raised. Printed volume is not enforced volume.
VOLUME_FLOORS = {
    "clients": 10,
    "scenarios": 2,
    "datagrams": 1200,
    "delivered": 1200,
    "dropped": 2,
    "duplicated": 4,
    "reordered": 6,
    "delayed": 6,
    "frames": 150,
    "snapshots": 600,
    "usercmds": 500,
}

FAULTS = [
    "local",
    "sequencing",
    "impairment",
    "bots",
    "reconnect",
    "pure",
    "packet-external-paks",
    "demo",
    "udp",
    "qvm",
]


def environment():
    extra = [Path.home() / ".cargo" / "bin"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def build_drive(out: Path, env) -> list[str]:
    package = out / "drive"
    package.mkdir(parents=True, exist_ok=True)
    (package / "Cargo.toml").write_text(f"""
[package]
name = "drive"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "drive"
path = "{HERE / 'drive.rs'}"
[dependencies]
contracts = {{ package = "idt3-contracts", path = "{ROOT / 'rust' / 'contracts'}" }}
runtime = {{ package = "idt3-runtime", path = "{ROOT / 'rust' / 'runtime'}", features = ["harness"] }}
client = {{ package = "idt3-client", path = "{ROOT / 'rust' / 'client'}" }}
server = {{ package = "idt3-server", path = "{ROOT / 'rust' / 'server'}" }}
netcode = {{ package = "idt3-netcode", path = "{ROOT / 'rust' / 'netcode'}" }}
host-native = {{ package = "idt3-host-native", path = "{ROOT / 'rust' / 'host-native'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(
        ["cargo", "build", "--release", "--quiet", "--manifest-path",
         str(package / "Cargo.toml"), "--target-dir", str(package / "target")],
        cwd=ROOT / "rust", env=env, check=True)
    return [str(package / "target" / "release" / "drive")]


def extract_assets(assets: Path, out: Path) -> list[str]:
    """Pull QVMs, the aggressor BSP, and demos out of pack pk3s."""
    wanted = {
        "vm/qagame.qvm": "qagame.qvm",
        "vm/cgame.qvm": "cgame.qvm",
        "maps/aggressor.bsp": "aggressor.bsp",
    }
    found = {}
    demos = []
    dest = out / "assets"
    dest.mkdir(parents=True, exist_ok=True)
    for pk3 in sorted(assets.glob("*.pk3")):
        try:
            archive = zipfile.ZipFile(pk3)
        except zipfile.BadZipFile:
            continue
        for name in archive.namelist():
            if name in wanted and name not in found:
                path = dest / wanted[name]
                path.write_bytes(archive.read(name))
                found[name] = path
            elif name.startswith("demos/") and ".dm_" in name:
                path = dest / Path(name).name
                if path not in demos:
                    if not path.exists():
                        path.write_bytes(archive.read(name))
                    demos.append(path)
    args = []
    if "vm/qagame.qvm" in found:
        args += ["--qagame", str(found["vm/qagame.qvm"])]
    if "vm/cgame.qvm" in found:
        args += ["--cgame", str(found["vm/cgame.qvm"])]
    if "maps/aggressor.bsp" in found:
        args += ["--bsp", str(found["maps/aggressor.bsp"])]
    for demo in sorted(demos):
        args += ["--demo", str(demo)]
    return args


def run_drive(program: list[str], *args: str) -> list[str]:
    result = subprocess.run([*program, *args], capture_output=True)
    text = result.stdout.decode("latin-1")
    if result.returncode or not text.endswith("done\n"):
        raise SystemExit(
            f"drive {' '.join(args)} failed:\n{text[-3000:]}\n"
            f"{result.stderr.decode('latin-1')[-3000:]}")
    return text.splitlines()


def verdict(lines: list[str]) -> tuple[set[str], list[str]]:
    passed, failures = set(), []
    for line in lines:
        if line.startswith("leg-pass "):
            passed.add(line.removeprefix("leg-pass ").split()[0])
        elif line.startswith("leg-fail "):
            failures.append(line)
    return passed, failures


def check_clean(lines: list[str], enforce_volume: bool = False) -> list[str]:
    passed, failures = verdict(lines)
    problems = []
    for leg in REQUIRED_LEGS:
        if leg not in passed:
            problems.append(f"required leg did not pass: {leg}")
    problems.extend(failures)
    if enforce_volume:
        ledger = next(
            (line for line in lines if line.startswith("ledger clients=")),
            None)
        if ledger is None:
            problems.append("case-volume ledger missing")
        else:
            values = {key: int(value)
                      for key, value in re.findall(r"(\w+)=(\d+)", ledger)}
            for key, floor in VOLUME_FLOORS.items():
                if values.get(key, 0) < floor:
                    problems.append(
                        f"case volume {key}={values.get(key, 0)} below floor {floor}")
    return problems


def ledger_lines(lines: list[str]) -> list[str]:
    return [line for line in lines if line.startswith("ledger ")]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default=str(ROOT / "harness/out/assembled-client"))
    parser.add_argument("--negative-test", action="store_true")
    parser.add_argument("--assets", default=None,
                        help="dist/baseoa directory with pack pk3s")
    args = parser.parse_args()

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    program = build_drive(out, environment())
    asset_args = extract_assets(Path(args.assets), out) if args.assets else []

    clean = run_drive(program, "run", *asset_args)
    problems = check_clean(clean, enforce_volume=True)
    # Deterministic rerun: same ledger, byte for byte.
    rerun = run_drive(program, "run", *asset_args)
    if ledger_lines(clean) != ledger_lines(rerun):
        problems.append("deterministic rerun ledger differs")
    if problems:
        print("assembled-client: FAIL")
        for problem in problems:
            print(f"  {problem}")
        for line in ledger_lines(clean):
            print(f"  {line}")
        return 1
    for line in ledger_lines(clean):
        print(line)
    print(f"assembled-client: {len(REQUIRED_LEGS)} legs pass, "
          "deterministic rerun identical")

    if args.negative_test:
        stub = run_drive(program, "stub")
        if not check_clean(stub):
            print("assembled-client negative test: do-nothing stand-in was not caught")
            return 1
        print("  stub: caught")
        for fault in FAULTS:
            lines = run_drive(program, "run", "--fault", fault, *asset_args)
            if not check_clean(lines):
                print(f"assembled-client negative test: fault {fault} was not caught")
                return 1
            print(f"  {fault}: caught")
    return 0


if __name__ == "__main__":
    sys.exit(main())
