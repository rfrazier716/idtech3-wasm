#!/usr/bin/env python3
"""Corpus: run the fixed evaluation sessions (S1-S8) by hand.

  ./tools/corpus.py list
  ./tools/corpus.py verify [--ensure]
  ./tools/corpus.py run S1 [--dist dist] [--out DIR]
  ./tools/corpus.py run --all [--slots 2] [--fail-fast]
  ./tools/corpus.py record --all --i-know-this-moves-the-golden \\
      --reason "why the golden must move"

This is the developer-facing front door to harness/corpus/ (see its
README). The gate judges every candidate against the same locked
goldens; this tool runs the same sessions against the same goldens so
you can reproduce a gate corpus failure locally, one session at a
time, before pushing.

Shared code, not a second implementation: sessions run through
harness/corpus/session.py exactly as loop/evaluate.py's corpus step
invokes it, and goldens are ensured / re-recorded through
`python3 -m loop corpus verify|record` (loop/corpus.py
ensure_goldens / record_all). Tools must not import loop/ (see
tools/sanity.py), so those go through the loop CLI as a subprocess.
What lives here is only the developer surface: listing, a read-only
golden check, scheduling, and naming the first divergence on failure.

Exit codes: 0 = pass / clean, 1 = a session failed or goldens do not
match the lock, 2 = usage or setup error (nothing ran, or a record
was refused). Record refusals are exit 2: nothing was touched.
"""
import argparse
import ast
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
import tomllib
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
CORPUS_DIR = "harness/corpus"
PACK = "baseoa/harness.pk3"  # duplicate of loop/gate.py PACK
# Duplicate of loop/evaluate.py CORPUS_ORDER (keep in step): static
# longest-first guess, refined by corpus-times.json when the gate has
# measured wall times.
CORPUS_ORDER = ("ctf", "ffa", "lifecycle", "ffa-shouse", "netsched",
                "demo", "synthvm", "scenes")
# Playback comparison rules (harness/playback.py, harness/smoke.py):
# ledger floats within 1e-3, screenshots mean|diff| <= 2 and
# pixels>16 <= 2%. Summary floats: 1e-3 absolute and relative
# (network-schedule summary_difference). Semantic milestones: floats
# within 1e-3 (bot-match semantic_difference).
LEDGER_TOL = 1e-3
SHOT_MEAN_MAX = 2.0
SHOT_FRAC_MAX = 0.02


class SetupError(RuntimeError):
    """Usage/setup problem: exit 2, nothing ran."""


# ---------------------------------------------------------------- load

def load_corpus(root: Path) -> tuple[dict, dict | None]:
    """(corpus.toml, goldens.lock or None) of a checkout."""
    base = root / CORPUS_DIR
    try:
        corpus = tomllib.loads((base / "corpus.toml").read_text())
    except OSError as e:
        raise SetupError(f"cannot read {base / 'corpus.toml'}: {e}")
    lock_path = base / "goldens.lock"
    lock = None
    if lock_path.exists():
        try:
            lock = json.loads(lock_path.read_text())
        except (OSError, ValueError) as e:
            raise SetupError(f"cannot read {lock_path}: {e}")
    return corpus, lock


def _python(root: Path) -> str:
    """Same choice as loop/evaluate.py _python: the venv if present."""
    venv = root / ".venv" / "bin" / "python"
    return str(venv) if venv.exists() else sys.executable


def cache_root(root: Path) -> Path:
    """loop/.gate-cache of the main clone, also from a worktree.

    Duplicate of loop/corpus.py cache_root (tools must not import
    loop/), minus the mkdir: listing/verifying must not create it.
    """
    try:
        r = subprocess.run(
            ["git", "-C", str(root), "rev-parse",
             "--path-format=absolute", "--git-common-dir"],
            capture_output=True, text=True, timeout=30)
        if r.returncode == 0 and r.stdout.strip():
            return Path(r.stdout.strip()).parent / "loop" / ".gate-cache"
    except (OSError, subprocess.TimeoutExpired):
        pass
    return root / "loop" / ".gate-cache"


def golden_dir(root: Path, corpus: dict, session: str) -> Path:
    return (cache_root(root) / "corpus" /
            f"v{corpus['corpus_version']}" / session)


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fingerprint(golden: Path) -> dict:
    """{relative path: sha256} under a golden dir.

    Duplicate of loop/corpus.py fingerprint: console.log and
    meta.json are playback byproducts, not compared artifacts.
    """
    if not golden.is_dir():
        return {}
    skip = {"console.log", "meta.json"}
    return {f.relative_to(golden).as_posix(): sha256(f)
            for f in sorted(golden.rglob("*"))
            if f.is_file() and f.name not in skip}


def measured_times(root: Path) -> dict:
    """Gate-measured session wall times, if any (corpus-times.json)."""
    try:
        times = json.loads(
            (cache_root(root) / "corpus-times.json").read_text())
        return times if isinstance(times, dict) else {}
    except (OSError, ValueError):
        return {}


def session_rows(corpus: dict, lock: dict | None,
                 times: dict | None = None) -> list[dict]:
    """One row per session, S1..S8 order, for `list` (and tests)."""
    times = times or {}
    budgets = corpus.get("budgets", {})
    rows = []
    for name, spec in corpus.get("sessions", {}).items():
        files = sorted((lock or {}).get("sessions", {}).get(name, {}))
        rows.append({
            "id": spec.get("id", "?"),
            "name": name,
            "channels": list(spec.get("channels", [])),
            "replaces": list(spec.get("replaces", [])),
            "golden_source": spec.get("golden_source", "t0-reference"),
            "golden_files": files,
            # corpus.toml budgets the whole corpus, not a session;
            # the measured gate time is the per-session number.
            "budget_s": budgets.get("corpus"),
            "measured_s": times.get(name),
        })
    def key(row):
        m = re.fullmatch(r"S(\d+)", str(row["id"]))
        return (0, int(m.group(1))) if m else (1, row["name"])
    return sorted(rows, key=key)


def resolve_sessions(corpus: dict, wanted: list[str]) -> list[str]:
    """Session names from names or S-ids (S1, s1, demo), deduped."""
    by_id = {str(spec.get("id", "")).lower(): name
             for name, spec in corpus.get("sessions", {}).items()}
    out = []
    for w in wanted:
        name = w if w in corpus.get("sessions", {}) else by_id.get(w.lower())
        if name is None:
            known = ", ".join(
                f"{r['id']} {r['name']}" for r in session_rows(corpus, None))
            raise SetupError(f"no session {w!r}; known: {known}")
        if name not in out:
            out.append(name)
    return out


def order_longest_first(names: list[str], times: dict) -> list[str]:
    """Same estimate as loop/evaluate.py _corpus_order."""
    def estimate(name):
        if name in times:
            return times[name]
        if name in CORPUS_ORDER:
            return (len(CORPUS_ORDER) - CORPUS_ORDER.index(name)) * 60
        return 0
    return sorted(names, key=lambda n: -estimate(n))


# ---------------------------------------------------------------- list

def cmd_list(root: Path, as_json: bool, out) -> int:
    corpus, lock = load_corpus(root)
    rows = session_rows(corpus, lock, measured_times(root))
    if as_json:
        print(json.dumps({
            "corpus_version": corpus.get("corpus_version"),
            "budgets": corpus.get("budgets", {}),
            "lock": None if lock is None else {
                k: lock.get(k) for k in (
                    "corpus_version", "reference_commit",
                    "main_recorded_commit", "pack_sha256")},
            "sessions": rows,
        }, indent=2), file=out)
        return 0
    budgets = corpus.get("budgets", {})
    print(f"corpus_version {corpus.get('corpus_version')}  "
          f"budget: corpus {budgets.get('corpus')}s, "
          f"checks {budgets.get('checks')}s (whole-corpus, watched "
          f"not enforced per session)", file=out)
    if lock is None:
        print("goldens.lock: MISSING (operator must record; "
              "see harness/corpus/README.md)", file=out)
    else:
        print(f"goldens.lock: corpus_version {lock.get('corpus_version')}, "
              f"reference {str(lock.get('reference_commit'))[:12]}, "
              f"main recorded {str(lock.get('main_recorded_commit'))[:12]}, "
              f"pack sha256 {str(lock.get('pack_sha256'))[:12]}...",
              file=out)
    for r in rows:
        measured = (f", last gate run {r['measured_s']:.0f}s"
                    if isinstance(r["measured_s"], (int, float)) else "")
        print(f"\n{r['id']} {r['name']}{measured}", file=out)
        print(f"  channels: {', '.join(r['channels']) or '-'}", file=out)
        print(f"  replaces: {', '.join(r['replaces']) or '-'}", file=out)
        print(f"  golden_source: {r['golden_source']}", file=out)
        files = r["golden_files"]
        print(f"  golden files ({len(files)}): "
              f"{', '.join(files) if files else 'none in goldens.lock'}",
              file=out)
    return 0


# -------------------------------------------------------------- verify

def golden_problems(root: Path, corpus: dict, lock: dict | None,
                    sessions: list[str] | None = None) -> list[str]:
    """Every way the cached goldens disagree with goldens.lock.

    Read-only: unlike ensure_goldens this never re-records, so it can
    list all missing/mismatched files instead of stopping at the
    first. `verify --ensure` and `run` call the loop CLI to ensure.
    """
    if lock is None:
        return [f"no {CORPUS_DIR}/goldens.lock: operator must record "
                f"(./tools/corpus.py record --all "
                f"--i-know-this-moves-the-golden --reason \"...\")"]
    problems = []
    if lock.get("corpus_version") != corpus.get("corpus_version"):
        problems.append(
            f"goldens.lock is for corpus_version "
            f"{lock.get('corpus_version')}, corpus.toml says "
            f"{corpus.get('corpus_version')}")
    ref_path = root / "loop" / "reference.json"
    if ref_path.exists():
        try:
            ref = json.loads(ref_path.read_text())
            if lock.get("reference_commit") != ref.get("commit"):
                problems.append(
                    "goldens.lock was recorded from another reference "
                    "commit than loop/reference.json")
        except (OSError, ValueError):
            problems.append(f"cannot read {ref_path}")
    for name, spec in corpus.get("sessions", {}).items():
        if sessions is not None and name not in sessions:
            continue
        want = lock.get("sessions", {}).get(name)
        if not want:
            problems.append(f"{name}: not in goldens.lock")
            continue
        source = spec.get("golden_source", "t0-reference")
        if lock.get("golden_sources", {}).get(name, source) != source:
            problems.append(
                f"{name}: golden_source {source} in corpus.toml, "
                f"{lock['golden_sources'][name]} in goldens.lock")
        golden = golden_dir(root, corpus, name)
        got = fingerprint(golden)
        for f in sorted(set(want) - set(got)):
            problems.append(f"{name}: missing golden file {f} "
                            f"(expected in {golden})")
        for f in sorted(set(want) & set(got)):
            if want[f] != got[f]:
                problems.append(f"{name}: golden file {f} hash "
                                f"mismatch vs goldens.lock")
        for f in sorted(set(got) - set(want)):
            problems.append(f"{name}: unexpected file {f} in golden "
                            f"dir (not in goldens.lock)")
    return problems


def _loop_cli(root: Path, args: list[str]) -> int:
    """Run the loop CLI (ensure_goldens / record_all live there).

    Output streams to this terminal: recording is long browser work
    and must stay watched, never detached.
    """
    cmd = [_python(root), "-m", "loop", *args]
    print("$", " ".join(cmd[1:]), flush=True)
    return subprocess.call(cmd, cwd=root)


def cmd_verify(root: Path, ensure: bool, out, err) -> int:
    corpus, lock = load_corpus(root)
    problems = golden_problems(root, corpus, lock)
    if problems and ensure:
        print("goldens do not match goldens.lock; ensuring via the "
              "loop (t0 sessions re-record from the reference and "
              "must reproduce the lock; main-v2 sessions cannot be "
              "re-recorded there)...", file=out)
        code = _loop_cli(root, ["corpus", "verify"])
        if code != 0:
            print(f"ensure failed (exit {code}); problems before it:",
                  file=err)
            for p in problems:
                print(f"  {p}", file=err)
            return 1
        problems = golden_problems(root, corpus, lock)
    if problems:
        print("goldens do NOT match goldens.lock:", file=out)
        for p in problems:
            print(f"  {p}", file=out)
        print("Restore the gate cache, or run "
              "`./tools/corpus.py verify --ensure` (re-records only "
              "t0-reference sessions). Moving a golden on purpose is "
              "`record --all` with flag + reason; see "
              "harness/corpus/README.md.", file=out)
        return 1
    for r in session_rows(corpus, lock):
        print(f"{r['id']} {r['name']}: "
              f"{golden_dir(root, corpus, r['name'])} matches "
              f"goldens.lock ({len(r['golden_files'])} files)", file=out)
    print("verify: all goldens match goldens.lock", file=out)
    return 0


# ------------------------------------------------------- diff summary
#
# On failure, name the channel and the first divergence. Sources, in
# order of trust: candidate artifacts the session left in --out
# (demo ledger, traps/summary json) diffed against the golden here;
# then the check's own first-difference line in the session output
# (semantic_difference / summary_difference / golden-picture lines
# already name the first differing path or scene); then, honestly
# labelled, whatever FAIL/DIFFERENT lines the output has. The check
# owns the comparison rules; tolerances below mirror them so the
# first divergence named here is the one the check judged, not an
# earlier within-tolerance wobble.

def _short(value, limit=120) -> str:
    if isinstance(value, dict):
        text = f"{{{len(value)} keys}}"
    elif isinstance(value, list):
        text = f"[{len(value)} entries]"
    else:
        text = repr(value)
    return text if len(text) <= limit else text[:limit - 3] + "..."


def first_diff(golden, candidate, path="", rel_tol=False) -> str:
    """First differing key path, or "" if equal within tolerance.

    Floats: LEDGER_TOL absolute (ledger/semantic), plus relative
    when rel_tol (summary json). Ints/strings/bools exact. Dict key
    order is the golden file's order, so "first" is stable.
    """
    if isinstance(golden, dict) and isinstance(candidate, dict):
        for k in golden:
            if k not in candidate:
                return (f"{path}.{k}: golden {_short(golden[k])} != "
                        f"candidate <missing>")
            if (d := first_diff(golden[k], candidate[k],
                                 f"{path}.{k}", rel_tol)):
                return d
        for k in candidate:
            if k not in golden:
                return (f"{path}.{k}: golden <missing> != candidate "
                        f"{_short(candidate[k])}")
        return ""
    if isinstance(golden, list) and isinstance(candidate, list):
        for i, (x, y) in enumerate(zip(golden, candidate)):
            if (d := first_diff(x, y, f"{path}[{i}]", rel_tol)):
                return d
        if len(golden) != len(candidate):
            return (f"{path}: golden {len(golden)} entries != "
                    f"candidate {len(candidate)} entries")
        return ""
    if (isinstance(golden, (int, float)) and not isinstance(golden, bool)
            and isinstance(candidate, (int, float))
            and not isinstance(candidate, bool)
            and (isinstance(golden, float)
                 or isinstance(candidate, float))):
        tol = LEDGER_TOL + (LEDGER_TOL * abs(golden) if rel_tol else 0)
        return "" if abs(golden - candidate) <= tol else \
            f"{path}: golden {golden} != candidate {candidate}"
    return "" if golden == candidate else \
        f"{path}: golden {_short(golden)} != candidate {_short(candidate)}"


def _ledger_diff(golden_dir: Path, out_dir: Path) -> list[str]:
    """Demo: first differing ledger event (frame + field), by channel."""
    golden_file = golden_dir / "ledger.jsonl"
    candidate_file = next(
        (p for p in (out_dir / "candidate" / "ledger.jsonl",
                     out_dir / "ledger.jsonl") if p.is_file()), None)
    if not golden_file.is_file() or candidate_file is None:
        return []
    try:
        golden = [json.loads(l) for l in
                  golden_file.read_text().splitlines() if l.strip()]
        candidate = [json.loads(l) for l in
                     candidate_file.read_text().splitlines() if l.strip()]
    except (OSError, ValueError):
        return []
    for i, (g, c) in enumerate(zip(golden, candidate)):
        if (d := first_diff(g, c)):
            channel = g.get("type") or c.get("type") or "ledger"
            return [f"[{channel}] first divergence at ledger event "
                    f"{i} (frame golden {g.get('frame')} vs candidate "
                    f"{c.get('frame')}), field{d} "
                    f"(candidate artifact {candidate_file})"]
    if len(golden) != len(candidate):
        longer = golden if len(golden) > len(candidate) else candidate
        extra = longer[min(len(golden), len(candidate))]
        return [f"[{extra.get('type', 'ledger')}] ledger length: "
                f"golden {len(golden)} events != candidate "
                f"{len(candidate)} events; first extra event is "
                f"type {extra.get('type')} at frame "
                f"{extra.get('frame')}"]
    return []


def _artifact_json_diffs(session: str, golden_dir: Path,
                         out_dir: Path) -> list[str]:
    """Candidate summary/golden json left in --out, vs the golden.

    Only some steps leave one (ffa's traps summary does; the summary
    checks compare in memory and print the diff instead, which the
    output parser below picks up). Scenes' golden.json is reduced
    pictures: compare scene names/marks only, never dump pictures.
    """
    lines = []
    if not golden_dir.is_dir() or not out_dir.is_dir():
        return lines
    for golden_file in sorted(golden_dir.glob("*.json")):
        candidates = [p for p in sorted(out_dir.rglob(golden_file.name))
                      if golden_dir not in p.parents]
        if not candidates:
            continue
        try:
            golden = json.loads(golden_file.read_text())
            candidate = json.loads(candidates[0].read_text())
        except (OSError, ValueError):
            continue
        if session == "scenes" and isinstance(golden, dict) \
                and "scenes" in golden:
            g_scenes = golden.get("scenes", {})
            c_scenes = candidate.get("scenes", {}) \
                if isinstance(candidate, dict) else {}
            for name in sorted(set(g_scenes) | set(c_scenes)):
                g, c = g_scenes.get(name), c_scenes.get(name)
                if g is None or c is None:
                    lines.append(f"[pictures] scene {name}: present "
                                 f"in {'golden only' if c is None else 'candidate only'}")
                    break
                if g.get("marks") != c.get("marks"):
                    lines.append(f"[pictures] first differing scene "
                                 f"{name}: marks golden "
                                 f"{g.get('marks')} != candidate "
                                 f"{c.get('marks')}")
                    break
                if g.get("picture") != c.get("picture"):
                    lines.append(f"[pictures] first differing scene "
                                 f"{name}: reduced picture bytes "
                                 f"differ (perceptual numbers are in "
                                 f"the session output)")
                    break
            continue
        rel = golden_file.name.endswith("-summary.json")
        if (d := first_diff(golden, candidate, rel_tol=rel)):
            channel = _channel_for(session, golden_file.name, d)
            lines.append(f"[{channel}] first divergence in "
                         f"{golden_file.name}{d} (candidate artifact "
                         f"{candidates[0]})")
    return lines


def _channel_for(session: str, step: str, path: str) -> str:
    """Channel a divergence belongs to, inferred from step + path.

    Checks name the differing path/scene but not always the corpus
    channel; this mapping is a heuristic over the channels in
    corpus.toml, and the path itself is always printed alongside.
    """
    text = f"{step} {path}".lower()
    if session == "scenes" or "picture" in text:
        return "pictures"
    if "qvm-traps" in text or "traps" in text:
        return "game-trap-trace"
    if "qvm-opcodes" in text:
        return "opcode-results"
    if "virtual-clock" in text:
        return "clock-trace"
    if session == "netsched":
        return "prediction-misses" if "miss" in text \
            else "decoded-snapshots"
    if "flag" in text:
        return "flag-events"
    if "configstring" in text:
        return "configstrings"
    if "goal" in text:
        return "bot-goals"
    if "packet" in text or ".pkt" in text or ".net" in text:
        return "packets"
    if "cmd" in text or "usercmd" in text:
        return "usercmds"
    if "score" in text:
        return "scores"
    if session == "lifecycle":
        return "server-events"
    if session in ("ffa", "ffa-shouse", "ctf"):
        return "entities"
    return session


def _output_diffs(session: str, output: str,
                  have_artifact: bool) -> list[str]:
    """First-divergence lines the checks themselves printed."""
    lines, step = [], session
    for raw in output.splitlines():
        line = raw.strip()
        m = re.search(r"(?:checks|oracles)/([\w-]+)/\w+\.py", line)
        if line.startswith("$") and m:
            step = m.group(1)
            continue
        m = re.search(r"(?:golden match|summary golden):\s*"
                      r"DIFFERENT\s*(.+)", line)
        if m:
            channel = _channel_for(session, step, m.group(1))
            lines.append(f"[{channel}] first divergence ({step}): "
                         f"{m.group(1)}")
            continue
        m = re.search(r"not the golden picture,\s*([^:]+):\s*(.+)", line)
        if m:
            lines.append(f"[pictures] first differing scene "
                         f"{m.group(1)}: {m.group(2)}")
            continue
        m = re.search(r"not the summary golden:\s*(\{.*\})\s*!=\s*"
                      r"(\{.*\})\s*$", line)
        if m:
            try:
                want, got = ast.literal_eval(m.group(1)), \
                    ast.literal_eval(m.group(2))
            except (SyntaxError, ValueError):
                want = got = None
            if isinstance(want, dict) and isinstance(got, dict) \
                    and (d := first_diff(want, got, rel_tol=True)):
                channel = _channel_for(session, step, d)
                lines.append(f"[{channel}] first divergence in "
                             f"summary ({step}){d} "
                             f"(from session output; the check "
                             f"writes no candidate summary)")
            continue
        m = re.search(r"summary differs in ([^:]+): golden (.+) != "
                      r"candidate (.+)", line)
        if m and not have_artifact:
            lines.append(f"[game-trap-trace] first divergence in "
                         f"qvm-traps game summary key {m.group(1)}: "
                         f"golden {m.group(2)} != candidate "
                         f"{m.group(3)}")
            continue
        m = re.match(r"(\S+\.jpg): mean\|diff\| ([\d.]+), "
                     r"pixels>16 ([\d.]+)", line)
        if m and (float(m.group(2)) > SHOT_MEAN_MAX
                  or float(m.group(3)) > SHOT_FRAC_MAX):
            if not any("[screenshots]" in l for l in lines):
                lines.append(f"[screenshots] first differing "
                             f"screenshot {m.group(1)}: mean|diff| "
                             f"{m.group(2)} (max {SHOT_MEAN_MAX}), "
                             f"pixels>16 {m.group(3)} "
                             f"(max {SHOT_FRAC_MAX})")
            continue
        m = re.match(r"(\S+\.jpg): size mismatch", line)
        if m:
            lines.append(f"[screenshots] screenshot {m.group(1)}: "
                         f"size mismatch vs golden")
            continue
        m = re.search(r"screenshot pairs:.*|count mismatch: (\d+) vs "
                      r"(\d+)", line)
        if m and m.group(1):
            lines.append(f"[screenshots] screenshot count: golden "
                         f"{m.group(1)} vs candidate {m.group(2)}")
    return lines


def summarize_diff(session: str, golden_dir: Path, out_dir: Path,
                   output: str) -> list[str]:
    """Per-channel first-divergence lines for a failed session.

    Artifact diffs first, then the check's own first-difference
    output; if neither exists, the FAIL/DIFFERENT output lines,
    labelled as output-only so nobody mistakes them for a diff.
    """
    lines = _ledger_diff(golden_dir, out_dir) if session == "demo" \
        else []
    artifact = _artifact_json_diffs(session, golden_dir, out_dir)
    lines += artifact
    for line in _output_diffs(session, output, bool(artifact)):
        # The demo ledger artifact already named state/sound; the
        # playback output repeats it. Screenshots only exist there.
        if session == "demo" and lines and "[screenshots]" not in line:
            continue
        if line not in lines:
            lines.append(line)
    if lines:
        return lines
    fallback = []
    for raw in output.splitlines():
        line = raw.strip()
        if re.search(r"\bFAIL\b|DIFFERENT|differs|mismatch|"
                     r"not the golden|no golden|Traceback", line) \
                and line not in fallback:
            fallback.append(line)
        if len(fallback) >= 5:
            break
    if fallback:
        return ["(output only: no candidate artifact or "
                "first-difference line to diff; session output said:)"] \
            + [f"  {l}" for l in fallback]
    return ["(no divergence line found in session output; "
            "see the session log)"]


# ----------------------------------------------------------------- run

def _run_session(root: Path, session: str, dist: Path, golden: Path,
                 out_dir: Path, log: Path, timeout: int) -> int:
    """One session.py run, exactly as loop/evaluate.py invokes it.

    Output goes to the log file as it runs (tail -f it); on timeout
    the whole process group goes (browsers, xvfb), exit 124, same
    as evaluate's _run.
    """
    cmd = [_python(root), str(root / CORPUS_DIR / "session.py"), "run",
           "--session", session, "--dist", str(dist),
           "--golden", str(golden), "--out", str(out_dir)]
    log.parent.mkdir(parents=True, exist_ok=True)
    with open(log, "w") as fh:
        fh.write("$ " + " ".join(cmd) + "\n")
        fh.flush()
        p = subprocess.Popen(cmd, cwd=root, stdout=fh,
                             stderr=subprocess.STDOUT, text=True,
                             start_new_session=True)
        try:
            return p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            p.wait()
            with open(log, "a") as fh2:
                fh2.write(f"\nTIMEOUT after {timeout}s\n")
            return 124


def run_sessions(root: Path, corpus: dict, names: list[str],
                 dist: Path, out_base: Path, slots: int,
                 timeout: int, fail_fast: bool, out,
                 runner=None) -> int:
    """Run sessions (longest first, `slots` at a time); 0/1."""
    runner = runner or _run_session
    order = order_longest_first(names, measured_times(root))
    results, lock = {}, threading.Lock()
    pending, failed = list(order), threading.Event()

    def worker():
        while True:
            with lock:
                if not pending or (fail_fast and failed.is_set()):
                    return
                session = pending.pop(0)
            out_dir = out_base / session
            log = out_base / f"{session}.log"
            shutil.rmtree(out_dir, ignore_errors=True)
            golden = golden_dir(root, corpus, session)
            with lock:
                print(f"running {session} (log {log})", file=out,
                      flush=True)
            t0 = time.monotonic()
            try:
                code = runner(root, session, dist, golden, out_dir,
                              log, timeout)
            except Exception as e:  # a crashing session fails, not us
                code = 2
                log.parent.mkdir(parents=True, exist_ok=True)
                log.write_text(f"{type(e).__name__}: {e}\n")
            dur = time.monotonic() - t0
            output = log.read_text(errors="replace") \
                if log.exists() else ""
            diff = summarize_diff(session, golden, out_dir, output) \
                if code != 0 else []
            with lock:
                results[session] = (code, dur, diff, log)
                print(f"{session}: "
                      f"{'pass' if code == 0 else f'FAIL exit {code}'}"
                      f" ({dur:.0f}s)", file=out, flush=True)
                for line in diff:
                    print(f"  {line}", file=out, flush=True)
            if code != 0:
                failed.set()

    threads = [threading.Thread(target=worker, daemon=True)
               for _ in range(max(1, min(slots, len(order))))]
    for t in threads:
        t.start()
    for t in threads:
        t.join()

    rows = {r["name"]: r for r in session_rows(corpus, None)}
    print(f"\ncorpus summary ({len(results)} of {len(order)} run, "
          f"{slots} at a time; out {out_base})", file=out)
    for name in sorted(order, key=lambda n: rows[n]["id"]):
        if name not in results:
            print(f"  {rows[name]['id']} {name}: not run "
                  f"(--fail-fast stopped after a failure)", file=out)
            continue
        code, dur, diff, log = results[name]
        print(f"  {rows[name]['id']} {name}: "
              f"{'pass' if code == 0 else f'FAIL exit {code}'} "
              f"({dur:.0f}s) log {log}", file=out)
        for line in diff:
            print(f"    {line}", file=out)
    return 1 if any(c != 0 for c, *_ in results.values()) \
        or len(results) != len(order) else 0


def cmd_run(root: Path, args, out, err) -> int:
    corpus, lock = load_corpus(root)
    if args.all and args.sessions:
        raise SetupError("run takes SESSION... or --all, not both")
    if not args.all and not args.sessions:
        raise SetupError("run needs a SESSION (name or S-id, e.g. S1 "
                         "or demo) or --all; see `list`")
    names = list(corpus.get("sessions", {})) if args.all \
        else resolve_sessions(corpus, args.sessions)
    if args.slots < 1:
        raise SetupError("--slots must be at least 1")
    dist = (args.dist if args.dist.is_absolute()
            else Path.cwd() / args.dist).resolve() \
        if args.dist else root / "dist-debug"
    if not (dist / "ioquake3.wasm").is_file():
        raise SetupError(f"no build in {dist} (ioquake3.wasm "
                         f"missing); run ./tools/build.sh first, or "
                         f"pass --dist")
    pack = dist / PACK
    if not pack.is_file():
        raise SetupError(f"no harness pack in {dist} ({PACK} "
                         f"missing); run ./tools/fetch-assets.sh && "
                         f"python3 tools/make-harness-pack.py")
    if lock is not None and lock.get("pack_sha256") \
            and sha256(pack) != lock["pack_sha256"]:
        raise SetupError(
            f"the pack in {dist} is not the one the goldens were "
            f"recorded with (goldens.lock pack_sha256); the gate "
            f"refuses this too. Rebuild the harness pack from the "
            f"pinned assets, or move the golden deliberately "
            f"(record --all with flag + reason).")
    problems = golden_problems(root, corpus, lock, sessions=names)
    if problems:
        print("goldens do not match goldens.lock; ensuring via the "
              "loop before running...", file=out)
        for p in problems:
            print(f"  {p}", file=out)
        code = _loop_cli(root, ["corpus", "verify"])
        problems = golden_problems(root, corpus, lock, sessions=names)
        if code != 0 or problems:
            for p in problems:
                print(f"  {p}", file=err)
            raise SetupError(
                "goldens unavailable (see above); "
                "`./tools/corpus.py verify` lists what is missing. "
                "main-v2 goldens cannot be re-recorded from the t0 "
                "reference: restore the gate cache or move the "
                "golden deliberately (record --all).")
    out_base = (args.out if args.out.is_absolute()
                else Path.cwd() / args.out).resolve() \
        if args.out else root / "harness" / "out" / "corpus"
    cache = cache_root(root).resolve()
    if out_base in (root, root.parent, Path.home()) \
            or cache in out_base.parents or out_base == cache:
        raise SetupError(f"refusing --out {out_base}: session "
                         f"subdirs there are cleaned before each run")
    out_base.mkdir(parents=True, exist_ok=True)
    return run_sessions(root, corpus, names, dist, out_base,
                        args.slots, args.timeout, args.fail_fast, out)


# -------------------------------------------------------------- record

def cmd_record(root: Path, args, out, err) -> int:
    """Move the golden: whole-corpus only, flag + reason required.

    Per-session record is refused, deliberately: goldens.lock is a
    whole-corpus lock (one corpus_version, one reference/pack pin,
    every session's hashes), and loop/corpus.py record_all records
    every session twice and refuses a lock that does not repeat.
    Re-recording one session would silently mix recording dates and
    sources inside one version. If one session's golden must move,
    the corpus moves: bump corpus_version if corpus.toml changed,
    record --all, and say why in --reason and the commit message.
    corpus_version is never bumped for you here.
    """
    corpus, _lock = load_corpus(root)
    missing = []
    if not args.i_know_this_moves_the_golden:
        missing.append("--i-know-this-moves-the-golden")
    if not (args.reason or "").strip():
        missing.append("--reason \"why the golden must move\"")
    if missing:
        print("record refused: re-recording moves the golden every "
              "candidate is judged against, so it needs "
              + " and ".join(missing) + ".\n"
              "Nothing was touched. If a session is failing, that "
              "is the corpus doing its job: fix the candidate, or "
              "if the golden itself is wrong, record --all with "
              "the flag and a reason that will go in the commit "
              "message.", file=err)
        return 2
    if args.sessions and not args.all:
        print("record refused: per-session record is not supported. "
              "goldens.lock locks the whole corpus at one "
              "corpus_version (reference, pack, every session), so "
              "moving one session inside it would mix recording "
              "dates/sources under one version. Record --all "
              "instead; the reason covers why.", file=err)
        return 2
    if not args.all:
        print("record refused: pass --all (whole corpus; see above) "
              "with the flag and --reason.", file=err)
        return 2
    dist = root / "dist"
    if not (dist / "ioquake3.wasm").is_file() \
            or not (dist / PACK).is_file():
        raise SetupError(
            f"record needs a current build in {dist} (wasm + "
            f"{PACK}): S1 records from the frozen reference, "
            f"S2-S8 from this dist. Build main first "
            f"(./tools/build.sh, harness pack).")
    print(f"Moving the golden for corpus_version "
          f"{corpus.get('corpus_version')} (not bumped for you: if "
          f"corpus.toml changed, bump it first and commit it with "
          f"the new lock).\nReason: {args.reason.strip()}\n"
          f"Recording every session twice via the loop "
          f"(record_all refuses a lock that does not repeat)...",
          file=out, flush=True)
    code = _loop_cli(root, ["corpus", "record"])
    if code != 0:
        print(f"record failed (exit {code}); goldens.lock may be "
              f"unchanged or partial in the cache - run "
              f"`./tools/corpus.py verify` before trusting it.",
              file=err)
        return 1
    print(f"\nRecorded. Reason: {args.reason.strip()}\n"
          f"Now: verify current main passes the new corpus "
          f"(./tools/corpus.py run --all), then commit "
          f"harness/corpus/corpus.toml + harness/corpus/goldens.lock "
          f"together with the reason in the commit message. The "
          f"golden files themselves stay in the gate cache "
          f"(gitignored), never committed.", file=out)
    return 0


# ---------------------------------------------------------------- main

def main(argv=None, out=sys.stdout, err=sys.stderr) -> int:
    ap = argparse.ArgumentParser(
        prog="corpus.py", description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--root", type=Path, default=SCRIPT_DIR.parent,
                        help="checkout to judge (default: this repo)")

    p = sub.add_parser("list", parents=[common],
                       help="sessions S1-S8: channels, replaces, "
                            "golden source/files, budget")
    p.add_argument("--json", action="store_true",
                   help="machine-readable list")

    p = sub.add_parser("verify", parents=[common],
                       help="cached goldens match goldens.lock? "
                            "(read-only; lists missing/mismatched)")
    p.add_argument("--ensure", action="store_true",
                   help="if they do not match, ensure via the loop "
                        "(re-records t0 sessions from the reference; "
                        "main-v2 cannot be restored that way)")

    p = sub.add_parser("run", parents=[common],
                       help="run session(s) against the locked "
                            "goldens, like the gate")
    p.add_argument("sessions", nargs="*", metavar="SESSION",
                   help="session name or S-id (demo, S1, ...)")
    p.add_argument("--all", action="store_true",
                   help="every session, longest first")
    p.add_argument("--dist", type=Path,
                   help="candidate build (default: dist/)")
    p.add_argument("--out", type=Path,
                   help="candidate artifacts + logs "
                        "(default: harness/out/corpus; each "
                        "session subdir is cleaned before its run)")
    p.add_argument("--slots", type=int, default=2,
                   help="sessions at a time (default: 2, as the gate)")
    p.add_argument("--timeout", type=int, default=900,
                   help="per-session timeout seconds (default: 900)")
    p.add_argument("--fail-fast", action="store_true",
                   help="stop starting sessions after the first "
                        "failure (default: run all requested)")

    p = sub.add_parser("record", parents=[common],
                       help="OPERATOR: move the golden (whole corpus "
                            "only; flag + reason required)")
    p.add_argument("sessions", nargs="*", metavar="SESSION",
                   help="refused: record is whole-corpus only")
    p.add_argument("--all", action="store_true",
                   help="record every session and rewrite goldens.lock")
    p.add_argument("--i-know-this-moves-the-golden",
                   action="store_true",
                   help="explicit acknowledgement that this moves "
                        "the golden candidates are judged against")
    p.add_argument("--reason",
                   help="why the golden must move (required, "
                        "non-empty; put it in the commit message too)")

    args = ap.parse_args(argv)
    root = args.root.resolve()
    try:
        if args.cmd == "list":
            return cmd_list(root, args.json, out)
        if args.cmd == "verify":
            return cmd_verify(root, args.ensure, out, err)
        if args.cmd == "run":
            return cmd_run(root, args, out, err)
        if args.cmd == "record":
            return cmd_record(root, args, out, err)
    except SetupError as e:
        print(f"corpus: {e}", file=err)
        return 2
    return 2


if __name__ == "__main__":
    sys.exit(main())
