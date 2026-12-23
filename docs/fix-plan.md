# Fix plan

Every actionable suggestion in
[architecture-proposal-claude-opus.md](architecture-proposal-claude-opus.md)
("the proposal"), as phased work with acceptance criteria. "P1"
to "P9" refer to the proposal's sections. The reasoning is there; this
file says what has to be true for an item to be done.

These phases are work packages. They are not the product phases 0 to 3
in [plan.md](plan.md): fix-plan phases 1 and 2 harden the harness, and
phases 4 to 9 carry out plan.md's Phase 2. The order of slices is set by
[behavior-tree.md](behavior-tree.md).

A box is ticked only when the check was actually run and passed.

## Decisions (Ryan, 2026-12-19)

| Item | Decision |
|---|---|
| `OP_CVFI` | **Keep the Wasm behavior.** `Q_ftol` is `lrintf` on this target (`q_shared.h:466`), which rounds; x86 builds truncate. This is an accepted, documented divergence. No desktop matching, because there is no legacy interop to preserve. The C reference is not changed. |
| Renderer | **Single cutover approved**, as the sole exception to incremental substitution. Built in slices, switched once. |
| "Done" | **Unlinked equals done** for replaced C. Deleting it is later cleanup. |
| VoIP, Mumble, AVI capture | **Port in a later phase** (phase 8). Not dropped. |
| Order | **Reorder approved**: snapshot codec second, collision before sound, botlib after the server host, platform split into clock first and Emscripten removal last. |

The proposal recommended correcting `OP_CVFI` and dropping
VoIP/Mumble/AVI. The decisions above override it.

Not individually ruled on. This plan follows the proposal as the working
default, and Ryan can overrule any of them:

| Item | Working default | Earlier position |
|---|---|---|
| GPU API | WebGL2 through explicit host imports | plan.md: `wgpu` |
| Wire protocol | No fork during the rewrite; it would discard the demo corpus | plan.md: may fork |
| How Rust is joined to C | Static library linked into the same Wasm module | plan.md: separate Wasm module |
| Shared entity storage | Guest memory is authoritative | Tree: free-form |

## Phase 1: make the gate and the metric trustworthy

### 1.1 Loop gate integrity

A candidate must not be able to loosen the gate that judges it, and
small within-tolerance errors must not add up across merges. (P1, P9.1)

- [x] Harness code, tolerances, and asset guard run from the baseline
      commit, not from the candidate's copies.
- [x] Every candidate is compared with a frozen all-C reference as well
      as with the previous main.
- [x] A test proves that a behavior-changing candidate that loosens
      tolerances still fails.
- [x] A test proves that two merges, each within tolerance of main,
      fail once their sum leaves tolerance of the reference.
- [x] The loop test suite passes.
- [x] The full gate passes on an unchanged engine.

Evidence, 2026-12-19: `python3 -m unittest discover loop/tests`, 26
tests, all pass, against a stub engine and stub harness. It includes
`test_loosened_tolerance_still_fails`: a candidate that changes
behavior and loosens the tolerance is rejected by gate-integrity, and
with `--allow-gate-changes` it is still rejected by seeded-compare.
`test_drift_fails_against_reference` covers the two-merge case.

Full gate on commit `3c36780` (engine unchanged), run with
`python3 -m loop evaluate --allow-gate-changes --skip-measure` in a
separate clone: every step passed. Against both main and the frozen all-C
reference: 2,392 ledger events each, 0 differences.

### 1.2 Progress metric blind spots

(P1)

- [x] Legacy weights come from the committed baseline, not from the
      build being measured.
- [x] Rust and shim execution is measured, not hard-coded to 0.
- [x] Interpreter work is counted per dispatched instruction, so
      replacing the VM registers as progress.
- [x] `loop/profile-baseline.json` re-frozen on the all-C engine with
      interpreter accounting.
- [x] After re-freezing: two seeded runs give identical counts, and the
      baseline engine measures 0.000% progress.
- [x] A dump read with the wrong record layout is rejected.

Evidence, 2026-12-19, `demo088-test1`, seed 1337, 10 samples:

| Measurement | Result |
|---|---|
| Freeze, two runs | Identical: 108,697,048 calls, 39,744,828,076 legacy instructions |
| Verify, two more runs | Identical, same totals, progress 0.000%, ours 0, shim 0 |
| Interpreter loop | 136,068,614 dispatches x 52 = 17.8% of the baseline |
| Scratch build with a probe named `idt3_rs_probe` | ours = 10,836 = 301 frames x 36 instructions |

The earlier baseline (445,505,836) was invalid: the dump used a 48-byte
record stride where this compiler writes 56 bytes, so about five in six
functions were missing. Cost rankings quoted before this fix, including
those in the proposal, are void.

Limits: shim counting is covered by a unit test only, because the
compiler inlined the shim probe. The probe run counted one extra legacy
call (122 instructions in 39.7 billion); the cause is not known, and
wall-clock reads (2.1) are one candidate.

### 1.3 Slice-check rule

(P1, P3)

- [x] The loop prompt, `docs/harness.md`, and `docs/behavior-tree.md`
      require each slice to bring a check for paths the seeded demo
      does not exercise.
- [x] The silent-mixer class of false pass is named explicitly.

### 1.4 One consistent set of instructions

Two conflicting orders would send agents in different directions. (P9)

- [x] The proposal is in the repository and this plan covers all of it.
- [x] The decisions above are applied to `behavior-tree.md`, `plan.md`,
      and the loop prompt.

## Phase 2: enabling work before the first Rust slice

Proposal step 0 and P9.2 to P9.5. No behavior is substituted.

### 2.1 Virtual clock

`CG_MILLISECONDS` and `G_MILLISECONDS` return `Sys_Milliseconds()`, and
`GAME_INIT` gets `Com_Milliseconds()` as its seed argument.

- [x] One virtual clock under `Sys_Milliseconds` serves all three when
      the harness asks for it. Normal play keeps the real clock.
- [x] Guests seeded from these values produce the same random stream in
      two runs, including client-side effects.
- [x] Seeded self-check still reports 0 differences.
- [x] `docs/harness.md` no longer lists guest RNG and
      `trap_Milliseconds` as unpinned.

Done 2026-12-20 (Neon attempt, merged `01ed123`; agent hit its time
limit at exit 3 after committing, gate passed). Evidence: gate
`checks` step passed in 749.5s including the new
`harness/checks/virtual-clock/` check (synthetic qagame/cgame/ui
probes: `CG_`/`G_`/`UI_MILLISECONDS` and the `GAME_INIT` seed from one
virtual clock, identical guest PRNG streams across two runs under an
injected 180ms wall-clock stall including client-side sound effects,
distinct streams per seed, real clock in normal play, negative
unpinned-clock test fails as expected); seeded-compare and
reference-compare passed in the same gate.

### 2.2 Toolchain spike

Whether rustc and emsdk 6.0.12 can be linked together is the first risk
to retire.

- [x] A trivial Rust function, built as a static library for
      `wasm32-unknown-emscripten`, is linked into `ioquake3.wasm` and
      called from C.
- [x] It builds in CI with a pinned rustc version. (Green workflow run
      50542188052.)
- [x] Size added to the Wasm is recorded.
- [x] In the profile build, the function appears as "ours" with a
      nonzero count.

Evidence, 2026-12-19, rustc 1.100.1 (LLVM 23.1.5), emsdk 6.0.12 (LLVM 24):

| Check | Result |
|---|---|
| Link and call | `Com_Init` calls `idt3_rs_link_probe`, checks the value, and prints `rust: link probe ok`, seen in the menu, map, and timedemo smoke runs |
| Size | 2,316,579 to 2,316,860 bytes: +281, including the C call site and its strings |
| Profile, two runs | Identical; ours = 15 = 1 call x 15 instructions |
| Seeded compare, 10 samples | Pass against main and against the frozen all-C reference |
| CI | Green workflow run 50542188052 |

The extra console line costs 53 legacy calls (4,627 instructions), so
measured progress is -0.00001%.

Linking works, so a static library in the same module stays the plan.
What later slices need to know:

- **rustc's archive must be filtered.** It bundles `compiler_builtins`,
  and the linker used those for the C engine as well: `memcpy`, `memset`,
  `fmodf`, `rintf`, `sqrtf`, and about 30 others (+1,701 bytes instead of
  +281). That
  silently changes the C reference. `binder/build.sh` removes them and
  fails on any other unexpected object.
- **rustc cannot instrument this target.** It ships no profiler runtime
  for it, so emsdk's clang instruments rustc's LLVM IR. The LLVM of rustc
  must therefore not be newer than that of emsdk.
- **Private Rust functions need external linkage in the profile build.**
  Otherwise LLVM records them as `unit;name`, `tools/profile.py` does not
  recognize them, and their cost reads as 0. `binder/build.sh` handles
  this; checked with a private function in a scratch copy.
- Instrumentation runs after rustc's optimizer, so inlined Rust functions
  count toward their callers, as in C. The highest counter of a loop may
  not be its dispatch count; check that when the Rust VM lands (4.1).
- The toolchain pin is in `binder/`, not the repository root, because the
  gate exports only the paths in `BUILD_INPUTS` (`loop/gate.py`).

### 2.3 Trap signature table and transcripts

Done 2026-12-19 (Neon attempt, merged `f57552c`; agent hit its time
limit at exit 3 after committing, gate passed, check re-verified
independently by the operator). `harness/checks/qvm-traps/`:
`trap_signatures.json` (game 195, cgame 99, ui 96 traps + 31 vmMain
exports, explicit exceptions), generated `vm_trap_table.h`,
`record.py` scenario check. Verified: `test_table.py` 5/5;
`record.py --all --debug --repeat 2 --negative-test` PASS — ui
7,158 traps, cgame 36,398, game (live server + bots) 25,947 traps /
98 unique / 2 host-write events, 0 unpredicted writes everywhere,
byte-identical transcripts across repeats (sha256 match per QVM),
fault injection caught (14 unpredicted events).

- [x] One table gives each trap's number and argument kinds (`i32`,
      `f32`, string, input buffer, output buffer) for game, cgame, and
      ui. Traps that do not fit, such as entity linking and
      `LOCATE_GAME_DATA`, are explicit exceptions.
- [x] A transcript records calls, arguments, returns, **and every guest
      memory write**, including entity writes by the C server between
      calls.
- [x] A debug mode hashes all guest memory around each trap and reports
      writes the table does not predict. It reports none on the
      scenarios below.
- [x] Transcripts exist for all three QVMs. The game QVM needs a short
      live-server scenario with bots; the ui QVM needs a scripted menu.
- [x] Recording twice gives identical transcripts.

### 2.4 Opcode semantics

- [x] An opcode test run on the C Wasm build records what `OP_CVFI` does
      for positive, negative, halfway, and out-of-range inputs. The
      result is documented as the accepted divergence from desktop.
- [x] Integer division by zero, `i32::MIN / -1`, oversized shifts, and
      out-of-range float conversion each have a defined result and a
      test. C leaves these undefined.

Done 2026-12-20 (same Neon attempt, merged `01ed123`).
`docs/qvm-opcodes.md` records the contract: `OP_CVFI` rounds ties to
even, saturates out-of-range, `NaN -> 0` (49 recorded cases vs desktop
x86 truncation); div/mod by zero is a clean `ERR_DROP` VM fault,
`i32::MIN / -1 == i32::MIN`, `i32::MIN % -1 == 0`, shift counts mask to
5 bits. Verified by `harness/checks/qvm-opcodes/` (100 cases + 6
negative fault-injection checks) in the same passing gate `checks`
step.

### 2.5 Harness coverage gaps

| Gap | Acceptance criterion |
|---|---|
| Gate ignores `harness/checks/` | The gate runs the merged checks from the baseline commit and fails on any failure |
| CI does not run `loop/tests` | The build workflow runs them on every push |
| Profile flags come from the candidate | Measurement fails if a function instrumented in the baseline loses its counters while still linked |
| Harness screenshots count as engine cost | JPEG encoding for the harness is excluded from, or labelled in, the baseline |
| Harness and engine changes in one attempt | Rejected by the gate (done in 1.1, operator override only) |
| Tolerance changes | Need human review, enforced by the same rule |

- [x] Merged checks run in the gate, from the baseline commit.
- [x] CI runs `loop/tests`. (Green workflow run 50558567069, `loop-tests`
      job success.)
- [x] Lost counters fail the measurement.
- [x] Harness JPEG encoding is excluded from the baseline.
- [x] Gate and tolerance changes are rejected without the operator.

Evidence, 2026-12-20:

| Check | Result |
|---|---|
| Check step of the real gate, `qvm-traps` from baseline `68e8fe5` on this build | Pass in 566s: ui, cgame, game, 0 unpredicted writes, repeats identical, fault injection caught. The slowest command took 378s of its 900s limit |
| Candidate breaks, weakens, shadows, or deletes a merged check | Rejected by gate-integrity; with `--allow-gate-changes`, the baseline's copy still fails it (`loop/tests`, "silent mixer" stub) |
| `loop/tests` | 79 pass, also in a fresh clone with an empty environment, using the CI command |
| `huffman.c` built without counters (scratch build) | Measurement refused, naming all 5 of its functions still linked |
| Re-freeze on the all-C engine (`3c36780`), two runs | Identical: 108,697,048 calls, 38,594,667,505 legacy, 1,150,160,571 harness JPEG. The sum is the old baseline, 39,744,828,076 |
| This branch against the new baseline, two runs | Identical; same JPEG cost; ours 15; progress -0.0004% (startup code added in 2.2 and 2.3) |

Limits: the gate checks that a check passes, not that it is strong.

Operator correction, 2026-12-22: checks are provisional and
path-scoped. Corpus scenarios are law and run every attempt; no new
per-layer evals are added beside them. A merged check's `check.json`
declares `paths` (it runs only when the diff touches its module),
`expires` (retire into the corpus or renew by then; sanity fails an
expired check), and `provisional_since` (its introducing commit,
backfilled for the existing 26). A new check without `paths` and
`expires` is rejected at admission. The sweep still runs every
check regardless of scope.

Operator correction, 2026-12-22 (later): scoping is by crate, not
hand-declared paths. A check declares root `crates`; the gate reads
the cargo dependency graph (rust workspace + binder) and selects a
check when the diff mutates a crate a root transitively depends on,
so a shared-crate diff selects downstream checks automatically.
Binder, shim C and build-script diffs select no differential
checks (no root depends on the binder; no pseudo-crate fallback);
build, corpus and sanity judge those. `c_only` + `paths` remains only for a check covering
only C. The rename commit also ate the `n` of `can`/`than`/
`qboolean` before `check` in six engine files (article fix without
a word boundary); restored. Pipeline depth is 1: single lane.
`qvm-traps` checks the trap table, unpredicted writes, and repeatability;
it does not compare against transcripts recorded from the C reference.
Its spec (`check.json`) is new here, so until this merges the gate can
run it only with `--allow-gate-changes`.

## Phase 3: Rust structure and guardrails

Lands with the first crate, not before it: no empty scaffolding. Applies
to every later phase. (P2, P4, P5)

### 3.1 Crate layout

- [x] Day one is `rust/abi`, `rust/qvm`, and `binder/`. Other crates
      (`formats`, `vfs`, `collision`, `netcode`, `audio`, `render`,
      `server`, `client`, `bots`, `runtime`, `host-web`, `host-native`)
      appear only with their first slice. `tools/check` is never shipped.
- [x] `abi` depends on nothing and contains no behavior.
- [ ] The only system-to-system edges are `server -> collision`,
      `server -> netcode`, and `client -> netcode`. Everything else goes
      through `runtime`.
- [x] Systems are `#![no_std]` plus `alloc`. Exempt: `runtime`, the
      hosts, `binder`, `tools/check`.

Evidence, 2026-12-20. The rules are written down in
[rust/README.md](../rust/README.md).

| Check | Result |
|---|---|
| `cargo metadata` | `idt3-abi` has no dependencies, `idt3-qvm` only `idt3-abi`; no other crates in `rust/` |
| `cargo test` in `rust/` | 12 pass. They compare the ABI constants, the 60 opcode numbers, and the operand encodings with the C sources |
| Seeded faults in a scratch copy: two opcodes swapped, operand size wrong, branch operand not marked, ABI constants wrong | Each fails a test |
| `cargo build --release --target wasm32-unknown-unknown` | `abi` and `qvm` build |
| Engine with the binder using `abi::Word` in the link probe | `ioquake3.wasm` is byte-identical to the baseline `5151c03`, and so is the profile build. The optimizer inlines `abi`, so it is compiled into the product but leaves no symbol of its own |
| Seeded compare with the baseline, 10 samples; menu smoke | Pass: 2,392 events each, 0 differences |

Not ticked: the system-to-system edges. They are documented, but no two
systems exist yet, so nothing has tested the rule. `no_std` holds for
`qvm`, the only system so far. The checks that keep all of this true are
3.4; there the edge rule is tested on fixture crates.

### 3.2 Interface rules

Checked in review of each slice. Documented in
[rust/README.md](../rust/README.md) on 2026-12-20, but not ticked: no
system, `runtime`, entity storage, or extension exists yet to apply them
to. `abi::EntityNum` already takes its capacity at run time, default 1024.

- [ ] Plain structs and methods; data in, data out.
- [ ] Time and randomness are inputs. The harness step API is the same
      `Engine::step(FrameInput) -> FrameOutput` the browser calls.
- [ ] Errors are `Result`. Only `runtime` decides whether one drops the
      connection or is fatal.
- [ ] No trait with a single implementation. No event bus; frame order is
      written out in `runtime::step`.
- [ ] Shared entities stay in guest memory behind typed accessors that
      copy by offset. Engine-private entity data is a dense array indexed
      by `EntityNum`. Capacity is a runtime value, default 1024.
- [ ] Extensions use one query trap that maps a capability name to a trap
      number, outside the stock ranges; unknown names return
      "unsupported". Quake3e's `trap_GetValue` convention is checked
      before inventing one. Nothing ships before plan.md's Phase 3.

### 3.3 Binder rules

- [x] All FFI is in `binder/` (and `host-web`). C calls Rust; unavoidable
      calls the other way are listed in the manifest.
- [x] `longjmp` never crosses a Rust frame. Rust returns a status and a C
      shim raises the error afterwards. Panics abort.
- [x] Pointers are valid only during the call, except for listed cases
      with a stated owner and lifetime.
- [x] Layouts are asserted on both sides (`offset_of!`, `_Static_assert`).
- [x] No runtime switch between C and Rust in the product.
- [x] Where practical the binder exports the existing C symbol and the C
      file leaves the CMake source list, so callers stay untouched.
- [x] `binder/seams.toml` lists every crossing and the slice that removes
      it. A slice is not done while a seam it should remove exists.

Evidence, 2026-12-20. The rules are written down in
[binder/README.md](../binder/README.md).

| Check | Result |
|---|---|
| `llvm-nm` on `libidt3_binder.a` | One export, `idt3_rs_link_probe`, which is the one entry in `seams.toml`. No C function is imported |
| Search for `extern "C"`, `no_mangle`, `unsafe` in `rust/` and `binder/` sources | Only the probe in `binder/`; `abi` and `qvm` forbid unsafe code |
| Release build of the binder with `panic = "unwind"` | Does not compile |

The other five were ticked with 4.1 (2026-12-20), the first slice they apply
to: faults and traps are return values and the C shim raises the error; the
one pointer that outlives a call, the decoded program, is in `seams.toml`
with its owner; sizes are asserted in `guest.rs` and `vm_rust.h`; the product
contains only the Rust runtime. `vm_interpreted.c` left the CMake list. Its
symbol names were not reused, because C has to own the loop that calls trap
handlers.

### 3.4 CI checks

Each check must be shown to fail on a deliberate violation.

| Rule | Check | Done |
|---|---|---|
| Dependency direction | `cargo metadata` against an allowlist of edges | [x] |
| No clock, I/O, threads in systems | `no_std`; build for `wasm32-unknown-unknown` | [x] |
| No unsafe outside boundaries | `forbid(unsafe_code)` except `binder`, `host-web` | [x] |
| No globals | Reject `static mut` and interior-mutable statics | [x] |
| FFI stays in place | Reject `extern "C"` and `no_mangle` elsewhere | [x] |
| Seams are declared | Exported and imported symbols match `seams.toml` | [x] |
| C is really gone | Retired C symbols absent from the product, present in the reference build | [x] |
| Dependencies approved | `Cargo.lock` matches `rust/DEPENDENCIES.md` | [x] |
| Size does not creep | Product size against a committed budget | [x] |
| Host imports explicit | Final Wasm import list matches an allowlist | [x] |
| Check has teeth | Each slice ships a seeded fault its test catches | [x] |

Evidence, 2026-12-20. The checker is
[tools/check-rust-guardrails.py](../tools/check-rust-guardrails.py).
`source` runs in its own CI job with `cargo test`; `artifact` runs in the
`wasm` job after the build. A tick means: passes on this repository, and
rejects the violations seeded by `tools/tests/`, which CI also runs. With any
one check replaced by a stub that always passes, those tests fail.

| Check | On this repository | Violations shown to fail |
|---|---|---|
| Dependency direction | 3 crates, 2 edges | `collision -> vfs`; renamed, dev, build and target-specific dependencies; unlisted crate; crate outside the workspace |
| `no_std` | `abi` and `qvm` build for `wasm32-unknown-unknown` | `std::time::Instant` (does not build); missing or conditional attribute; `extern crate std` |
| `forbid(unsafe_code)` | 2 crate roots | Missing, `deny`, commented out, conditional; a `build.rs` without it |
| No globals | No statics | `static mut`; atomics, locks and cells, also inside a struct or behind an alias; `thread_local!`; a type that cannot be judged |
| FFI in place | 8 files | `extern` blocks and functions, `no_mangle`, `export_name`, in sources, tests and `tools/` |
| Seams | Library exports only the probe, imports nothing | Undeclared export or import; declared but absent; incomplete entry |
| Retired C | **Vacuous: no C has been retired.** | Against the real product and reference maps: `Com_Init` and `common.c` declared retired but still linked; a symbol the reference never had. Synthetic maps: symbol moved to another C file |
| Dependencies | **Zero third-party crates**, in both lock files | Synthetic lock entries: unapproved, other version, not from crates.io; stale approval |
| Size | 2,351,265 of 2,360,000 bytes; JS 268,758 of 270,000 | One byte over, for each file |
| Host imports | 424, all listed | Import not listed; listed but not imported; import the JS does not explain |
| Check has teeth | 3 checks | No `check.json`; no `--negative-test` command; script that does not implement it; not documented |

Limits:

- The checks read source tokens and do not expand macros. `include!` and
  `#[path]` are rejected in product code because they would hide files.
- `no_std` covers our crates. A third-party crate may still use `std`; that
  is for its review under 3.6.
- "Check has teeth" checks that a fault-injection run exists and is part of
  what the gate runs. Whether the fault is a good one is for review.
- The product has no symbol names, so retired C is looked up in the linker
  map, which `tools/build.sh` now writes. The product is byte-identical with
  and without it. The first slice that retires C lists it in
  `binder/retired.toml`; CI then also builds the reference. That CI step has
  not run yet, only its script, locally.
- The workflow itself has not run on GitHub. Its commands were run locally.

### 3.5 Review triggers

Symptoms of a 1:1 port, or of needless machinery. They start a review;
they prove nothing by themselves.

- [x] A script flags a slice when more than 10% of its normalized Rust
      function names match its C reference files, when a Rust file is
      named after a C file, and when integer status returns, output
      parameters, or `MAX_*` arrays appear outside `abi` and `binder`.
- [x] Every attempt summary answers: what can a player, guest, or peer
      observe; which C structures were not carried over and what replaced
      them; which quirks were kept and which test covers each; which C
      files left the product build. No real answer to the second question
      means the slice goes back.
- [x] No ECS, generational arena, or slotmap crate. Protocol-numbered
      things are indexed by that number; assets are append-only vectors
      cleared on map change. A generic container needs two existing users.

Evidence, 2026-12-20:

- The script is
  [tools/check-review-triggers.py](../tools/check-review-triggers.py), for
  the whole tree, a git range, or a list of files. Each trigger has seeded
  cases and idiomatic counterexamples in `tools/tests/`. On the current tree
  it flags nothing: of 11 function names in `abi`, `qvm` and `binder`, none
  is a C name.
- `loop/prompt.md` asks for the four answers, and the loop prints them in
  the summary. A missing answer shows as `NOT ANSWERED`.
- The storage rules are in [rust/README.md](../rust/README.md), "Storage".
  The guardrail check rejects known ECS, arena and slotmap crates.

Limits:

- Names such as `new`, `get` and `len`, which Rust convention dictates, are
  left out of the 10% count on both sides.
- The script has no type information. Integer statuses and output parameters
  are recognized by shape, so it misses some and flags some good code.
- It is not a CI step, because a finding is not a failure. The agent runs it
  (`loop/prompt.md`), and so can the reviewer.
- The gate does not reject an empty answer. Sending a slice back is the
  reviewer's decision.
- The summary of the attempt that added the questions does not contain them:
  the loop process that writes it started before the change. Its answers are
  in its commit message.
- Indexing by protocol number, append-only assets and the two-user rule are
  checked in review only. No code exists yet to which they apply.

### 3.6 Dependencies

- [x] Each dependency is recorded in `rust/DEPENDENCIES.md` as: hard to
      write correctly rather than tedious, works on
      `wasm32-unknown-unknown` without generated JS, measured size,
      transitive dependencies, GPL-compatible license.
- [x] Likely accepted: `libm`, `miniz_oxide`, `itertools` if useful.
      Decided by measurement: image and Vorbis decoders. Not in the
      product: `wgpu`, `winit`, `bevy*`, ECS crates, `slotmap`, `tokio`,
      `wasm-bindgen`/`web-sys`, general `image`.

Evidence, 2026-12-20: the policy is
[rust/DEPENDENCIES.md](../rust/DEPENDENCIES.md). There are still **no
third-party crates**, so no row has been filled in and no size measured; the
image and Vorbis decoders are decided when their slice comes. The guardrail
check rejects a row with an empty cell, and any crate of the last list in a
`Cargo.lock`, even with a row. Both are tested with seeded violations.
Whether a row is true is for review.

## Phases 4 to 9: the slices

Every slice also has to meet "What done means" in
[behavior-tree.md](behavior-tree.md). Its check exists first, with
expected results recorded from C, and fails on a do-nothing stub.

### Phase 4: VM and snapshot codec

**4.1 QVM runtime** (order 1)

- [x] Transcripts from 2.3 replay exactly for game, cgame, and ui,
      including guest memory writes.
- [x] The interpreter **suspends on each trap** and is resumed with the
      result. No Rust frame is live while a C trap handler runs.
- [x] Nested entry works (`BOTLIB_USER_COMMAND` reaches
      `GAME_CLIENT_THINK` in the same VM).
- [x] An error raised during a trap abandons the activation cleanly, and
      a surviving VM's activation depth is reset. Tested directly.
- [x] Bytecode is verified at load; runtime faults are values, not
      undefined behavior.
- [x] `OP_CVFI` rounds, as recorded in 2.4.
- [x] `qvm` starts with no `unsafe`. If bounds checks prove costly,
      `unsafe` is allowed in its memory module only, with the benchmark
      in the commit.
- [x] The metric shows the interpreter's share moving from legacy to
      ours, and the dispatch count for the Rust loop is checked.

Evidence, 2026-12-20. Code: `rust/qvm`, `binder/src/guest.rs`,
`engine/code/qcommon/vm_rust.c`. Check:
[harness/checks/qvm-runtime/](../harness/checks/qvm-runtime/README.md).

| Check | Result |
|---|---|
| Transcripts recorded from the all-C build, replayed into Rust | ui 7,158 traps, cgame 36,398, game 25,922: every number, argument, and return equal, and the hash of final guest memory |
| Transcripts recorded from the Rust build, compared with those from C | ui and game byte-identical. cgame differs only in the 15 returns of `CG_MEMORY_REMAINING` (below) |
| Synthetic guests on C and Rust side by side | 18,597 cases, 0 differences in result, traps, error text, or guest memory; each of 56 exchanged opcodes is noticed |
| Nested entry | 28 in the game transcript (`BOTLIB_USER_COMMAND`), 37 in cgame |
| Error during a trap, three calls deep | Call depth and program stack are reset by the engine's own `VM_Forced_Unload_Done`, and the guest then runs normally |
| Seeded compare with main, 10 samples | 0 differences, screenshots identical |
| Progress metric | 18.334% of legacy eliminated; the Rust loop counts 136,068,614 dispatches, exactly as many as C, at 66 instructions each (C: 52) |
| Speed, no unsafe code | Guest-only loop 15% slower than C (median of 7). Transcript replays, run once each: cgame 173 ms against 213 ms in C, ui and game about equal. Node, one machine; frame time in the browser was not measured |
| Wasm size | 2,351,265 to 2,356,115 bytes |

What changed for guests and hosts:

- Decoded code moved from the hunk to the C heap, so `CG_MEMORY_REMAINING`
  reports about 3.8 MB more free. Stock cgame compares it with 4 MB to decide
  whether to defer loading player models.
- Malformed bytecode and stack accesses that were undefined behavior in C are
  refused or fault ([qvm-opcodes.md](qvm-opcodes.md), section 4).

Limits: reading the file, the header, and the data segment is still C
(`VM_LoadQVM`), because the guest's memory is allocated on the hunk and C uses
it directly until 7.1. rustc's LLVM IR needed a second adjustment for the
profile build (alias scopes, see `binder/build.sh`).

**4.2 Snapshot codec, read and write** (order 2)

- [x] A demo corpus decodes to the same entity and player states as C.
- [x] Encode and decode are cross-checked in both directions against C.
- [x] The stock protocol stays bit-compatible.
- [x] Truncated and corrupt messages return errors.

Evidence, 2026-12-20. Code: `rust/netcode`, `binder/src/message.rs`,
`engine/code/qcommon/msg_rust.c`. Check:
[harness/checks/snapshot-codec/](../harness/checks/snapshot-codec/README.md),
which compiles `msg.c` and `huffman.c` and compares them with the Rust codec.

| Check | Result |
|---|---|
| All messages of the 10 OpenArena demos, decoded and encoded again | 11,748 snapshots, 159,714 entity updates, 0 differences in states, text, read position, `cl_shownet` output, or encoded bytes. The gate's pack has one of the demos |
| 38,500 generated cases: overflow, damaged and cut-off messages, garbage, edge values, connect packets | 0 differences, error texts included |
| Codec that does nothing; one flipped bit in each of 179 places | All caught |
| Seeded compare with main, 10 samples; smoke on a live map | 0 differences, screenshots identical; pass |
| Progress metric | 51.067% of legacy eliminated, from 18.334% |
| Wasm size | 2,356,115 to 2,349,475 bytes |
| The constant code table against id's training data | `cargo test` repeats the training and gets the same 257 code words |

As in C, a message that ends early is not refused at once: the reader yields
zeros and reports that it is exhausted, and the C parsers act on that. Only an
impossible field count or entity number is an error by itself.

Limits: the `MSG_*` names and `msg_t` remain as a C shim until the hosts are
replaced (7.1, 7.2). Voice packets use the same functions but were not tested.

### Phase 5: filesystem, collision, sound

**5.1 pk3 lookup and reads** (order 3)

- [x] A corpus of path resolutions, listings, and content hashes matches
      C, including pure-server accept and reject.
- [x] Lookup semantics only. Lazy fetching is a separate, later change
      that surfaces missing content as "needs fetch" before a map or VM
      starts; guest file traps stay synchronous.

Evidence: [harness/checks/pk3-files/](../harness/checks/pk3-files/README.md),
sections `lookup`, `list`, `build`, and `pure`. No fetching was added.

**5.2 Collision and visibility** (order 4)

- [ ] A recorded and generated query corpus matches C: fraction and end
      position within tolerance, contents and flags exact.
- [x] The corpus covers patches, bevels, capsules, transformed submodels,
      zero-length traces, and starts in solid.

Evidence: [harness/checks/collision/](../harness/checks/collision/README.md),
sections `world`, `synth`, and `capsule`. The comparison is of printed values,
equal without a tolerance. Open: the queries are generated, on real and
synthetic maps; none were recorded from a game.

Map checksum (attempt `2026-12-23-claude-opus-d62c7a`): the checksum
`CM_LoadMap` reports (`Com_BlockChecksum`, MD4 folded to 32 bits) is answered by
`vfs::block_checksum`, the same function as the pk3 checksums, now over bytes;
`md4.c` has left the product. Check
[harness/checks/map-checksum/](../harness/checks/map-checksum/README.md): 3,975
checksums including 72 maps, 0 differences; a stub and 5 faults caught.

Client guid (attempt `2026-12-23-claude-sonnet-f54354`): `cl_guid`, the MD5 of the
client key file after the server address, is hashed by `vfs::md5_hex` through
`idt3_rs_md5_hex`, asked by `CL_UpdateGUID`; `md5.c` has left the product. Check
[harness/checks/client-guid/](../harness/checks/client-guid/README.md): 1,500
digests, 0 differences; a stub and 5 faults caught.

**5.3 Sound** (order 5)

- [x] A tap below the sound API records resolved channel, gain, and
      sample position.
- [x] Mixed PCM is compared with C. A silent mixer fails.
- [x] Mixing happens in Rust and the host gets one output call, so the
      same code runs natively in tests.

Evidence, 2026-12-20. Code: `rust/audio`, `rust/formats/src/wav.rs`,
`binder/src/audio.rs`, `engine/code/client/snd_rust.c`. Check:
[harness/checks/sound/](../harness/checks/sound/README.md).

| Check | Result |
|---|---|
| Tap and mixed PCM against the C software mixer, synthetic sounds and the OpenArena sounds (54 in the gate's pack) | 180 lines, 0 differences |
| Silent mixer; 20 faults, one at a time | Caught in all 10 sections; all caught |
| Native tests mix without a device (`Mixer::mix_linear`) and without allocating | `cargo test` |
| Seeded compare with main and with the all-C reference, 10 samples; smoke on the menu and a live map | 0 differences, screenshots identical; pass. They say nothing about the mixer |
| Wasm size | 2,391,620 to 2,391,966 bytes, budget 2,400,000 |

What changed for players: the C Wasm build played through OpenAL. The product
now mixes in software, as C did with `s_useOpenAL 0`, so panning, attenuation,
and Doppler are those of id's mixer and not OpenAL's. 35 host imports went away.
Music the mixer cannot play (24-bit samples, more than two channels, less than
one frame) is stopped; the C software mixer never returned from it.

Limits: Ogg and Opus decoding, reading files, and the SDL device are still C.
Nobody has listened to the result in a browser; the harness has no audio output.

### Phase 6: renderer, single cutover

Order 6. The approved exception to incremental substitution. May proceed
alongside 5.2 and 5.3 once `vfs` is in.

- [ ] Built in slices inside `render` (materials, 2D, world, models,
      effects), each merged to main. No long-lived branch.
- [ ] CI builds a second, non-shipped artifact with the Rust renderer and
      gates each slice on scenes that contain only finished features.
- [ ] No other unshipped implementation exists at the same time.
- [ ] Map and shader corpus with fixed cameras passes perceptually. (The
      corpus exists, recorded from C: `harness/checks/renderer-scenes/`. At
      the cutover run it with `--baseline-dist` too.)
- [x] `LerpTag`, `ModelBounds`, `MarkFragments`, `LightForPoint`, and
      `inPVS` return values to guests and are checked numerically.
- [ ] One cutover at the `refexport_t` seam, after the full corpus
      passes; `renderergl2` then leaves the product build.
- [ ] AVI frame capture still works after the cutover, through C until
      8.4.

**6.1 Material scripts** (linked now, not part of the cutover)

Which definition a material name means: checking the `.shader` files, their
order, and the lookup. This touches no GL state and has a narrow boundary,
text in and text out, so it replaces C in the product like any other slice
instead of waiting unlinked. The cutover rule stays as it is for everything
that draws. Parsing a definition into a material comes next; it belongs to the
unlinked renderer, because C stages hold image and GL state.

- [x] Definitions found, and warnings about refused scripts, match C on
      generated scripts and on those of the packs.
- [x] The C index and the linear search behind it have left the product.

Evidence, 2026-12-20. Code: `rust/render/src/library.rs`,
`rust/formats/src/script.rs`, `binder/src/material.rs`,
`engine/code/renderergl2/tr_shader_rust.c`. Check:
[harness/checks/material-scripts/](../harness/checks/material-scripts/README.md).

| Check | Result |
|---|---|
| 1,500 generated sets and the scripts of the packs, against `tr_shader.c` | 67,536 lines, 0 differences |
| Library that does nothing; 15 faults, one at a time | All caught |
| Seeded compare with main, 10 samples; smoke on the menu and a live map | 0 differences, screenshots identical; pass |
| Progress metric | 77.997% of legacy eliminated, from 52.686%. Most of it was one search through all scripts for every name that has no definition |
| Wasm size | 2,391,966 to 2,395,270 bytes, budget 2,400,000 |

Limits: C still parses the definition it is given, in place, so the library
keeps its text with a NUL at the end. The texts moved from the hunk to the C
heap, so `CG_MEMORY_REMAINING` reports more free memory.

**6.2 Impact marks** (linked now, not part of the cutover)

`MarkFragments` (`CG_CM_MARKFRAGMENTS`): projecting a polygon onto world
geometry (faces, patches, triangle meshes) to return clipped surface fragments
to guests. No GL state is involved, so it replaces C in the product now instead
of waiting for the cutover.

- [x] Fragment counts and guest output buffers match C exactly on the maps of
      the pack (and altered map variants).
- [x] `tr_marks.c` has left the product.

Evidence, 2026-12-20 (attempt `2026-12-20-claude-opus-e58a20`, merged
`55c5dcf`; agent timed out at exit 124 before recording review answers,
independent gate passed). Code: `rust/render/src/decal.rs`,
`rust/render/src/vector.rs`, `binder/src/decal.rs`,
`engine/code/renderergl2/tr_marks_rust.c`. Check:
[harness/checks/impact-marks/](../harness/checks/impact-marks/README.md).

| Check | Result |
|---|---|
| Maps of the harness pack (and two altered versions per map), against `tr_marks.c` | Pass in independent gate (`checks` step 857.0s total); exact line/fragment counts and `--all-maps` run: not recorded |
| Library that does nothing; 19 faults, one at a time | All caught (via `--negative-test` in the gate) |
| Seeded compare with main and the all-C reference; smoke | Pass (`smoke` 13.3s, `seeded-compare` 74.2s, `reference-compare` 39.8s) |
| Progress metric | 79.119% of legacy eliminated, from 77.997% |
| Wasm size | 2,395,270 to 2,399,180 bytes (recorded in `rust/guardrails.toml`; budget 2,400,000 at merge) |

Limits: C (`tr_bsp.c` and `tr_marks_rust.c`) still decides which surfaces take
marks and hands over subdivided/stitched triangles on map load until the
renderer cutover. Intentional differences from C (writing nothing when
`maxFragments` is 0 instead of overflowing the guest buffer, returning 0 before
a map is loaded instead of dereferencing null, normalizing minus zero) are
documented in
[harness/checks/impact-marks/README.md](../harness/checks/impact-marks/README.md)
and tested in `rust/render/tests/decal.rs`.

**6.3 Light sampling** (linked now, not part of the cutover)

`LightForPoint` (`CG_R_LIGHTFORPOINT`), entity lighting from the light grid
plus dynamic lights (`R_SetupEntityLighting`, `R_SetupEntityLightingGrid`), and
map-vertex light directions on load (`R_LightDirForPoint`). No GL state is
involved, so it replaces C in the product now instead of waiting for the
cutover.

- [x] Light-grid samples, entity lighting with dynamic lights, and map-vertex
      light directions match C exactly on the pack's maps and generated grids.
- [x] `R_SetupEntityLightingGrid` (and the C bodies of `R_SetupEntityLighting`,
      `R_LightForPoint`, and `R_LightDirForPoint`) have left the product.

Evidence, 2026-12-20 (attempt `2026-12-20-claude-opus-3c3217`, merged
`7467b53`; agent exited before recording review answers, independent gate
passed). Code: `rust/render/src/light.rs`, `binder/src/light.rs`,
`engine/code/renderergl2/tr_light_rust.c`. Check:
[harness/checks/light-grid/](../harness/checks/light-grid/README.md).

| Check | Result |
|---|---|
| Maps of the harness pack and 60 generated grids, against `tr_light.c` | Pass in independent gate (`checks` step 898.5s total); exact line counts and `--all-maps` run: not recorded |
| Library that does nothing; 18 faults, one at a time | All caught (via `--negative-test` in the gate) |
| Seeded compare with main and the all-C reference; smoke | Pass (`smoke` 15.6s, `seeded-compare` 73.4s, `reference-compare` 38.0s) |
| Progress metric | 79.196% of legacy eliminated, from 79.119% |
| Wasm size | 2,399,180 to 2,400,452 bytes, budget raised to 2,405,000 (recorded in `rust/guardrails.toml`) |

Limits: dynamic-light transforms and cubemap lookup stay in `tr_light.c` for
drawing; the C lighting functions stay under `IDT3_C_LIGHTING` as the
reference. Intentional differences from C (normalizing minus zero on entity
light directions, dropping unused `ambientLightInt`, treating an empty light
lump on a tiny world as no grid instead of reading past the end) are documented
in
[harness/checks/light-grid/README.md](../harness/checks/light-grid/README.md)
and tested in `rust/render/tests/light.rs`.

**6.4 Model tags and bounds** (linked now, not part of the cutover)

`LerpTag` and `ModelBounds`: where one model is attached to another, and how
large a model is. A model file goes in when it is loaded; after that a name and
two frames go in, and a place comes out. No GL state is involved.

- [x] Answers match C exactly for the models of the packs and for generated
      MD3 and MDR files.
- [x] `R_LerpTag` and `R_ModelBounds` have left the product.

Evidence, 2026-12-20. Code: `rust/render/src/rig.rs`,
`rust/formats/src/model.rs`, `binder/src/rig.rs`,
`engine/code/renderergl2/tr_model_rust.c`. Check:
[harness/checks/model-tags/](../harness/checks/model-tags/README.md).

| Check | Result |
|---|---|
| 93 models of the harness pack and 480 generated ones, against `tr_model.c` | 100,280 lines, 0 differences; 206 models of all packs, 123,215 lines, 0 differences |
| Library that does nothing; 17 faults, one at a time | All caught |
| Seeded compare with main, 10 samples; smoke on the menu and a live map | 0 differences, screenshots identical; pass |
| Wasm size | 2,400,452 to 2,404,383 bytes, budget 2,405,000 |

Limits: IQM tags stay in C, behind the same calls, because drawing computes the
same joints. The packs have no MDR or IQM models, so MDR was tested with
generated files only. C still keeps the bones and tags of MDR for drawing. Tags
moved from the hunk to the C heap, so `CG_MEMORY_REMAINING` reports slightly
more. The size budget has 617 bytes left.

**6.5 Picture files** (linked now, not part of the cutover)

PNG, TGA, PCX, and BMP decoding to 32-bit RGBA (`R_LoadPNG`, `R_LoadTGA`,
`R_LoadPCX`, `R_LoadBMP`) in `rust/formats`, reusing `miniz_oxide` (already in
the product from 5.1) for PNG DEFLATE inflate. No GL state is involved (decoded
RGBA buffers are handed to C for texture upload), so it replaces C in the
product now instead of waiting for the cutover.

- [x] Decoded dimensions, RGBA pixel hashes, warnings, and errors match C
      exactly on the pack's pictures and generated whole and damaged files.
- [x] `tr_image_png.c`, `tr_image_tga.c`, `tr_image_pcx.c`, `tr_image_bmp.c`,
      and `puff.c` have left the product.

Evidence, 2026-12-20 (attempt `2026-12-20-claude-opus-5ca6de`, merged
`a7f72c1`; agent stopped at exit 1 before writing docs and review answers,
independent gate passed; check README and status docs completed in the rescue
attempt). Code: `rust/formats/src/image.rs`,
`rust/formats/src/image/{png,tga,pcx,bmp}.rs`, `binder/src/image.rs`,
`engine/code/renderercommon/tr_image_rust.c`. Check:
[harness/checks/image-files/](../harness/checks/image-files/README.md).

| Check | Result |
|---|---|
| Pictures of the harness pack and generated whole/damaged PNG, TGA, PCX, and BMP files, against `tr_image_*.c` and `puff.c` | Pass in independent gate (`checks` step 1081.2s total); exact picture/line counts and `--all-packs` run: not recorded |
| Library that does nothing; 21 faults, one at a time | All caught (via `--negative-test` in the gate) |
| Seeded compare with main and the all-C reference; smoke | Pass (`smoke` 14.8s, `seeded-compare` 71.6s, `reference-compare` 37.2s) |
| Progress metric | 79.216% of legacy eliminated (vs 79.218% in 6.4; image decoding runs only at load time) |
| Wasm size | Not recorded in the 6.5 attempt summary or `rust/guardrails.toml` (budget 2,405,000) |

Limits: JPEG decoding left the product too (`rust/formats/src/image/jpeg.rs`,
check [harness/checks/image-jpeg/](../harness/checks/image-jpeg/README.md);
the 20 linked libjpeg decoder files are in `binder/retired.toml`); only libjpeg's
encoder (screenshots) stays in C. PVR (`tr_image_pvr.c`)
left the product on 2026-12-21 (`rust/formats/src/image/pvr.rs`, check
[harness/checks/image-pvr/](../harness/checks/image-pvr/README.md): 3,001
generated files, 0 differences, stub and 11 faults caught).
`miniz_oxide` was already linked for pk3 inflate (5.1), so adding it to
`rust/formats` introduced no new crate or transitive dependency
([rust/DEPENDENCIES.md](../rust/DEPENDENCIES.md)). Intentional safety
differences from C (16-bit BMP reading input instead of overflowing `pixbuf`,
truncated PCX stopping cleanly instead of continuing on freed memory, refused
PCX freeing the file buffer, short PCX avoiding `end[-769]` underflow, PNG
bounding `PLTE` and short `IDAT` payloads) are documented in
[harness/checks/image-files/README.md](../harness/checks/image-files/README.md).

**View PVS** (linked now, not part of the cutover)

cgame's `trap_R_inPVS`: can a point see another, by the clusters the map
compiler recorded. It always read the collision map's rows, so it is answered
by `rust/collision` (`Space::sees`, `CM_InViewPVS` in `cm_rust.c`) with the
renderer's rule for points on a split (ties go to the back). `R_inPVS` has
left the product (`re.inPVS` is `NULL`). Evidence, 2026-12-21: check
[harness/checks/view-pvs/](../harness/checks/view-pvs/README.md), 3 maps of
the harness pack, 442,368 pairs, 0 differences; stub and 5 faults caught. A
target outside the map is "not seen" where C read `vis[-1]`. `LerpTag`,
`ModelBounds`, `MarkFragments`, `LightForPoint`, and `inPVS` are now all
checked numerically.

**6.9 World visibility** (linked now, not part of the cutover)

Which surfaces of the map a view draws: PVS marks with the five-cluster cache,
area mask, frustum walk over the tree, face/box/ball culling, dynamic light and
player shadow bits, visible bounds. Planes, boxes and bits go in, surface
numbers come out; C still calls `R_AddDrawSurf`. No GL state is involved.

- [x] `R_MarkLeaves`, `R_RecursiveWorldNode` and `R_ClusterPVS` have left the
      product (`IDT3_C_WORLD` builds the C reference).
- [x] A check that compares surface lists and bits against `tr_world.c`
      directly, including dynamic lights, player shadows, `r_lockpvs` and
      `r_showcluster`.
- [x] Doors and platforms (brush models): `R_AddWorldSurface` and with it
      `R_CullSurface`, `R_DlightSurface` and `R_PshadowSurface` (inlined into
      it in the reference) have left the product; `tr_world_rust.c` defines
      `R_AddBrushModelSurfaces` on top of `Map::select_door`.

Evidence, 2026-12-22. Code: `rust/render/src/world.rs`, `binder/src/sight.rs`,
`engine/code/renderergl2/tr_world_rust.c`. Checked through
[harness/checks/renderer-scenes/](../harness/checks/renderer-scenes/README.md)
(55 of 55 golden pictures), the corpus sessions, and directly by
[harness/checks/world-visibility/](../harness/checks/world-visibility/README.md):
60,000 views on the 3 maps of the harness pack, 68,900 lines, 0 differences;
a library that sees nothing and 26 faults caught. Doors and platforms
(attempt `2026-12-22-claude-sonnet-4f6c07`) are checked by
[harness/checks/door-visibility/](../harness/checks/door-visibility/README.md):
3 maps, 20,000 views each, about 14,500 doors per run, 0 differences; a
library that draws no doors and 10 of 15 faults caught. Limits: faults 1, 2,
3, 6 and 8 of `door-visibility` (eye in world space, no turn, no move, far
plane, `r_nocurves`) are not caught, too few random doors reach those tests.

**6.10 Entity culling** (linked now, not part of the cutover)

Whether a box or a ball is inside the view's pyramid: world boxes, boxes and
balls in a model's space, and the result for an entity. Planes, a pose and
bounds go in; In, Clip or Out comes out. `R_CullBox`, `R_CullLocalBox`,
`R_CullPointAndRadiusEx` and `R_CullLocalPointAndRadius` in `tr_main.c` ask
`rust/render/src/cull.rs` through `binder/src/cull.rs`; the C bodies stay as the
reference (`IDT3_C_CULL`). The names stay in the product, so nothing is listed
in `binder/retired.toml`; `BoxOnPlaneSide` is still used by `tr_marks.c` and
`tr_world.c`. The model culls of all three formats (below) combine the answers
in Rust too.

Evidence, 2026-12-22. Check:
[harness/checks/entity-culling/](../harness/checks/entity-culling/README.md):
200,000 random views, boxes and balls, 0 differences; a library that sees
everything and 16 faults caught. Limit: the Rust box test treats every plane as
non axial, which is what `R_SetupFrustum` sets; an axial `cplane_t` type would be
read the same.

Model culling (attempt `2026-12-22-claude-sonnet-fb8104`): `R_CullModel` in
`tr_mesh.c` (MD3 between two frames: balls first, then the box around both) is
answered by `Frustum::model_staged` through `idt3_rs_cull_model`; C keeps only
the r_speeds counters. Check:
[harness/checks/model-culling/](../harness/checks/model-culling/README.md),
200,000 cases with counters, 0 differences; a library that sees everything and
8 faults caught.

MDR and IQM (attempt `2026-12-22-claude-opus-d5bd57`): `R_MDRCullModel`
(`tr_animation.c`) and `R_CullIQM` (`tr_model_iqm.c`) only copy their frames
into `R_CullFrames` (`tr_mesh.c`), the same `idt3_rs_cull_model` call as MD3;
IQM has boxes and no balls and asks as a scaled model does. No new Rust. Check:
[harness/checks/skeletal-culling/](../harness/checks/skeletal-culling/README.md),
200,000 MDR and 200,000 IQM cases with counters, 0 differences; a library that
sees everything and 11 faults caught. The packs have no MDR or IQM models, so
only this check reaches the code.

Noise field (attempt `2026-12-22-claude-sonnet-b2607b`): `R_NoiseInit` and
`R_NoiseGet4f` (`renderercommon/tr_noise.c`, noise deforms and glow) are answered
by `render::Noise` through `idt3_rs_noise_*` (`binder/src/noise.rs`); C only makes
the same 512 `rand()` calls. The C stays as the reference under `IDT3_C_NOISE` and
in the native check build. Check
[harness/checks/noise-field/](../harness/checks/noise-field/README.md), 0
differences. Limit: the pack's scenes do not use noise deforms, so the wiring is
only exercised by the smoke, the seeded demo and renderer scenes (unchanged).

Draw order (attempt `2026-12-22-claude-sonnet-b70c5b`): `R_RadixSort` (`tr_main.c`,
the order surfaces of a view are drawn in) is answered by `render::draw_order`, a
stable sort on the packed sort key, through `idt3_rs_draw_order`
(`binder/src/order.rs`). The scratch table and four byte passes are gone from the
product; the C stays as the reference under `IDT3_C_ORDER`. Check
[harness/checks/draw-order/](../harness/checks/draw-order/README.md) cuts the C text out of
`tr_main.c`: 6,000 lists, 0 differences; 6 faults caught.

Level of detail (attempt `2026-12-22-claude-opus-21a515`): `R_ComputeLOD`
(`tr_mesh.c`, which of an MD3 or MDR model's levels is drawn, from the size of
the frame's ball on screen, `r_lodscale` and `r_lodbias`) is answered by
`render::Detail` through `idt3_rs_model_detail` (`binder/src/detail.rs`); C only
picks the frame's bounds. `ProjectRadius` and the C body stay as the reference
under `IDT3_C_LOD`. Check
[harness/checks/model-detail/](../harness/checks/model-detail/README.md), built
with emcc so rounding is the Wasm `lrintf`: 200,000 cases, 0 differences; a
library that always answers 0 and 11 faults caught.

Texture motion (attempt `2026-12-22-claude-sonnet-46f333`): the `tcMod` matrices
of `tr_shade_calc.c` (`RB_CalcScrollTexMatrix`, `RB_CalcScaleTexMatrix`,
`RB_CalcStretchTexMatrix`, `RB_CalcTransformTexMatrix`, `RB_CalcRotateTexMatrix`)
are answered by `render::Motion` through `idt3_rs_texmotion`
(`binder/src/motion.rs`); the function tables stay in C and are passed in. The C
bodies stay as the reference under `IDT3_C_MOTION` and in the native check.
Check [harness/checks/texture-motion/](../harness/checks/texture-motion/README.md),
3 x 100,000 cases bit for bit, 0 differences; a library that does nothing and 6
faults caught. Turbulent factors and entity scroll stay in C.

Waveform glow (attempt `2026-12-22-claude-sonnet-d8024c`): the value of a stage's
`rgbGen wave`/`alphaGen wave` and of `EvalWaveForm` (`tr_shade_calc.c`) is
answered by `render::Wave::{raw, alpha, glow}` through `idt3_rs_wave`
(`binder/src/motion.rs`); the C bodies stay under `IDT3_C_WAVE`. Check
[harness/checks/wave-glow/](../harness/checks/wave-glow/README.md), 3 seeds,
0 differences; 7 faults and a stub caught. Noise branch and per-vertex deform
waves stay in C.

Door lights (attempt `2026-12-22-claude-opus-249c7a`): which dynamic lights may
reach a door or platform (`R_DlightBmodel`, `tr_light.c`), and where the lights
are in a moved body's space (`R_TransformDlights`, also called by the back end
for every lit entity and the world), are answered by `render::Placement` and
`render::lamps_near_box` through `idt3_rs_lights_place` and
`idt3_rs_lights_near_box` (`binder/src/light.rs`); C only writes the bits into
the door's surfaces. The C bodies stay under `IDT3_C_LIGHTING`. Check
[harness/checks/door-lights/](../harness/checks/door-lights/README.md), 100,000
cases, 0 differences; a library that does nothing and 9 faults caught.

**6.6 Material definitions** (first slice of the cutover, **not linked**)

What a definition means (`ParseShader`, and `FinishShader` up to its choice of
GLSL programs): stages, blending, color and alpha sources, texture motion,
deforms, sky, fog, surface properties, draw order, messages. `Definition::read`
takes text, settings, and surroundings, and returns a value. It loads nothing:
pictures and videos come out as numbered requests, and reading again with the
list of missing ones gives what C does when a picture is not there.

- [x] Material, requests, changes to sun and exposure, and every message equal
      C on the packs and on generated definitions with mistakes.
- [ ] In the product. Only with the renderer cutover; until then
      `tr_shader.c` parses, and nothing has left the build.

Evidence, 2026-12-20. The attempt merged as `7a5ce79` under this title added
only two token helpers and a number reader; the parser, its check, and these
docs are from the rescue attempt. Code: `rust/render/src/definition.rs`,
`rust/render/src/material.rs`, `rust/formats/src/script.rs`. Check:
[harness/checks/material-parse/](../harness/checks/material-parse/README.md).

| Check | Result |
|---|---|
| Definitions of all OpenArena packs with 3 configurations, 2,079 generated forms with 6, 30,000 random ones | 59,667 cases, 1,334,651 lines, 0 differences. All 62 kinds of message occur |
| Parser that does nothing; 69 faults, one at a time | All caught |
| Product | 2,403,181 bytes, the same as before. 13 bytes differ: a line number in a panic message and two neighboring instructions in another order, because `script.rs` is shared. No code of this slice is linked |
| Progress metric | Unchanged by construction. It counts instructions of C that the demo no longer runs, and this slice removes none |

Limits, all `UNKNOWN` in [coverage.md](coverage.md): merging stages for
`lightall` and the search for `_n`, `_nh`, `_s` pictures; `r_vertexLight`,
`r_mergeLightmaps`, `r_sunlightMode`; vertex attributes and the fog pass;
materials for pictures without a definition; remapping. The formulas for gloss
and the direction of the sun need `libm`, so they are kept as written
(`Shine`, `Sun::angles`) and only the check evaluates them. One difference on
purpose: a `tcMod` with a mistake does nothing, where C shows what an earlier
material left in that slot.

Also fixed here: CI on `7a5ce79` was red because
`steady_state_audio_performs_zero_heap_allocations` counted the allocations of
the whole process. libtest's main thread allocates 2 to 4 times (its channel and
waker) when it starts to wait for the test, sometimes in the middle of the
measurement. The audio code allocated nothing. The three `zero_alloc` tests now
count the test's own thread and check first that it is counted at all.

### Corpus expansion (Ryan, 2026-12-20)

The progress metric in every table above is measured **on the seeded demo**. It
is not the share of the game that is done: the demo runs no server, bots, or
prediction. [coverage.md](coverage.md) lists what is checked, what is `UNKNOWN`
(unexercised, not dead), and the next corpus slices in order. Widening the
corpus comes before declaring further slices complete.

- [x] 1. Live bot match with a deterministic ledger and fault detection
      (`harness/checks/bot-match/`), and the coverage inventory.
- [x] 2. Renderer scenes, before the renderer cutover
      (`harness/checks/renderer-scenes/`): 55 fixed scenes through
      `refexport_t`, on both pack maps and a generated one. IQM and MDR, HDR,
      shadows, and resize are still `UNKNOWN`.
- [x] 3. Network schedule: loss, latency, reorder, duplicates, and prediction
      misses (`harness/checks/network-schedule/`), on the `sv_net_harness.c`
      loopback hook. Fragments during impairment, reliable command overflow,
      timeouts, and rate limits stay `UNKNOWN`. Before 7.2.
- [x] 4a. More matches: `oa_shouse` (lava deaths, moving platforms), seed
      4242 on `aggressor`, skills 1 and 5 (`harness/checks/bot-match-maps/`).
      Team modes stay `UNKNOWN`: no CTF map in the harness pack.
- [x] 4b. Server lifecycle (`harness/checks/server-lifecycle/`): mid-match
      `map_restart 0`, `fraglimit` intermission -> automatic `nextmap` map
      change (`aggressor` -> `oa_shouse`), spectator follow and rejoin, direct
      `kick`, `callvote kick` execution, and `sv_fps 30` / `fixedtime 50`
      multi-tick frames (`dt = 33` ms, 135 one-tick and 142 two-tick frames),
      with semantic goldens and 16 negative tests (~2m52s). `reconnect`
      (blocked on single-process listen server), failed/multi-human votes,
      several remote clients, time wrap, and dedicated server stay `UNKNOWN` in
      [coverage.md](coverage.md). Before 7.1.
- [x] 4c. CTF map in the default harness pack (`oa_ctf2` in
      `tools/make-harness-pack.py`) and team-match check
      (`harness/checks/ctf-match/`): 3,000-tick `g_gametype 4` match on
      `oa_ctf2` with 5 bots across Red/Blue and a scripted local player on Red,
      byte-identical across runs (ledger + console up to `HARNESS_MATCH_DONE`),
      asserting `PERS_TEAM` assignment, flag base/carry/drop/return/capture
      state, `CS_SCORES1`/`CS_SCORES2` and `CS_FLAGSTATUS` dumps, semantic
      golden milestones, and 16 negative tests (~4m03s). Other team modes (TDM,
      tournament, Team Arena / OA modes), Red-team capture, and `capturelimit`
      stay `UNKNOWN` in [coverage.md](coverage.md). Before 7.1.

### Phase 7: server and client hosts

**7.1 Server host** (order 7)

- [ ] A deterministic bot match gives matching state on every tick,
      including tick order and reentrancy.
- [ ] Covers entity linking, area queries, and snapshot selection
      (visibility and rate).

**7.2 Client host and network channel** (order 8)

- [ ] Recorded usercmds give matching predicted state.
- [ ] Loopback with loss and latency converges: sequencing, fragments,
      and reliable commands.
- [ ] `runtime` owns the frame and calls the remaining C; the binder
      shrinks from here on.

### Phase 8: remaining services

**8.1 Cvars, commands, console, UI host, cinematics** (order 9)

- [ ] Scripted menus and a config round trip match C.
- [ ] Cinematic traps are covered.
- [ ] The `PC_*` script parser is split out of botlib, because cgame and
      ui call it.
- [ ] Until then Rust systems receive settings as plain values, never
      `cvar_t *`.

**8.2 Bots** (order 10)

- [ ] Multi-seed bot-match statistics can tell competent bots from
      deliberately broken ones, and the Rust bots fall inside the C range.
- [ ] Existing `.aas` data is consumed unchanged.

**8.3 VoIP and Mumble** (order 11)

Ported, not dropped. After sound and the client host, because both
depend on them; before Emscripten removal, because C cannot outlive it.

- [ ] Voice packets survive a capture, encode, channel, decode, mix round
      trip, and mute, target, and gain controls match C.
- [ ] The position and identity data Mumble receives matches C. A browser
      has no shared memory, so there it is offered to the embedder and
      off by default; the native runner can test it.
- [ ] The codec dependency passes 3.6.

**8.4 AVI capture** (order 11)

- [ ] Recording a seeded demo gives a valid file whose frame count,
      frame contents, and audio length match C.

### Phase 9: platform, Emscripten removal

Order 12, last.

- [ ] All C has left the product, including SDL and libc. The product
      target is `wasm32-unknown-unknown`.
- [ ] Every check above passes on the final artifact.
- [ ] `seams.toml` is empty and `binder/` is deleted.
- [ ] Later cleanup, not required for "done": delete replaced C once
      upstream merges stop and the corpus stands on its own.

### Sequencing update (Ryan, 2026-12-23): big swings

Slices are ownership moves (state to Rust, C unlinks, carrying seams
deleted same diff); decision-helper slices are done. Contract
(outside-world surface) is permanent and not debt; seam (scaffolding
in a C-owned subsystem) is debt to zero. Seam count is a diagnostic,
not a gate; a static ratchet was rejected because guarding the count
incentivizes gaming it. Order: renderer cutover (Neon campaign in
flight), then cvars/commands/console core BEFORE the server cutover
(Phase 8.1 core ahead of 7.1, so the server flip adds back no service
seams), server connectionless path, server cutover, client host,
botlib, Emscripten removal, binder zero. Seeded queue:
`loop/queue.toml`. Open Ryan decisions: botlib full port vs declared
C exception; operator check-repointing pass off binder symbols.
Verification corpus-by-default; new checks only when corpus cannot
observe, crates natively, real expiry. Headline metric: C lines still
linked; shim/binder is debt.

## Performance rules

Apply from phase 4 on. Match the ledger, measure, then optimize behind an
unchanged interface. (P6)

- [ ] Choices that are costly to reverse are made in the first version:
      predecoded QVM words with jumps resolved at load; reusable geometry
      buffers batched by material; materials compiled at load; draws
      sorted by packed key and uniforms grouped by update rate; static
      world buffers; flat collision arrays with caller-owned scratch;
      reused snapshot buffers.
- [ ] No allocation in steady state for VM, trace, scene, mixing, and
      codec paths, tested natively with a counting allocator.
- [ ] Host calls per frame are counted and budgeted.
- [ ] Names resolve to typed indices at registration.
- [ ] One `libm` for `sin`, `cos`, and `atan2` on native and Wasm. No
      relaxed SIMD or fused multiply-add where results reach a guest.
- [ ] Accept or reject on the Wasm build; native numbers are a hint.

Proposed budgets, to be confirmed by the first measurements: a slice at
most 10% slower than C on its own benchmark (VM 25% at first); final Wasm
no larger than today's ~2.3MB, with transitional increases recorded;
95th-percentile frame time in a bot match as well as the mean.

## Deliberately not decided

Do not write abstraction layers in anticipation of any of these. (P7)

| Question | Default until then | Evidence that decides it |
|---|---|---|
| AOT-compile QVMs to Wasm? | Interpret | Guest execution above ~25% of frame time in a bot match on target hardware |
| WebGPU? | WebGL2 | Corpus passes, and host-call or driver cost still dominates |
| Threads? | Single thread | Frame budget missed after batching, and the embedder can serve isolation headers |
| SIMD? | Scalar | A profile naming a kernel, with identical corpus results |
| New collision structure? | BSP-based | Query-corpus timing plus bot-match trace counts |
| Image/audio decoding in Rust or the browser? | Rust | Decoder size versus load time and cross-browser differences |
| Lazy-fetch granularity? | Whole pk3 | Recorded share of each pack used per map |
| Entity cap above 1024? | 1024 | A real pack that needs it, plus snapshot size under loss |
| Bot redesign? | Same AAS data and semantics | Statistics that reliably tell good bots from broken ones |
| Physics engine? | None | A plan.md Phase 3 pack with a concrete trap design |
| Per-field state tolerances? | Exact on the same target | Measured C-versus-Rust differences |

Entity placement (attempt `2026-12-22-claude-sonnet-8ab7e9`): `R_RotateForEntity`
(`tr_main.c`, the model-to-world and model-to-eye matrices of an entity and where the
viewer stands in its space) is answered by `render::Entity::seen_from` through
`idt3_rs_entity_seat` (`binder/src/placement.rs`); C copies position and axes and keeps
sprites. The C body stays under `IDT3_C_PLACEMENT`. Check
[harness/checks/entity-placement/](../harness/checks/entity-placement/README.md):
200,000 cases bit for bit, 0 differences; a library that places everything at the
origin and 10 faults caught. Renderer scenes: 55 of 55 match.

View matrix (attempt `2026-12-22-claude-sonnet-1a514b`): `R_RotateForViewer` (`tr_main.c`,
the camera's modelview matrix, run for every view) is answered by `render::Camera::world_to_eye`
through `idt3_rs_view_matrix` (`binder/src/viewpoint.rs`); C resets `tr.or` and keeps the
copy into the view. The C body stays under `IDT3_C_VIEWPOINT`. Check
[harness/checks/view-matrix/](../harness/checks/view-matrix/README.md): 200,000 cameras bit
for bit, 0 differences; a zero-matrix library and 8 faults caught.

Fog vectors (attempt `2026-12-22-claude-sonnet-7cde00`): `ComputeFogValues` (`tr_shade.c`, the
fog distance and depth vectors and the eye's depth handed to the shader per stage) is answered
by `render::Fog::vectors` through `idt3_rs_fog_values` (`binder/src/fog.rs`); C keeps the fog
lookup. The C body stays under `IDT3_C_FOG`. Check
[harness/checks/fog-vectors/](../harness/checks/fog-vectors/README.md): 200,000 cases bit for
bit, 0 differences; a zero-writing library and 9 faults caught.

Far clip (attempt `2026-12-22-claude-sonnet-c2be4c`): `R_SetFarClip` (`tr_main.c`, how far the
depth of a view reaches: the eye's distance to the farthest corner of the visible box) is
answered by `render::far_clip` through `idt3_rs_far_clip` (`binder/src/farclip.rs`); C keeps
the 2048 of a view without a world. The C body stays under `IDT3_C_FARCLIP`. Check
[harness/checks/far-clip/](../harness/checks/far-clip/README.md): 200,000 views bit for bit,
0 differences; a zero library and 6 faults caught.

Box view (attempt `2026-12-22-claude-sonnet-b5e9c9`): `R_SetupProjectionOrtho` (`tr_main.c`, the
matrix and five side planes of a view through a box, used by sun shadow cameras) is answered by
`render::through_box` through `idt3_rs_projection_box` (`binder/src/projection.rs`); C keeps the
plane type, sign bits and flag. The C body stays under `IDT3_C_ORTHO`. Check
[harness/checks/box-view/](../harness/checks/box-view/README.md): 200,000 views bit for bit, 0
differences; a stub library and 8 faults caught.

Portal carry (attempt `2026-12-22-claude-sonnet-753f7e`): the viewer's stance on the far side of a
portal or mirror (`R_MirrorPoint`/`R_MirrorVector` as used by `R_MirrorViewBySurface`, now
`R_CarryView` in `tr_main.c`) and the new view's portal plane are answered by `render::carried`
through `idt3_rs_portal_carry` (`binder/src/portal.rs`). The C body stays under `IDT3_C_MIRROR`.
Check [harness/checks/portal-carry/](../harness/checks/portal-carry/README.md): 200,000 views
bit for bit, 0 differences; a stub library and 8 faults caught.

Fog holding (attempt `2026-12-22-claude-opus-c145ed`): which fog volume of the map a sprite, an
MD3/MDR/IQM frame or a scene polygon is in (`R_SpriteFogNum`, `R_ComputeFogNum`,
`R_MDRComputeFogNum`, `R_ComputeIQMFogNum`, the fog part of `RE_AddPolyToScene`) is answered by
`render::fog_holding` with one `Extent` (a ball, or a polygon's box) through
`idt3_rs_fog_holding_ball/frame/poly` (`binder/src/fog.rs`). The C loops stay under
`IDT3_C_FOGNUM`. Check [harness/checks/fog-holding/](../harness/checks/fog-holding/README.md):
200,000 cases, 0 differences; a stub library and 8 faults caught.

Flare sight (attempt `2026-12-22-claude-sonnet-764ef8`): whether a flare point is wanted (the surface faces
the viewer, the point is inside the picture) and its window position, eye depth and fade
(`R_FlareSighting`, cut from `RB_AddFlare` in `tr_flares.c`) are answered by `render::sight` through
`idt3_rs_flare_sight` (`binder/src/flare.rs`). The C body stays under `IDT3_C_FLARE`. Check
[harness/checks/flare-sight/](../harness/checks/flare-sight/README.md): 200,000 views bit for bit, 0
differences; a stub library and 8 faults caught.

Cube faces (6.x, 2026-12-22). Which way each side of a cube map looks, for light cube maps and probes (`CubeFaceAxes` in `tr_main.c`) is answered by `render::cube_face` through `idt3_rs_cube_face`. The C table stays under `IDT3_C_CUBEFACE`. Check: [harness/checks/cube-face/](../harness/checks/cube-face/README.md), sides -8 to 15 bit for bit, 6 faults and a do-nothing library caught.

Picture brightness (6.x, 2026-12-22). The `r_gamma` and `r_intensity` curves (`R_SetColorMappings`), the colour of a texture before upload (`R_LightScaleTexture`), the hardware gamma ramp and screenshot gamma (`R_GammaCorrect`) in `tr_image.c` are answered by `render::Brightness` through `idt3_rs_brightness_*` (`binder/src/brightness.rs`); C keeps the cvar clamps and overbright bits. The C tables stay under `IDT3_C_BRIGHTNESS`. Check: [harness/checks/picture-brightness/](../harness/checks/picture-brightness/README.md), 2280 settings bit for bit, a do-nothing library and 9 faults caught.

Picture shrinking (6.x, 2026-12-22). Stretching a picture to power-of-two sides (`ResampleTexture`) and halving it for `r_picmip`, the texture size limit and CPU-made mip levels (`R_MipMapsRGB`, `R_MipMapNormalHeight`) in `tr_image.c` are answered by `render::stretch` and `render::Halver` through `idt3_rs_halver_*` and `idt3_rs_picture_stretch` (`binder/src/shrink.rs`); C keeps the 2048 width limit and the size decisions of `RawImage_ScaleToPower2`. The C stays under `IDT3_C_SHRINK`. Check: [harness/checks/picture-shrink/](../harness/checks/picture-shrink/README.md), 13,880 cases bit for bit, a do-nothing library and 7 faults caught.

Overbright colour (6.x, 2026-12-22). How bright stored light is made (`R_ColorShiftLightingBytes` and `R_ColorShiftLightingFloats` in `tr_bsp.c`, for lightmaps, the light grid and vertex colours) is answered by `render::Overbright` through `idt3_rs_overbright_*` (`binder/src/overbright.rs`); C keeps the cvar and `tr.overbrightBits` and passes the step. The product opts in with `IDT3_RUST_OVERBRIGHT` (renderer_gl2.cmake); without it the C stays as the reference, so stand-alone checks that include `tr_bsp.c` (light-grid, world-visibility, door-visibility, impact-marks) keep it. Check: [harness/checks/overbright/](../harness/checks/overbright/README.md), 192,192 cases bit for bit, steps -2 to 3, a do-nothing library and 7 faults caught.
