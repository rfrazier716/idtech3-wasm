# Fix plan

**Incomplete.** This plan is meant to hold every actionable suggestion
from an external architecture review. The session that wrote it had no
permission to read that review, so it contains only what the task
description stated plus gaps found in this repository while doing
Phase 1. Nothing here is a guess at the review's other contents.
Before Phase 2 is scheduled, someone with access has to add the rest.

Status values: `open`, `code written, not run`, `done`,
`pending-decision`.

## Phase 1: make the gate and the metric trustworthy

### 1.1 Loop gate integrity (code written, not run)

A candidate must not be able to loosen the gate that judges it, and
small within-tolerance errors must not add up across merges.

Acceptance criteria:

- [ ] Harness code, tolerances, and asset guard run from the baseline
      commit, not from the candidate's copies.
- [ ] Every candidate is compared with a frozen all-C reference as well
      as with the previous main.
- [ ] A test proves that a behavior-changing candidate that loosens
      tolerances still fails.
- [ ] A test proves that two merges, each within tolerance of main,
      fail once their sum leaves tolerance of the reference.
- [ ] The full gate passes on an unchanged engine.

### 1.2 Progress metric blind spots (code written, not run)

Acceptance criteria:

- [ ] Legacy weights come from the committed baseline, not from the
      build being measured.
- [ ] Rust and shim execution is measured, not hard-coded to 0.
- [ ] Interpreter work is counted per dispatched instruction, so
      replacing the VM registers as progress.
- [ ] `loop/profile-baseline.json` re-frozen on the all-C engine with
      interpreter accounting. **Until then the interpreter stays out of
      the metric** and `tools/profile.py` prints a warning.
- [ ] After re-freezing: two seeded runs give identical counts, and the
      baseline engine measures 0% progress.

Operator steps, on the all-C engine:

```bash
source ~/workspace/emsdk/emsdk_env.sh && ./tools/build-profile.sh
.venv/bin/python tools/profile.py run --repeat 2 --samples 10 --freeze-baseline
.venv/bin/python tools/profile.py run --repeat 2 --samples 10   # expect 0.000%
```

### 1.3 Slice-oracle rule (done, documentation only)

Acceptance criteria:

- [x] The loop prompt, `docs/harness.md`, and `docs/behavior-tree.md`
      require each slice to bring an oracle for paths the seeded demo
      does not exercise.
- [x] The silent-mixer class of false pass is named explicitly.

## Pending decisions

Not to be implemented until Ryan decides.

| Item | Question | Status |
|---|---|---|
| `OP_CVFI` rounding correction | Correct the rounding, or keep today's behavior as a contract quirk? | pending-decision |
| Single renderer cutover | Allow the renderer to be replaced in one cutover, as an exception to slice-by-slice substitution? | pending-decision |
| Unlinked equals done | Does a C implementation count as replaced once it is no longer linked, or only once it is deleted? | pending-decision |
| VoIP, Mumble, AVI | Drop these features instead of porting them? | pending-decision |

## Later phases

Phases 2 and up from the review: **not transcribed** (see top).

Gaps found in this repository during Phase 1, not yet scheduled:

| Gap | Acceptance criterion | Status |
|---|---|---|
| Oracles under `harness/oracles/` are not run by the gate | The gate runs the merged oracles from the baseline commit and fails on any failure | open |
| CI does not run `loop/tests` | The build workflow runs them on every push | open |
| The profile build's flags come from the candidate, so it could leave legacy code uninstrumented | The measurement fails if functions instrumented in the baseline lose their counters while still linked | open |
