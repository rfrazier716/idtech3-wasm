#!/usr/bin/env python3
"""M2.2 scaffold: connectionless check, server::Lobby against the reference
arms of SV_ConnectionlessPacket and its handlers (sv_main.c, sv_client.c).

Both arms read the same generated datagram streams and print reply bytes,
console text with the developer flag, the act taken, seat/port fix-ups and
the draws per datagram; the lines have to be equal. --negative-test also
shows that a Lobby that does nothing is caught, and each fault in drive.rs
(and faults.c, if any).

Moves to harness/checks/connectionless/ in M2.2's [gate] commit, with
check.json (crates ["idt3-server"], expires 2027-01-22). Bodies are M2.2's.
"""
import argparse
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def generate_streams(out: Path, seed: int) -> list[Path]:
    """Every question, every address kind, flood bursts, the challenge
    lifecycle, browser replies, rcon good/bad/flooded, bans at connect, and
    the authorize path (com_standalone 0; resolver resolved/failed/timed out).
    """
    raise NotImplementedError("M2.2")


def build_c(out: Path, env) -> list:
    """driver.c over the IDT3_C_* reference arms, extracted by marker."""
    raise NotImplementedError("M2.2")


def build_stub(out: Path, env) -> list:
    """driver.c with a Lobby that does nothing (the negative test)."""
    raise NotImplementedError("M2.2")


def build_rust(out: Path, env) -> list:
    """A generated Cargo package over rust/server (material-parse pattern),
    never the binder."""
    raise NotImplementedError("M2.2")


def run(program: list, stream: Path, fault=0) -> list[str]:
    raise NotImplementedError("M2.2")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--negative-test", action="store_true")
    ap.parse_args()
    raise NotImplementedError("M2.2")


if __name__ == "__main__":
    sys.exit(main())
