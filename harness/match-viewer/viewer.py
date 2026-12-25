#!/usr/bin/env python3
"""Match viewer: Perfetto-style consumer for match-runner records.

Matches are traces, bots are tracks, every panel is a SQL slice
(issue #18). Layered headless backend for agent use: store.py is
the core library (load/query/summary, no session state), this
CLI wraps it with JSON on stdout so agents load sweeps and run
SQL heuristics without a server, and serve is the same core as
REST + presentation. The runner produces records; this viewer
never runs a match, and the deployment contains no match data.

  viewer.py serve [--port N] [--db DB]   server + UI
  viewer.py load PATH... [--db DB]       load matches into DB cache
  viewer.py runs [--db DB]               loaded runs (JSON)
  viewer.py query SQL [--db DB]          read-only SQL (JSON)
  viewer.py summary [--mode match|pooled] [--t0 N] [--t1 N] [--db DB]

Exit 0 success, 2 bad input/query. PATH is a record.jsonl, a
match directory, or a sweep directory; load some, load more,
dedupe by run_id. Event schema contract:
docs/match-viewer-event-schema.md.
"""
import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))


def _json_out(obj):
    print(json.dumps(obj))
    return 0


def cmd_serve(args):
    import server
    server.serve(args.port, args.db)
    return 0


def cmd_load(args):
    import store
    loaded, present, warnings = [], [], []
    for path in args.paths:
        res = store.load_path(path, args.db)
        loaded += res["loaded"]
        present += res["already_present"]
        warnings = res["warnings"]
    return _json_out({"loaded": loaded, "already_present": present,
                      "warnings": warnings})


def cmd_runs(args):
    import store
    return _json_out(store.runs(args.db))


def cmd_query(args):
    import store
    return _json_out(store.query_sql(args.sql, args.db))


def cmd_summary(args):
    import store
    return _json_out(store.summary(args.t0, args.t1, args.mode, args.db))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name, fn in (("serve", cmd_serve), ("load", cmd_load),
                     ("runs", cmd_runs), ("query", cmd_query),
                     ("summary", cmd_summary)):
        p = sub.add_parser(name)
        p.add_argument("--db", default=None,
                       help="SQLite cache file (default match-viewer.db)")
        p.set_defaults(fn=fn)
    sub.choices["serve"].add_argument("--port", type=int, default=8765)
    sub.choices["load"].add_argument("paths", nargs="+")
    sub.choices["query"].add_argument("sql")
    summ = sub.choices["summary"]
    summ.add_argument("--mode", choices=("match", "pooled"),
                      default="match")
    summ.add_argument("--t0", type=int, default=0)
    summ.add_argument("--t1", type=int, default=10**9)
    args = ap.parse_args(argv)
    try:
        return args.fn(args)
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
