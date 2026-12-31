#!/usr/bin/env python3
"""Record gameplay videos from the end-to-end scenarios.

Runs the idt3-e2e scenarios (OpenArena and push-cube by default,
core journeys with --journeys) with Playwright video recording,
shrinks each webm, and writes a manifest, a pull-request-ready
README table, and a WebVTT caption sidecar per video carrying the
scenario title and each check at its timestamp.

    .venv/bin/python harness/e2e/record_videos.py [--journeys]
        [--only NAME ...] [--merge] [--out DIR]

Output defaults to harness/out/videos/. A crashed or failed run
never passes off a stale video: run directories are cleared first
unless --merge resumes a partial set.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GAMES = ("openarena", "push-cube")


def ffmpeg() -> str | None:
    found = shutil.which("ffmpeg")
    if found:
        return found
    # Playwright's bundled ffmpeg: VP9/PNG only, no filters.
    cache = Path.home() / ".cache" / "ms-playwright"
    for cand in sorted(cache.glob("ffmpeg-*/ffmpeg-*")):
        if cand.is_file() and os.access(cand, os.X_OK):
            return str(cand)
    return None


def shrink(src: Path, dst: Path) -> None:
    """Re-encode smaller (VP9, capped size/rate); keep the smaller."""
    tool = ffmpeg()
    if tool is None:
        shutil.copyfile(src, dst)
        return
    tmp = dst.with_suffix(".tmp.webm")
    cmd = [tool, "-y", "-i", str(src), "-c:v", "libvpx-vp9",
           "-crf", "34", "-b:v", "0", "-deadline", "realtime",
           "-cpu-used", "8", "-row-mt", "1", "-an"]
    if shutil.which("ffmpeg"):
        cmd += ["-vf", "scale='min(1280,iw)':-2", "-r", "30"]
    cmd.append(str(tmp))
    done = subprocess.run(cmd, capture_output=True)
    if done.returncode == 0 and tmp.exists() and \
            tmp.stat().st_size < src.stat().st_size:
        tmp.replace(dst)
    else:
        tmp.unlink(missing_ok=True)
        shutil.copyfile(src, dst)


def duration(path: Path) -> float:
    probe = shutil.which("ffprobe")
    if probe:
        out = subprocess.run(
            [probe, "-v", "quiet", "-show_entries", "format=duration",
             "-of", "csv=p=0", str(path)], capture_output=True,
            text=True)
        try:
            return round(float(out.stdout.strip()), 1)
        except ValueError:
            pass
    return 0.0


def stamp(seconds: float) -> str:
    seconds = max(0.0, seconds)
    return (f"{int(seconds // 3600):02d}:"
            f"{int(seconds % 3600 // 60):02d}:"
            f"{seconds % 60:06.3f}")


def write_vtt(path: Path, title: str, checks: list[dict],
              length: float) -> None:
    lines = ["WEBVTT", "",
             f"00:00:00.000 --> {stamp(min(3.0, length or 3.0))}",
             title, ""]
    for check in checks:
        t = float(check.get("t", 0))
        if length:
            t = min(t, max(0.0, length - 0.5))
        mark = "pass" if check.get("ok") else "FAIL"
        lines += [f"{stamp(t)} --> {stamp(t + 2.5)}",
                  f"[{mark}] {check.get('check', '')}", ""]
    path.write_text("\n".join(lines))


def collect(raw: Path, out: Path, results_by_dir: dict) -> list[dict]:
    entries = []
    for webm in sorted(raw.rglob("*.webm")):
        rel = webm.relative_to(raw)
        scenario = rel.parts[0]
        suffix = "-".join(rel.parts[1:-1])
        name = scenario + (f"-{suffix}" if suffix else "")
        dst = out / f"{name}.webm"
        shrink(webm, dst)
        length = duration(dst)
        checks = results_by_dir.get(scenario, [])
        write_vtt(out / f"{name}.vtt", name, checks, length)
        entries.append({
            "name": name, "file": dst.name, "captions": f"{name}.vtt",
            "bytes": dst.stat().st_size, "seconds": length,
            "checks": checks,
            "passed": bool(checks) and all(c.get("ok") for c in checks),
        })
        print(f"  {dst.name}: {dst.stat().st_size} bytes, {length}s")
    return entries


def run(cmd: list[str], env: dict) -> int:
    print("+", " ".join(cmd), flush=True)
    return subprocess.call(cmd, cwd=ROOT, env=env)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--journeys", action="store_true",
                    help="also record the 10 core journeys")
    ap.add_argument("--only", nargs="*", default=None,
                    help="only these scenario names")
    ap.add_argument("--merge", action="store_true",
                    help="resume: keep existing videos, add missing")
    ap.add_argument("--out", default=str(ROOT / "harness/out/videos"))
    ap.add_argument("--collect-only", action="store_true",
                    help="skip recording; collect raw/ already recorded")
    args = ap.parse_args()

    out = Path(args.out)
    raw = out / "raw"
    if args.collect_only:
        args.merge = True
    if not args.merge:
        shutil.rmtree(out, ignore_errors=True)
    raw.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "TMPDIR": str(ROOT / "harness/out/tmp")}
    Path(env["TMPDIR"]).mkdir(parents=True, exist_ok=True)
    python = sys.executable
    failures = []

    for game in () if args.collect_only else GAMES:
        cmd = [python, "-m", "idt3e2e", f"harness/e2e/games/{game}",
               "--video", str(raw)]
        if args.only:
            cmd += args.only
        if run(cmd, env) != 0:
            failures.append(game)
    if args.journeys and not args.collect_only:
        cmd = [python, "harness/e2e/journey.py", "--journeys",
               "--video"]
        if run(cmd, env) != 0:
            failures.append("journeys")
        # journey.py records to harness/out/e2e/<name>-800x600@1/video/
        for webm in (ROOT / "harness/out/e2e").glob("*/video/*.webm"):
            name = webm.parent.parent.name.rsplit("-", 1)[0]
            dst = raw / f"journey-{name}"
            dst.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(webm, dst / webm.name)
            results = webm.parent.parent / "results.json"
            if results.exists():
                (dst / "results.json").write_text(results.read_text())

    if args.collect_only and args.journeys:
        for webm in (ROOT / "harness/out/e2e").glob("*/video/*.webm"):
            name = webm.parent.parent.name.rsplit("-", 1)[0]
            dst = raw / f"journey-{name}"
            if not list(dst.glob("*.webm")):
                dst.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(webm, dst / webm.name)
            results = webm.parent.parent / "results.json"
            if results.exists():
                (dst / "results.json").write_text(results.read_text())
    results_by_dir: dict[str, list[dict]] = {}
    framework = ROOT / "harness/out/e2e-framework"
    for results in [*framework.glob("*/results.json"),
                    *raw.glob("*/results.json")]:
        try:
            results_by_dir[results.parent.name] = json.loads(
                results.read_text())
        except (OSError, json.JSONDecodeError):
            pass

    entries = collect(raw, out, results_by_dir)
    if args.merge and (out / "manifest.json").exists():
        old = {e["name"]: e for e in
               json.loads((out / "manifest.json").read_text())}
        old.update({e["name"]: e for e in entries})
        entries = [old[k] for k in sorted(old)]
    (out / "manifest.json").write_text(json.dumps(entries, indent=1))
    rows = ["| Scenario | Video | Seconds | Size | Checks |",
            "|---|---|---|---|---|"]
    for e in entries:
        checks = e["checks"]
        passed = sum(1 for c in checks if c.get("ok"))
        rows.append(f"| {e['name']} | [{e['file']}]({e['file']}) "
                    f"| {e['seconds']} | {e['bytes'] // 1024} KiB "
                    f"| {passed}/{len(checks)} |")
    (out / "README.md").write_text(
        "# End-to-end gameplay videos\n\n" + "\n".join(rows) + "\n")
    print(f"{len(entries)} videos in {out}")
    if failures:
        print("FAILED runs:", ", ".join(failures))
        return 1
    return 0 if entries else 1


if __name__ == "__main__":
    raise SystemExit(main())
