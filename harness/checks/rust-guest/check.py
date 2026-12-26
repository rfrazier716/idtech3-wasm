#!/usr/bin/env python3
"""Harness delegate for the Rust guest check.

The real driver is guest/check/check.py: the guest tree lives outside
the engine Cargo workspace (different target, unsafe statics the engine
crates forbid), so the check lives with the code it checks and this
entry only forwards arguments, including --negative-test, which the
driver implements by corrupting one expected value and passing only
if the assertion machinery catches it.
"""
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[3]

if __name__ == "__main__":
    result = subprocess.run(
        [sys.executable, str(ROOT / "guest/check/check.py"), *sys.argv[1:]],
        cwd=ROOT,
    )
    sys.exit(result.returncode)
