"""CLI: python3 -m loop init|run-once|pipeline|resume|status|progress|history|evaluate|gate-regress|corpus"""
import argparse
import json
import sys

from . import limits, pipeline as pipeline_mod, runner
from .db import DB
from .evaluate import evaluate, prepare_manual
from .gitutil import current_branch, git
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
    r.add_argument("--override-limits", action="store_true",
                   help="operator only: ignore the cost caps and failure "
                        "budget for this run (recorded in the attempt)")
    r.add_argument("--no-push", action="store_true")
    r.add_argument("--skip-build", action="store_true")
    r.add_argument("--skip-smoke", action="store_true")
    r.add_argument("--skip-seeded", action="store_true")
    r.add_argument("--samples", type=int, default=None)
    pl = sub.add_parser("pipeline",
                        help="single-lane loop: agent, gate and merge in the primary tree "
                             "(loop/pipeline-design.md)")
    pl.add_argument("--agents", default="claude-opus,neon-xhigh,helium-xhigh",
                    help="comma-separated rotation")
    pl.add_argument("--max-attempts", type=int, default=None,
                    help="stop launching after N attempts (testing)")
    pl.add_argument("--no-push", action="store_true")
    rs = sub.add_parser("resume", help="resume an interrupted attempt")
    rs.add_argument("--attempt", default=None,
                    help="attempt ID to resume (default: latest non-terminal)")
    rs.add_argument("--no-push", action="store_true")
    rs.add_argument("--skip-build", action="store_true")
    rs.add_argument("--skip-smoke", action="store_true")
    rs.add_argument("--skip-seeded", action="store_true")
    rs.add_argument("--samples", type=int, default=None)
    rs.add_argument("--rerun-agent", action="store_true",
                    help="re-run agent from scratch if no agent commit/work "
                         "exists on the attempt branch")
    rs.add_argument("--abort", action="store_true",
                    help="abort an interrupted attempt that died mid-agent "
                         "with no work")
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
    gr = sub.add_parser("gate-regress",
                        help="replay the gate regression set "
                             "(loop/regress/set.json) through a gate")
    gr.add_argument("--only", nargs="+", default=None,
                    help="entry ids to replay")
    gr.add_argument("--gate-ref", default="HEAD",
                    help="commit whose gate judges (default HEAD)")
    gr.add_argument("--list", action="store_true", help="list entries")
    sw = sub.add_parser("sweep", help="negative tests, determinism and "
                                      "variants on main (loop/sweep.py)")
    sw.add_argument("--ref", default="main")
    sw.add_argument("--slots", type=int, default=None)
    co = sub.add_parser("corpus", help="operator: t0 goldens of the "
                                       "fixed corpus (harness/corpus/)")
    co.add_argument("action", choices=("record", "verify"))
    for p in (r, e, rs, gr):
        p.add_argument("--skip-checks", "--skip-oracles",
                       action="store_true", dest="skip_checks",
                       help="do not run the slice checks")
        p.add_argument("--skip-sanity", action="store_true",
                       help="do not run the sanity admission step")
        p.add_argument("--skip-measure", action="store_true",
                       help="do not run the profile build after a pass")
        p.add_argument("--allow-gate-changes", action="store_true",
                       help="operator only: let this candidate edit the "
                            "gate (it is still judged by the baseline's)")
    args = ap.parse_args(argv)

    loop_dir = runner.LOOP_DIR
    root = runner.ROOT

    if args.cmd == "gate-regress":
        from . import regress
        if args.list:
            for x in regress.load_set():
                print(f"{x['id']:60} expect {x['expected']:5} {x['cls']}")
            return 0
        cfg = runner.load_config()
        _apply_eval_flags(cfg, args)
        return regress.run(root, cfg, args.only, args.gate_ref)

    if args.cmd == "sweep":
        from . import sweep
        cfg = runner.load_config()
        db = DB(loop_dir / "loop.db")
        try:
            return 0 if sweep.run(root, cfg, db, loop_dir / "logs",
                                  args.ref, args.slots) else 1
        finally:
            db.close()

    if args.cmd == "corpus":
        from . import corpus
        from .evaluate import _python, build_engine
        cfg = runner.load_config()
        timeout = cfg["evaluation"].get("step_timeout_s", 900)
        pack = root / "dist" / "baseoa" / "harness.pk3"
        build = lambda tree: build_engine(tree, timeout)  # noqa: E731
        try:
            if args.action == "record":
                lock = corpus.record_all(root, pack, _python(root), build,
                                         timeout)
                print(json.dumps(lock, indent=2))
                print("wrote harness/corpus/goldens.lock; commit it")
            else:
                from .gitutil import head_sha
                for s, d in corpus.ensure_goldens(
                        root, root, head_sha(root), pack, _python(root),
                        build, timeout, True).items():
                    print(f"{s}: {d} matches goldens.lock")
        except corpus.GoldenError as e:
            print(f"corpus: {e}", file=sys.stderr)
            return 1
        return 0

    if args.cmd == "init":
        (loop_dir / "logs").mkdir(exist_ok=True)
        (loop_dir / "attempts").mkdir(exist_ok=True)
        DB(loop_dir / "loop.db").close()
        print(f"initialized {loop_dir / 'loop.db'}")
        return 0

    if args.cmd == "run-once":
        cfg = runner.load_config()
        _apply_eval_flags(cfg, args)
        result = runner.run_once(agent=args.agent, task_hint=args.task,
                                 cfg=cfg,
                                 push=False if args.no_push else None,
                                 model=args.model,
                                 override_limits=args.override_limits)
        print(json.dumps(result))
        return 0 if result["outcome"] in ("merged", "noop") else 1

    if args.cmd == "pipeline":
        cfg = runner.load_config()
        pipe = pipeline_mod.Pipeline(
            [a.strip() for a in args.agents.split(",") if a.strip()],
            cfg=cfg, push=False if args.no_push else None,
            max_attempts=args.max_attempts)
        result = pipe.run()
        print(json.dumps(result))
        return 0 if not result["errors"] else 1

    if args.cmd == "resume":
        cfg = runner.load_config()
        _apply_eval_flags(cfg, args)
        result = runner.resume(attempt_id=args.attempt, cfg=cfg,
                               push=False if args.no_push else None,
                               rerun_agent=args.rerun_agent,
                               abort=args.abort)
        print(json.dumps(result))
        return 0 if result["outcome"] in (
            "merged", "noop", "already_terminal", "nothing_to_do",
            "aborted") else 1

    db = DB(loop_dir / "loop.db")
    try:
        if args.cmd == "status":
            print("attempts by state:", db.counts() or "(none yet)")
            for row in db.history(5):
                print(f"  {row['id']} [{row['state']}] {row['agent']} "
                      f"({describe_model(row)}; {describe_cost(row)}) "
                      f"{row['task_title'] or ''}{limits.row_flags(row)}")
            print("\n".join(rollup_lines(db.cost_rollup())))
            print("\n".join(limits.status_lines(db, runner.load_config())))
            for line in runner.status_hints(db):
                print(line)
            return 0
        if args.cmd == "progress":
            from .progress import measure, write_chart
            rows = db.progress_rows()
            write_chart(rows, loop_dir / "progress.csv",
                        loop_dir / "progress.svg")
            cur = measure(root)
            print(f"current: proxy {cur['proxy_pct']}% ours "
                  f"(ours {cur['ours_loc']} + shim {cur['shim_loc']} vs "
                  f"legacy {cur['legacy_loc']} LOC); measured "
                  f"{cur['measured_pct']} (null = not instrumented yet)")
            for r in rows:
                print(f"  {r['recorded_at']} {r['attempt_id']} "
                      f"[{r['state']}] proxy={r['proxy_pct']}% "
                      f"measured={r['measured_pct']}")
            print(f"wrote {loop_dir/'progress.csv'} and "
                  f"{loop_dir/'progress.svg'}")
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
                      f"task={row['task_title'] or '-'}"
                      f"{limits.row_flags(row)}")
            print("\n".join(rollup_lines(db.cost_rollup())))
            return 0
        if args.cmd == "evaluate":
            # Settings come from the baseline commit, not this branch.
            main_branch = runner.load_config()["merge"]["main_branch"]
            branch = current_branch(root)
            baseline = git(root, "merge-base", main_branch,
                           "HEAD").stdout.strip()
            cfg = json.loads(git(root, "show",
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
            pins = (prepare_manual(root, baseline, cfg)
                    if cfg["evaluation"].get("seeded_compare", True)
                    else None)
            passed = evaluate(root, db, attempt_id, baseline, cfg,
                              loop_dir / "logs", pins)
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
    if getattr(args, "skip_checks", False):
        ev["checks"] = False
    if getattr(args, "skip_sanity", False):
        ev["sanity"] = False
    if getattr(args, "skip_measure", False):
        ev["measure_progress"] = False
    if getattr(args, "allow_gate_changes", False):
        ev["allow_gate_changes"] = True
    if getattr(args, "samples", None):
        ev["samples"] = args.samples


if __name__ == "__main__":
    sys.exit(main())
