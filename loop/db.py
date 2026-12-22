"""SQLite attempt ledger. Local only, gitignored (loop/loop.db).

The DB is the machine-readable history; the human-readable record
that travels with the code is the summary markdown committed on each
attempt branch (loop/attempts/<attempt-id>.md). A localhost monitor
can read this DB later; nothing here is deployed.
"""
import json
import sqlite3
from datetime import datetime, timezone
from pathlib import Path

from .state import State, TERMINAL, check_transition

SCHEMA = """
CREATE TABLE IF NOT EXISTS runs (
    id INTEGER PRIMARY KEY,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    agent TEXT NOT NULL,
    baseline_sha TEXT,
    outcome TEXT
);
CREATE TABLE IF NOT EXISTS attempts (
    id TEXT PRIMARY KEY,
    run_id INTEGER NOT NULL REFERENCES runs(id),
    branch TEXT NOT NULL,
    state TEXT NOT NULL,
    baseline_sha TEXT,
    head_sha TEXT,
    agent TEXT NOT NULL,
    agent_exit INTEGER,
    task_title TEXT,
    behavior TEXT,
    substantive INTEGER,
    created_at TEXT NOT NULL,
    finished_at TEXT
    -- plus ATTEMPT_COLUMNS, added by the migration below
);
CREATE TABLE IF NOT EXISTS tasks (
    id INTEGER PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES attempts(id),
    title TEXT,
    behavior TEXT,
    rationale TEXT,
    predicted_delta_pct REAL,
    review TEXT,                   -- JSON, answers to loop/runner.py REVIEW
    status TEXT NOT NULL DEFAULT 'picked'
);
CREATE TABLE IF NOT EXISTS evaluations (
    id INTEGER PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES attempts(id),
    step TEXT NOT NULL,
    status TEXT NOT NULL,          -- pass | fail | skipped
    exit_code INTEGER,
    duration_s REAL,
    output_tail TEXT,
    started_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS progress (
    id INTEGER PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES attempts(id),
    measured_pct REAL,  -- legacy elimination vs fixed baseline; null until instrumented
    ours_share_pct REAL,           -- secondary diagnostic, gameable, never headline
    perf_ratio REAL,               -- total/baseline total; >1 = slower
    proxy_pct REAL NOT NULL,       -- static LOC share, always labeled proxy
    legacy_loc INTEGER, ours_loc INTEGER, shim_loc INTEGER,
    method TEXT NOT NULL,
    recorded_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS claims (
    attempt_id TEXT PRIMARY KEY REFERENCES attempts(id),
    task_key TEXT,
    title TEXT,
    behavior TEXT,
    paths TEXT NOT NULL DEFAULT '[]',  -- JSON changed paths
    claimed_at TEXT NOT NULL,
    released_at TEXT
);
CREATE TABLE IF NOT EXISTS jobs (
    -- Rescue (and later continue) work for the agent lane. In the DB,
    -- not in memory, so a restart cannot strand it.
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,            -- rescue
    hint TEXT NOT NULL,
    rescue_of TEXT,                -- attempt the job follows up
    status TEXT NOT NULL,          -- queued | taken | started | dropped
    attempt_id TEXT,               -- attempt that took it
    created_at TEXT NOT NULL,
    taken_at TEXT
);
CREATE TABLE IF NOT EXISTS main_progress (
    -- measure-progress on main after merges (pipeline main lane).
    id INTEGER PRIMARY KEY,
    main_sha TEXT NOT NULL,
    status TEXT NOT NULL,          -- pass | fail
    duration_s REAL,
    output_tail TEXT,
    coverage TEXT,                 -- harness/out/coverage.json, if any
    recorded_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sweeps (
    -- loop/sweep.py: negative tests, determinism, variants, on main.
    id INTEGER PRIMARY KEY,
    main_sha TEXT NOT NULL,
    status TEXT NOT NULL,          -- running | green | red
    duration_s REAL,
    output_tail TEXT,
    started_at TEXT NOT NULL,
    finished_at TEXT
);
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES attempts(id),
    from_state TEXT,
    to_state TEXT NOT NULL,
    detail TEXT,
    at TEXT NOT NULL
);
"""

# Added after the first attempts ran; NULL in rows older than that.
ATTEMPT_COLUMNS = {
    "harness": "TEXT",             # CLI: claude | agy | dry-run | custom
    "provider": "TEXT",            # model vendor
    "model": "TEXT",               # as passed to the CLI
    "effort": "TEXT",
    "agent_duration_s": "REAL",
    "input_tokens": "INTEGER",     # uncached
    "output_tokens": "INTEGER",    # including thinking
    "cache_read_tokens": "INTEGER",
    "cache_write_tokens": "INTEGER",
    "cost_usd": "REAL",            # imputed API-equivalent, not billed
    "cost_source": "TEXT",         # provider | estimated[-placeholder]
    "usage_json": "TEXT",          # raw CLI result minus the answer text
    "session_id": "TEXT",          # claude session_id / agy conversation_id
    "task_key": "TEXT",            # assigned task, normalized (loop/limits.py)
    "breached_cap_usd": "REAL",    # per-attempt cap this attempt's cost passed
    "breach_cleared_by": "TEXT",   # attempt launched with --override-limits
    "limits_override": "TEXT",     # what --override-limits bypassed
    "worktree": "TEXT",            # tree the attempt ran in (primary tree;
    # legacy rows may name a pre-2026-12-22 agent worktree)
    "rescue_of": "TEXT",           # attempt this rescue re-picks
    "failure_class": "TEXT",       # noop | infra-auth | ... (classify)
}


def now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


class DB:
    def __init__(self, path: Path):
        path.parent.mkdir(parents=True, exist_ok=True)
        # Pipeline lanes hold one connection each on the same file.
        self.conn = sqlite3.connect(str(path), timeout=30,
                                    check_same_thread=False)
        self.conn.row_factory = sqlite3.Row
        self.conn.execute("PRAGMA foreign_keys = ON")
        self.conn.execute("PRAGMA journal_mode = WAL")
        self.conn.execute("PRAGMA busy_timeout = 30000")
        self.conn.executescript(SCHEMA)
        cols = {r[1] for r in self.conn.execute("PRAGMA table_info(progress)")}
        for col in ("ours_share_pct", "perf_ratio"):
            if col not in cols:
                self.conn.execute(f"ALTER TABLE progress ADD COLUMN {col} REAL")
        tcols = {r[1] for r in self.conn.execute("PRAGMA table_info(tasks)")}
        if "predicted_delta_pct" not in tcols:
            self.conn.execute(
                "ALTER TABLE tasks ADD COLUMN predicted_delta_pct REAL")
        if "review" not in tcols:
            self.conn.execute("ALTER TABLE tasks ADD COLUMN review TEXT")
        acols = {r[1] for r in self.conn.execute(
            "PRAGMA table_info(attempts)")}
        for col, kind in ATTEMPT_COLUMNS.items():
            if col not in acols:
                self.conn.execute(
                    f"ALTER TABLE attempts ADD COLUMN {col} {kind}")
        self.conn.commit()

    def close(self):
        self.conn.close()

    # -- runs / attempts -------------------------------------------------
    def start_run(self, agent: str, baseline_sha: str) -> int:
        cur = self.conn.execute(
            "INSERT INTO runs(started_at, agent, baseline_sha) VALUES (?,?,?)",
            (now(), agent, baseline_sha))
        self.conn.commit()
        return cur.lastrowid

    def finish_run(self, run_id: int, outcome: str):
        self.conn.execute(
            "UPDATE runs SET finished_at=?, outcome=? WHERE id=?",
            (now(), outcome, run_id))
        self.conn.commit()

    def create_attempt(self, attempt_id, run_id, branch, baseline_sha, agent):
        self.conn.execute(
            "INSERT INTO attempts(id, run_id, branch, state, baseline_sha,"
            " agent, created_at) VALUES (?,?,?,?,?,?,?)",
            (attempt_id, run_id, branch, State.CREATED.value,
             baseline_sha, agent, now()))
        self.conn.execute(
            "INSERT INTO events(attempt_id, from_state, to_state, at)"
            " VALUES (?,?,?,?)", (attempt_id, None, State.CREATED.value, now()))
        self.conn.commit()

    def transition(self, attempt_id: str, new: State, detail: str = ""):
        # BEGIN IMMEDIATE: pipeline lanes must not race a transition.
        self.conn.execute("BEGIN IMMEDIATE")
        try:
            row = self.conn.execute(
                "SELECT state FROM attempts WHERE id=?",
                (attempt_id,)).fetchone()
            old = State(row["state"])
            check_transition(old, new)
            self.conn.execute("UPDATE attempts SET state=? WHERE id=?",
                              (new.value, attempt_id))
            self.conn.execute(
                "INSERT INTO events(attempt_id, from_state, to_state,"
                " detail, at) VALUES (?,?,?,?,?)",
                (attempt_id, old.value, new.value, detail, now()))
            self.conn.commit()
        except BaseException:
            self.conn.rollback()
            raise

    def update_attempt(self, attempt_id: str, **fields):
        if not fields:
            return
        cols = ", ".join(f"{k}=?" for k in fields)
        self.conn.execute(f"UPDATE attempts SET {cols} WHERE id=?",
                          (*fields.values(), attempt_id))
        self.conn.commit()

    # -- tasks / evaluations ---------------------------------------------
    def record_task(self, attempt_id, title, behavior, rationale,
                    predicted_delta_pct=None, review=None):
        self.conn.execute(
            "INSERT INTO tasks(attempt_id, title, behavior, rationale,"
            " predicted_delta_pct, review) VALUES (?,?,?,?,?,?)",
            (attempt_id, title, behavior, rationale, predicted_delta_pct,
             None if review is None else json.dumps(review)))
        self.update_attempt(attempt_id, task_title=title, behavior=behavior)
        self.conn.commit()

    def get_task(self, attempt_id: str):
        row = self.conn.execute(
            "SELECT title, behavior, rationale, predicted_delta_pct, review,"
            " status"
            " FROM tasks WHERE attempt_id=? ORDER BY id DESC LIMIT 1",
            (attempt_id,)).fetchone()
        if row is None:
            return None
        d = dict(row)
        d["predicted_progress_delta_pct"] = d.pop("predicted_delta_pct")
        d["review"] = json.loads(d["review"]) if d["review"] else None
        return d

    def clear_evaluations(self, attempt_id: str):
        self.conn.execute(
            "DELETE FROM evaluations WHERE attempt_id=?", (attempt_id,))
        self.conn.commit()

    def record_evaluation(self, attempt_id, step, status, exit_code,
                          duration_s, output_tail):
        self.conn.execute(
            "INSERT INTO evaluations(attempt_id, step, status, exit_code,"
            " duration_s, output_tail, started_at) VALUES (?,?,?,?,?,?,?)",
            (attempt_id, step, status, exit_code, duration_s,
             (output_tail or "")[-4000:], now()))
        self.conn.commit()

    def evaluation_output(self, attempt_id, step):
        """The recorded output tail of the latest run of `step`."""
        row = self.conn.execute(
            "SELECT output_tail FROM evaluations WHERE attempt_id=? AND "
            "step=? ORDER BY id DESC LIMIT 1", (attempt_id, step)).fetchone()
        return (row[0] or "") if row else ""

    def record_progress(self, attempt_id, m: dict):
        existing = self.conn.execute(
            "SELECT id FROM progress WHERE attempt_id=? ORDER BY id",
            (attempt_id,)).fetchall()
        vals = (m["measured_pct"], m.get("ours_share_pct"),
                m.get("perf_ratio"), m["proxy_pct"], m["legacy_loc"],
                m["ours_loc"], m["shim_loc"], m["method"], now())
        if existing:
            keep_id = existing[0]["id"]
            if len(existing) > 1:
                self.conn.execute(
                    "DELETE FROM progress WHERE attempt_id=? AND id!=?",
                    (attempt_id, keep_id))
            self.conn.execute(
                "UPDATE progress SET measured_pct=?, ours_share_pct=?,"
                " perf_ratio=?, proxy_pct=?, legacy_loc=?, ours_loc=?,"
                " shim_loc=?, method=?, recorded_at=? WHERE id=?",
                (*vals, keep_id))
        else:
            self.conn.execute(
                "INSERT INTO progress(attempt_id, measured_pct, ours_share_pct,"
                " perf_ratio, proxy_pct, legacy_loc, ours_loc, shim_loc,"
                " method, recorded_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
                (attempt_id, *vals))
        self.conn.commit()

    def get_progress(self, attempt_id: str):
        row = self.conn.execute(
            "SELECT measured_pct, ours_share_pct, perf_ratio, proxy_pct,"
            " legacy_loc, ours_loc, shim_loc, method, recorded_at"
            " FROM progress WHERE attempt_id=? ORDER BY id DESC LIMIT 1",
            (attempt_id,)).fetchone()
        return dict(row) if row is not None else None

    def progress_rows(self):
        return [dict(r) for r in self.conn.execute(
            "SELECT p.attempt_id, p.recorded_at, p.measured_pct,"
            " p.ours_share_pct, p.perf_ratio,"
            " p.proxy_pct, p.method, a.state FROM progress p"
            " JOIN attempts a ON a.id=p.attempt_id ORDER BY p.id")]

    # -- queries -----------------------------------------------------------
    def history(self, limit=20):
        return self.conn.execute(
            "SELECT a.*, r.outcome"
            " FROM attempts a JOIN runs r ON r.id=a.run_id"
            " ORDER BY a.created_at DESC, a.rowid DESC LIMIT ?",
            (limit,)).fetchall()

    def non_terminal_attempts(self, include_manual: bool = False):
        placeholders = ",".join("?" for _ in TERMINAL)
        manual_filter = "" if include_manual else " AND a.agent != 'manual'"
        return [dict(r) for r in self.conn.execute(
            f"SELECT a.*, r.outcome FROM attempts a"
            f" JOIN runs r ON r.id=a.run_id"
            f" WHERE a.state NOT IN ({placeholders}){manual_filter}"
            f" ORDER BY a.created_at DESC, a.rowid DESC",
            tuple(s.value for s in TERMINAL))]

    def attempt_detail(self, attempt_id):
        a = self.conn.execute("SELECT * FROM attempts WHERE id=?",
                              (attempt_id,)).fetchone()
        if a is None:
            return None
        ev = self.conn.execute(
            "SELECT step, status, exit_code, duration_s FROM evaluations"
            " WHERE attempt_id=? ORDER BY id", (attempt_id,)).fetchall()
        events = self.conn.execute(
            "SELECT from_state, to_state, detail, at FROM events"
            " WHERE attempt_id=? ORDER BY id", (attempt_id,)).fetchall()
        return {"attempt": dict(a),
                "evaluations": [dict(r) for r in ev],
                "events": [dict(r) for r in events]}

    def cost_rollup(self):
        """Sums per harness + model + cost source (NULL = cost unknown).
        Attempts without a recorded model are left out."""
        return [dict(r) for r in self.conn.execute(
            "SELECT harness, provider, model, cost_source,"
            " COUNT(*) attempts, SUM(cost_usd) cost_usd,"
            " SUM(agent_duration_s) agent_duration_s,"
            " SUM(input_tokens) input_tokens,"
            " SUM(output_tokens) output_tokens,"
            " SUM(cache_read_tokens) cache_read_tokens,"
            " SUM(cache_write_tokens) cache_write_tokens"
            " FROM attempts WHERE model IS NOT NULL"
            " GROUP BY harness, provider, model, cost_source"
            " ORDER BY harness, provider, model, cost_source")]

    # -- limits (loop/limits.py) -------------------------------------------
    def day_spend(self, day: str):
        """-> (imputed cost, attempts with unknown cost) of agent attempts
        started on this UTC day."""
        row = self.conn.execute(
            "SELECT COALESCE(SUM(cost_usd), 0), COUNT(*) - COUNT(cost_usd)"
            " FROM attempts WHERE substr(created_at, 1, 10) = ?"
            " AND agent NOT IN ('manual', 'dry-run')", (day,)).fetchone()
        return row[0], row[1]

    def task_outcomes(self):
        """Agent attempts, newest first."""
        return self.conn.execute(
            "SELECT id, state, task_key, task_title FROM attempts"
            " WHERE agent NOT IN ('manual', 'dry-run')"
            " ORDER BY rowid DESC").fetchall()

    def open_breaches(self):
        return self.conn.execute(
            "SELECT id, cost_usd, breached_cap_usd FROM attempts"
            " WHERE breached_cap_usd IS NOT NULL"
            " AND breach_cleared_by IS NULL ORDER BY rowid").fetchall()

    def clear_breaches(self, override_id: str):
        self.conn.execute(
            "UPDATE attempts SET breach_cleared_by=?"
            " WHERE breached_cap_usd IS NOT NULL"
            " AND breach_cleared_by IS NULL", (override_id,))
        self.conn.commit()

    # -- pipeline claims / queues --------------------------------------
    def register_claim(self, attempt_id, task_key, title, behavior, paths):
        self.conn.execute(
            "INSERT OR REPLACE INTO claims(attempt_id, task_key, title,"
            " behavior, paths, claimed_at, released_at)"
            " VALUES (?,?,?,?,?,?,NULL)",
            (attempt_id, task_key, title, behavior,
             json.dumps(sorted(paths)), now()))
        self.conn.commit()

    def active_claims(self, exclude_attempt=None):
        # A claim whose attempt is terminal is not active, even if
        # release was skipped (e.g. push raised after the merge
        # transition, 2026-12-22: the leaked claim discarded three
        # rescue attempts pre-eval).
        rows = self.conn.execute(
            "SELECT claims.* FROM claims JOIN attempts"
            " ON attempts.id = claims.attempt_id"
            " WHERE claims.released_at IS NULL"
            " AND attempts.state NOT IN"
            " ('merged','kept_branch','noop','aborted')"
            " ORDER BY claims.claimed_at").fetchall()
        return [dict(r, paths=json.loads(r["paths"])) for r in rows
                if r["attempt_id"] != exclude_attempt]

    def release_claim(self, attempt_id):
        self.conn.execute(
            "UPDATE claims SET released_at=? WHERE attempt_id=?"
            " AND released_at IS NULL", (now(), attempt_id))
        self.conn.commit()

    def add_job(self, kind, hint, rescue_of=None) -> int:
        cur = self.conn.execute(
            "INSERT INTO jobs(kind, hint, rescue_of, status, created_at)"
            " VALUES (?,?,?,'queued',?)", (kind, hint, rescue_of, now()))
        self.conn.commit()
        return cur.lastrowid

    def take_job(self):
        """Oldest queued job, marked taken; None if there is none."""
        row = self.conn.execute(
            "SELECT * FROM jobs WHERE status='queued' ORDER BY id"
            " LIMIT 1").fetchone()
        if row is None:
            return None
        self.conn.execute("UPDATE jobs SET status='taken', taken_at=?"
                          " WHERE id=?", (now(), row["id"]))
        self.conn.commit()
        return dict(row)

    def start_job(self, job_id, attempt_id):
        self.conn.execute("UPDATE jobs SET status='started', attempt_id=?"
                          " WHERE id=?", (attempt_id, job_id))
        self.conn.commit()

    def requeue_job(self, job_id):
        """A job whose attempt never started goes back to the queue."""
        self.conn.execute("UPDATE jobs SET status='queued', taken_at=NULL"
                          " WHERE id=? AND status='taken'", (job_id,))
        self.conn.commit()

    def requeue_taken_jobs(self) -> int:
        """Jobs taken by a lane that died before starting an attempt."""
        n = self.conn.execute("UPDATE jobs SET status='queued', taken_at="
                              "NULL WHERE status='taken'").rowcount
        self.conn.commit()
        return n

    def queued_jobs(self) -> int:
        return self.conn.execute("SELECT COUNT(*) FROM jobs WHERE status IN"
                                 " ('queued','taken')").fetchone()[0]

    def record_main_progress(self, main_sha, status, duration_s, output,
                             coverage=None):
        self.conn.execute(
            "INSERT INTO main_progress(main_sha, status, duration_s,"
            " output_tail, coverage, recorded_at) VALUES (?,?,?,?,?,?)",
            (main_sha, status, duration_s, (output or "")[-4000:],
             coverage, now()))
        self.conn.commit()

    def main_progress_shas(self):
        return {r[0] for r in self.conn.execute(
            "SELECT main_sha FROM main_progress")}

    def start_sweep(self, main_sha) -> int:
        cur = self.conn.execute(
            "INSERT INTO sweeps(main_sha, status, started_at)"
            " VALUES (?,'running',?)", (main_sha, now()))
        self.conn.commit()
        return cur.lastrowid

    def finish_sweep(self, sweep_id, status, duration_s, output):
        self.conn.execute(
            "UPDATE sweeps SET status=?, duration_s=?, output_tail=?,"
            " finished_at=? WHERE id=?",
            (status, duration_s, (output or "")[-8000:], now(), sweep_id))
        self.conn.commit()

    def last_sweep(self):
        row = self.conn.execute(
            "SELECT * FROM sweeps WHERE status != 'running'"
            " ORDER BY id DESC LIMIT 1").fetchone()
        return dict(row) if row else None

    def merges_since(self, when: str | None) -> int:
        return self.conn.execute(
            "SELECT COUNT(*) FROM attempts WHERE state='merged'"
            " AND (? IS NULL OR finished_at > ?)", (when, when)).fetchone()[0]

    def attempts_in_states(self, states):
        ph = ",".join("?" for _ in states)
        return [dict(r) for r in self.conn.execute(
            f"SELECT * FROM attempts WHERE state IN ({ph})"
            " AND agent != 'manual' ORDER BY created_at, rowid",
            tuple(s.value if isinstance(s, State) else s for s in states))]

    def non_terminal_count(self):
        ph = ",".join("?" for _ in TERMINAL)
        return self.conn.execute(
            f"SELECT COUNT(*) FROM attempts WHERE state NOT IN ({ph})"
            " AND agent != 'manual'",
            tuple(s.value for s in TERMINAL)).fetchone()[0]

    def counts(self):
        rows = self.conn.execute(
            "SELECT state, COUNT(*) n FROM attempts GROUP BY state").fetchall()
        return {r["state"]: r["n"] for r in rows}
