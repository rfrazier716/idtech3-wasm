#!/usr/bin/env python3
"""Deterministic executed-instruction measurement (frozen weights).

  run             seeded demo on dist-profile/, dump counters at the
                  final ledger sample, write coverage.json +
                  profile-report.json, print top legacy functions by
                  executed-instruction estimate
  run --repeat 2  run twice, verify counts identical (repeatability)
  run --freeze-baseline
                  save weights + legacy total + top list to
                  loop/profile-baseline.json (committed; rebaseline
                  is a deliberate documented event)

Estimate = sum(entry_count[f] x static_instructions[f]). Entry counts
come from LLVM PGO counters (-fprofile-instr-generate) dumped at a
deterministic demo frame. (-finstrument-functions was tried first:
engine idled after init under it.) Static counts come from wasm-dis:
for legacy functions, the values frozen in the baseline; for ours, the
current build. Interpreter loops are the exception: they count
dispatched guest instructions, not entries.

Otherwise not a basic-block counter: loop trip counts inside a
function are weighted by static size. Deterministic and repeatable,
unlike walltime. See loop/README.md 'Progress metric'.
"""
import argparse
import json
import re
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "harness"))
sys.path.insert(0, str(ROOT))

# Rust symbols (v0 and legacy mangling) and our unmangled exports.
# C++ also mangles to _ZN, so legacy Rust needs its hash suffix.
OURS = re.compile(r"_R[CMXYNI]|_ZN.*17h[0-9a-f]{16}E|idt3_rs_")
SHIM = re.compile(r"idt3_shim_")

# Interpreter loops: entry count says nothing about the work done, so
# they are charged per dispatched guest instruction, at the mean size
# of an opcode handler. Value = the function whose body holds the loop
# (the C one is inlined into VM_Call).
DISPATCH_LOOPS = {"VM_CallInterpreted": "VM_Call",
                  "idt3_rs_vm_run": "idt3_rs_vm_run"}
QVM_OPCODES = 60  # opcode_t in engine/code/qcommon/vm_local.h

# The harness samples a JPEG screenshot every 30 frames. Encoding it is
# harness work, so it is reported but not charged to the engine. Only
# encoder code matches: the decoder (jd*.c) and the parts both share
# (jcomapi.c, jmemmgr.c, jutils.c) also load textures and stay charged.
HARNESS = re.compile(
    r"j(c(?!omapi)\w+|fdct\w+|datadst)\.c:"
    r"|tr_image_jpg\.c:(init_destination|empty_output_buffer"
    r"|term_destination|jpegDest)$"
    r"|(jpeg_(fdct_\w+|CreateCompress|(start|finish|destroy|abort)_compress"
    r"|suppress_tables|write_\w+|set_(defaults|colorspace|quality"
    r"|linear_quality)|default_(colorspace|qtables)|quality_scaling"
    r"|add_quant_table|simple_progression|make_c_derived_tbl"
    r"|gen_optimal_table|calc_jpeg_dimensions|(mem|stdio)_dest)"
    r"|jinit_(c_\w+|compress_master|color_converter|downsampler"
    r"|forward_dct|huff_encoder|arith_encoder|marker_writer)"
    r"|RE_SaveJPG(ToBuffer)?|R_ScreenShotJPEG_f)$")

# Runs every frame in any build of the engine, C or Rust host alike,
# until the client host is replaced.
ALWAYS_CALLED = ("Com_Frame",)


# --- wasm parsing: table index -> function index -> name -------------
def _leb(data, i):
    result = shift = 0
    while True:
        b = data[i]; i += 1
        result |= (b & 0x7F) << shift
        if not b & 0x80:
            return result, i
        shift += 7


def wasm_table_names(path: Path):
    """Return {table_index: function_name} from elem + name sections."""
    data = path.read_bytes()
    assert data[:4] == b"\0asm", "not a wasm file"
    i = 8
    elem = {}
    names = {}
    n_imported = 0
    while i < len(data):
        sec = data[i]; i += 1
        size, i = _leb(data, i)
        body = data[i:i + size]
        if sec == 2:  # import: count function imports
            n, j = _leb(body, 0)
            for _ in range(n):
                ln, j = _leb(body, j); j += ln
                ln, j = _leb(body, j); j += ln
                kind = body[j]; j += 1
                if kind == 0:
                    _, j = _leb(body, j); n_imported += 1
                elif kind == 1:
                    j += 1; flags, j = _leb(body, j); _, j = _leb(body, j)
                    if flags & 1: _, j = _leb(body, j)
                elif kind == 2:
                    flags, j = _leb(body, j); _, j = _leb(body, j)
                    if flags & 1: _, j = _leb(body, j)
                elif kind == 3:
                    j += 2
        elif sec == 9:  # elem
            n, j = _leb(body, 0)
            for _ in range(n):
                flags, j = _leb(body, j)
                if flags == 0:
                    # expr: i32.const <offset> end
                    assert body[j] == 0x41; j += 1
                    offset, j = _leb(body, j)
                    assert body[j] == 0x0B; j += 1
                    m, j = _leb(body, j)
                    for k in range(m):
                        funcidx, j = _leb(body, j)
                        elem[offset + k] = funcidx
                else:
                    raise ValueError(f"unsupported elem flags {flags}")
        elif sec == 0:  # custom
            ln, j = _leb(body, 0)
            if body[j:j + ln] == b"name":
                j += ln
                while j < len(body):
                    sub = body[j]; j += 1
                    subsize, j = _leb(body, j)
                    subbody = body[j:j + subsize]
                    if sub == 1:  # function names
                        n, k = _leb(subbody, 0)
                        for _ in range(n):
                            idx, k = _leb(subbody, k)
                            ln2, k = _leb(subbody, k)
                            names[idx] = subbody[k:k + ln2].decode(
                                errors="replace")
                            k += ln2
                    j += subsize
        i += size
    return {t: names.get(f, f"func{f}") for t, f in elem.items()}, names


def static_instruction_counts(wasm: Path):
    """{function_name: static instruction count} via wasm-dis."""
    dis = next((d for d in (Path.home() / ".emsdk",
                            Path.home() / "workspace" / "emsdk")
                if (d / "upstream" / "bin" / "wasm-dis").exists()), None)
    cmd = [str(dis / "upstream" / "bin" / "wasm-dis") if dis
           else "wasm-dis", str(wasm)]
    wat = subprocess.run(cmd, capture_output=True, text=True,
                         check=True).stdout
    counts = {}
    current = None
    for line in wat.splitlines():
        m = re.match(r' \(func \$([^\s(]+)', line)
        if m:
            current = m.group(1)
            counts[current] = 0
            continue
        if current is not None:
            if line == ' )':
                current = None
                continue
            stripped = line.strip()
            if stripped and not stripped.startswith(
                    ("(param", "(result", "(local", ";;")):
                counts[current] += 1
    return counts


# --- run ---------------------------------------------------------------
def check_dump(counts, remainder, instrumented, weights):
    """Reject a dump read with the wrong record layout.

    Such a dump is perfectly repeatable, so --repeat cannot catch it."""
    names = {name_hash(n) for n in [*instrumented, *weights]}
    unknown = sum(1 for h in counts if h not in names)
    missing = [n for n in ALWAYS_CALLED if name_hash(n) not in counts]
    if remainder != 0 or unknown or missing:
        raise SystemExit(
            "counter dump is not trustworthy: section remainder "
            f"{remainder}, {unknown} records with unknown names, never "
            f"called: {missing}. Does RECORD_SIZE in "
            "harness/profile_hook.c match this compiler?")


def run_once(dist: Path, samples=10, seed=1337, demo="demo088-test1"):
    """Seeded demo on profile build; return {name_hash: (entry count,
    highest region count)} dumped at the final ledger sample frame
    (deterministic point), and the dump's section remainder."""
    from smoke import run_engine
    from playback import RENDER_CMDS, resolve_demo
    name, extra = resolve_demo(demo)
    cmds = RENDER_CMDS + ["+set fixedtime 50", "+set timedemo 1",
                          f"+set harness_seed {seed}",
                          "+set harness_ledger 1", f"+demo {name}"]
    args = SimpleNamespace(browser="firefox", full=False, timeout=300)

    def done(console, names):
        states = sum(1 for l in console
                     if "HARNESS_LEDGER" in l and '"type":"state"' in l)
        dumps = sum(1 for l in console if "HARNESS_COUNTS_END" in l)
        return states >= samples and dumps >= samples

    console, _ = run_engine(args, cmds, dist, stop_when=done,
                            extra_files=extra)
    dumps, current = [], None
    for line in console:
        if "HARNESS_COUNTS_BEGIN" in line:
            current = {}
        elif line.startswith("HARNESS_COUNTS ") and current is not None:
            _, h, entry, _nc, peak = line.split()
            current[h] = (int(entry), int(peak))
        elif "HARNESS_COUNTS_END" in line and current is not None:
            m = re.search(r"remainder=(\d+)", line)
            dumps.append((current, int(m[1]) if m else None))
            current = None
    if len(dumps) < samples:
        tail = "\n".join(console[-10:])
        raise SystemExit(f"only {len(dumps)} count dumps; profile "
                         f"build linked?\n{tail}")
    return dumps[samples - 1]


def instrumented_names(wasm: Path):
    """All PGO-instrumented function names in the wasm (statics are
    'file.c:name'), from the linked __llvm_prf_names section.

    The section is a run of chunks, one per object file: uleb size,
    uleb compressed size (0 = stored as is), then the names joined by
    \\x01. Small objects are stored uncompressed, so scanning for zlib
    headers alone would miss them."""
    import zlib
    data = wasm.read_bytes()

    def chunk(i):
        """-> (names, next offset), or None if no chunk starts at i."""
        try:
            size, i = _leb(data, i)
            packed, i = _leb(data, i)
            end = i + (packed or size)
            raw = data[i:end]
            if packed:
                raw = zlib.decompress(raw)
        except (IndexError, zlib.error):
            return None
        if not size or len(raw) != size or not all(
                32 <= c < 127 or c == 1 for c in raw):
            return None
        return [n.decode() for n in raw.split(b"\x01")], end

    # A zlib stream whose preceding sizes fit it is a chunk for certain.
    start = next((i for m in re.finditer(rb"\x78[\x01\x5e\x9c\xda]", data)
                  for i in range(m.start() - 6, m.start() - 1)
                  if i >= 0 and _leb(data, _leb(data, i)[1])[1] == m.start()
                  and chunk(i)), None)
    names = []
    while start is not None and start < len(data):
        found = chunk(start)
        if found:
            names += found[0]
            start = found[1]
        elif data[start] == 0:  # alignment between chunks
            start += 1
        else:
            break
    return names


def name_hash(name: str) -> str:
    """The NameRef LLVM stores in a counter record."""
    import hashlib, struct
    return "%016x" % struct.unpack(
        "<Q", hashlib.md5(name.encode()).digest()[:8])[0]


def bare(name: str) -> str:
    """Statics are recorded as 'file.c:name'."""
    return name.split(":")[-1]


def origin_of(name: str) -> str:
    if OURS.match(name):
        return "ours"
    return "shim" if SHIM.match(name) else "legacy"


def dispatch_weights(weights) -> dict:
    """Instructions charged per dispatch, for loops in this build."""
    return {loop: max(1, round(weights[holder] / QVM_OPCODES))
            for loop, holder in DISPATCH_LOOPS.items()
            if weights.get(holder)}


def linked_bodies(weights):
    """{source name: bodies in this wasm}. The linker renames statics
    that share a name to 'name_123'."""
    bodies = {}
    for fn in weights:
        base = re.sub(r"_\d+$", "", fn)
        for name in {fn, base}:
            bodies[name] = bodies.get(name, 0) + 1
    return bodies


def lost_counters(baseline, instrumented, weights):
    """Functions instrumented in the baseline that have no counters now
    although they are still linked. Their cost would silently read as 0,
    which looks exactly like progress.

    Several files may have a static of the same name, and the wasm does
    not say which one a body came from. If a file has no counters left at
    all, such a body is taken to belong to another file."""
    now = set(instrumented)
    bodies = linked_bodies(weights)
    shared = {}
    for name in {*now, *baseline["instrumented"]}:
        shared.setdefault(bare(name), set()).add(name)
    files_left = {n.split(":")[0] for n in now if ":" in n}
    lost = []
    for name in baseline["instrumented"]:
        fn = bare(name)
        if name in now or not bodies.get(fn):
            continue
        others = len(shared[fn] & now)
        if others and bodies[fn] <= others \
                and name.split(":")[0] not in files_left:
            continue
        lost.append(name)
    return sorted(lost)


def account(counts, instrumented, weights, baseline=None, top_n=20):
    """Executed-instruction estimate split by origin.

    counts        {name hash: (entry count, highest region count)}
    instrumented  names of all instrumented functions in the build
    weights       {function: static instructions} of the build
    baseline      profile-baseline.json, or None when freezing one

    Legacy functions use the baseline's weights, so unrelated codegen
    changes do not move progress. A legacy function the baseline does
    not know is charged its current size and listed as unfrozen: new or
    renamed C is still C.
    """
    names = {name_hash(n): n for n in [*instrumented, *weights]}
    frozen = baseline["weights"] if baseline else {}
    inlined_at_baseline = set((baseline or {}).get("inlined", ()))
    dispatch = dispatch_weights(weights)
    if baseline is not None:
        # An older baseline has no interpreter total; counting it on one
        # side only would be a fake regression.
        base_dispatch = baseline.get("dispatch_weights")
        dispatch = ({} if base_dispatch is None
                    else {**dispatch, **base_dispatch})

    # Same for baselines frozen before harness work was split out.
    split_harness = baseline is None or "harness_functions" in baseline

    if baseline and "instrumented" in baseline:
        lost = lost_counters(baseline, instrumented, weights)
        if lost:
            raise SystemExit(
                f"{len(lost)} functions are still linked but lost the "
                "counters they had in the baseline; they would be reported "
                f"as eliminated: {lost[:20]}")
    if (any(origin_of(n) == "ours" and w for n, w in weights.items())
            and not any(origin_of(bare(n)) == "ours"
                        for n in instrumented)):
        raise SystemExit("build contains Rust functions but none are "
                         "instrumented; ours would be reported as 0")

    executed = {"legacy": 0, "ours": 0, "shim": 0, "harness": 0}
    per_func, unfrozen = {}, []
    unknown = inlined = 0
    for h, (calls, peak) in counts.items():
        name = names.get(h)
        if name is None:
            unknown += calls
            continue
        fn = bare(name)
        origin = origin_of(fn)
        if split_harness and HARNESS.match(name):
            origin = "harness"
        units = calls
        if fn in dispatch:
            units, w = peak, dispatch[fn]
        elif origin in ("legacy", "harness") and fn in frozen:
            w = frozen[fn]
        elif fn in inlined_at_baseline:
            w = 0
        else:
            w = weights.get(fn, 0)
            if w and baseline and origin == "legacy":
                unfrozen.append(name)
        if not w:
            # No standalone body: its instructions are already inside
            # its callers' weights.
            inlined += calls
            continue
        executed[origin] += units * w
        per_func[name] = {"calls": units, "weight": w,
                          "executed": units * w, "origin": origin}
    legacy = executed["legacy"]
    top = sorted(((n, e) for n, e in per_func.items()
                  if e["origin"] == "legacy"),
                 key=lambda kv: -kv[1]["executed"])[:top_n]
    return {"legacy_executed_instructions": legacy,
            "ours_executed_instructions": executed["ours"],
            "shim_executed_instructions": executed["shim"],
            "harness_executed_instructions": executed["harness"],
            "harness_functions": sorted(
                n for n, e in per_func.items() if e["origin"] == "harness"),
            "total_calls": sum(c for c, _ in counts.values()),
            "inlined_calls": inlined,
            "unknown_calls": unknown,
            "functions_called": len(per_func),
            "unfrozen_legacy_functions": sorted(unfrozen),
            "interpreter_counted": bool(dispatch),
            "dispatch_weights": dispatch,
            "top": [{"name": n, "calls": e["calls"], "weight": e["weight"],
                     "executed": e["executed"],
                     "share_pct": round(100 * e["executed"] / legacy, 3)
                     if legacy else 0} for n, e in top]}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("--samples", type=int, default=10)
    r.add_argument("--seed", type=int, default=1337)
    r.add_argument("--demo", default="demo088-test1")
    r.add_argument("--repeat", type=int, default=1)
    r.add_argument("--freeze-baseline", action="store_true")
    r.add_argument("--dist", type=Path, default=ROOT / "dist-profile")
    r.add_argument("--out-dir", type=Path, default=ROOT / "harness" / "out")
    args = ap.parse_args()

    baseline_file = ROOT / "loop" / "profile-baseline.json"
    baseline = None
    if baseline_file.exists() and not args.freeze_baseline:
        baseline = json.loads(baseline_file.read_text())
        want = (baseline["demo"], baseline["seed"], baseline["samples"])
        if want != (args.demo, args.seed, args.samples):
            raise SystemExit("baseline was frozen with demo/seed/samples "
                             f"{want}; totals are not comparable")

    wasm = args.dist / "ioquake3.wasm"
    weights = static_instruction_counts(wasm)
    instrumented = instrumented_names(wasm)
    runs = []
    for _ in range(args.repeat):
        counts, remainder = run_once(args.dist, args.samples, args.seed,
                                     args.demo)
        check_dump(counts, remainder, instrumented, weights)
        runs.append(counts)
    if args.repeat > 1:
        identical = all(r == runs[0] for r in runs[1:])
        print(f"repeatability: {args.repeat} runs, entry counts "
              f"{'IDENTICAL' if identical else 'DIFFER'} "
              f"(total_calls="
              f"{[sum(c for c, _ in r.values()) for r in runs]})")
        if not identical:
            diff = [k for r in runs[1:] for k in {*runs[0], *r}
                    if runs[0].get(k) != r.get(k)]
            print("differing functions:", diff[:20])
            return 1
    rep = account(runs[0], instrumented, weights, baseline)
    if args.freeze_baseline and rep["ours_executed_instructions"]:
        raise SystemExit("refusing to freeze: this build already runs "
                         "Rust; the baseline must be all-legacy")
    base_legacy = (baseline["legacy_executed_instructions"] if baseline
                   else rep["legacy_executed_instructions"])
    progress = 100 * (1 - rep["legacy_executed_instructions"] / base_legacy)
    coverage = {
        "legacy_instructions": rep["legacy_executed_instructions"],
        "ours_instructions": rep["ours_executed_instructions"],
        "shim_instructions": rep["shim_executed_instructions"],
        "harness_instructions": rep["harness_executed_instructions"],
        "baseline_legacy_instructions": base_legacy,
        "baseline_total_instructions": base_legacy,
        "interpreter_counted": rep["interpreter_counted"],
        "method": "frozen-weight call counters, seeded demo, "
                  f"samples={args.samples} seed={args.seed}"}
    out = args.out_dir
    out.mkdir(parents=True, exist_ok=True)
    (out / "coverage.json").write_text(json.dumps(coverage, indent=2))
    (out / "profile-report.json").write_text(json.dumps(rep, indent=2))
    print(f"legacy executed instructions (est): "
          f"{rep['legacy_executed_instructions']:,} "
          f"ours={rep['ours_executed_instructions']:,} "
          f"shim={rep['shim_executed_instructions']:,} "
          f"harness_jpeg={rep['harness_executed_instructions']:,} "
          f"calls={rep['total_calls']:,} "
          f"functions={rep['functions_called']} "
          f"inlined_calls={rep['inlined_calls']:,} "
          f"unknown_calls={rep['unknown_calls']:,}")
    if not rep["interpreter_counted"]:
        print("WARNING: baseline predates interpreter accounting; the QVM "
              "loop is NOT counted. Re-freeze with --freeze-baseline on "
              "the all-C engine.")
    if rep["unfrozen_legacy_functions"]:
        print("legacy functions without a frozen weight (new, renamed or "
              f"no longer inlined): {rep['unfrozen_legacy_functions']}")
    print(f"progress vs baseline: {progress:.3f}% legacy eliminated")
    print("top legacy functions by executed-instruction estimate:")
    for t in rep["top"]:
        print(f"  {t['share_pct']:6.2f}%  {t['executed']:>14,}  "
              f"calls={t['calls']:>9,} w={t['weight']:>5}  {t['name']}")
    if args.freeze_baseline:
        baseline_file.write_text(json.dumps({
            "demo": args.demo, "seed": args.seed, "samples": args.samples,
            "legacy_executed_instructions":
                rep["legacy_executed_instructions"],
            "harness_executed_instructions":
                rep["harness_executed_instructions"],
            "harness_functions": rep["harness_functions"],
            "total_calls": rep["total_calls"],
            "top": rep["top"],
            "dispatch_weights": rep["dispatch_weights"],
            "weights": weights,
            "inlined": sorted({bare(n) for n in instrumented
                               if not weights.get(bare(n))}
                              - set(DISPATCH_LOOPS)),
            "instrumented": sorted(set(instrumented)),
            "note": "Frozen baseline. Rebaseline only deliberately, "
                    "documented in commit message."}, indent=2))
        print(f"froze baseline -> {baseline_file}")
    return 0


if __name__ == "__main__":
    # Firefox/llvmpipe needs a display; re-exec under xvfb like smoke.py.
    import os, shutil
    if not os.environ.get("DISPLAY") and shutil.which("xvfb-run") \
            and not os.environ.get("PROFILE_XVFB"):
        os.environ["PROFILE_XVFB"] = "1"
        os.execvp("xvfb-run", ["xvfb-run", "-a", sys.executable,
                               str(Path(__file__).resolve()), *sys.argv[1:]])
    sys.exit(main())
