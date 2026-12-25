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

## E0 executor fill

The five scaffold bodies in `rust/host-web/src/contract.rs` are
implemented with no signature, type, constant, or scaffold-test
changes. Controller diffs emit key events in standard button
order; a disconnected next snapshot releases every held button
and a disconnected prev snapshot counts as nothing held. The
event queue is bounded drop-oldest with a dropped count; an
evicted key release is synthesized at the head of the next
drain, deduplicated per key in latest-eviction order, including
at capacity 0. Storage completions queue unbounded in arrival
order. Controller snapshots replace by id in first-seen order
and persist across drains as state; a disconnected snapshot is
reported once, then removed. Three tests pin the persistence,
zero-capacity, and synthesis-order behavior. One private field
holds synthesized releases between eviction and drain. The
module stays alloc-only (`rg "std::"` finds nothing), and
`cargo fmt` reformatted scaffold enum variants in the same file.

Checks: `cargo test -p idt3-host-web` 18 passed, 0 failed.
Clippy with `-D warnings` clean. `cargo fmt --check` clean
after formatting. Guardrails source and `sanity.py --quick`
fail on a pre-existing branch defect, not this fill:
`cargo metadata` for `harness/match-runner/Cargo.toml` cannot
update its lock file under `--locked`, failing 5 guardrail
checks. Verified identical at scaffold tip `ecbc57b` with the
fill stashed. The lock file is in `harness/`, outside this
slice; arbiter owns the fix.

## E0 accepted

Arbiter verdict 2026-12-25: accepted. Independently reran
`cargo test -p idt3-host-web` (18 passed) on the pushed fill
`e85cd06`. The guardrails defect was merge integration, not the
fill: main's match-runner lock predates the 7.2 runtime gaining
its `idt3-client` dependency, so `--locked` metadata failed.
Regenerated `harness/match-runner/Cargo.lock` (adds `idt3-client`
only); guardrails source ok (300 seams, 106 retired) and
`sanity.py --quick` clean. Next: E1 host-web beside the product.

## E1 host-web beside the product, scaffold

Arbiter scaffold: `rust/host-web/src/heap.rs` free-list heap
core over a `Grow` trait, native-tested against fake memory
(alignment above 8, non-overlap, reuse without growth,
coalescing, growth refusal, zero-sized). `rust/host-web/src/wasm.rs`
export surface: `idt3_abi_version`, `idt3_alloc`/`idt3_free`,
`idt3_queue_key`, `idt3_drain_frame`, `idt3_dropped`. Crate is
`no_std` on wasm32 and builds as cdylib plus rlib. Executor fill:
allocator bodies, wasm exports with global allocator and panic
handler, CallbackTransport off std collections, JS shell in
`web/host.js` with a Node round-trip test, and
`tools/build-host-web.sh` reporting wasm size (report-only).
