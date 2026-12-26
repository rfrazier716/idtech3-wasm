---
title: "Writing a game module in Rust"
---

# Writing a Game Module in Rust

*Tutorial 3. This assumes tutorials 1 and 2: you know what a trap is,
what `vmMain` is, and why the engine and the game are separate
programs. Here you write the game side in Rust instead of C, build it
with one command, and ship the same `.qvm` bytecode a C author ships.
Everything below is real code in this tree, and every command was run
as written.*

## The shape of the thing

A Rust game module is a `no_std` crate. It has no operating system, no
threads, no clock, and no entropy except what the engine hands it,
which is exactly the world tutorial 1 described. The author-facing
surface is three pieces. The generated trap bindings give you every
trap the C headers expose, with typed signatures, generated from the
single trap table so Rust and C authors cannot drift apart. The
generated shared types give you the struct layouts that cross the
boundary, `entityState_t`, `playerState_t`, `trace_t`, and friends,
with sizes and offsets proven against the C headers. The guest
runtime crate, `guest/qvm-runtime`, gives you the pieces `std` would
have: an arena allocator so `alloc` types like `Vec` and `String`
work, a panic handler, f32 math, a seeded RNG, and the state cell
that owns your game state across `vmMain` calls.

Under the hood, rustc compiles your crate for
`wasm32-unknown-unknown`, a translator in `tools/wasm2qvm` rewrites the
linked module into q3asm assembly, and the vendored `q3asm` links it
with the module family's syscall table, exactly as it links q3lcc
output. Wasm is an invisible compiler intermediate. You never write
it, the engine never sees it, and the artifact is ordinary QVM
bytecode that loads in any engine implementing the trap table. The
reason for the detour is simple: rustc has no QVM backend, and wasm32
is the closest existing stack machine with a maintained frontend and
prebuilt `core` and `alloc`. Borrowing its backend and retargeting
the output is a translator-sized problem, while teaching LLVM a new
machine and shipping a forked rustc is not.

## Start from the template

`guest/template` is the smallest honest game module. It answers the
game export commands, prints through the trap boundary, seeds its RNG
from `GAME_INIT`, and declares its map entities in
`guest/template/entities.json`. Copy the crate, rename it, and grow.
Build and package it with one command from the repo root:

```sh
python3 tools/build-guest.py --kind game --crate guest/template \
    --manifest guest/template/entities.json \
    --out build/template/pak0.pk3
```

That produces a pk3 containing `vm/qagame.qvm` and `entities.json`.
The same tool builds cgame and ui modules, several modules at once,
and packages extra files such as maps:

```sh
python3 tools/build-guest.py \
    --module game=guest/pushcube-game \
    --module cgame=guest/pushcube-cgame \
    --out build/pushcube/pak0.pk3
```

`examples/push-cube/build-rust.py` is a caller of this tool that
builds the four Rust and C combinations of the push-cube game, which
is the proof that Rust and C modules mix freely in one pk3. Run the
guest check to see the whole surface exercised natively, transcripts
and parity against the C modules included:

```sh
python3 guest/check/check.py --out /tmp/guest-check
```

## Writing the module

Open `guest/template/src/lib.rs`. The skeleton is short enough to hold
in your head. Three macro invocations set up the runtime: the arena
allocator with its size, the panic handler, and the state cell. The
generated bindings come in by path, so there is no copied file to
drift:

```rust
#[path = "../../../harness/checks/qvm-traps/generated/game_traps.rs"]
mod traps;

qvm_runtime::arena_allocator!(256 * 1024);
qvm_runtime::panic_handler!();
qvm_runtime::guest_state!(Game);
```

Your game state is one struct. Dispatch borrows it in place for each
`vmMain` call, so a state larger than the shadow stack lives in the
cell by value with no `Box`. `vmMain` is re-entrant, because a trap
can call back into the module before the outer activation returns, so
the dispatch API makes that visible in the types: the nested handler
does not receive `&mut Game`, and nested code can only touch state
you explicitly keep elsewhere. That is the one sanctioned global in
the guest world, and its boundary is the point.

Traps are plain function calls. Printing is `traps::trap_Print` with a
null-terminated buffer, tracing is `traps::trap_Trace` with the
generated `Trace` layout, and the full table is in the generated
bindings file. Shared types come from the generated
`shared_types.rs` the same way; `guest/pushcube-game/src/types.rs`
shows the pattern, including which constants remain hand-defined and
why. When your game grows entities and clients, you publish their
arrays with `trap_LocateGameData` exactly as the C module does, with
the published prefix first in each struct. The push-cube game guest
is that finished shape at small scale, about 900 lines, and it is the
best next read after the template.

Player movement deserves its own paragraph because it is the classic
shared-code problem: the game module moves the player authoritatively
and the cgame module predicts the same movement, and the two must
agree. The `guest/qvm-movement` crate is that shared core, one
implementation compiled into both guests, with world queries injected
through a trait and a trap adapter per module family. Write movement
once there, or depend on it as the push-cube guests do, rather than
forking physics per module.

## Declaring your entities

A map editor cannot know your invented classnames. Push-cube's
`func_pushcube` is flagged unknown by caulk for exactly this reason:
the game code defines the classname and nothing tells the editor. The
entity manifest closes that gap. `entities.json` beside your crate
declares each classname, whether it is a brush entity that owns map
geometry or a point entity, and the keys your code reads with their
types and defaults. Validate it any time:

```sh
python3 tools/entity_manifest.py guest/template/entities.json
```

The build tool validates the manifest and packages it into the pk3 at
`entities.json`, next to the module that implements it. Keep the
classname constants in your crate in agreement with the manifest; the
guest check enforces that for the template. Caulk is not in this
tree, so editor-side consumption is not wired yet. The manifest
format, parser, and validator in `tools/entity_manifest.py` are the
contract an editor consumes, and that wiring is ledgered rather than
pretended.

## Determinism rules

Same seed, same command sequence, same transcript, in every engine.
That sentence is the contract, and it has teeth. Randomness comes
only from the `GAME_INIT` seed through the runtime RNG; there is no
host entropy and no clock except through traps you call deliberately,
and a simulation that reads `trap_Milliseconds` has chosen to be
non-deterministic. Floats are f32 end to end. `sqrt`, `floor`, and
`ceil` go through the shared trap symbols and match the C guest
library exactly. `sin`, `cos`, and `atan2` are deterministic
polynomials in the runtime. C guests call the host sin/cos/atan2
traps (the `bg_lib` table is `#if 0` dead code), so C values are the
host libm's; measured over all 65536 usercmd yaws, polynomial sine
diverges from that dead table by at most 0.001534, and swapping only
the trig source over a 221-command movement sequence moves the origin
by at most 0.451 units. Whether guests should call the host traps
like C does is an open decision, so do not build gameplay that depends on the
last ulp of a sine. Hash-map iteration order must never reach
simulation state; the probe guest uses `BTreeMap` for that reason.

## The constraints ledger, with measured costs

Honesty about costs is part of the author experience, so here they
are, measured on the push-cube modules in this tree. The Rust
qagame is 190,840 bytes against the C module's 67,864, about 2.8
times the size. The Rust cgame is 102,444 bytes against 62,908,
about 1.6 times. The template module is 32,804 bytes, most of it
runtime and `core`. On the bench workload in the guest check, the
Rust guest runs roughly three to four times slower per entity frame
than the C twin compiled by q3lcc, with identical checksums. The
cause is known: the translator lowers every wasm operand-stack value
through a frame slot, so slot load and store traffic dominates. The
optimization path, keeping top-of-stack values on the QVM operand
stack within basic blocks, is clear and deliberately not taken yet,
because correctness came first and an earlier peephole attempt was
unsound. Size is a reported number here, never a gate, but you
should know the exchange rate before you spend it.

Three hard edges fail loudly at build time rather than miscompiling.
True f64 arithmetic is rejected by name, because QVM has no 64-bit
float to hold the result; write f32. `memory.grow` is rejected,
because guest memory is fixed at load; size your arena instead.
SIMD, atomics, and reference types are rejected by the census step.
i64 works, including division and shifts, through translator
sequences, and float-to-int casts truncate with saturation the way
Rust specifies, never through the rounding conversion opcode.

Two softer edges deserve respect. Formatting floats through
`core::fmt` works end to end, including converted i64 values, but it
pulls in enough machinery to notice in module size; the guests in
this tree format integers by hand and keep float formatting out of
hot paths. And a panic is terminal for the module instance. It
reports through `trap_Error` with a fixed string, the payload is
never formatted, and later `vmMain` calls are answered by the nested
handler. That matches the engine contract, where `trap_Error`
abandons the module. A guest that must survive errors returns error
codes instead of panicking.

## C authors get the same table

None of this takes anything from C authors. The trap table generates
C prototypes and shared types alongside the Rust bindings, and
`examples/c-guest/template_game.c` is the template game written
against that generated header package with no engine headers vendored.
The recipe is alias the generated `qvm_` types to their plain names,
stub the types you do not touch, include the prototypes, and write
`vmMain`. The guest check compiles it with q3lcc, links it with the
generated syscall table, and drives it through the same export
sequence as the Rust template. One shim is needed: the generated
shared types include `<stddef.h>` and use host layout assertions, so
`examples/c-guest/stddef.h` compiles those assertions away in a guest
build. They already ran at generation time and in the qvm-traps
check, so nothing is lost, but the warnings q3lcc prints for the
emptied assertions are the visible seam.

## Where to go next

Grow the template toward the push-cube game guest: entity arrays,
spawning, client think, movement from the shared crate. Package maps
and modules together with the build tool's `--include` flag, and run
the result the way tutorial 2 runs push-cube. Extension traps, new
capabilities beyond the stock table, are a designed next step with a
verdict still pending on number allocation, so build against the
stock table today and treat anything beyond it as unallocated. The
contract you can rely on is the one this tutorial exercised: write
`no_std` Rust, ship QVM, and let the engine stay ignorant of both.
