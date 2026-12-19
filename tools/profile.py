#!/usr/bin/env python3
"""Deterministic executed-instruction measurement (frozen weights).

  run             seeded demo on dist-profile/, dump call counts at
                  the final ledger sample, write harness/out/
                  coverage.json + profile-report.json, print top
                  legacy functions by executed-instruction estimate
  run --repeat 2  run twice, verify counts identical (repeatability)
  freeze-baseline save weights + baseline legacy total + top list to
                  loop/profile-baseline.json (committed; rebaseline
                  is a deliberate documented event)

Estimate = sum(entry_count[f] x static_instructions[f]). Static
counts from wasm-dis on the profile wasm; entry counts from LLVM
PGO counters (-fprofile-instr-generate) dumped at a deterministic
demo frame. (-finstrument-functions was tried first: engine
idled after init under it.)
Not a basic-block counter: loop trip counts inside a function are
weighted by static size. Deterministic and repeatable, unlike
walltime. See loop/README.md 'Progress metric'.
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
    dis = Path.home() / "workspace" / "emsdk" / "upstream" / "bin" / "wasm-dis"
    cmd = [str(dis) if dis.exists() else "wasm-dis", str(wasm)]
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
def run_once(samples=10, seed=1337, demo="demo088-test1"):
    """Seeded demo on profile build; return {name_hash: entry_count}
    dumped at the final ledger sample frame (deterministic point)."""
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

    console, _ = run_engine(args, cmds, ROOT / "dist-profile",
                            stop_when=done, extra_files=extra)
    dumps, current = [], None
    for line in console:
        if "HARNESS_COUNTS_BEGIN" in line:
            current = {}
        elif line.startswith("HARNESS_COUNTS ") and current is not None:
            _, h, count, _nc = line.split()
            current[h] = int(count)
        elif "HARNESS_COUNTS_END" in line and current is not None:
            dumps.append(current)
            current = None
    if len(dumps) < samples:
        tail = "\n".join(console[-10:])
        raise SystemExit(f"only {len(dumps)} count dumps; profile "
                         f"build linked?\n{tail}")
    return dumps[samples - 1]


def instrumented_names(wasm: Path):
    """All PGO-instrumented function names from the compressed
    __llvm_prf_names blobs embedded in the wasm (per-object zlib
    streams of \x01-separated names; statics are 'file.c:name')."""
    import zlib
    data = wasm.read_bytes()
    names = []
    for m in re.finditer(rb"\x78\xda", data):
        try:
            raw = zlib.decompress(data[m.start():m.start() + 60000])
        except Exception:
            continue
        if b"\x01" in raw and all(32 <= c < 127 or c == 1
                                  for c in raw[:200]):
            names += [n.decode() for n in raw.split(b"\x01") if n]
    return names


def hash_to_name(weights, wasm: Path):
    import hashlib, struct
    out = {}
    for name in instrumented_names(wasm) + list(weights):
        h = struct.unpack("<Q", hashlib.md5(name.encode()).digest()[:8])[0]
        out[f"{h:016x}"] = name
    return out


def report(counts, top_n=20):
    wasm = ROOT / "dist-profile" / "ioquake3.wasm"
    weights = static_instruction_counts(wasm)
    names = hash_to_name(weights, wasm)
    per_func = {}
    unmapped = 0
    for h, calls in counts.items():
        if calls == 0:
            continue
        name = names.get(h)
        if name is None:
            unmapped += calls
            continue
        # statics are 'file.c:name'; inlined functions have no
        # standalone body in wasm-dis (their instructions are
        # already inside callers' static weights, so excluding
        # them here avoids double counting; calls still reported)
        w = weights.get(name.split(":")[-1], 0)
        if w == 0:
            unmapped += calls
            continue
        per_func[name] = {"calls": calls, "weight": w,
                          "executed": calls * w}
    total = sum(e["executed"] for e in per_func.values())
    top = sorted(per_func.items(), key=lambda kv: -kv[1]["executed"])
    return {"legacy_executed_instructions": total,
            "total_calls": sum(counts.values()),
            "unmapped_calls": unmapped,
            "functions_called": len(per_func),
            "top": [{"name": n, **e,
                     "share_pct": round(100 * e["executed"] / total, 3)
                     if total else 0} for n, e in top[:top_n]],
            "weights": weights, "per_func": per_func}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("--samples", type=int, default=10)
    r.add_argument("--seed", type=int, default=1337)
    r.add_argument("--demo", default="demo088-test1")
    r.add_argument("--repeat", type=int, default=1)
    r.add_argument("--freeze-baseline", action="store_true")
    args = ap.parse_args()

    runs = [run_once(args.samples, args.seed, args.demo)
            for _ in range(args.repeat)]
    if args.repeat > 1:
        identical = all(r == runs[0] for r in runs[1:])
        print(f"repeatability: {args.repeat} runs, entry counts "
              f"{'IDENTICAL' if identical else 'DIFFER'} "
              f"(total_calls={[sum(r.values()) for r in runs]})")
        if not identical:
            diff = [k for k in runs[0] if runs[0][k] != runs[1].get(k)]
            print("differing functions:", diff[:20])
            return 1
    rep = report(runs[0])
    baseline_file = ROOT / "loop" / "profile-baseline.json"
    baseline = (json.loads(baseline_file.read_text())
                if baseline_file.exists() else None)
    base_legacy = (rep["legacy_executed_instructions"]
                   if args.freeze_baseline or not baseline
                   else baseline["legacy_executed_instructions"])
    progress = 100 * (1 - rep["legacy_executed_instructions"] / base_legacy)
    coverage = {
        "legacy_instructions": rep["legacy_executed_instructions"],
        "ours_instructions": 0, "shim_instructions": 0,
        "baseline_legacy_instructions": base_legacy,
        "baseline_total_instructions": base_legacy,
        "method": "frozen-weight call counters, seeded demo, "
                  f"samples={args.samples} seed={args.seed}"}
    out = ROOT / "harness" / "out"
    out.mkdir(parents=True, exist_ok=True)
    (out / "coverage.json").write_text(json.dumps(coverage, indent=2))
    (out / "profile-report.json").write_text(json.dumps(
        {k: v for k, v in rep.items() if k not in ("weights", "per_func")},
        indent=2))
    print(f"legacy executed instructions (est): "
          f"{rep['legacy_executed_instructions']:,} "
          f"calls={rep['total_calls']:,} "
          f"functions={rep['functions_called']} "
          f"unmapped_calls={rep['unmapped_calls']}")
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
            "total_calls": rep["total_calls"],
            "top": rep["top"],
            "weights": rep["weights"],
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
