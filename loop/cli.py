"""CLI: python3 -m loop init|run-once|status|history|evaluate"""
import argparse
import json
import sys

from .db import DB
from .evaluate import evaluate, prepare_manual
from .gitutil import current_branch, git, head_sha
from .runner import LOOP_DIR, ROOT, load_config, run_once
from .state import State
from .usage import describe_cost, describe_model, rollup_lines


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="loop", description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("init", help="create DB + dirs")
    r = sub.add_parser("run-once", help="one full iteration")
    r.add_argument("--agent", default="dry-run",
                   help="name from the agents registry in config.json, "
                        "e.g. claude-opus, neon-xhigh, dry-run")
    r.add_argument("--model", default=None,
                   help="override the agent's model ({model} in its "
                        "command)")
    r.add_argument("--task", default=None,
                   help="assign a task instead of agent picking")
    r.add_argument("--no-push", action="store_true")
    r.add_argument("--skip-build", action="store_true")
    r.add_argument("--skip-smoke", action="store_true")
    r.add_argument("--skip-seeded", action="store_true")
    r.add_argument("--samples", type=int, default=None)
    sub.add_parser("status", help="attempt counts + latest")
    sub.add_parser("progress",
                   help="ours-vs-legacy trend; writes progress.csv/.svg")
    h = sub.add_parser("history", help="recent attempts")
    h.add_argument("--limit", type=int, default=20)
    h.add_argument("--attempt", default=None, help="detail for one attempt")
    e = sub.add_parser("evaluate",
                       help="run gate on current branch vs main baseline")
    e.add_argument("--skip-build", action="store_true")
    e.add_argument("--skip-smoke", action="store_true")
    e.add_argument("--skip-seeded", action="store_true")
    e.add_argument("--samples", type=int, default=None)
    for p in (r, e):
        p.add_argument("--skip-measure", action="store_true",
                       help="do not run the profile build after a pass")
        p.add_argument("--allow-gate-changes", action="store_true",
                       help="operator only: let this candidate edit the "
                            "gate (it is still judged by the baseline's)")
    args = ap.parse_args(argv)

    if args.cmd == "init":
        (LOOP_DIR / "logs").mkdir(exist_ok=True)
        (LOOP_DIR / "attempts").mkdir(exist_ok=True)
        DB(LOOP_DIR / "loop.db").close()
        print(f"initialized {LOOP_DIR / 'loop.db'}")
        return 0

    if args.cmd == "run-once":
        cfg = load_config()
        _apply_eval_flags(cfg, args)
        result = run_once(agent=args.agent, task_hint=args.task, cfg=cfg,
                          push=False if args.no_push else None,
                          model=args.model)
        print(json.dumps(result))
        return 0 if result["outcome"] in ("merged", "noop") else 1

    db = DB(LOOP_DIR / "loop.db")
    try:
        if args.cmd == "status":
            print("attempts by state:", db.counts() or "(none yet)")
            for row in db.history(5):
                print(f"  {row['id']} [{row['state']}] {row['agent']} "
                      f"({describe_model(row)}; {describe_cost(row)}) "
                      f"{row['task_title'] or ''}")
            print("\n".join(rollup_lines(db.cost_rollup())))
            return 0
        if args.cmd == "progress":
            from .progress import measure, write_chart
            rows = db.progress_rows()
            write_chart(rows, LOOP_DIR / "progress.csv",
                        LOOP_DIR / "progress.svg")
            cur = measure(ROOT)
            print(f"current: proxy {cur['proxy_pct']}% ours "
                  f"(ours {cur['ours_loc']} + shim {cur['shim_loc']} vs "
                  f"legacy {cur['legacy_loc']} LOC); measured "
                  f"{cur['measured_pct']} (null = not instrumented yet)")
            for r in rows:
                print(f"  {r['recorded_at']} {r['attempt_id']} "
                      f"[{r['state']}] proxy={r['proxy_pct']}% "
                      f"measured={r['measured_pct']}")
            print(f"wrote {LOOP_DIR/'progress.csv'} and "
                  f"{LOOP_DIR/'progress.svg'}")
            return 0
        if args.cmd == "history":
            if args.attempt:
                detail = db.attempt_detail(args.attempt)
                if detail is None:
                    print(f"no attempt {args.attempt}", file=sys.stderr)
                    return 2
                print(json.dumps(detail, indent=2))
                return 0
            for row in db.history(args.limit):
                print(f"{row['created_at']} {row['id']} [{row['state']}] "
                      f"{row['agent']} ({describe_model(row)}; "
                      f"{describe_cost(row)}) branch={row['branch']} "
                      f"task={row['task_title'] or '-'}")
            print("\n".join(rollup_lines(db.cost_rollup())))
            return 0
        if args.cmd == "evaluate":
            # Settings come from the baseline commit, not this branch.
            main_branch = load_config()["merge"]["main_branch"]
            branch = current_branch(ROOT)
            baseline = git(ROOT, "merge-base", main_branch,
                           "HEAD").stdout.strip()
            cfg = json.loads(git(ROOT, "show",
                                 f"{baseline}:loop/config.json").stdout)
            _apply_eval_flags(cfg, args)
            attempt_id = f"manual-{branch.replace('/', '-')}"
            run_id = db.start_run("manual-evaluate", baseline)
            if db.attempt_detail(attempt_id) is None:
                db.create_attempt(attempt_id, run_id, branch, baseline,
                                  "manual")
                db.transition(attempt_id, State.BRANCHED)
                db.transition(attempt_id, State.AGENT_RUNNING)
                db.transition(attempt_id, State.AGENT_DONE)
                db.transition(attempt_id, State.COMMITTING)
                db.transition(attempt_id, State.EVALUATING)
            pins = (prepare_manual(ROOT, baseline, cfg)
                    if cfg["evaluation"].get("seeded_compare", True)
                    else None)
            passed = evaluate(ROOT, db, attempt_id, baseline, cfg,
                              LOOP_DIR / "logs", pins)
            db.finish_run(run_id, "eval_passed" if passed else "eval_failed")
            print("evaluate:", "PASS" if passed else "FAIL")
            return 0 if passed else 1
    finally:
        db.close()
    return 2


def _apply_eval_flags(cfg, args):
    ev = cfg["evaluation"]
    if getattr(args, "skip_build", False):
        ev["build"] = False
    if getattr(args, "skip_smoke", False):
        ev["smoke"] = False
    if getattr(args, "skip_seeded", False):
        ev["seeded_compare"] = False
    if getattr(args, "skip_measure", False):
        ev["measure_progress"] = False
    if getattr(args, "allow_gate_changes", False):
        ev["allow_gate_changes"] = True
    if getattr(args, "samples", None):
        ev["samples"] = args.samples


if __name__ == "__main__":
    sys.exit(main())
