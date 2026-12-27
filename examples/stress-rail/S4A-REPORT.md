# S4a report: gated VM instrumentation

Status: landed on `stress-rail-campaign` (local commit, not
pushed; arbiter audits before push). S4b measurement,
recording, and sparkline compositing remain.

## What landed

Gate cvar `vm_perfSeries`, default 0, registered in
`Com_Init`. While on, `Com_Frame` emits one console line per
frame (wall measured after pacing):

    vm-perf frame=N wall_ms=W instr_qagame=I instr_cgame=J traps=T guest_ms=G trap_ms=S engine_ms=E

`instr_*` are interpreter instruction counts per module,
`traps` is qagame+cgame trap dispatches, `guest_ms`/`trap_ms`
sum both modules, `engine_ms` is `wall - guest - trap`
clamped at zero. Trap calls per second derives as
`traps / wall_ms`. The ui module is excluded. Spec pin:
`spec.md` measurement section, "S4 pin".

Paths:

- Interpreter (`rust/qvm`): `Activation::run_counted` is a
  monomorphized counted loop; gate off runs the existing
  uncounted loop with no per-instruction branch or increment.
  Counters live on the activation (size 1036 -> 1056 bytes,
  align 8; C opaque updated with `_Alignas(8)`).
- Qagame (runtime host): `QvmGame::drive` times guest
  segments and trap sink dispatch when the gate is on; the
  binder drains totals after each `SV_Frame` into the C
  accumulator (`idt3_c_vm_perf_add_qagame`, integer
  microseconds across the seam). The gate rides
  `idt3_sv_frame_external_t.perf_series`.
- Cgame (product shim path): `idt3_shim_vm_call` runs the
  counted loop only for the module named `cgame`, times run
  segments and `systemCall`, and nets nested activations
  (a trap that re-enters cgame) out of the outer trap
  segment. `VmExit` gained per-segment instruction/trap
  deltas (8 -> 24 bytes). The native `QvmCgame` host mirrors
  the same accounting for non-product paths.
- Clock: `idt3_c_vm_perf_now_us`, `performance.now()` via
  the already-imported int asm-const host function, wrapping
  uint32 microseconds. `emscripten_get_now` was tried first
  and rejected: its double return adds an `invoke_d` host
  import (guardrails keep `rust/wasm-imports.txt` exact).
  `clock_gettime` was also rejected: the browser coarsens it
  to whole milliseconds, which quantizes per-trap segments
  (observed trap_ms swinging 33-131 ms on identical frames).
  Segment deltas straddling the 71-minute wrap read negative
  and are dropped; gate runs stay under that. Observed
  resolution in headless Firefox is still whole milliseconds
  (`performance.now` coarsening), so per-frame guest/trap
  milliseconds are quantized; instruction counts are exact,
  and S4b smooths the millisecond bands over a window.

Gate-off cost by construction: one cvar check in `Com_Frame`,
one per cgame activation in the shim, one frame-external
field for qagame, uncounted interpreter loop, no clock reads.
Gate on/off overhead pairs are S4b measurement on the
measurement host, not claimed here.

## Provenance

Engine built from this branch/worktree, not the sibling dist:
`source ~/workspace/emsdk/emsdk_env.sh && ./tools/build.sh`,
base `063ac64` plus this slice. Final `ioquake3.wasm`
3,299,255 bytes, sha256 `c7c8a177bff7bcf9...` (full hash in
the commit-time check log; recomputed below at report time).
Verify dist `examples/stress-rail/build/dist-s4a` symlinks
the built engine and the full OpenArena baseoa pk3s.
Guest pk3s are the S3 `build-rust` matrix, unchanged.

## Checks

- `cargo test -p idt3-qvm -p idt3-runtime`: pass, including
  new `counted_run_counts_instructions_and_traps` (uncounted
  counters stay zero; counted segment counts exact).
- `tools/gen_spec.py --check` and `--self-test`: pass.
  `verify.py --self-test`: pass.
- Gate off, c-c + rust-rust + repeat, branch-built engine:
  `STRESS VERIFY: pass`, game hashes `e48fc7c7 76f62142
  5a375ea0 12298c4e 84cffb98`, cgame hashes `945ae33c
  da60b378 09bf14de 809787c7 3fdc88cb`, screenshots
  byte-identical to S3 (final `97604659ce41714c...`), and
  zero `vm-perf` lines in every console log (negative
  evidence).
- Gate on (`+set vm_perfSeries 1`, new `verify.py
  --extra-cmd`): parity hashes unchanged; series excerpt in
  the S4a executor report. Instruction counts are exact and
  repeat-stable per frame shape (zone 4 frame: c-c
  instr_qagame 407731, instr_cgame ~3.17M, traps 6344;
  rust-rust instr_qagame 726481, instr_cgame ~3.55M, traps
  4298, on this VM under software GL and fixedtime; these
  are sanity values, not measurement-host numbers).
- `./tools/sanity.py --quick`: clean (forbidden-paths,
  check-no-assets, rust-guardrails, rewrite-stats,
  cargo-fmt, python-syntax, check-specs).
- `tools/check-rust-guardrails.py artifact`: seams declared
  ok (179 exported, 137 imported), host imports ok (444, no
  new import), size report ok. One pre-existing environment
  failure: `build/reference.map` missing (retired-C check
  needs `tools/build-reference-map.sh`), unrelated to this
  slice.

## Unverified / S4b

- Gate on/off overhead pairs, interleaved perf pairs,
  recording, and sparkline compositing: S4b, on the GCP
  measurement host. No perf number in this report is a
  measurement result.
- Four-variant parity was run as c-c + rust-rust (+repeat)
  gate-off and gate-on, not the diagonals; S3 already proved
  all four on the pre-instrumentation engine, and the gate-off
  path is the uncounted loop.
- Corpus/goldens untouched; full corpus not re-run for this
  slice.
- `stress_all_zones_think` interaction with the series not
  exercised; bucketing pins are in `spec.md`.
