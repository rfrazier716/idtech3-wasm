"""Spend caps and failure budget, checked before run-once starts an agent.

All costs are imputed API-equivalent values, not billed (loop/usage.py).
The CLIs report cost only when they exit, so no cap can stop an agent
that is already running; a cap stops the next launch. Definitions are in
loop/README.md, "Limits".
"""
import math
import re
from datetime import datetime, timezone

from .state import State

DEFAULTS = {
    "per_attempt_cost_usd": 10.0,
    "per_day_cost_usd": 40.0,
    "max_consecutive_failures": 3,
}
FAILED = (State.KEPT_BRANCH.value, State.EVAL_FAILED.value)
NOTE = "imputed API-equivalent, not billed"


def resolve(cfg: dict) -> dict:
    """The config's limits over the defaults; null turns a limit off."""
    given = cfg.get("limits", {})
    if not isinstance(given, dict):
        raise SystemExit("loop/config.json: limits must be an object")
    if unknown := sorted(given.keys() - DEFAULTS.keys()):
        raise SystemExit(f"loop/config.json: unknown limits {unknown}; "
                         f"known: {sorted(DEFAULTS)}")
    out = {**DEFAULTS, **given}
    for key, value in out.items():
        if value is None:
            continue
        kinds = int if key == "max_consecutive_failures" else (int, float)
        if (isinstance(value, bool) or not isinstance(value, kinds)
                or not math.isfinite(value) or value <= 0):
            raise SystemExit(f"loop/config.json: limits.{key} must be a "
                             f"positive number or null, not {value!r}")
    return out


def task_key(text) -> str | None:
    """Task identity: the whole text, ignoring case and punctuation.

    Not the attempt slug: that is cut at 40 characters, which would merge
    different tasks with the same opening words."""
    if not isinstance(text, str):
        return None
    return re.sub(r"[\W_]+", " ", text.casefold()).strip() or None


def failure_streak(rows, key: str) -> int:
    """Failures of one task since it last merged. rows: newest first."""
    n = 0
    for row in rows:
        if key not in (row["task_key"], task_key(row["task_title"])):
            continue
        if row["state"] == State.MERGED.value:
            break
        n += row["state"] in FAILED
    return n


def record_breach(db, attempt_id: str, cfg: dict) -> None:
    """Flag the attempt if its recorded cost is over the per-attempt cap."""
    cap = resolve(cfg)["per_attempt_cost_usd"]
    row = db.attempt_detail(attempt_id)["attempt"]
    if (cap is not None and row["cost_usd"] is not None
            and row["cost_usd"] > cap and row["breached_cap_usd"] is None):
        db.update_attempt(attempt_id, breached_cap_usd=cap)
        print(f"  LIMIT BREACH: {describe_breach(row['cost_usd'], cap)}; "
              "further run-once launches need --override-limits")


def describe_breach(cost, cap) -> str:
    return f"${cost:.2f} is over the ${cap:.2f} per-attempt cap ({NOTE})"


def _today() -> str:
    return datetime.now(timezone.utc).date().isoformat()


def _cost_blocks(db, lim) -> list[str]:
    """Blocks that apply to every task."""
    blocks = []
    cap = lim["per_day_cost_usd"]
    spent, _ = db.day_spend(_today())
    if cap is not None and spent >= cap:
        blocks.append(f"daily cap: ${spent:.2f} spent today (UTC) of "
                      f"${cap:.2f} ({NOTE})")
    if lim["per_attempt_cost_usd"] is not None:
        blocks += [
            f"per-attempt cap: {row['id']} cost "
            + describe_breach(row["cost_usd"], row["breached_cap_usd"])
            for row in db.open_breaches()]
    return blocks


def _streak_block(n, lim, what) -> str:
    return (f"failure budget: {n} consecutive failures (max "
            f"{lim['max_consecutive_failures']}) on {what}")


def active_blocks(db, cfg: dict, task_hint: str | None) -> list[str]:
    """Why run-once must not start an agent for this task; [] if it may."""
    lim = resolve(cfg)
    blocks = _cost_blocks(db, lim)
    key, budget = task_key(task_hint), lim["max_consecutive_failures"]
    if key and budget is not None:
        n = failure_streak(db.task_outcomes(), key)
        if n >= budget:
            blocks.append(_streak_block(n, lim, "this task"))
    return blocks


def headroom_warning(db, cfg: dict) -> str | None:
    """A warning, not a block: most attempts cost far less than the cap."""
    lim = resolve(cfg)
    day, attempt = lim["per_day_cost_usd"], lim["per_attempt_cost_usd"]
    if day is None or attempt is None:
        return None
    left = day - db.day_spend(_today())[0]
    if not 0 < left < attempt:
        return None
    return (f"warning: ${left:.2f} headroom left today is less than the "
            f"${attempt:.2f} per-attempt cap; one attempt could pass the "
            "daily cap")


def status_lines(db, cfg: dict) -> list[str]:
    lim = resolve(cfg)
    show = lambda v: "off" if v is None else f"${v:.2f}"
    budget, cap = lim["max_consecutive_failures"], lim["per_day_cost_usd"]
    spent, unknown = db.day_spend(_today())
    lines = [
        f"limits, {NOTE}:",
        f"  per attempt {show(lim['per_attempt_cost_usd'])}; per day "
        f"{show(cap)}; max consecutive failures per task "
        f"{'off' if budget is None else budget}",
        f"  today (UTC): ${spent:.2f} spent, "
        + ("no daily cap" if cap is None
           else f"${max(0, cap - spent):.2f} headroom")
        + (f"; {unknown} attempt(s) with unknown cost not counted"
           if unknown else "")]
    if warning := headroom_warning(db, cfg):
        lines.append(f"  {warning}")
    blocks = _cost_blocks(db, lim)
    if budget is not None:
        rows = db.task_outcomes()
        # dict: one entry per task, in order.
        for key in dict.fromkeys(r["task_key"] or task_key(r["task_title"])
                                 for r in rows):
            if key and (n := failure_streak(rows, key)) >= budget:
                name = key if len(key) <= 60 else key[:57] + "..."
                blocks.append(_streak_block(n, lim, f"task {name!r} "
                                            "(blocks only that task)"))
    lines += [f"  BLOCKED by {b}" for b in blocks]
    lines.append("  run-once --override-limits bypasses blocks for one run"
                 if blocks else "  no active block")
    return lines


def row_flags(row) -> str:
    """Suffix for an attempt's line in status and history."""
    out = ""
    if row["breached_cap_usd"] is not None:
        out += (" LIMIT BREACH: "
                + describe_breach(row["cost_usd"], row["breached_cap_usd"])
                + (f", overridden by {row['breach_cleared_by']}"
                   if row["breach_cleared_by"] else ""))
    if row["limits_override"]:
        out += f" LIMITS OVERRIDDEN: {row['limits_override']}"
    return out
