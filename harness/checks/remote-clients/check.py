#!/usr/bin/env python3
"""Remote clients check (M5.3): dedicated-mode Rust server host with four
remote scripted protocol clients plus listen/local coverage, virtual clock,
seeded impairment, C-correct outcome legs, named known failures for the two
M6.1 punch items, and --negative-test faults plus a do-nothing stand-in.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent

REQUIRED_LEGS = [
    "dedicated-no-local",
    "listen-local",
    "connect",
    "gamestate",
    "snapshots",
    "usercmds",
    "rates",
    "packet-duplication",
    "fragments-impairment",
    "reliable-overflow",
    "timeout",
    "reconnect",
    "pure-refusal",
    "download-refusal",
    "rcon",
]

# C-correct legs the current product cannot pass until M6.1. The signature
# is exact: a different failure is a defect, and M6.1 must turn the leg
# green without changing this expectation.
KNOWN_FAILURES = {
    "client-redirect": "known-failure client-redirect output-to-console-not-seat",
    "packet-external-paks": "known-failure packet-external-paks counts-zero-null",
}

# Clean-run case-volume floors. Printed volume is not enforced volume:
# a future edit must not shrink the scenario family while keeping every
# leg green. Raising a floor is a tightening gate change; lowering one
# needs the same four-point record as any gate change.
VOLUME_FLOORS = {
    "clients": 10,
    "scenarios": 4,
    "datagrams": 474,
    "delivered": 474,
    "dropped": 1,
    "duplicated": 2,
    "reordered": 2,
    "delayed": 2,
    "frames": 73,
}

FAULTS = [
    "sequencing",
    "fragments",
    "reliable",
    "rate",
    "timeout",
    "reconnect",
    "pure",
    "download",
    "rcon",
    "client-redirect-signature",
    "packet-external-paks-signature",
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
runtime = {{ package = "idt3-runtime", path = "{ROOT / 'rust' / 'runtime'}" }}
server = {{ package = "idt3-server", path = "{ROOT / 'rust' / 'server'}" }}
netcode = {{ package = "idt3-netcode", path = "{ROOT / 'rust' / 'netcode'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(
        ["cargo", "build", "--release", "--quiet", "--manifest-path", str(package / "Cargo.toml"),
         "--target-dir", str(package / "target")],
        cwd=ROOT / "rust", env=env, check=True)
    return [str(package / "target" / "release" / "drive")]


def run_drive(program: list[str], *args: str) -> list[str]:
    result = subprocess.run([*program, *args], capture_output=True)
    text = result.stdout.decode("latin-1")
    if result.returncode or not text.endswith("done\n"):
        raise SystemExit(
            f"drive {' '.join(args)} failed:\n{text[-2000:]}\n"
            f"{result.stderr.decode('latin-1')[-2000:]}")
    return text.splitlines()


def verdict(lines: list[str]) -> tuple[set[str], dict[str, str], list[str]]:
    passed, known, failures = set(), {}, []
    for line in lines:
        if line.startswith("leg-pass "):
            passed.add(line.removeprefix("leg-pass "))
        elif line.startswith("known-failure "):
            name = line.split()[1]
            known[name] = line
        elif line.startswith("leg-fail "):
            failures.append(line)
    return passed, known, failures


def check_clean(lines: list[str], enforce_volume: bool = False) -> list[str]:
    passed, known, failures = verdict(lines)
    problems = []
    for leg in REQUIRED_LEGS:
        if leg not in passed:
            problems.append(f"required leg did not pass: {leg}")
    for name, signature in KNOWN_FAILURES.items():
        if known.get(name) != signature:
            problems.append(
                f"known failure {name} signature mismatch: {known.get(name)!r} != {signature!r}")
    for name in known:
        if name not in KNOWN_FAILURES:
            problems.append(f"unexpected known failure: {name}")
    problems.extend(failures)
    if enforce_volume:
        ledger = next((line for line in lines if line.startswith("ledger case-volume ")), None)
        if ledger is None:
            problems.append("case-volume ledger missing")
        else:
            values = {key: int(value) for key, value in re.findall(r"(\w+)=(\d+)", ledger)}
            for key, floor in VOLUME_FLOORS.items():
                if values.get(key, 0) < floor:
                    problems.append(
                        f"case volume {key}={values.get(key, 0)} below floor {floor}")
    return problems


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default=str(ROOT / "harness/out/remote-clients"))
    parser.add_argument("--negative-test", action="store_true")
    args = parser.parse_args()

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    program = build_drive(out, environment())

    clean = run_drive(program, "run")
    problems = check_clean(clean, enforce_volume=True)
    if problems:
        print("remote-clients: FAIL")
        for problem in problems:
            print(f"  {problem}")
        return 1
    print(
        f"remote-clients: {len(REQUIRED_LEGS)} legs pass, "
        f"{len(KNOWN_FAILURES)} known failures named")

    if args.negative_test:
        stub = run_drive(program, "stub")
        if not check_clean(stub):
            print("remote-clients negative test: do-nothing stand-in was not caught")
            return 1
        print("  stub: caught")
        for fault in FAULTS:
            lines = run_drive(program, "run", "--fault", fault)
            if not check_clean(lines):
                print(f"remote-clients negative test: fault {fault} was not caught")
                return 1
            print(f"  {fault}: caught")
    return 0


if __name__ == "__main__":
    sys.exit(main())
