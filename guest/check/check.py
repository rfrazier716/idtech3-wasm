#!/usr/bin/env python3
"""Rust guest check: build probe/neg/bench guests, drive them through
rust/qvm, assert transcripts.

The probe sequence expected values were cross-checked against the same
wasm module running under Node with stub trap imports (the wasm oracle),
so they pin translator semantics, not just self-consistency.

Usage: check.py --out DIR [--negative-test]
--negative-test corrupts one expected value and passes only if the
assertion machinery catches it.
"""
import argparse
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]

PROBE_SEQUENCE = [
    # command, arg0, arg1, expected return
    (0, 1000, 42, 111),          # GAME_INIT, seed 42
    (8, 5000, 0, 6129),          # GAME_RUN_FRAME + trap_GetUsercmd
    (101, 0, 0, 1168381),        # formatting, FNV hash, BTreeMap
    (102, 0, 0, 371667),         # 208/468-byte structs by value, sort
    (103, 0, 0, 239114972),      # f32 math sweep + i64 hash loop
    (104, 0, 0, 2352),           # recursion depth 48, big locals
    (105, 0, 0, 1291001),        # reentrancy: nested vmMain(200) -> 1000
    (107, 0, 0, 189894836),      # allocator stress
    (108, 0, 0, 20002003),       # i64-load hi-word regression
    (109, 0, 0, 26),             # i64/u64 -> f32 table, all 26 exact
    (999, 0, 0, -1),             # unknown command
]

BIGSTATE_SEQUENCE = [
    # 64 KiB state by value in the cell, no Box: fill, verify,
    # re-enter mid-handler, verify again. Pattern byte sum is
    # 8355840; command 2 is nested 1000 + buf[12345]=238 +
    # buf[65535]=232.
    (0, 0, 0, 8355840),
    (1, 0, 0, 8355841),
    (2, 0, 0, 1470),
    (1, 0, 0, 8355842),
    (3, 12345, 0, 238),
    (999, 0, 0, -1),
]

NEG_SEQUENCE = [
    (4, 12345, 0, 188370),       # i64 mul
    (5, 12345, 0, -1590894037),  # u64 wrapping mul, high word
    (6, 5, 0, 1428571429),       # i64 div
    (7, 5, 0, 2),                # i64 rem
    (8, 5, 0, -8),               # u64 div, same bits as 4294967288
    (9, 305419896, 0, 1183502080),  # u64 rotate
    (20, 305419896, 0, 35),      # u64 leading_zeros
    (21, 305419896, 0, 13),      # u64 count_ones
    (22, 305419896, 0, 3),       # u32 leading_zeros
    (23, 305419896, 0, 3),       # u32 trailing_zeros
    (24, 305419896, 0, 13),      # u32 count_ones
    (25, 305419896, 0, -1064197453),  # u32 rotate_right
    (26, 5, 0, -15),             # negative i64 div
    (27, 6, 0, -1),              # negative i64 rem
    (28, 0, 0, 2000),            # 20-byte copy_from_slice
    (29, 0, 0, 1122),            # unaligned u64 read/write copy
]


def run(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, **kw)


def build_guest(crate, out_qvm, extra=None, features=None, syscalls=None):
    cmd = [sys.executable, str(ROOT / "tools/wasm2qvm/build_guest.py"),
           str(ROOT / crate), "--out", str(out_qvm)]
    if syscalls:
        cmd += ["--syscalls", str(ROOT / syscalls)]
    if extra:
        cmd += ["--extra-asm", str(ROOT / extra)]
    if features:
        cmd += ["--features", features]
    return run(cmd, cwd=ROOT)


def drive(runner, qvm, sequence):
    args = [str(runner), str(qvm)]
    for cmd, a0, a1, _ in sequence:
        args += [str(cmd), str(a0), str(a1)]
    result = run(args, cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    return result.stdout


def check_sequence(runner, qvm, sequence, label):
    transcript = drive(runner, qvm, sequence)
    assert "trap_unknown" not in transcript, transcript
    assert "fault" not in transcript, transcript
    for cmd, a0, a1, expected in sequence:
        needle = f"vmMain({cmd},{a0},{a1}) -> Some({expected})"
        assert needle in transcript, f"{label}: missing {needle}\n{transcript}"
    return transcript


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True)
    parser.add_argument("--negative-test", action="store_true")
    args = parser.parse_args()
    out = pathlib.Path(args.out)
    out.mkdir(parents=True, exist_ok=True)

    # Runner (host binary over rust/qvm).
    cargo = pathlib.Path.home() / ".cargo/bin/cargo"
    result = run([str(cargo), "build", "--release", "-q",
                  "--manifest-path", str(ROOT / "guest/check/runner/Cargo.toml")],
                 cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    runner = ROOT / "guest/check/runner/target/release/qvm-guest-runner"

    # Probe guest, driven twice on fresh modules: byte-identical.
    probe_qvm = out / "probe.qvm"
    result = build_guest("guest/probe", probe_qvm,
                         extra="guest/probe/probe_syscalls.asm")
    assert result.returncode == 0, result.stdout + result.stderr
    sequence = list(PROBE_SEQUENCE)
    if args.negative_test:
        sequence[2] = (101, 0, 0, 424242)
    if args.negative_test:
        try:
            check_sequence(runner, probe_qvm, sequence, "probe")
        except AssertionError:
            print("negative test: corrupted expectation caught")
        else:
            print("negative test FAILED: corrupted expectation not caught")
            return 1
        sequence = list(PROBE_SEQUENCE)
    first = check_sequence(runner, probe_qvm, sequence, "probe")
    second = check_sequence(runner, probe_qvm, sequence, "probe rerun")
    assert first == second, "probe transcripts differ between fresh runs"
    assert 'trap_Print "probe: frame 1 entities 32 score 129 pi 3.142\\n"' in first
    assert 'trap_Print "fmt 1.50 -2.2 123456792.00 conv 26/26\\n"' in first
    assert "trap_ProbeReenter nested vmMain(200) -> 1000" in first

    # Panic maps to trap_Error with the fixed string, fresh module.
    panic = drive(runner, probe_qvm, [(0, 1000, 42, 111), (100, 0, 0, 0)])
    assert 'trap_Error "rust guest panic"' in panic, panic
    assert "vmMain(100,0,0) -> None" in panic, panic

    # Large-state guest: in-place dispatch with a state larger than
    # the shadow stack, nested activation mid-handler.
    bigstate_qvm = out / "bigstate.qvm"
    result = build_guest("guest/bigstate", bigstate_qvm,
                         extra="guest/probe/probe_syscalls.asm")
    assert result.returncode == 0, result.stdout + result.stderr
    transcript = check_sequence(runner, bigstate_qvm,
                                BIGSTATE_SEQUENCE, "bigstate")
    assert 'trap_Print "bigstate: init\\n"' in transcript
    assert "trap_ProbeReenter nested vmMain(200) -> 1000" in transcript

    # Negative guest correctness cases.
    neg_qvm = out / "neg.qvm"
    result = build_guest("guest/neg", neg_qvm)
    assert result.returncode == 0, result.stdout + result.stderr
    check_sequence(runner, neg_qvm, NEG_SEQUENCE, "neg")

    # Unsupported shapes fail loudly, naming the opcode/feature.
    for feature, needle in (("f64case", "f64."), ("grow", "memory.grow")):
        result = build_guest("guest/neg", out / f"neg-{feature}.qvm",
                             features=feature)
        assert result.returncode != 0, f"{feature} unexpectedly built"
        assert needle in result.stdout + result.stderr, \
            f"{feature} rejection does not name {needle}: {result.stdout}"

    # C bench twin: same checksum as the Rust bench command.
    q3tools = out / "q3tools"
    bench_asm = out / "bench.asm"
    bench_c = out / "bench-c.qvm"
    result = run([str(q3tools / "q3lcc"), "-DQAGAME", "-o", str(bench_asm),
                  str(ROOT / "guest/bench/bench.c")], cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    result = run([str(q3tools / "q3asm"), "-o", str(bench_c), str(bench_asm),
                  str(ROOT / "engine/code/game/g_syscalls.asm")], cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    checksums = []
    for qvm in (probe_qvm, bench_c):
        result = run([str(runner), "--bench", str(qvm), "50", "1"], cwd=ROOT)
        assert result.returncode == 0, result.stdout + result.stderr
        print(result.stdout.strip())
        checksums.append(result.stdout.split("checksum=Some(")[1].split(")")[0])
    assert checksums[0] == checksums[1], f"bench checksums differ: {checksums}"

    # Push-cube cgame module (M4): Rust guest built with the generated
    # cgame syscall table, driven natively through the cgame sink
    # (init, six draw frames with fresh snapshots/usercmds, a repeat
    # frame, an aged-out snapshot, the remaining exports, an unknown
    # command), twice for transcript determinism, and against the C
    # module driven identically. The sink logs every scene submission
    # with float bit patterns and full refEntity/refdef bytes, so
    # transcript equality is scene-submission equality. The first
    # line (guest memory size) legitimately differs and is excluded.
    cgame_qvm = out / "pushcube-cgame.qvm"
    result = build_guest(
        "guest/pushcube-cgame", cgame_qvm,
        syscalls="harness/checks/qvm-traps/generated/cgame_syscalls.asm")
    assert result.returncode == 0, result.stdout + result.stderr
    print(result.stdout.strip().splitlines()[-2])  # census line
    cgame_transcripts = []
    for _ in range(2):
        result = run([str(runner), "--pushcube-cgame", str(cgame_qvm), "6"],
                     cwd=ROOT)
        assert result.returncode == 0, result.stdout + result.stderr
        assert "trap_unknown" not in result.stdout, result.stdout
        assert "fault" not in result.stdout, result.stdout
        assert 'trap_Print "pushcube cgame: initialized for ' \
            'maps/pushcube.bsp, client 0\\n"' in result.stdout
        assert "vmMain(999,0,0) -> Some(-1)" in result.stdout
        cgame_transcripts.append(result.stdout)
    assert cgame_transcripts[0] == cgame_transcripts[1], \
        "pushcube cgame transcripts differ between fresh runs"

    c_cgame_asm = []
    for src in ("examples/push-cube/code/cgame/pushcube_cgame.c",
                "engine/code/game/bg_lib.c",
                "engine/code/qcommon/q_shared.c",
                "engine/code/qcommon/q_math.c"):
        asm = out / (pathlib.Path(src).stem + "-pushcube-cgame.asm")
        result = run([str(q3tools / "q3lcc"), "-DCGAME", "-o", str(asm),
                      str(ROOT / src)], cwd=ROOT)
        assert result.returncode == 0, result.stdout + result.stderr
        c_cgame_asm.append(str(asm))
    c_cgame_qvm = out / "pushcube-cgame-c.qvm"
    result = run([str(q3tools / "q3asm"), "-o", str(c_cgame_qvm),
                  *c_cgame_asm,
                  str(ROOT / "engine/code/cgame/cg_syscalls.asm")], cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    result = run([str(runner), "--pushcube-cgame", str(c_cgame_qvm), "6"],
                 cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    rust_lines = cgame_transcripts[0].splitlines()[1:]
    c_lines = result.stdout.splitlines()[1:]
    assert rust_lines == c_lines, \
        "pushcube cgame transcript differs from C module:\n" + "\n".join(
            f"rust: {r}\nc:    {c}"
            for r, c in zip(rust_lines, c_lines) if r != c)
    print(f"pushcube cgame: rust qvm {cgame_qvm.stat().st_size} bytes, "
          f"c qvm {c_cgame_qvm.stat().st_size} bytes, "
          f"transcripts identical ({len(rust_lines)} lines)")

    # UI scaffold (M4): generated UI bindings compile and link, the
    # export commands answer safely, twice for determinism. Not
    # packaged into any pk3; see guest/pushcube-ui/src/lib.rs.
    ui_qvm = out / "pushcube-ui.qvm"
    result = build_guest(
        "guest/pushcube-ui", ui_qvm,
        syscalls="harness/checks/qvm-traps/generated/ui_syscalls.asm")
    assert result.returncode == 0, result.stdout + result.stderr
    print(result.stdout.strip().splitlines()[-2])  # census line
    ui_transcripts = []
    for _ in range(2):
        result = run([str(runner), "--pushcube-ui", str(ui_qvm)], cwd=ROOT)
        assert result.returncode == 0, result.stdout + result.stderr
        assert "trap_unknown" not in result.stdout, result.stdout
        assert "fault" not in result.stdout, result.stdout
        assert result.stdout.count("vmMain(0,0,0) -> Some(6)") == 2, \
            result.stdout
        assert 'trap_Print "pushcube ui: initialized\\n"' in result.stdout
        assert "vmMain(999,0,0) -> Some(-1)" in result.stdout
        ui_transcripts.append(result.stdout)
    assert ui_transcripts[0] == ui_transcripts[1], \
        "pushcube ui transcripts differ between fresh runs"
    print(f"pushcube ui: rust qvm {ui_qvm.stat().st_size} bytes, "
          "UI_GETAPIVERSION -> 6")

    # Push-cube game module (M3): Rust guest built with the generated
    # game syscall table, driven natively through the push-cube sink
    # (200 forward usercmds), twice for transcript determinism, and
    # against the C module driven identically. Final origins are the
    # behavior contract: cube against the east wall, player stopped
    # behind it. Cube z is the C module's own gravity resting point
    # against the east wall; both modules must agree exactly.
    push_qvm = out / "pushcube-qagame.qvm"
    result = build_guest(
        "guest/pushcube-game", push_qvm,
        syscalls="harness/checks/qvm-traps/generated/game_syscalls.asm")
    assert result.returncode == 0, result.stdout + result.stderr
    print(result.stdout.strip().splitlines()[-2])  # census line
    expected_player = "player_origin 176.500 0.000 24.000"
    expected_cube = "cube_origin 224.500 0.000 0.000"
    if args.negative_test:
        expected_cube = "cube_origin 999.000 0.000 0.000"
    transcripts = []
    try:
        for _ in range(2):
            result = run([str(runner), "--pushcube", str(push_qvm), "200"],
                         cwd=ROOT)
            assert result.returncode == 0, result.stdout + result.stderr
            assert "trap_unknown" not in result.stdout, result.stdout
            assert "fault" not in result.stdout, result.stdout
            assert 'trap_Print "pushcube: game initialized\\n"' in result.stdout
            assert expected_player in result.stdout, result.stdout
            assert expected_cube in result.stdout, result.stdout
            transcripts.append(result.stdout)
        assert transcripts[0] == transcripts[1], \
            "pushcube transcripts differ between fresh runs"
    except AssertionError:
        if args.negative_test:
            print("negative test: corrupted pushcube expectation caught")
            return 0
        raise
    if args.negative_test:
        print("negative test FAILED: corrupted pushcube expectation "
              "not caught")
        return 1

    # C baseline: same drive, same final origins.
    c_asm = []
    for src in ("examples/push-cube/code/game/pushcube_game.c",
                "engine/code/game/bg_lib.c",
                "engine/code/qcommon/q_shared.c",
                "engine/code/qcommon/q_math.c"):
        asm = out / (pathlib.Path(src).stem + "-pushcube.asm")
        result = run([str(q3tools / "q3lcc"), "-DQAGAME", "-o", str(asm),
                      str(ROOT / src)], cwd=ROOT)
        assert result.returncode == 0, result.stdout + result.stderr
        c_asm.append(str(asm))
    c_qvm = out / "pushcube-qagame-c.qvm"
    result = run([str(q3tools / "q3asm"), "-o", str(c_qvm), *c_asm,
                  str(ROOT / "engine/code/game/g_syscalls.asm")], cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    result = run([str(runner), "--pushcube", str(c_qvm), "200"], cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    assert expected_player in result.stdout, result.stdout
    assert expected_cube in result.stdout, result.stdout
    print(f"pushcube: rust qvm {push_qvm.stat().st_size} bytes, "
          f"c qvm {c_qvm.stat().st_size} bytes, origins match")

    # Cgame movement fixture (M4 lane C): qvm-movement wired to the
    # generated cgame trap family, driven through the CM trap sink
    # over the same AABB world as the host parity test. The return
    # value is the final playerState checksum; -234765 is
    # 0xfffc6af3, the checksum the host parity test prints for the
    # same script through both adapters (spawn fall, 200 forward
    # usercmds, clip at the cube face, origin -47 0 24).
    fixture_qvm = out / "movement-cgame-fixture.qvm"
    result = build_guest(
        "guest/movement-cgame-fixture", fixture_qvm,
        syscalls="harness/checks/qvm-traps/generated/cgame_syscalls.asm")
    assert result.returncode == 0, result.stdout + result.stderr
    print(result.stdout.strip().splitlines()[-2])  # census line
    result = run([str(runner), "--cgame-move", str(fixture_qvm)], cwd=ROOT)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "trap_unknown" not in result.stdout, result.stdout
    assert "fault" not in result.stdout, result.stdout
    assert 'trap_Print "movement-cgame-fixture: prediction done\\n"' in result.stdout
    assert "vmMain(0,0,0) -> Some(-234765)" in result.stdout, result.stdout
    print(f"movement-cgame-fixture: qvm {fixture_qvm.stat().st_size} bytes, "
          "checksum matches host parity")

    print("rust-guest check: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
