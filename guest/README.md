# Rust QVM guests

Game modules written in Rust, compiled to ordinary QVM bytecode. The
author writes a `no_std` crate against trap bindings with the same
functionality as the C headers and ships a `.qvm`; the engine never
sees Rust or wasm. Wasm is an invisible compiler intermediate:
`rustc` targets `wasm32-unknown-unknown`, `tools/wasm2qvm` translates
the linked module to q3asm assembly, and the vendored `q3asm` links it
with the module family's syscall equ table, exactly as it links
q3lcc output. A Rust-compiled `qagame.qvm` is format-identical to a C
one and loads in any engine that implements the trap table.

## Layout of this tree

- `qvm-runtime/` -- the guest runtime crate: arena allocator, panic
  handler, f32 math, seeded RNG, state cell, `vmMain` scaffold.
- `probe/` -- a push-cube-shaped guest exercising the core/alloc
  surface a game module needs; the census and breadth fixture.
- `pushcube-game/` -- the push-cube game module in Rust (M3 proof):
  a behavior port of the C example using the generated game trap
  bindings and the generated shared types (both included by `#[path]`
  from `harness/checks/qvm-traps/generated/`; see the ledger of what
  stays hand-defined in `pushcube-game/src/types.rs`), packaged
  beside the C cgame by
  `examples/push-cube/build-rust.py` and verified in-engine by
  `examples/push-cube/verify-rust.py`.
- `qvm-movement/` -- shared bg-shaped player movement: one core
  compiled into game and cgame guests, world queries injected
  through a trait with a game-trap adapter and a cgame CM-trap
  adapter. Scope ledger and parity/trig numbers in its README.
- `movement-cgame-fixture/` -- smallest guest wiring qvm-movement
  to the generated cgame bindings; the guest check drives it
  through a CM trap sink and asserts its prediction checksum
  matches the host parity test.
- `pushcube-cgame/` -- the push-cube cgame module in Rust (M4 proof):
  a behavior port of the C example using the generated cgame trap
  bindings. The native check drives it and the C module through the
  same snapshot/usercmd script and compares the full trap
  transcripts, scene-submission bytes included; build-rust.py
  packages it beside either game module for the in-engine proof.
- `pushcube-ui/` -- a minimal UI guest scaffold (M4 bindings proof):
  answers `UI_GETAPIVERSION` with 6 and every other export safely,
  draws nothing. Built and driven natively by the check; deliberately
  not packaged into the push-cube pk3, where it would replace the
  engine's menu UI with a blank screen.
- `template/` -- the author starting point (M6): smallest honest
  game module plus `entities.json`, the entity manifest declaring
  its classnames and keys for map editors. One command builds and
  packages it: `python3 tools/build-guest.py --kind game --crate
  guest/template --manifest guest/template/entities.json --out
  build/template/pak0.pk3`. Tutorial 03 is the walkthrough.
- `neg/` -- negative-test guest: shapes that must translate correctly
  (truncating casts, i64 basics) and shapes that must fail loudly
  (f64, memory.grow), one cargo feature each.
- `bigstate/` -- large-state fixture: a 64 KiB state array held by
  value in the state cell, no `Box`, proving in-place dispatch and
  nested-activation isolation at a size the shadow stack cannot hold.
- `bench/bench.c` -- C twin of the probe bench command, compiled with
  q3lcc, for checksum equality and throughput comparison.
- `check/` -- the check driver and its trap-sink runner. It lives
  here, not only under `harness/checks/`, because guest checks build
  guest crates and host tools, which the corpus gate does not; the
  harness entry is a thin delegate with an expiry date.

Guest crates live outside the engine Cargo workspace under `rust/`
deliberately. They compile for a different target, they need `unsafe`
and interior-mutable statics the engine workspace forbids, and the
engine must never depend on them. The engine workspace rules
(`rust/README.md`, `guardrails.toml`) therefore do not apply here;
the rules below do.

## Guest memory layout contract

Guest memory is a power of two, 2 MiB by default, fixed at load.
`memory.grow` is rejected at translate time. Addresses are guest
offsets; the engine masks them to the memory size.

```
[0, 1024)                    reserved null region
[1024, __data_end)           static data + BSS (allocator arena here)
[__data_end, __heap_base)    shadow stack, 64 KiB, grows down
[__heap_base, +R)            translator reserved region (see below)
[__heap_base+R, end-64 KiB)  unused headroom
[end-64 KiB, end)            QVM program stack (q3asm convention)
```

The linker establishes the first three regions
(`--global-base=1024 --no-stack-first -z stack-size=65536`); the
build driver owns those flags so authors never see them. The shadow
stack holds Rust locals and by-value structs; 64 KiB fits roughly
130 nested `playerState_t` copies and is the deliberate choice for
game-shaped guests. A guest that needs more raises it in the build
driver, which moves `__heap_base` and everything after it.

The translator reserved region holds wasm globals, the function
table as (address, type id) pairs, and the trap fail message. It
sits in QVM BSS past `__heap_base`, so it costs no file bytes, and
the `vmMain` wrapper proc at instruction 0 initializes it on first
entry before forwarding to the guest. `call_indirect` checks bounds,
null, and the type id against the call site's signature; a mismatch
fails through `trap_Error`. The guest heap is the runtime allocator's
static arena inside BSS, never the headroom region, so allocation
cannot collide with translator state or either stack. `memory.size`
reports the full memory including the program-stack reserve; guest
code must not treat the top 64 KiB as heap, and the runtime never
does.

## State ownership and re-entrancy

The engine rule is no globals; state belongs to a value the caller
owns. A guest has no caller inside the module, and `vmMain` is
re-entrant: a trap such as `BOTLIB_USER_COMMAND` or a synchronous
console command can call back into `vmMain` before the outer
activation returns. The sanctioned exception is exactly one state
cell per guest (`qvm_runtime::guest_state!`). Dispatch borrows the
state in place for the duration of a handler call and marks the cell
borrowed, so a nested activation observes a borrowed cell and is
answered by the author's nested handler, which does not receive
`&mut State`. The state value never moves: construction writes
directly into the cell slot, so a state larger than the 64 KiB
shadow stack lives in the cell by value with no `Box`, at a stable
address across activations. The re-entrancy boundary is therefore
visible in the type signatures: nested code can only touch state the
author explicitly keeps elsewhere. The allocator and RNG follow the
same rule: allocation never calls a trap, so no nested activation
can observe the free list mid-update, and randomness comes only from
the `GAME_INIT` seed.

## Determinism

Same seed, same command sequence, same transcript, in every engine.
No clock except through traps the author calls deliberately, no host
entropy, no hash-map iteration in simulation paths (the probe uses
`BTreeMap`), f32 end to end. Panics report through `trap_Error` with
a fixed string; the payload is never formatted, so transcripts do
not depend on panic message text. A panic is terminal for the module
instance: `trap_Error` drops the activation, the cell stays marked
borrowed, and later `vmMain` calls are answered by the nested
handler. That matches the engine contract,
where `trap_Error` abandons the module; a guest that must survive
errors returns error codes instead of panicking. Float-to-int casts truncate with
saturation via a bit-level sequence, never bare `OP_CVFI`, whose
round-to-nearest contract would miscompile Rust `as` casts.
i64/u64-to-f32 casts (`f32.convert_i64_s`/`_u`) are likewise a
bit-level sequence in the translator, correctly rounded (nearest,
ties to even) for every input; a hi/lo float sum would round twice
and land one ulp off for some values. Float formatting through
`core::fmt` therefore works end to end, including formatting a
converted i64/u64 value. True f64 arithmetic remains rejected by
name at build time: QVM has no 64-bit float to hold the result.

Math: `sqrt`/`floor`/`ceil` go through the shared trap symbols, so
they match the C guest library exactly. `sin`/`cos`/`atan2` are
deterministic polynomials in the runtime. C guests do not use a
table here: `bg_lib.c`'s sintable and its sin/cos/atan2 are inside
`#if 0`, and C modules call the host sin/cos/atan2 traps, so the
C values are the host libm's. Measured (qvm-movement parity test,
all 65536 usercmd yaws): polynomial sin max error against true
sine is 1.569e-4, divergence from the (dead) bg_lib table is max
0.001534, and swapping only the trig source over a 221-command
movement sequence diverges origin by at most 0.451 units. An
earlier revision of this paragraph claimed 2e-6 polynomial
error; that was wrong by two orders of magnitude. Whether guests
should call the host traps like C does, improve the polynomial, or
keep it is an open campaign decision; the probe math sweep pins
current values either way.

## Dependencies

Zero. The translator and parser are Python stdlib, the runtime and
probe use only `core`/`alloc`, and the runner uses the engine's own
`rust/qvm`. The M0 spike proved a hand parser sufficient for real
rustc output; if the translator moves to Rust later, `wasmparser`
gets the full dependency audit then, with measured size.

## Building a guest

```
python3 tools/build-guest.py --kind game --crate guest/template \
    --manifest guest/template/entities.json \
    --out build/template/pak0.pk3
```

`tools/build-guest.py` is the author-facing tool: it builds modules
by kind (game/cgame/ui), packages pk3s with extra files, and
validates and packages the entity manifest. The lower-level driver
it calls remains available for fixtures:

```
python3 tools/wasm2qvm/build_guest.py guest/probe \
    --out /tmp/probe.qvm --extra-asm guest/probe/probe_syscalls.asm
```

The driver pins only stable target-feature names (`-simd128`,
`-reference-types`) and verifies the census: f64, SIMD, atomics,
reference types, and `memory.grow` fail the build naming the
feature, so a future rustc enabling one by default breaks here
rather than silently changing the guest.

`guest/rust-toolchain.toml` is a symlink to the binder pin, so cargo
in any guest crate resolves the pinned toolchain and its
`wasm32-unknown-unknown` target instead of the machine default. CI
installs that target explicitly in the rust-guardrails job, whose
source checks build every guest crate for the target as the no_std
proof.
