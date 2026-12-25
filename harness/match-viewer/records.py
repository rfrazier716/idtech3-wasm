"""Loader for match-runner records (schema version 1).

The runner (harness/match-runner) is the producer; this
module is the consumer side of that contract. It enumerates
runs from a record file, a match directory, or a sweep
directory (via sweep-summary.json) using only what is on
disk — no runner present, no database. Record files are
the source of truth; anything derived is built on load.

Validation is loud: an unknown schema version, a corrupt
line, a missing record named by a sweep index, or a record
with no summary raises RecordError naming the file.
"""
import json
from dataclasses import dataclass, field
from pathlib import Path

SCHEMA = 1


class RecordError(Exception):
    pass


@dataclass
class Run:
    label: str
    path: Path                 # record.jsonl
    meta: dict
    summary: dict
    # frames[tick - 1][seat] = bot row dict, or None holes
    # when a seat has no row that tick. Empty when the
    # record was written with --record none.
    frames: list = field(default_factory=list)

    @property
    def map(self):
        return self.meta["map"]

    @property
    def seed(self):
        return self.meta["seed"]

    @property
    def ticks(self):
        return self.meta["ticks"]

    @property
    def roster(self):
        return self.meta["roster"]

    @property
    def has_rows(self):
        return bool(self.frames)


def _read_json(path):
    try:
        return json.loads(path.read_text())
    except (OSError, json.JSONDecodeError) as e:
        raise RecordError(f"{path}: cannot read JSON: {e}") from e


def load_record(path, label=None):
    path = Path(path)
    if not path.is_file():
        raise RecordError(f"{path}: no such record file")
    meta = summary = None
    frames = []
    seats = 0
    with path.open() as fh:
        for lineno, line in enumerate(fh, 1):
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except json.JSONDecodeError as e:
                raise RecordError(
                    f"{path}:{lineno}: corrupt JSON line: {e}") from e
            kind = row.get("t")
            if kind == "meta":
                if meta is not None:
                    raise RecordError(f"{path}:{lineno}: second meta line")
                if row.get("schema") != SCHEMA:
                    raise RecordError(
                        f"{path}: unknown record schema "
                        f"{row.get('schema')!r} (this viewer reads "
                        f"schema {SCHEMA})")
                for key in ("map", "seed", "ticks", "roster"):
                    if key not in row:
                        raise RecordError(
                            f"{path}: meta missing {key!r}")
                meta = row
                seats = len(row["roster"])
                frames = [[None] * seats for _ in range(row["ticks"])]
            elif kind == "bot":
                if meta is None:
                    raise RecordError(
                        f"{path}:{lineno}: bot row before meta")
                tick, seat = row.get("tick"), row.get("c")
                if not (1 <= tick <= meta["ticks"]) or \
                        not (0 <= seat < seats):
                    raise RecordError(
                        f"{path}:{lineno}: bot row tick/seat out of "
                        f"range (tick={tick}, c={seat})")
                frames[tick - 1][seat] = row
            elif kind == "snap":
                continue  # 1 Hz entity snapshots; not consumed yet
            elif kind == "summary":
                summary = row
            else:
                raise RecordError(
                    f"{path}:{lineno}: unknown row type {kind!r}")
    if meta is None:
        raise RecordError(f"{path}: no meta line (empty or truncated?)")
    if summary is None:
        raise RecordError(
            f"{path}: no summary line (match did not finish?)")
    if not any(any(seat is not None for seat in frame)
               for frame in frames):
        frames = []
    if label is None:
        label = f"{path.parent.name} seed {meta['seed']}"
    return Run(label=label, path=path, meta=meta,
               summary=summary, frames=frames)


def _load_sweep(sweep_dir):
    index = _read_json(sweep_dir / "sweep-summary.json")
    if index.get("schema") != SCHEMA:
        raise RecordError(
            f"{sweep_dir}/sweep-summary.json: unknown sweep schema "
            f"{index.get('schema')!r} (this viewer reads schema "
            f"{SCHEMA})")
    runs, skipped = [], []
    for entry in index.get("per_match", []):
        if entry.get("status") != "ok":
            skipped.append(
                f"match {entry.get('index')} seed "
                f"{entry.get('seed')}: status "
                f"{entry.get('status')!r}")
            continue
        record = sweep_dir / entry["record"]
        if not record.is_file():
            raise RecordError(
                f"{sweep_dir}: sweep index names missing record "
                f"{entry['record']}")
        label = (f"{sweep_dir.name}/{entry.get('out', record.parent.name)}"
                 f" seed {entry.get('seed')}")
        runs.append(load_record(record, label=label))
    if not runs:
        raise RecordError(
            f"{sweep_dir}: sweep index lists no completed matches")
    return runs, skipped


def load_runs(paths):
    """Enumerate runs from record files / match dirs / sweep dirs.

    Returns (runs, skipped) where skipped names sweep matches
    the index marks failed. Duplicate record paths load once.
    """
    runs, skipped, seen = [], [], set()

    def add(run):
        key = run.path.resolve()
        if key not in seen:
            seen.add(key)
            runs.append(run)

    for raw in paths:
        path = Path(raw)
        if path.is_file() and path.name == "record.jsonl":
            add(load_record(path))
        elif path.is_file() and path.suffix == ".jsonl":
            add(load_record(path))
        elif path.is_dir() and (path / "sweep-summary.json").is_file():
            sweep_runs, sweep_skipped = _load_sweep(path)
            skipped.extend(sweep_skipped)
            for run in sweep_runs:
                add(run)
        elif path.is_dir() and (path / "record.jsonl").is_file():
            add(load_record(path / "record.jsonl"))
        elif path.is_dir():
            children = sorted(path.glob("*/record.jsonl"))
            if not children:
                raise RecordError(
                    f"{path}: no record.jsonl, sweep-summary.json, "
                    f"or match subdirectories here")
            for child in children:
                add(load_record(child))
        else:
            raise RecordError(f"{path}: no such file or directory")
    if not runs:
        raise RecordError("no runs loaded")
    return runs, skipped
