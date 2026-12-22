"""Explicit state machine for one eval-loop attempt.

The loop is deterministic scaffolding around a nondeterministic agent:
every phase transition is named, validated here, and persisted to the
DB (attempts.state + events) before the next phase runs. An invalid
transition is a bug in the loop, never something to paper over.
"""
from enum import Enum


class State(str, Enum):
    CREATED = "created"                # run + attempt rows exist
    BRANCHED = "branched"              # attempt/<date>-<slug> checked out
    AGENT_RUNNING = "agent_running"    # agent process launched
    AGENT_DONE = "agent_done"          # agent exited 0
    AGENT_FAILED = "agent_failed"      # agent exited nonzero / timeout
    COMMITTING = "committing"          # loop commits whatever exists
    EVAL_QUEUED = "eval_queued"        # pipeline: waiting for eval lane
    EVALUATING = "evaluating"          # independent gate running
    EVAL_PASSED = "eval_passed"
    EVAL_FAILED = "eval_failed"
    MERGING = "merging"
    MERGED = "merged"                  # terminal: landed on main
    KEPT_BRANCH = "kept_branch"        # terminal: branch kept, not merged
    NOOP = "noop"                      # terminal: no substantive change
    ABORTED = "aborted"                # terminal: guard tripped pre-agent


TERMINAL = {State.MERGED, State.KEPT_BRANCH, State.NOOP, State.ABORTED}

TRANSITIONS = {
    State.CREATED: {State.BRANCHED, State.ABORTED},
    State.BRANCHED: {State.AGENT_RUNNING, State.ABORTED},
    State.AGENT_RUNNING: {State.AGENT_DONE, State.AGENT_FAILED, State.ABORTED},
    # Even a failed/timed-out agent gets its work committed and
    # evaluated: partial work is history, and the gate, not the
    # agent's exit code, decides mergeability.
    State.AGENT_DONE: {State.COMMITTING},
    State.AGENT_FAILED: {State.COMMITTING},
    # committing -> noop: admission, an empty diff never reaches the gate.
    State.COMMITTING: {State.EVALUATING, State.EVAL_QUEUED, State.NOOP},
    State.EVAL_QUEUED: {State.EVALUATING, State.KEPT_BRANCH},
    # evaluating -> eval_queued: pipeline crash recovery requeues.
    State.EVALUATING: {State.EVAL_PASSED, State.EVAL_FAILED,
                       State.EVAL_QUEUED},
    # eval_passed -> eval_queued: main moved with overlap, rebased,
    # full gate re-runs against the new main before merging.
    State.EVAL_PASSED: {State.MERGING, State.NOOP, State.KEPT_BRANCH,
                        State.EVAL_QUEUED},
    State.EVAL_FAILED: {State.KEPT_BRANCH},
    State.MERGING: {State.MERGED, State.KEPT_BRANCH},
    State.MERGED: set(),
    State.KEPT_BRANCH: set(),
    State.NOOP: set(),
    State.ABORTED: set(),
}


class InvalidTransition(RuntimeError):
    pass


def check_transition(old: State, new: State) -> None:
    if new not in TRANSITIONS[old]:
        raise InvalidTransition(f"{old.value} -> {new.value} not allowed")
