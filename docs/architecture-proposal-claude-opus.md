<!-- Repository note, not part of the proposal. Imported 2026-12-19 from an external review; the text below is verbatim.
Ryan's decisions in fix-plan.md override it where they differ: OP_CVFI stays as the Wasm build does it (not corrected),
and VoIP, Mumble and AVI capture are ported later (not dropped). For the order of work, read behavior-tree.md. -->

# Architecture proposal: Rust engine structure and guardrails

Status: proposal, 2026-12-19. Author: Claude Opus 5.5. Docs only.

Scope: how the Rust engine is divided, the order in which C is
replaced, how the two halves meet in the meantime, and which rules a
machine can enforce. [behavior-tree.md](behavior-tree.md) remains the
behavior contract. Where this document disagrees with it, the
disagreement is marked **[DISAGREE]** and summarized in section 8.

Basis: read from source at `3dc8c9b`. I ran no builds, harness runs, or
Rust toolchain checks for this. Claims about C behavior cite the file.
Thresholds are proposals until measured.

## 0. Summary

1. **Systems are isolated `no_std` libraries. One `runtime` crate
   composes them.** Systems do not call each other, read clocks, or
   perform I/O. The compiler enforces most of that.
2. **The QVM interpreter suspends on every trap instead of calling
   back.** This keeps C `longjmp` out of Rust frames, makes guest
   reentrancy safe, and provides the trap trace.
3. **Guest memory is the entity store.** The QVM ABI already fixes
   entity identity and layout, so there is nothing for an ECS or
   slotmap to own on the server.
4. **Reorder the work.** The snapshot codec moves from last to second,
   because demo playback already tests it. Botlib moves after the
   server host. Platform splits into a clock (first) and Emscripten
   removal (last).
5. **The current gate is too narrow to validate most slices.** It never
   runs the server, the game QVM, bots, prediction, or the sound
   implementation. Each slice must bring its oracle with it.
6. **Keep the C implementation as an oracle after substitution.** Remove
   it from the product build, not from the tree.

## 1. What validation exists today

This determines the order of work, so it comes first.

The seeded gate plays one demo. The state sample is projected from
`cl.snap` (`engine/code/client/cl_cgame.c:77`), which is the decoded
network snapshot, *before* cgame runs. Sound events are recorded at the
trap (`cl_cgame.c:578`), *before* the sound system runs.

| Behavior | Exercised by the gate? | What would catch a fault |
|---|---|---|
| Snapshot/delta decode | Yes, strongly | State samples, directly |
| cgame on the QVM | Yes | Sound events and screenshots only |
| Renderer | Yes, one map and path | Screenshots every 30 frames |
| Filesystem reads | Partly | Missing assets in screenshots |
| Collision | Only cgame's queries | Indirectly, via effects |
| Sound implementation | Runs, unobserved | **Nothing**: a silent mixer passes |
| Game QVM, server host | No | Nothing |
| Botlib AI | No | Nothing |
| Prediction, usercmds | No; demos interpolate | Nothing |
| Snapshot *encode*, net channel | No | Nothing |
| UI QVM | Menu boot only | Non-black check |

Five problems to fix before trusting the gate with Rust code:

- **Baseline drift.** The loop compares a candidate against the previous
  `main` (`loop/evaluate.py`, `.baseline-dist`). Every merge may spend
  the full tolerance again. Compare against a **frozen all-C reference
  build** as well.
- **The gate trusts the candidate's harness.** `evaluate.py` runs
  `harness/*.py` from the attempt branch, so an attempt can loosen its
  own tolerances. Run the gate from the baseline revision.
- **Wall clock reaches guests.** `CG_MILLISECONDS` and `G_MILLISECONDS`
  return `Sys_Milliseconds()` directly (`cl_cgame.c:494`,
  `sv_game.c:300`), and `GAME_INIT` gets `Com_Milliseconds()` as its
  seed argument (`sv_game.c:891`). One virtual clock under
  `Sys_Milliseconds` fixes all three. harness.md says pinning guest RNG
  needs a trap intercept or mod cooperation; for guests seeded from
  these values, the clock is enough.
- **The progress metric cannot see the interpreter.**
  `VM_CallInterpreted` is inlined into `VM_Call` in the profile build, and
  its loop counts as one entry. Replacing the VM will show roughly zero
  progress. In addition, 16.97M of 19.02M calls are unmapped, and 8.6% of the
  baseline is `forward_DCT`, i.e. JPEG encoding, almost certainly the
  harness's own screenshots.
- **The metric does not match its description.** `tools/profile.py`
  recomputes weights from the current binary rather than using the
  frozen ones, and hard-codes `ours_instructions` to 0. Fix both before
  the first Rust merge.

Until that is done, use the metric as a renderer cost hint, not as a
reason to choose or reject a slice.

## 2. Crate structure

### Layout

`loop/progress.py` already counts `rust/**/*.rs` as ours and `binder/`
as shim, so the layout follows that.

```
rust/
  abi/         guest and wire layouts, trap numbers and signatures, Vec3
  qvm/         bytecode loader, verifier, interpreter, guest memory
  formats/     BSP, MD3, shader script, image and sound parsing
  vfs/         pk3 mounting, search order, pure checks
  collision/   traces, contents, PVS, area portals
  netcode/     bit codec, delta, Huffman, channel; no sockets
  audio/       channel allocation, spatialization, mixing to PCM
  render/      scene, materials, batching, GPU backend
  server/      client slots, linking, tick, snapshot selection
  client/      connection state, usercmds, snapshot history, demos
  bots/        AAS, routing, movement and goal services
  runtime/     composition root: frame order, trap routing, cvars, console
  host-web/    Wasm imports and exports; the only product target
  host-native/ headless runner for tests
binder/        transition-only FFI, Rust plus C shims; deleted at the end
tools/oracle/  differential test runner; never shipped
```

Create a crate only when its first slice lands. No empty scaffolding.
Day one is `abi`, `qvm`, and `binder`.

### Dependency rules

```mermaid
flowchart TD
    HW[host-web] --> RT[runtime]
    HN[host-native] --> RT
    RT --> QVM[qvm]
    RT --> VFS[vfs]
    RT --> AU[audio]
    RT --> RE[render]
    RT --> CL[client]
    RT --> SV[server]
    RT --> BO[bots]
    SV --> COL[collision]
    SV --> NET[netcode]
    CL --> NET
    COL --> FMT[formats]
    RE --> FMT
    AU --> FMT
    BO --> FMT
    FMT --> ABI[abi]
    NET --> ABI
    QVM --> ABI
```

- `abi` depends on nothing and contains no behavior.
- Only three system-to-system edges exist: `server -> collision`,
  `server -> netcode`, and `client -> netcode`. Adding one is an
  architecture change.
- Everything else goes through `runtime`. For example, `vfs` reads a
  file, `runtime` passes the bytes to `collision`. Collision never
  learns what a filesystem is.
- All crates except `runtime`, the hosts, `binder`, and `tools/oracle`
  are `#![no_std]` plus `alloc`. Clocks, files, threads, environment
  variables, and randomized `HashMap` are then unavailable by
  construction, rather than by review.

### System interfaces

Plain structs and methods. Data in, data out. Sketches, not final
signatures:

```rust
// qvm
impl Vm {
    fn enter(&mut self, command: i32, args: &[i32; 12]) -> Exit;
    fn resume(&mut self, trap_result: i32) -> Exit;
    fn memory(&mut self) -> &mut GuestMemory;
}
enum Exit { Trap(TrapCall), Returned(i32), Fault(VmFault) }

// collision
impl ClipMap {
    fn load(bsp: &Bsp) -> Result<ClipMap, MapError>;
    fn trace(&self, q: &TraceQuery, scratch: &mut TraceScratch) -> Trace;
}

// netcode
fn read_entity_delta(r: &mut BitReader, from: &EntityState)
    -> Result<DeltaResult, WireError>;

// runtime
impl Engine {
    fn step(&mut self, input: &FrameInput) -> FrameOutput;
}
```

- **Time and randomness are inputs.** `FrameInput` carries the clock,
  events, arrived datagrams, and completed fetches. The harness step API
  is therefore the same function the browser calls.
- **Errors are `Result`.** Only `runtime` decides whether an error drops
  the connection or is fatal.
- **No service traits with one implementation.** Use a trait only when
  two real implementations exist in the product or tests.
- **No event bus.** Frame order is written out in `runtime::step`,
  where it can be read and tested.

### Guest memory is special

`SV_LocateGameData` (`sv_game.c:253`) gives the engine a base address and
stride into *guest* memory. The server then reads and writes entities
there. Both the layout and entity number are ABI.

**[DISAGREE]** Behavior tree node 4 says internal entity storage is
free-form. Only the engine's private side is. The design is:

- The authoritative shared entity stays in `GuestMemory`, accessed
  through typed accessors that copy fields in and out by offset. No
  long-lived `&mut` into guest memory.
- Engine-private data (baseline, linked clusters, area membership) is a
  dense array indexed by entity number.
- `EntityNum` is a validated newtype. It needs no generation counter:
  guests reuse numbers, and that reuse is observable behavior.
- The capacity is a runtime value from the start, default 1024. The wire
  and stock guest limits remain 1024 until negotiated.

### Traps

`abi` holds one signature table: for each trap, its number and argument
kinds (`i32`, `f32`, string, input buffer, output buffer). It drives
trace recording, replay, bounds checking, and later the Rust router.
Traps whose effects don't fit the table, such as entity linking and
`LOCATE_GAME_DATA`, are listed as explicit exceptions.

**Extensions** use one new query trap, outside the stock number ranges,
that maps a capability name to a trap number. Unknown names return
"unsupported". No such trap exists in this tree today. I recall Quake3e
having a `trap_GetValue` convention; check it before inventing our own,
because sharing a convention would help content authors. Extensions are
namespaced, never change stock behavior, and arrive in Phase 3.

## 3. Strangler sequence

A slice starts only when its oracle exists. "Oracle" here means a test
that fails when the new implementation is deliberately broken.

| Step | Slice | Lands in | Oracle required first |
|---|---|---|---|
| 0 | Virtual clock, frozen reference, gate fixes, toolchain spike | `harness/`, `binder` | Self-check still reports 0 differences |
| 1 | QVM runtime | `qvm`, `abi` | Trap transcript replay; opcode tests |
| 2 | Snapshot codec, read and write | `netcode` | Demo corpus decode; encode/decode cross-check against C |
| 3 | pk3 lookup and reads | `vfs` | Resolution and content-hash corpus; pure checks |
| 4 | Collision and visibility | `collision`, `formats` | Recorded and generated query corpus |
| 5 | Sound | `audio` | Tap *below* the sound API; PCM comparison |
| 6 | Renderer | `render`, `formats` | Map/shader corpus with fixed cameras |
| 7 | Server host | `server` | Deterministic bot match with per-tick state |
| 8 | Client host and net channel | `client`, `netcode` | Recorded usercmds; loss/latency loopback |
| 9 | Cvars, commands, console, UI host, script parser | `runtime` | Scripted menus; config round trip |
| 10 | Bots | `bots` | Multi-seed bot-match statistics |
| 11 | Platform; remove Emscripten | `host-web` | All of the above on the final artifact |

Renderer work may proceed alongside steps 4 and 5 once `vfs` is in. The
other steps should be taken in order.

### Notes per step

**1. QVM.** Agree it goes first, but the tree's description of it as a
pure function of bytecode and trap returns is incomplete: traps also
*write guest memory*, and the C server writes entities between calls. A
transcript must record those writes. Use the signature table, and verify
it in a debug mode that hashes all guest memory around each trap. Cover
the game and ui QVMs too; the demo only runs cgame.

Quirks to settle explicitly:

- `OP_CVFI` uses `Q_ftol`. On x86 that truncates (`asm/ftola.c`); on
  other targets, including Wasm, it is `lrintf`, which rounds
  (`q_shared.h:466`). A C cast in guest code expects truncation, so our
  reference probably differs from desktop Quake 3. Confirm with an opcode
  test. If confirmed, **fix the C reference first, as its own change with
  new goldens**, and then match it. Do not hide the fix inside the Rust
  VM.
- Define integer division by zero, `i32::MIN / -1`, oversized shifts, and
  out-of-range float conversion. C leaves these undefined.
- Release C builds skip several stack and program-counter checks. Rust
  verifies at load and faults cleanly at run time.

**2. Codec. [DISAGREE]** The tree puts all netcode last. That merges
three things with different risk:

- The *codec* (`msg.c`, `huffman.c`) is a pure function, and a demo is a
  recorded stream of its input. It is the best-covered behavior we have.
- The *channel* (sequencing, fragments, reliable commands) needs
  loopback tests, so it moves with the client host.
- *Snapshot selection* (visibility, rate) belongs to the server host.

Keep the stock protocol bit-compatible throughout. **[DISAGREE]** with
plan.md's suggestion of forking it during the rewrite: existing demos are
our test corpus, and a fork discards them.

**3. Filesystem.** Port lookup semantics only. Lazy fetching is a
separate change after equivalence passes, or a failure could have two
causes. Missing content should surface as "needs fetch" in `runtime`
*before* a map or VM starts; guest file traps stay synchronous.

**4. Collision before sound. [DISAGREE], mildly.** Collision is testable
offline, and the server, prediction, and bots all depend on it. Sound
blocks nothing. The corpus must include patches, bevels, capsules,
transformed submodels, zero-length traces, and starts in solid.

**5. Sound.** The tree calls this low risk because the ledger covers it.
The ledger covers what cgame *asked for*, not what we did. Add a tap for
resolved channel, gain, and sample position. Mix in Rust to PCM and give
the host one output call, so the same code runs natively in tests.

**6. Renderer. [DISAGREE]** with substituting it slice by slice in
production. C and Rust would share one GL context, whose state both
sides cache, and 2D and 3D interleave within a frame (HUD models, for
example). The mixed state would cost more than the slices.

Instead, use the existing whole-renderer seam, `refexport_t`
(`renderercommon/tr_public.h`):

- Build slices inside `render` in this order: materials, 2D, world,
  models, effects. Merge each to `main`.
- CI builds a second, non-shipped artifact that uses the Rust renderer,
  and gates each slice on scenes containing only finished features.
- Cut over once, when the full corpus passes. Then remove
  `renderergl2` from the product build.

This is the one exception to "each slice replaces C". To keep it from
becoming a six-month branch: no long-lived branch, every slice has a
gate, and no other dark implementation may exist at the same time.

`refexport_t` also includes non-drawing queries: `LerpTag`,
`ModelBounds`, `MarkFragments`, `LightForPoint`, `inPVS`. These return
values to the guest, so check them numerically, not by screenshot.

**7. Server.** Includes entity linking and area queries
(`sv_world.c`), which sit on top of collision. Tick order and reentrancy
are the contract.

**8. Client.** After this step the frame loop inverts: `runtime` owns the
frame and calls the remaining C.

**9. Cvars and commands. The tree has no node for these**, though every
system and all three guests use them. They move late because C code holds
raw `cvar_t *` everywhere. Until then Rust systems receive settings as
plain config values. The tree should also gain cinematics, which are
guest-visible traps.

The `PC_*` script parser lives in botlib, but cgame and ui call it
(`cl_cgame.c:727`, `cl_ui.c:1030`). Split it out here, or the UI host can
never be separated from bots.

**10. Bots after the server. [DISAGREE]** with the tree's #7 before #8.
Bots depend on server traces and entities, and their only meaningful test
is a match run on the server. Doing them first means building that
adapter twice. Bots are also a leaf: nothing else waits for them.

**11. Platform.** The tree's #5 is split. The virtual clock and event
input are needed at step 0. SDL, libc, and the Emscripten runtime cannot
go while any C remains, so they go last.

### What stays C longest

Botlib, then the SDL/Emscripten layer. The hunk and zone allocators also
stay until their last C user goes; Rust never allocates from them.

## 4. The binder

### Form

Rust is built as a static library for `wasm32-unknown-emscripten` and
linked into the existing `ioquake3.wasm`. plan.md describes the VM as a
separate Wasm module; that does not work well here, because the C server
dereferences guest memory directly and needs the same address space. The
final product target is `wasm32-unknown-unknown`.

**Toolchain compatibility between rustc and emsdk 6.0.12 is the first
risk to retire.** Step 0 includes a trivial linked function, in CI,
before any interpreter work.

### Rules

1. **All FFI lives in `binder/`.** `extern "C"` and raw pointers appear
   nowhere else except `host-web`.
2. **C calls Rust. Rust does not call C.** If a system needs something, it
   is passed in or returned as a request. The few unavoidable leaf calls
   are listed in the manifest.
3. **`longjmp` never crosses a Rust frame.** `Com_Error` ends in
   `longjmp` (`common.c:321`). Rust returns a status; a C shim raises
   the error after Rust has returned.
4. **Panics abort.** Expected failures are values. A panic is a bug.
5. **Pointers are valid only during the call**, except for listed cases
   with a stated owner and lifetime: VM data memory, the PVS row
   (`CM_ClusterPVS`), and the entity string (`CM_EntityString`).
6. **Layouts are asserted on both sides**: `size_of`/`offset_of` in Rust
   and `_Static_assert` in C.
7. **No runtime switch between C and Rust in the product.** A/B testing
   uses two builds, which is what the harness already compares.

Where practical, export the existing C symbol (`CM_BoxTrace`, say) from
the binder and drop the C file from the CMake source list. Callers and
the upstream subtree stay untouched.

### Worked example: the VM

The obvious design, Rust calling a C trap callback, is unsound here:

- A trap can raise `Com_Error`, which jumps over the Rust frames.
- Before jumping, `Com_Error` shuts down and frees VMs, possibly the one
  that is currently executing.
- Traps re-enter the same VM. `BOTLIB_USER_COMMAND` calls
  `SV_ClientThink` (`sv_game.c:467`), which calls `GAME_CLIENT_THINK`
  (`sv_client.c:1672`).

Suspending solves all three:

```c
/* binder/c/vm_shim.c -- sketch */
exit = rs_vm_enter( vm->id, args );
while ( exit.kind == RS_VM_TRAP ) {
    intptr_t r = vm->systemCall( exit.args );  /* no Rust frame live */
    exit = rs_vm_resume( vm->id, r );
}
if ( exit.kind == RS_VM_FAULT )
    Com_Error( ERR_DROP, "%s", exit.message );
return exit.value;
```

- `Vm` keeps a stack of suspended activations, so nested `enter` works.
- If an error abandons an activation, unloading the VM discards it. Any
  VM that survives must have its activation depth reset when the engine
  reaches its recovery point. Test this directly.
- `VM_Call` is variadic, so this shim stays in C. It must also keep
  `currentVM` correct, since `VM_ArgPtr` depends on it.
- After step 8, the same loop is written in Rust, in `runtime`. The VM is
  not borrowed while a trap runs, so the handler can take
  `&mut Engine` without `RefCell`.

### Shrinking to zero

`binder/seams.toml` lists every crossing:

```toml
[[export]]
symbol = "CM_BoxTrace"
slice = "collision"
callers = ["server", "client"]
removed_by = "client-host"
```

The binder will grow before it shrinks. It should peak around the
renderer cutover and fall after the step 8 inversion. The rule is
therefore not "always smaller" but:

- every seam names the slice that removes it;
- that slice cannot be marked done while the seam exists;
- at step 11 the manifest is empty and `binder/` is deleted.

### "Done" means unlinked, not deleted

**[DISAGREE]** with "C implementation deleted". Two costs: `engine/` is an
upstream subtree, so deletions cause merge conflicts, and the C code is
the oracle for later optimization. Instead:

- the product build no longer compiles it;
- CI checks the product's symbols to prove that;
- the reference build still does.

Once upstream merges stop and the corpus stands on its own, `engine/` can
go entirely.

## 5. Guardrails

### Enforced in CI

| Rule | Check |
|---|---|
| Dependency direction | Compare `cargo metadata` to an allowlist of edges |
| No clock, I/O, or threads in systems | `#![no_std]`; build for `wasm32-unknown-unknown` |
| No unsafe outside boundaries | `#![forbid(unsafe_code)]` except `binder`, `host-web` |
| No globals | Reject `static mut`, and `static` with interior mutability |
| FFI stays in place | Reject `extern "C"` and `no_mangle` elsewhere |
| Seams are declared | Exported and imported symbols match `seams.toml` |
| C is really gone | Retired C symbols absent from the product |
| Dependencies are approved | `Cargo.lock` matches `rust/DEPENDENCIES.md` |
| Size does not creep | Product size against a committed budget |
| Host imports stay explicit | Final Wasm import list matches an allowlist |
| Gate is not self-modified | Gate code and tolerances come from the baseline revision |
| Oracle has teeth | Each slice ships a seeded fault that its test catches |

Start `qvm` fully safe. If bounds checks prove costly, allow `unsafe` in
its memory module only, with the benchmark in the commit.

Harness changes and engine changes should not share an attempt.
Tolerance changes need human review.

### Against a 1:1 port

A script can find the symptoms, so make it a **review trigger, not a
proof**:

- **Name overlap.** Normalize C and Rust function names
  (`CM_TraceThroughLeaf` becomes `trace_through_leaf`). Flag a slice when
  more than 10% of its Rust functions match its C reference files.
- **File overlap.** Flag a Rust file named after a C file, such as
  `cm_trace.rs`.
- **C idioms.** Flag integer status returns, output parameters, and
  `MAX_*` fixed arrays outside `abi` and `binder`.

Every slice also includes a short design note in its attempt summary:

1. What can a player, guest, or peer observe?
2. Which C structures were *not* carried over, and what replaced them?
3. Which quirks were kept, and which test covers each?
4. Which C files left the product build?

A reviewer rejects a slice if question 2 has no real answer. Opcode
tables, wire field order, and ABI layouts are legitimate exceptions;
there, the structure *is* the behavior.

### Against the ECS and slotmap trap

- No ECS, generational arena, or slotmap crate.
- Entities, clients, and configstrings are indexed by their protocol
  number. Assets are append-only vectors with typed indices, cleared as a
  group on map change.
- A generic container needs two existing users. "We might need it" does
  not count.
- A system's state should be readable as one struct. If finding an
  entity's origin takes a query, the design is wrong.

Phase 3 physics may keep dense parallel arrays *for bodies*. That does
not justify converting everything else.

### Against dependency bloat

A dependency must pass all of these:

1. It replaces code that is hard to write correctly, not merely tedious.
2. It works on `wasm32-unknown-unknown` without generated JS glue.
3. Its measured addition to the final Wasm is recorded.
4. Its transitive dependencies are also listed.
5. Its license is compatible with the engine's GPL.

| | Crates |
|---|---|
| Likely yes | `libm`; `miniz_oxide` for inflate; `itertools` if actually useful |
| Decide by measurement | Image and Vorbis decoders |
| No, for the product | `wgpu`, `winit`, `bevy*`, ECS crates, `slotmap`, `tokio`, `wasm-bindgen`/`web-sys`, general `image` |

Test and tool crates are less restricted but must not appear in the
product's dependency tree.

**[DISAGREE]** with plan.md on `wgpu`. It brings a large cross-API
abstraction for what is one browser backend. Start with WebGL2 through
explicit host imports, matching the API the reference renderer uses.

## 6. Performance posture

Order: match the ledger, measure, then optimize behind an unchanged
interface. Some choices are expensive to reverse, so make those now.

| Hot path | Evidence | Choose now | Leave for later |
|---|---|---|---|
| QVM dispatch | Invisible to the metric; runs all game logic | Predecode to compact words; resolve jumps at load; masked flat memory | Fused opcodes, AOT to Wasm |
| Dynamic geometry | `RB_AddQuadStampExt` 17.8% | Append to reusable buffers; batch by material | GPU expansion of sprites |
| Texture animation | `ComputeTexMods` 14.7% | Compile materials at load, keeping texmods as data | Evaluate in shaders |
| GL state | `GLSL_SetUniformInt` 10.4%, 372k calls | Sort by packed key; group uniforms by update rate | Uniform buffers, instancing |
| World surfaces | `R_AddDrawSurf` 5.1% | Static buffers with index ranges | Merge by cluster |
| Collision | `CM_PointContents` 2.8%; higher with a server | Flat arrays; caller-owned scratch | SIMD, a different tree |
| Snapshot building | Unmeasured | Reused buffers; per-client work is independent | Shared encoding |

Percentages come from `loop/profile-baseline.json` and carry the caveats
in section 1. They also include startup and map loading.

General rules:

- **No allocation in steady state** for VM, trace, scene, mixing, and
  codec paths. Test it natively with a counting allocator.
- **Each GL call crosses into JavaScript.** Count and budget host calls
  per frame; this count is deterministic, unlike time.
- **Resolve names to typed indices at registration.** No string lookups
  or dynamic dispatch per entity, surface, or opcode.
- **Pin math functions.** Use one `libm` for `sin`, `cos`, and `atan2`
  on native and Wasm, so platforms do not diverge. Do not use relaxed
  SIMD or fused multiply-add where results reach a guest.
- **Native performance is a hint.** Accept or reject on the Wasm build.

One tradeoff: suspending on each trap does not suit AOT-compiled guests,
which would call traps as direct imports. The loop that drives a VM is a
single function in `runtime`, so AOT would add a second driver rather
than change any system. That is acceptable.

Proposed budgets, to be confirmed by the first measurements:

- A slice may be at most 10% slower than C on its own benchmark; the VM
  gets 25% initially.
- Final Wasm no larger than today's ~2.3MB. Transition builds may exceed
  it, but each increase is recorded.
- Use the 95th-percentile frame time in a bot match, not only the mean.

## 7. Deliberately not decided

| Question | Default until then | Evidence that decides it |
|---|---|---|
| AOT-compile QVMs to Wasm? | Interpret | Guest execution exceeds ~25% of frame time in a bot match on target hardware |
| WebGPU? | WebGL2 | Corpus passes on WebGL2, and host-call or driver cost still dominates |
| Threads? | Single thread | Frame budget missed after batching; embedder can serve the required isolation headers |
| SIMD? | Scalar | A profile showing a specific kernel matters, with identical corpus results |
| New collision structure? | BSP-based | Query-corpus timing plus bot-match trace counts |
| Image/audio decoding in Rust or the browser? | Rust, for determinism | Decoder size versus load time and cross-browser differences |
| Lazy-fetch granularity? | Whole pk3 | Recorded file-access traces: share of each pack used per map |
| Entity cap above 1024? | 1024 | A real content pack that needs it, plus snapshot size under loss |
| Bot redesign? | Same AAS data and semantics | Multi-seed statistics that can reliably tell good bots from broken ones |
| Physics engine? | None | A Phase 3 pack with a concrete trap design |
| Per-field state tolerances? | Exact on the same target | Measured C-versus-Rust differences, then per-field limits |

Do not write abstraction layers in anticipation of any of these.

## 8. Disagreements, in one place

| Existing position | Proposed change | Reason |
|---|---|---|
| Tree: netcode is one unit, last | Split; codec goes second | Demos already test it directly |
| Tree: sound (#3) before collision (#4) | Swap | Collision unblocks three later slices; sound lacks a real oracle |
| Tree: botlib (#7) before server (#8) | Swap | Bots can only be tested against a server |
| Tree: platform at #5 | Clock first, Emscripten last | The harness needs one; remaining C needs the other |
| Tree: renderer substituted in slices | Build in slices, cut over once | Shared GL state is too costly |
| Tree: entity storage is free | Only the engine-private part | Shared entities live in guest memory |
| Tree: delete the C | Unlink it, keep it as oracle | Subtree merges; later optimization |
| Tree: no cvar/command node | Add one, plus cinematics | Guest-visible and used everywhere |
| plan.md: VM as a separate Wasm module | Static link | C server shares guest memory |
| plan.md: renderer on `wgpu` | WebGL2 directly | Size and the zero-dependency goal |
| plan.md: protocol may fork | Not during the rewrite | It would discard the demo corpus |

## 9. First steps and decisions needed

In order:

1. Freeze the all-C reference build. Run the gate from the baseline
   revision, and compare to both `main` and the reference.
2. Put a virtual clock under `Sys_Milliseconds`.
3. Link a trivial Rust function into the Emscripten build, in CI.
4. Add the trap signature table and transcript recording for all three
   QVMs. This needs a short live-server scenario for the game QVM.
5. Test and settle `OP_CVFI`.
6. Build `qvm` against the transcripts, then substitute it.

Decisions for Ryan:

- **`OP_CVFI`:** if the test confirms that Wasm rounds, do we correct the
  reference to match desktop Quake 3? I recommend yes, since unmodified
  content was written for truncation.
- **Renderer:** is one cutover acceptable as the sole exception to
  incremental substitution? I recommend yes.
- **C as oracle:** is "unlinked from the product" enough for "done"? I
  recommend yes.
- **Scope:** VoIP, Mumble, and AVI capture are not QVM ABI. I recommend
  dropping them rather than porting them.

If accepted, update behavior-tree.md and plan.md to match. The loop
prompt treats the tree as the contract, so two conflicting orders would
send agents in different directions.
