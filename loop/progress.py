"""Progress metric: how much of the engine is ours yet?

Headline number Ryan wants: percentage of demo-run executed code
that is ours (Rust/shim) vs legacy C. It should climb per merged
attempt. Two numbers, never conflated:

MEASURED (dynamic) -- the real metric, once instrumentation
exists. Headline is LEGACY ELIMINATION against a FIXED baseline,
not share of current CPU time:

  progress% = 100 * (1 - legacy_cpu_current / legacy_cpu_baseline)

both measured on the same seeded demo. Why not walltime share
(ours_time / total_time)? That denominator moves: inefficient new
code inflates its own share, so the metric would reward making
Rust slower. With a fixed baseline denominator, progress only
rises when legacy code actually stops executing; slow new code
shows up where it belongs, in the secondary perf ratio
(total_time / baseline_total_time), never in the headline. Same
logic for instruction counters: legacy instructions now vs legacy
instructions at baseline.

Scope, explicitly: engine-side execution during the seeded demo.
QVM guest bytecode (game/cgame/ui) is EXCLUDED: it is content, not
engine, and stays QVM forever by design. Harness/web/JS host code
excluded too. Classification by origin: legacy = engine/ C,
ours = rust/, shim = binder/glue (reported separately so shim
bloat is visible). An instrumented build writes
harness/out/coverage.json:
  {"legacy_cpu_ms": N, "ours_cpu_ms": N, "shim_cpu_ms": N,
   "baseline_legacy_cpu_ms": N, "baseline_total_cpu_ms": N,
   "qvm_cpu_ms_excluded": N}
(or the *_instructions equivalents). Baseline is recorded once
from the all-legacy engine and never rebaselined silently; a
rebaseline is a deliberate, documented event. Until a build emits
that file, measured_pct is null. We do not fabricate it.

PROXY (static, available today) -- lines of code by origin over the
same denominator scope: legacy = engine/code/**/*.{c,h},
ours = rust/**/*.rs, shim = binder/**/*.rs + lines in engine/
marked `idtech3-wasm:` (our patches to legacy). LOC share is a
weak proxy for execution share (hot loops vs cold init code), so
it is always labeled proxy. Baseline today: ~0% ours, which is
the honest starting point. Behaviors substituted (of 12 in the
behavior tree) is the coarsest secondary signal, recorded when an
attempt summary names one; not computed here.

Recorded per attempt in the progress table; `python3 -m loop
progress` writes loop/progress.csv + loop/progress.svg (gitignored,
regenerated) and prints the trend.
"""
import csv
import json
from pathlib import Path


def _loc(path: Path) -> int:
    try:
        return sum(1 for line in path.read_text(errors="ignore")
                   .splitlines() if line.strip())
    except OSError:
        return 0


def static_proxy(root: Path) -> dict:
    legacy = ours = shim = 0
    engine = root / "engine" / "code"
    if engine.exists():
        for p in engine.rglob("*"):
            if p.suffix in (".c", ".h") and p.is_file():
                legacy += _loc(p)
                try:
                    shim += sum(1 for line in
                                p.read_text(errors="ignore").splitlines()
                                if "idtech3-wasm:" in line)
                except OSError:
                    pass
    rust = root / "rust"
    if rust.exists():
        ours = sum(_loc(p) for p in rust.rglob("*.rs"))
    binder = root / "binder"
    if binder.exists():
        shim += sum(_loc(p) for p in binder.rglob("*.rs"))
    total = legacy + ours + shim
    # Ryan 2026-12-23: headline is legacy C still linked; shim/binder
    # is debt, never progress. proxy_pct counts only ours; debt_pct
    # reports shim share separately so scaffolding stays visible.
    return {"legacy_loc": legacy, "ours_loc": ours, "shim_loc": shim,
            "proxy_pct": round(100.0 * ours / total, 3)
            if total else 0.0,
            "debt_pct": round(100.0 * shim / total, 3)
            if total else 0.0}


def measured(root: Path):
    """Legacy-elimination vs fixed baseline, or None if uninstrumented.

    Headline measured_pct = 100*(1 - legacy_now/legacy_baseline).
    Secondary: ours_share_pct (share of current engine CPU; diagnostic
    only, gameable by slow code) and perf_ratio (total now / total
    baseline; >1 means we made it slower)."""
    cov = root / "harness" / "out" / "coverage.json"
    if not cov.exists():
        return None
    try:
        d = json.loads(cov.read_text())
        unit = "cpu_ms" if "legacy_cpu_ms" in d else "instructions"
        legacy = float(d[f"legacy_{unit}"])
        ours = float(d.get(f"ours_{unit}", 0))
        shim = float(d.get(f"shim_{unit}", 0))
        base_legacy = float(d[f"baseline_legacy_{unit}"])
        base_total = float(d.get(f"baseline_total_{unit}", base_legacy))
    except (ValueError, KeyError, TypeError):
        return None
    if base_legacy <= 0:
        return None
    total = legacy + ours + shim  # QVM guest excluded by design
    return {"measured_pct": round(100.0 * (1 - legacy / base_legacy), 3),
            "ours_share_pct": round(100.0 * ours / total, 3)
            if total else 0.0,
            "perf_ratio": round(total / base_total, 4) if base_total else None}


def measure(root: Path) -> dict:
    m = measured(root)
    p = static_proxy(root)
    return {**p, "measured_pct": m["measured_pct"] if m else None,
            "ours_share_pct": m["ours_share_pct"] if m else None,
            "perf_ratio": m["perf_ratio"] if m else None,
            "method": "measured+proxy" if m else "proxy-only"}


def write_chart(rows, csv_path: Path, svg_path: Path):
    """rows: dicts with attempt_id, recorded_at, proxy_pct, measured_pct."""
    with open(csv_path, "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["attempt_id", "recorded_at", "proxy_pct",
                    "measured_pct"])
        for r in rows:
            w.writerow([r["attempt_id"], r["recorded_at"], r["proxy_pct"],
                        "" if r["measured_pct"] is None
                        else r["measured_pct"]])
    width, height, pad = 720, 320, 48
    def pts(key):
        vals = [(i, r[key]) for i, r in enumerate(rows)
                if r[key] is not None]
        if not vals:
            return ""
        n = max(len(rows) - 1, 1)
        return " ".join(
            f"{pad + i * (width - 2 * pad) / n:.1f},"
            f"{height - pad - v * (height - 2 * pad) / 100:.1f}"
            for i, v in vals)
    svg = f"""<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">
<rect width="100%" height="100%" fill="white"/>
<text x="{pad}" y="24" font-family="sans-serif" font-size="15">Legacy engine execution eliminated vs baseline (%) per attempt</text>
<line x1="{pad}" y1="{height-pad}" x2="{width-pad}" y2="{height-pad}" stroke="#999"/>
<line x1="{pad}" y1="{pad}" x2="{pad}" y2="{height-pad}" stroke="#999"/>
<text x="8" y="{pad+4}" font-family="sans-serif" font-size="11">100</text>
<text x="20" y="{height-pad+4}" font-family="sans-serif" font-size="11">0</text>
<polyline fill="none" stroke="#888" stroke-dasharray="5,4" stroke-width="2" points="{pts('proxy_pct')}"/>
<polyline fill="none" stroke="#1f6f43" stroke-width="2.5" points="{pts('measured_pct')}"/>
<text x="{pad}" y="{height-12}" font-family="sans-serif" font-size="11" fill="#888">- - static LOC proxy</text>
<text x="{pad+170}" y="{height-12}" font-family="sans-serif" font-size="11" fill="#1f6f43">— measured legacy elimination (QVM guest excluded)</text>
</svg>
"""
    svg_path.write_text(svg)
