#!/usr/bin/env python3
"""Ban list check: the operator's ban commands and what each one leaves in the list, which the Rust
arm answers from server::Lobby::bans (drive.rs, a generated Cargo package over rust/server, never the
binder), against the reference bodies kept under IDT3_C_BANS and IDT3_C_SEATS in sv_ccmds.c.

The C reference (driver.c) generates sessions of commands over four seats, runs them through the
reference arms (SV_AddBanToList, SV_DelBanFromList, SV_GetPlayerByNum, and NET_CompareBaseAdrMask
from net_ip.c), prints what each command prints and the list after it, and writes the stream the
Rust arm reads. Both arms then print the same text, byte for byte.

The connect check (SV_IsBanned) is not probed here: in M2.4a a connect still reads Facts::bans, not the
owned list, so the probe could not see this list. The connectionless check covers SV_IsBanned, and
M2.4b's connect_reads_the_owned_ban_list covers the owned list.

--negative-test also runs a lobby that does nothing and each fault (drive.rs) is caught.
"""
import argparse
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SERVER = ROOT / "engine" / "code" / "server"
STUB = 1000


def environment():
    """PATH with cargo; the gate does not source emsdk for checks."""
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def regions(out: Path) -> dict[str, Path]:
    """The C regions the driver includes, each in its own file."""
    ccmds = (SERVER / "sv_ccmds.c").read_text()
    # the reference arm of SV_GetPlayerByNum: the #else of its IDT3_C_SEATS guard
    seats_start = ccmds.index("static client_t *SV_GetPlayerByNum( void ) {")
    seats_end = ccmds.index("#endif", ccmds.index("\n#else\n", seats_start)) + len("#endif")
    start = ccmds.index("static qboolean SV_DelBanEntryFromList")
    end = ccmds.index("/*\n==================\nSV_ListBans_f")
    net = (ROOT / "engine" / "code" / "qcommon" / "net_ip.c").read_text()
    n_start = net.index("qboolean NET_CompareBaseAdrMask")
    n_end = net.index("\n}\n", n_start) + 3
    files = {
        "SEATS": ccmds[seats_start:seats_end] + "\n",
        "REGION": ccmds[start:end],
        "COMPARE": net[n_start:n_end],
    }
    paths = {}
    for key, text in files.items():
        paths[key] = out / f"{key.lower()}.c"
        paths[key].write_text(text)
    return paths


def build_c(out: Path, parts: dict[str, Path], env) -> list:
    binary = out / "c"
    defines = [f'-D{key}="{path}"' for key, path in parts.items()]
    subprocess.run(
        ["cc", "-O2", "-DNDEBUG", "-w", "-DIDT3_C_BANS", "-DIDT3_C_SEATS", *defines,
         str(HERE / "driver.c"), "-o", str(binary)],
        env=env, check=True)
    return [str(binary)]


def build_rust(out: Path, env) -> list:
    """A generated Cargo package over rust/server (material-parse pattern), never the binder."""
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
server = {{ package = "idt3-server", path = "{ROOT / 'rust' / 'server'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")], cwd=ROOT / "rust", env=env, check=True)
    return [str(package / "target" / "release" / "drive")]


def run(program: list, args: list[str]) -> list[str]:
    r = subprocess.run([*program, *args], capture_output=True)
    text = r.stdout.decode("latin-1")
    if r.returncode or not text.endswith("done\n"):
        raise SystemExit(f"{program[0]} {args} failed:\n{text[-800:]}{r.stderr.decode('latin-1')[-2000:]}")
    return text.splitlines()


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a[:120]}  !=  {b[:120]}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def outcomes(lines: list[str]) -> str:
    added = sum("Added " in line for line in lines)
    refused = sum("supersedes" in line for line in lines)
    deleted = sum("Deleting" in line for line in lines)
    listed = sum(line.startswith(("Ban #", "Except #")) for line in lines)
    return f"{added} added, {refused} refused, {deleted} deleted, {listed} list lines"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/ban-list")
    ap.add_argument("--sequences", type=int, default=100)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    stream = out / "ban-list.stream"

    parts = regions(out)
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build_c, out, parts, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

    expected = run(c, [str(stream), str(args.sequences)])
    got = run(rust, [str(stream)])
    found = differences(expected, got)
    print(f"{len(expected) - 1} lines ({outcomes(expected)}), {len(found)} differences")
    for line in found[:10]:
        print("  ", line)
    ok = not found

    if args.negative_test:
        faults = int(subprocess.run([*rust, "--faults"], capture_output=True, check=True).stdout)
        nothing = run(rust, [str(stream), str(STUB)])
        caught = bool(differences(expected, nothing))
        ok &= caught
        print("negative test, lobby that does nothing:", "caught" if caught else "MISSED")
        with ThreadPoolExecutor(4) as pool:
            spoiled = list(pool.map(lambda f: differences(expected, run(rust, [str(stream), str(f)])),
                                    range(1, faults + 1)))
        missed = [f for f, found in enumerate(spoiled, 1) if not found]
        print(f"negative test, faults: {faults - len(missed)} of {faults} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("BAN LIST CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
