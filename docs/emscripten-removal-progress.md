# Emscripten removal campaign progress

Plan: `docs/emscripten-removal-plan.md`, approved by Ryan
2026-12-25 with amendments (SDL dropped from wasm, kept available
for a future native client, native client postponed; PC parser
owned by the botlib campaign's `rust/script`; size budget
undecided, report-only until Ryan sets one).

Branch `emscripten-removal-campaign`, worktree
`~/workspace/idtech3-emscripten`, based on the 7.2 tip `82f1416`
merged with main `1ae0434` (botlib architecture and runner).
Merge conflict in `rust/guardrails.toml` resolved as a union:
7.2 check shims and botlib match-runner both kept.

## E0 boundary and contract scaffold

Arbiter scaffold landed first, executor fill follows:

- `docs/emscripten-removal-plan.md`: approved plan, decisions,
  inventory, milestones, collision rules, carried items, defect
  flags.
- `rust/host-web/src/contract.rs`: host contract scaffold.
  `FrameInput`/`HostRequest` step shape, explicit `Capabilities`,
  engine key numbers, standard-layout `ControllerSnapshot` with
  `STANDARD_BUTTON_KEYS` mapped to `K_PAD0_*` values, storage as
  named byte blobs, bounded `EventQueue`, `Host` trait, fake-host
  test. Bodies marked `unimplemented!("E0 executor fill: ...")`
  with acceptance tests in the same file: controller diff order,
  disconnect release, queue drain order, overflow drop-oldest
  with count, key-release survival across overflow, snapshot
  replacement, fake-host request order.

Defect flag carried to E2: `rust/client` `MAX_KEYS` 356 versus C
`MAX_KEYS` 372; pad/console keys above 355 ignored by Rust input.
