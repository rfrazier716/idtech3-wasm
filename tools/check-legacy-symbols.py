#!/usr/bin/env python3
"""Legacy QVM code is absent from a legacy-off link (deletability leg b).

`cargo tree` proves the qvm crate left the graph; this proves the
legacy capability set left the linked module. It reads the linker map
tools/build.sh keeps beside each build (`build/host_web-<variant>.map`,
every linked function's mangled name) and the module bytes (data
strings), and looks for the client legacy set's trap bodies and
hooks, the adapter and interpreter modules, and strings only that
code carries.

  python3 tools/check-legacy-symbols.py --map build/host_web-pushcube.map \\
      --wasm dist-pushcube/host_web.wasm
  python3 tools/check-legacy-symbols.py --map build/host_web.map \\
      --wasm dist/host_web.wasm --expect present   # positive control

`--expect absent` (default): exit 1 if any legacy marker is linked.
`--expect present`: exit 1 unless every marker is linked, the control
that the scan can see them at all (the OpenArena product links them
all). Seeded-fault tests: tools/tests/test_legacy_symbols.py.

Recorded server-side residue (not markers here): the botlib raw
trap dispatch behind `Engine::bot_trap`, linked through the `Engine`
vtable while the engine server's bot methods are ungated, and the
`vm/cgame.qvm` / `vm/ui.qvm` names the sv_pure protocol checksums
(rust/README.md, Deletability leg (b)).
"""
import argparse
import re
import sys
from pathlib import Path

# Function identifiers of the client legacy set (trap-shaped service
# bodies and guest hooks). Matched as Rust v0 mangled identifiers,
# `<len><ident>` with no digit before it, so `send_client_gamestate`
# or `classify_ui_trap` cannot match `ui_trap`.
FUNCTIONS = (
    "cgame_trap", "ui_trap", "collision_trap", "pc_trap", "cin_trap",
    "fs_trap", "math_trap",
    "guest_call_hook", "guest_trap_hook", "guest_load_hook",
    "guest_free_hook",
)

# Functions the release build may inline into a caller, so the
# positive control cannot require their symbol. Each has a string
# witness below (`collision_trap`: 'CM_InlineModel: bad index').
INLINABLE = {"collision_trap"}

# Module paths of the adapters and the interpreter: (label, regex).
# (engine::client::legacy holds only types: no code to link.)
MODULES = (
    ("runtime::client_game", r"7runtime11client_game"),
    ("runtime::qagame", r"7runtime6qagame"),
    ("runtime::vm_lifecycle", r"7runtime12vm_lifecycle"),
    ("qvm crate", r"Cs[0-9A-Za-z]+_3qvm[0-9]"),
)

# Data strings only the legacy set carries.
STRINGS = (
    b"Bad cgame system trap",
    b"Bad UI system trap",
    b"VM_Create on UI failed",
    b"VM_Create on cgame failed",
    b"CM_InlineModel: bad index",
    b"FS_FileForHandle: out of range",
    b"Bad game system trap",
)


def markers():
    """-> [(label, regex, required by the positive control)]."""
    out = [(f"fn {name}", re.compile(rf"(?<![0-9]){len(name)}{name}"),
            name not in INLINABLE) for name in FUNCTIONS]
    out += [(f"module {label}", re.compile(rx), True)
            for label, rx in MODULES]
    return out


def scan(map_text, wasm_bytes):
    """-> [(marker, found, control)] for every marker."""
    rows = [(label, bool(rx.search(map_text)), control)
            for label, rx, control in markers()]
    rows += [(f"string {s.decode()!r}", s in wasm_bytes, True)
             for s in STRINGS]
    return rows


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--map", type=Path, required=True,
                    help="linker map tools/build.sh kept for the build")
    ap.add_argument("--wasm", type=Path, required=True,
                    help="the linked module")
    ap.add_argument("--expect", choices=("absent", "present"),
                    default="absent")
    args = ap.parse_args(argv)
    for path in (args.map, args.wasm):
        if not path.is_file():
            print(f"legacy-symbols: {path} missing (build it first)")
            return 1
    map_text = args.map.read_text(errors="replace")
    if "Symbol" not in map_text.splitlines()[0]:
        print(f"legacy-symbols: {args.map} is not a linker map")
        return 1
    rows = scan(map_text, args.wasm.read_bytes())
    if args.expect == "absent":
        bad = [label for label, found, _ in rows if found]
        verdict = "linked in a legacy-off build"
    else:
        bad = [label for label, found, control in rows
               if control and not found]
        verdict = "not found where the legacy set is linked"
    if bad:
        print(f"legacy-symbols: {len(bad)} marker(s) {verdict} "
              f"({args.map.name}, {args.wasm}):")
        for label in bad:
            print(f"  {label}")
        return 1
    print(f"legacy-symbols: all {len(rows)} markers {args.expect} "
          f"({args.map.name}, {args.wasm})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
