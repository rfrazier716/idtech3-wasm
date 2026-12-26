#!/usr/bin/env python3
"""In-engine proof for the Rust push-cube game module (M3).

Runs the engine headlessly (harness/smoke.py run_engine, Firefox/
llvmpipe) with a pushcube pk3 overlay, scripted +forward under
fixedtime, and reads the harness ledger: final player origin and
cube entity origin from the last state sample. Runs the C baseline
pk3 and the Rust pk3 under the identical script, then the Rust pk3
again for ledger determinism. Screenshots land in the output dir.

Prerequisites: engine built (tools/build.sh), harness pack in
dist/baseoa/harness.pk3 (tools/fetch-assets.sh +
tools/make-harness-pack.py), pk3s built (build-rust.py). Run with
the harness venv python: .venv/bin/python examples/push-cube/
verify-rust.py [--pk3-dir DIR] [--out DIR]
"""
import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import types

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "harness"))
import smoke  # noqa: E402

CFG = """\
set sv_pure 0
set sv_fps 20
map pushcube
wait 30
record pushcube-verify
+forward
wait 400
-forward
wait 30
stoprecord
screenshotJPEG pushcube-verify
wait 5
echo PUSHCUBE_VERIFY_DONE
"""


def run_once(pk3: pathlib.Path, cfg: pathlib.Path, dist: pathlib.Path,
             label: str, out: pathlib.Path):
    args = types.SimpleNamespace(browser="firefox", timeout=240, full=False)
    base_cmds = ["+set r_mode -1", "+set r_customwidth 800",
                 "+set r_customheight 600", "+set r_postProcess 0",
                 "+set r_hdr 0", "+set r_normalMapping 0",
                 "+set r_specularMapping 0", "+set r_deluxeMapping 0",
                 "+set r_shadows 0", "+set r_picmip 2",
                 "+set fixedtime 50", "+set harness_seed 1337",
                 "+set in_mouse 0", "+set in_joystick 0",
                 "+set fs_game pushcube"]
    # Phase 1: scripted +forward, recording a demo. The harness
    # ledger only samples during demo playback, so origins are read
    # from the recorded snapshot stream in phase 2.
    memfs = {path: None for path in (
        "/pushcube/demos/pushcube-verify.dm_71",
        "./pushcube/demos/pushcube-verify.dm_71",
        "/home/web_user/.local/share/Quake3/pushcube/demos/"
        "pushcube-verify.dm_71",
        "/home/web_user/.config/Quake3/pushcube/demos/"
        "pushcube-verify.dm_71",
        "/home/web_user/.local/state/Quake3/pushcube/demos/"
        "pushcube-verify.dm_71",
    )}
    console, shots = smoke.run_engine(
        args, base_cmds + ["+exec pushcube-verify.cfg"], dist,
        extra_files=[("pushcube/pak0.pk3", "/pushcube", str(pk3)),
                     ("pushcube-verify.cfg", "/pushcube", str(cfg))],
        stop_when=lambda con, names: any(
            "PUSHCUBE_VERIFY_DONE" in x for x in con),
        memfs_out=memfs)
    (out / f"console-{label}.log").write_text("\n".join(console))
    for name, data in shots.items():
        (out / f"{label}-{name}").write_bytes(data)
    text = "\n".join(console)
    assert "pushcube: game initialized" in text, \
        f"{label}: game module did not initialize\n{text[-3000:]}"
    demo = next((v for v in memfs.values() if v), None)
    assert demo, f"{label}: no demo recorded\n{text[-3000:]}"
    demo_path = out / f"pushcube-verify-{label}.dm_71"
    demo_path.write_bytes(demo)

    # Phase 2: timedemo playback with the ledger on.
    console2, _shots2 = smoke.run_engine(
        args,
        base_cmds + ["+set timedemo 1", "+set harness_ledger 1",
                     "+demo pushcube-verify"],
        dist,
        extra_files=[("pushcube/pak0.pk3", "/pushcube", str(pk3)),
                     ("demos/pushcube-verify.dm_71", "/pushcube/demos",
                      str(demo_path))],
        stop_when=lambda con, names: sum(
            1 for x in con if "HARNESS_LEDGER" in x
            and '"type":"state"' in x) >= 6)
    (out / f"console-{label}-demo.log").write_text("\n".join(console2))
    ledger = smoke.parse_ledger(console2)
    states = [e for e in ledger if e["type"] == "state"]
    assert len(states) >= 6, \
        f"{label}: only {len(states)} ledger states in demo playback"
    last = states[-1]
    cube = [e for e in last["entities"] if e["id"] == 64]
    assert cube, f"{label}: cube entity 64 not in snapshot {last}"
    result = {
        "label": label,
        "player_origin": last["player"]["origin"],
        "cube_origin": cube[0]["origin"],
        "states": len(states),
        "screenshots": sorted(shots),
    }
    print(json.dumps(result))
    return result, ledger


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--pk3-dir", type=pathlib.Path,
                    default=pathlib.Path("/tmp/m3/pk3"))
    ap.add_argument("--out", type=pathlib.Path,
                    default=ROOT / "harness/out/pushcube-rust")
    ap.add_argument("--dist", type=pathlib.Path, default=ROOT / "dist")
    args = ap.parse_args()
    if not os.environ.get("DISPLAY") and not os.environ.get("HARNESS_XVFB") \
            and shutil.which("xvfb-run"):
        env = {**os.environ, "HARNESS_XVFB": "1"}
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
             sys.executable, str(pathlib.Path(__file__).resolve())]
            + sys.argv[1:], env=env)
    args.out.mkdir(parents=True, exist_ok=True)
    cfg = args.out / "pushcube-verify.cfg"
    cfg.write_text(CFG)
    rust_pk3 = args.pk3_dir / "pushcube/pak0.pk3"
    c_pk3 = args.pk3_dir / "pushcube-c/pak0.pk3"
    for pk3 in (rust_pk3, c_pk3):
        assert pk3.exists(), f"missing {pk3}; run build-rust.py first"

    c_result, _ = run_once(c_pk3, cfg, args.dist, "c", args.out)
    rust_result, rust_ledger = run_once(
        rust_pk3, cfg, args.dist, "rust", args.out)
    rust2_result, rust2_ledger = run_once(
        rust_pk3, cfg, args.dist, "rust2", args.out)

    for key in ("player_origin", "cube_origin"):
        for a, b in zip(c_result[key], rust_result[key]):
            assert abs(a - b) < 0.01, \
                f"{key} differs: C {c_result[key]} vs Rust {rust_result[key]}"
    assert rust_result["player_origin"] == rust2_result["player_origin"]
    assert rust_result["cube_origin"] == rust2_result["cube_origin"]
    diffs = smoke.ledger_diff(rust_ledger, rust2_ledger, "ledger")
    print(f"rust repeat ledger diff: {len(diffs)} differences")
    for d in diffs[:10]:
        print(" ", d)
    print("PUSHCUBE ENGINE PROOF: pass")
    return 0


if __name__ == "__main__":
    sys.exit(main())
