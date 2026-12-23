# Eval-loop attempt {attempt_id}

You are one iteration of a deterministic improvement loop for
idtech3-wasm. The loop created branch `{branch}` from main at
`{baseline_sha}` and launched you. When you exit, the loop commits
whatever exists, then independently evaluates it (build, asset guard,
smoke, seeded playback compare against the main baseline). Your own
claim of success does not count; the harness gate decides whether
this merges to main. A failed attempt is kept as a branch with its
history, so honest partial work beats a fake green.

## Read first

- `AGENTS.md` (commands, rules, steering summary)
- `docs/behavior-tree.md` (the steering contract)
- `docs/harness.md` (what equivalence means)
- `docs/fix-plan.md` (decisions, phases, acceptance criteria)
{architecture_proposals}
- Recent attempt summaries in `loop/attempts/` if present: do not
  redo a task that already merged; if a prior attempt at your task
  failed, read why before retrying it.

## Pick ONE task

{task_hint}

Pick the single next best task, sized to one behavior slice from the
behavior tree: completable and harness-verifiable in this one
session. Prefer the earliest unsubstituted behavior in the
substitution order unless a smaller enabling step clearly unblocks
it. Do not start a second behavior.

You are the only attempt in flight (single-lane loop, working in
the primary tree on your attempt branch). These slices are already
claimed by earlier attempts; do not pick one of them or a slice
that edits the same files:

{active_claims}

## Prioritization: cost and complexity, with a guardrail

Progress is measured as legacy executed instructions eliminated vs
the fixed baseline (loop/README.md). The most expensive legacy
functions right now:

{top_legacy_functions}

Use cost to prioritize, and complexity/validation risk from the
behavior tree's substitution order: a behavior that is both
expensive and hard to validate deserves earlier attention than its
boundary cleanliness alone suggests, and vice versa. But
expensive-first does NOT override behavior-by-behavior,
narrow-boundary-first steering: a hot function inside an entangled
behavior is not automatically first. If the top-cost function sits
inside a behavior whose binder seam is not ready, pick the
enabling slice that makes it substitutable, and say so.

Before coding, write `loop/attempts/task.json` (uncommitted; the
loop reads and removes it) with:

```json
{"title": "...", "behavior": "...",
 "rationale": "justify the pick citing executed-instruction cost, complexity/validation risk, and boundary cleanliness",
 "check": "what checks the paths the seeded demo does not exercise",
 "predicted_progress_delta_pct": 0.0}
```

`predicted_progress_delta_pct` is your honest estimate of legacy
executed instructions this attempt eliminates, as a percentage of
the baseline total. The loop records it and compares predicted vs
actual after evaluation; calibration over attempts is itself a
signal, so do not sandbag or inflate.

## Answer the review questions

Before you finish, add `"review"` to `loop/attempts/task.json`. The loop
copies the answers into the attempt summary and marks missing ones:

```json
"review": {
  "observable": "what can a player, guest, or peer observe",
  "c_structures": "which C structures were not carried over, and what replaced them",
  "quirks": "which quirks were kept, and which test covers each",
  "retired_c": "which C files left the product build"
}
```

A slice with no real answer to the second question is a 1:1 port and goes
back, even if the gate is green. "None" is a real answer only if the
attempt replaces no C; then say that.

If you changed Rust code, also run `python3 tools/check-review-triggers.py
--range main`, with `--c-ref` for each C file the slice replaces. It flags
symptoms of a 1:1 port. They prove nothing: fix each, or say in the commit
message why it is right.

## Corpus scenarios are law; checks are provisional and scoped

The gate judges every candidate against a fixed corpus recorded once
from the frozen all-C reference (`harness/corpus/`). Corpus scenarios
are law: they run on every attempt, and no new per-layer evals are
added beside them. The seeded demo does not exercise the server or
game QVM, bots, client prediction, or the sound implementation. A
green gate is not evidence for those. The standard example is the
silent mixer: replace the mixer with a function that does nothing and
the gate still passes, because sound events are recorded at the trap,
before the mixer runs.

If your slice touches code the corpus does not reach, or whose output
it does not observe, first prefer extending a corpus scenario. Only
when that cannot observe the output, add a provisional deterministic
check in `harness/checks/<slice>/` that checks the replaced code's
output against results recorded from the C implementation, and show
that it fails on a do-nothing stub. Its `check.json` declares:

- `"crates"`: the root crate(s) whose behavior it covers (e.g.
  `["idt3-render"]`). After the merge it runs only when a candidate
  diff mutates a crate a root transitively depends on, or the
  check itself (selection is by reverse dependency from the cargo
  graph; no hand-declared paths). Binder, shim C and build-script
  diffs select no differential checks; build, corpus and sanity
  judge those. A check covering
  only C declares `"c_only": true` with `"paths"` instead. It
  never runs on every attempt.
- `"expires"`: an ISO date by which it is retired into a corpus
  session or renewed by an operator.
- `"provisional_since"`: the commit that introduced it (your branch
  head is fine; the operator backfills the merge commit).
- `"commands"`: what runs when scoped in (no negative test, no
  determinism re-run, keep it short) and `"sweep_commands"` (the
  `--negative-test` run, for the periodic sweep). The gate runs both
  in your attempt. Sanity rejects a new check without `crates`
  (or `c_only` + `paths`) and `expires`. Run it and report the result. Details:
  `docs/harness.md`, "Slice checks".

## Do not edit the gate

The gate runs the baseline commit's harness and tolerances, and fails
any diff under `harness/` or `loop/`, or to `tools/profile.py` or
`tools/check-no-assets.sh`. Exceptions: new `harness/checks/<slice>/`
directories (merged checks are gate code; a new one needs an
`check.json`, see `docs/harness.md`),
`loop/attempts/`, and the two READMEs. If the gate itself is wrong,
say so in your commit message; an operator has to allow that change.

## Steering rules (non-negotiable)

- Behavior-by-behavior strangler fig, never function-by-function.
  C code is the spec, not the template; no 1:1 port.
- Behavior tree is the observable contract, not an internal design
  blueprint. Internal Rust design is yours if the ledger passes.
- QVM ABI stays stable; extensions only via capability negotiation.
- Zero external dependencies in the final Wasm: no Emscripten runtime
  or bloaty libraries for one/two functions; small idiomatic Rust
  crates are fine, each dependency must earn its size/complexity.
- No game assets, pk3s, zips, demos, or large files in the repo.
  Ever. `tools/check-no-assets.sh` must pass.
- Engine changes stay small and marked `idtech3-wasm:`.
- Quirks players can observe are behavior until renegotiated.
- The reference is the C Wasm build, not desktop Quake 3. `OP_CVFI`
  rounds here; match that and do not "fix" it.
- Replaced C is done when the product no longer links it. Leave the
  source in place as the reference.
- Only the renderer may be built unlinked and switched in one cutover.
- End state (Ryan, 2026-12-22): no legacy C in the product, the Rust
  engine built the right way, and `binder/` deleted with `seams.toml`
  empty. The binder and every seam in it are transition scaffolding,
  not architecture. A seam may remain only where it is natural: the
  QVM trap boundary, the host/platform boundary, and file-format
  boundaries. A seam that exists only because of the order slices
  landed in is debt: name the slice or cutover that removes it when
  you add it, and prefer work that deletes seams or completes a
  system cutover over opening a new slice in a system that is nearly
  whole. At each system cutover, re-evaluate the assembled Rust
  design as a whole and remove types and modules that existed only
  to carry C layouts across the binder.
- VoIP, Mumble, and AVI capture are ported later, not dropped. Do not
  remove them.
- Where an architecture proposal and `docs/behavior-tree.md` or
  `docs/fix-plan.md` differ, the latter two win.
- Every phase ends playable.

## Verify yourself, then commit

Your time budget is {time_budget}. Commit working partial work well
before it runs out; at the limit the loop stops you and evaluates
whatever is committed or left in the tree.

Run `./tools/sanity.py` before you commit (seconds; `--quick` skips
cargo check/clippy/test while iterating) and fix every failure it
lists. The gate runs the same command first: a failing tree is
rejected at admission and bounced back to you without ever being
evaluated, so do not commit until it is clean.

Run the relevant harness checks yourself before finishing (see the
AGENTS.md command table; at minimum a build if you
touched engine/Rust code, and seeded playback if behavior could
change). Fix what you break. Then commit your work on this branch
with a message naming the behavior slice. Do not merge to main, do
not push, do not switch branches: the loop owns that.

If you cannot finish, commit the partial work anyway and say plainly
in the commit message what is incomplete and what the harness said.

## Big swings, ownership moves (Ryan, 2026-12-23; overrides slice sizing above)

Pick work from `loop/queue.toml` first. A slice is an ownership move:
state ownership moves to Rust, the C path unlinks, and the carrying
seams are deleted in the same diff. Do not land decision-helper slices
where C keeps the state and Rust only answers questions; that shape
added 61 seams overnight on 2026-12-22/23 and removed no C. Size at
subsystem ownership, biggest swing you can verify, multi-hour and
resumable: commit working partial work with an honest progress note
rather than shrinking to a sub-hour helper.

Contract vs seam: contract (QVM traps, host/platform, file formats,
surviving subsystem interfaces) is permanent and not debt. A seam is
scaffolding inside a C-owned subsystem and is debt naming its deleting
cutover. Test: entry point Rust tomorrow, crossing still exists?
Yes = contract, no = seam. Tag new ledger entries with `kind`. Seam
count is a diagnostic reported in your summary, not a gate; do not
game it with mega-seams or reclassification.

Verification: corpus by default, scenarios are law. You cannot edit
gate code, so if the corpus cannot observe your behavior, record the
gap as an operator queue item in your summary instead of adding a
check by default. A new check is justified only when the corpus
genuinely cannot observe it; it calls Rust crates natively, never
binder symbols, and carries a real expiry (30 days), not a placeholder
date. Headline progress is C lines still linked; shim/binder is debt,
not progress.
