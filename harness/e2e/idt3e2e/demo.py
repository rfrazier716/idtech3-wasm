"""Demo file to Timeline, through the engine's own parser
(rust/host-native/src/bin/demo-dump.rs)."""

from __future__ import annotations

import json
import subprocess
from functools import lru_cache
from pathlib import Path

from .timeline import Snapshot, Timeline


@lru_cache(maxsize=None)
def build(engine: Path) -> Path:
    """The dumper of an engine checkout."""
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "-p", "idt3-host-native", "--bin", "demo-dump"],
                   cwd=engine / "rust", check=True)
    return engine / "rust" / "target" / "release" / "demo-dump"


def decode(path: Path, dumper: Path) -> Timeline:
    done = subprocess.run([dumper, path], capture_output=True, text=True)
    if done.returncode != 0:
        raise RuntimeError(f"demo-dump {path}: {done.stderr.strip()}")
    rows = [json.loads(line) for line in done.stdout.splitlines()]
    strings = next((r["cs"] for r in rows if "cs" in r), {})
    return Timeline([
        Snapshot(r["t"], r["num"], tuple(r["player"]),
                 tuple(tuple(e) for e in r["entities"]))
        for r in rows if "cs" not in r],
        {int(k): v for k, v in strings.items()})
