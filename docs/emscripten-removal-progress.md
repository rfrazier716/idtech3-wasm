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

## E1 executor fill

Heap, wasm exports, JS shell, and build script landed with no
signature or scaffold-test changes. The heap is a first-fit
free list sorted by address, splitting and coalescing on
every free, block extents rounded to 16 so alignment carves
never leave slivers. Free-block metadata lives in a fixed
1024-entry table inside the `Heap` value, not in heap
memory: native tests run over fake addresses that cannot be
dereferenced, and the wasm global allocator cannot allocate
its own metadata without recursing. A freed block that
cannot merge when the table is full is leaked, never
corrupting the list; the bound is revisited when the engine
composes on this heap. Two tests added: split remainder
reuse, and a 512-round churn that coalesces back to one
whole-heap block.

CallbackTransport is off std: `BTreeMap` endpoints (id order
makes resolve-by-label deterministic), alloc `VecDeque` and
`Box`, behavior unchanged, native tests green. `idt3-runtime`
compiles for `wasm32-unknown-unknown` as-is; no defect there.

Wasm exports are filled: global allocator over the heap
starting at the linker symbol `__heap_base` (first address
past static data and stack, so heap blocks cannot collide
with either), growth through `memory.grow` that first spends
pages the linker already reserved, panic handler traps via
`unreachable`, and the event queue (capacity 1024) behind a
spinlock cell with the safety argument in the module docs.
Scaffold attributes needed `#[unsafe(no_mangle)]` for edition
2024; the scaffold form only failed on the wasm target,
which native checks never compile. `web/host.js` is the
hand-written shell: grouped import table (`log`, `clock`,
`random`) with real browser defaults, ABI version check,
wrapped alloc/free/queueKey/drainFrame/dropped plus memory.
`web/host.test.mjs` round-trips it under Node;
`tools/build-host-web.sh` builds, copies to
`dist-host/host_web.wasm` (gitignored), prints size
report-only, and runs the Node test, failing clearly when
Node is absent. The module imports nothing and exports
memory plus the six `idt3_*` functions.

Checks: `cargo test -p idt3-host-web` 26 passed, 0 failed
(18 prior, 6 heap scaffold, 2 added). Clippy `-D warnings`
clean native and for `wasm32-unknown-unknown`. Node test 3
passed. Wasm size 15,386 bytes, report-only.

Defect flag for the arbiter: guardrails source and
`sanity.py --quick` fail on one cause. The no-globals check
flags the two interior-mutable statics in
`rust/host-web/src/wasm.rs` (the heap and the event queue),
and `rust/README.md` bans such statics with no exemption
path in the check. The export surface has no handle
parameter, so module state has nowhere else honest to live;
hiding it in heap memory to evade the scan would be gaming
the check. The arbiter owns the resolution: a named
exemption for the host-web wasm statics in the guardrail, or
a scaffold redesign around an explicit handle.

## E1.1 handle-based host state, named allocator exemption

Arbiter resolution of the E1 defect flag, split by what each
static actually is. The event queue had no reason to be a
global: it is ordinary host state, so it moved behind an
explicit handle instead of earning an exemption.
`idt3_create` returns an opaque `*mut HostState`
(`Box::into_raw` over the queue), `idt3_destroy` frees it,
and `idt3_queue_key`, `idt3_drain_frame`, and `idt3_dropped`
take the handle. Null is safe everywhere: queue and destroy
are no-ops, drain and dropped return 0. The shell creates
the handle in `loadHost`, closes over it, and releases it
through `api.destroy()`; two instances share nothing but the
allocator, which the Node test now asserts directly.

The heap is different. `GlobalAlloc` is static by language
design, reached through a `#[global_allocator]` static, so
the heap behind it cannot be handle-based. Hiding it in heap
memory to evade the scan would be gaming the check, so it
stays visible as the single named exemption: the no-globals
guardrail allows exactly one interior-mutable static, named
`HEAP`, in exactly `rust/host-web/src/wasm.rs`, and counts
it in every run (`1 allocator exemption`). Everything else
still rejects, with negative tests proving each edge: `HEAP`
in another file, a second interior-mutable static beside it,
a differently named static in the same file, a second `HEAP`,
and non-interior findings (`static mut`, raw pointer) on
`HEAP` itself. `rust/README.md` records the exception and
why beside the no-globals rule.

Checks: `cargo test -p idt3-host-web` 26 passed.
`tools/build-host-web.sh` built and ran the Node shell test,
4 passed including two-instance independence and destroy;
wasm size 16,116 bytes, report-only (15,386 before, the
handle surface is the growth). Guardrails test module 81
tests OK (6 skipped), including the new exemption cases.
Guardrails source ok, no-globals line reading 265 files, 14
statics, 1 allocator exemption. `sanity.py --quick` clean.
No defect flags.

## E1 accepted

Arbiter verdict 2026-12-25: accepted at `8fe6fe7`.
Independently reran `tools/build-host-web.sh`: Node shell tests
4 passed, wasm 16,116 bytes report-only, zero imports. The
no-globals resolution stands as designed: event state behind an
explicit handle, exactly one named allocator exemption with
negative tests. Next: E2, 8.1 console, UI host, cinematics.
