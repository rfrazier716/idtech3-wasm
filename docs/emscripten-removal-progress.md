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

## E2 boundary ledger

Inventory only, measured on this branch at `a642b99` (7.2 M7.3
state: the C client product paths left the build and
`cl_retained.c` carries the interleaved retained surface,
`engine/cmake/client.cmake:16-23`). No product code changed.
Marks used below: **Rust** means the service body is already Rust
behind a crossing, **C** means a retained C body answers today,
**check** means guest-visible behavior that needs a differential
check before its body moves. Most traps are Rust or C plus check;
the check mark names where coverage is thin today.

### 1. UI host

The UI guest is still C-owned: `uivm` is a C global created by
`VM_Create` in the shim (`engine/code/client/cl_rust.c:719-727`,
wrapping the renamed `CL_InitUI_C` so the LAN adapter is not
bypassed, `engine/cmake/client.cmake:37-38`), and trap dispatch
is `CL_UISystemCalls` in `cl_rust.c:729-760` for the 18 LAN
traps, falling through to `CL_UISystemCalls_C` in
`engine/code/client/cl_ui.c:722-1082` for the other 78. Total
dispatched UI traps: 96. Guest entry points called from C:
`UI_GETAPIVERSION` and `UI_INIT` (`cl_ui.c:1125-1141`),
`UI_SHUTDOWN` (`cl_ui.c:1094`), `UI_HASUNIQUECDKEY`
(`cl_ui.c:1148`), `UI_CONSOLE_COMMAND` (`cl_ui.c:1167`),
`UI_IS_FULLSCREEN` (`cl_rust.c:600`), `UI_SET_ACTIVE_MENU`
(`cl_rust.c:223,233`; `cl_retained.c:1466-1471`), `UI_REFRESH`
(`cl_rust.c:234`), `UI_DRAW_CONNECT_SCREEN` (`cl_rust.c:235`),
`UI_KEY_EVENT` (`cl_retained.c:1476-1572`), `UI_MOUSE_EVENT`
(`cl_retained.c:2092`).

Trap groups, with the answering body today:

- Cvar (9): `UI_CVAR_REGISTER` through `UI_CVAR_INFOSTRINGBUFFER`
  (`cl_ui.c:735-768`). **Rust**: `Cvar_*` in
  `engine/code/qcommon/console_rust.c:60-222` forwards to
  `binder/src/console.rs` over `rust/runtime/src/cvars.rs`.
  **Check**: guest copy update semantics (`Cvar_Update`,
  `cvars.rs:573`) and info-string bits are menu-visible.
- Command (3): `UI_ARGC`, `UI_ARGV`, `UI_CMD_EXECUTETEXT`
  (`cl_ui.c:770-787`), including the EXEC_NOW to EXEC_INSERT
  rewrite for `snd_restart`/`vid_restart`/`quit`
  (`cl_ui.c:778-785`). **Rust** body (`console_rust.c` cmd/cbuf
  surface, `rust/runtime/src/console.rs:131-154`); the rewrite
  rule itself is C dispatch logic and is **check** material.
- Filesystem (6): `UI_FS_FOPENFILE` through `UI_FS_SEEK`
  (`cl_ui.c:789-808`). **C** shim (`files.c`) over the Rust VFS
  crossings. Guest file handles and seek modes are **check**
  material; the body move belongs with E4 filesystem work, E2
  only re-routes the dispatch.
- Renderer (15): register model/skin/shader/font, scene build,
  render, color, stretch pic, model bounds, lerp tag, remap
  shader, update screen (`cl_ui.c:810-857,995-997,1068-1070`).
  **Rust**: `re.*` is `rust/render` behind `tr_rust.c`
  (`binder/README.md` renderer entry). `UI_UPDATESCREEN` calls
  `SCR_UpdateScreen` (`cl_rust.c:598-602`), whose screen order
  is already Rust (`rust/client/src/cgame.rs:101-341` screen
  calls). **Check**: menu pictures are covered by smoke and
  `qvm-traps` ui (`docs/coverage.md:92`); other menus, mouse,
  and server list are not.
- Sound (4): register, start local, background track start/stop
  (`cl_ui.c:859-864,1040-1045`). **Rust** mixer behind
  `snd_rust.c`; compressed decode stays C until E3.
- Key/input (9): keynum to string, get/set binding, is-down,
  overstrike get/set, clear states, catcher get/set
  (`cl_ui.c:866-898`), with the rule that UI cannot close the
  console (`cl_ui.c:896`). **C**: `keys[]`, bindings, and catcher
  live in `cl_retained.c:191-226,967-1330,1613-1630`, duplicating
  state the Rust client also keeps (`rust/client/src/input.rs`).
  This is the one UI service group whose state owner is still C
  and whose move is real E2 work. **Check**: bind names and
  catcher behavior are player-visible.
- PC parser (5): `UI_PC_*` (`cl_ui.c:1029-1038`) call
  `botlib_export->PC_*`. **C**, botlib-owned; E2 consumes
  `rust/script` when the botlib campaign lands it. That crate
  does not exist on this branch yet (no `rust/script` in the
  workspace), so these five traps route to the retained export
  table until the merge. Menu script parsing is **check**
  material owned by the botlib campaign's parser checks.
- Cinematics (5): `UI_CIN_*` (`cl_ui.c:1050-1066`). **C**,
  section 2 below.
- Server browser (18): `UI_LAN_*`. **Rust**: the shim adapter
  (`cl_rust.c:729-760`) routes to the Rust browser domain through
  `idt3_rs_client_command`; only cache load seeding
  (`cl_rust.c:653-698`) and save (`LAN_SaveServersToCache`,
  `cl_ui.c:75-91`) still touch retained C arrays. The C bodies
  in `cl_ui.c:50-583` are otherwise dead weight behind the
  adapter. **Check**: cache file round trip.
- Misc (22): error, print, milliseconds, clipboard, client
  state, glconfig, configstring, memory remaining, CD key
  get/set/verify, PunkBuster status stub, memset/memcpy/strncpy,
  sin/cos/atan2/sqrt/floor/ceil, real time
  (`cl_ui.c:724-734,900-914,979-993,999-1027,1047-1049,
  1072-1073`). Mixed: print/error/time are host facts, math is
  libm, client state and configstring read retained mirrors
  (`cl_ui.c:36-48,684-702`), clipboard is platform
  (`cl_ui.c:594-612`), CD key is a named cut in the plan that
  still dispatches today (defect flag 6).

Sharing with the cgame host: `rust/runtime/src/client_host/
cgame.rs` already owns a guest the way E2 needs to own the UI
guest. `QvmCgame` holds the module and drives suspend-on-trap
dispatch (`cgame.rs:153-310`); domain traps are answered from
client state and service traps route to `RetainedServices`
(`cgame.rs:11-19,462-482`). The UI host move is the same shape:
a `QvmUi` beside `QvmCgame`, domain traps (print, error, argv,
key catcher, math, memory) answered in runtime, service traps
(cvar, command, filesystem, renderer, sound, PC, cinematics,
browser) routed to the same retained-services surface cgame
uses, so one service implementation serves both guests. The
screen-call ordering for menu refresh, connect screen, and
fullscreen already exists as `ScreenCall` values settled by the
shim (`binder/src/client_host.rs:815`); E2 replaces the shim
legs with direct guest calls.

### 2. Cinematics

`engine/code/client/cl_cin.c` is 1,704 lines: handle table and
lifecycle (`cl_cin.c:138-171,1307-1505`), the RoQ decoder
(codebook, quad recurse, YUV tables, motion compensation,
`cl_cin.c:173-1265`), DPCM audio decode inside `RoQInterrupt`
(`cl_cin.c:1101-1235`), resample to 256x256
(`cl_cin.c:1518-1573`), draw and upload through the renderer
(`cl_cin.c:1576-1704`), and the console/screen legs
`CL_PlayCinematic_f`, `SCR_DrawCinematic`, `SCR_RunCinematic`,
`SCR_StopCinematic` (`cl_cin.c:1610-1660`), renamed `*_C` in
the build with shim wrappers (`engine/cmake/client.cmake:39-40`,
`cl_rust.c:762,764`).

Callers: UI traps `UI_CIN_*` (`cl_ui.c:1050-1066`), cgame traps
`CG_CIN_*` routed as retained service traps
(`cl_retained.c:3320-3334`, classified 8.1 in
`rust/runtime/src/client_host/cgame.rs:477`), the `cinematic`
console command (`cl_retained.c:5078` registers it, handler in
`cl_cin.c:1610`), renderer shader cinematics through the host
callbacks `play_cinematic`/`run_cinematic`/`upload_cinematic`
(`rust/render/src/host.rs:51-53`, binder legs to C in
`binder/src/renderer.rs:137-152`), and lifecycle/screen requests
from the Rust client (`rust/client/src/lifecycle.rs:31-32`,
`rust/client/src/cgame.rs:101`), settled by the shim as service
codes 14, 41, 53 (`cl_rust.c:221,227,232`).

Current Rust state: no RoQ code anywhere in `rust/` (search
finds only the renderer upload path and lifecycle requests).
`rust/formats` has image, wav, bsp, model, and material-script
parsers but no cinematic format. The pieces around the decoder
are Rust already: renderer raw-picture upload
(`rust/render/src/renderer.rs:891-950`), raw PCM streaming for
cinematic audio (`rust/audio/src/stream.rs:67-80`), and the
screen/lifecycle ordering that decides when cinematics run and
draw.

Smallest ownership move that deletes the C path: a RoQ decoder
in `rust/formats` (chunk walk, codebook, quad decode, YUV to
RGBA, DPCM audio) producing frames and PCM as values, plus a
cinematic player in runtime that owns the handle table, timing,
loop/hold/silent/shader bits, and extents, answering UI and
cgame traps and the renderer host callbacks from Rust state.
File bytes arrive through the existing VFS read path; frames go
to the existing renderer upload; audio goes to the existing raw
stream. That deletes `cl_cin.c` from the build, the three
`idt3_c_ref_cin_*` crossings, and the shim service codes for
cinematic run/stop/draw. Coverage today is UNKNOWN: the harness
pack has no `.roq` (`docs/coverage.md:95`), so the slice needs
its own differential check with a synthetic RoQ fixture before
the C body moves (section 6).

### 3. Console

Already Rust: the console engine state. `rust/runtime/src/
console.rs` (548 lines) owns the command buffer, execution,
exec-file, and outcome routing (`console.rs:40-448`);
`cvars.rs` (869 lines) owns the cvar store, guest copies,
info strings, archive output, cheat reset, and range checks
(`cvars.rs:94-726`); `commands.rs` (137 lines) owns the command
table and completion slot indices (`commands.rs:54-137`).
`binder/src/console.rs` (1,027 lines) is the FFI surface over
that state, and `engine/code/qcommon/console_rust.c` (454 lines)
re-exports the C names (`Cvar_*`, `Cmd_*`, `Cbuf_*`) for retained
C callers. Config round trip behavior is therefore Rust-owned
already; what crosses is only the C-shaped calling convention.

Still C: everything the player sees and types.
`engine/code/client/cl_console.c` (865 lines) owns the scrollback
buffer, notify lines, resize, drawing (`Con_DrawSolidConsole`,
`Con_DrawNotify`, `Con_DrawInput`, `cl_console.c:547-798`),
run/close/page movement (`cl_console.c:800-865`), the toggle and
message-mode commands (`cl_console.c:73-162`), condump
(`cl_console.c:183-262`), and history load at init
(`cl_console.c:365-395`). The retained adapter owns the edit
field and key delivery: `Field_*` editing and drawing
(`cl_retained.c:516-782`), `Console_Key` with history, scroll,
autochat, and tab completion dispatch (`cl_retained.c:783-926`),
`Message_Key` chat field (`cl_retained.c:928-965`), and console
history save. Completion itself is split three ways: the field
completion engine is in `engine/code/qcommon/common.c:3610-3900`
(E4 territory), command/cvar name sources are Rust behind
crossings (`console_rust.c:165-301`), and per-command completion
callbacks are C function pointers stored by the binder
(`binder/src/console.rs:159,733-789`). Screen drawing helpers
the console draws through (`SCR_Draw*`) are retained C
(`cl_retained.c:2265-2583`) over the Rust renderer.

Binder console crossings by `removed_by` tag: all 36 are tagged
`9 Emscripten removal`, none 8.1. Groups: `idt3_rs_console_*` 3
(new, output, fault), `idt3_rs_cvar_*` 15, `idt3_rs_cmd_*` 14,
`idt3_rs_cbuf_*` 4, all c-to-rust from `console_rust.c`. They
survive E2 as long as retained C calls `Cvar_*`/`Cmd_*` by name;
they delete in E5 when the last C caller leaves, or earlier per
caller as E2/E4 slices internalize their call sites. E2's
console slice deletes none of them directly; it deletes the
need for the C drawing/editing bodies that sit on top.

### 4. Seam ledger

Ledger total on this branch: 300 crossings (199 contract, 101
seam). By `removed_by`: Phase 9: 265; 8.1 long tag
(`8.1 Cvars, commands, console, UI host, cinematics`): 14;
8.1 short tag (`8.1 cvars/commands/console/UI/cinematics`): 2;
8.2 Bots: 13; 8.3 VoIP and Mumble: 3; 8.4 AVI capture: 3.

The 16 crossings carrying an 8.1 tag: `idt3_rs_vm_load`,
`idt3_rs_vm_free`, `idt3_rs_vm_enter`, `idt3_rs_vm_run` (guest
runtime entries from `vm_rust.c`); `idt3_rs_snd_info`,
`idt3_rs_snd_asset_info`, `idt3_rs_snd_active_voice` (sound
glue queries from `snd_rust.c`); `idt3_rs_md5_hex` (GUID),
`idt3_rs_info_line`, `idt3_rs_pattern_matches` (common.c
helpers); `idt3_c_ref_cin_play`, `idt3_c_ref_cin_run`,
`idt3_c_ref_cin_upload` (renderer to C cinematics);
`idt3_rs_sv_host_game_command`; `idt3_rs_client_command` and
`idt3_c_client_cvar` (short tag).

E2 deletes, by slice: the three `idt3_c_ref_cin_*` crossings
(cinematics move to Rust, renderer host callbacks answer
in-process). `idt3_c_client_cvar` deletes when settings refresh
reads the Rust cvar store directly instead of crossing to C
`Cvar_VariableString` (`cl_rust.c:154-184`), which the console
slice can do once runtime owns the store end to end.
`idt3_rs_client_command` narrows as UI/console command legs stop
routing through the shim, but the crossing itself survives E2
because connect/demo/browser command handlers still enter there.

Surviving E2, with reasons: the 36 console/cvar/cmd/cbuf
crossings (retained C callers remain until E4/E5, section 3);
the four `idt3_rs_vm_*` crossings (they serve every guest
through `vm_rust.c`, not just UI; they delete when the last
C-created guest does, E4/E5); the three `idt3_rs_snd_*` info
crossings and `idt3_rs_ref_upload_cinematic` (sound and renderer
glue, E4, despite the 8.1 tag on the sound trio);
`idt3_rs_md5_hex`, `idt3_rs_info_line`,
`idt3_rs_pattern_matches`, `idt3_rs_sv_host_game_command`
(tagged 8.1 but not console/UI/cinematics scope; common and
server glue for E4/E5); the Phase 9 client-host crossings
(`idt3_rs_client_*` 6, `idt3_c_client_*` 8) except as noted
above. Net E2 ledger effect: 300 to 296, plus retags proposed
in defect flag 1. The small count is honest: E2's win is C
bodies and state ownership (cl_ui.c, cl_cin.c, cl_console.c,
the retained key/field surface), not crossing count, because
most of its services already sit behind crossings.

### 5. MAX_KEYS defect

Confirmed. C: `MAX_KEYS` is the last enumerator in
`engine/code/client/keycodes.h:264-301`, value 372
(`K_PAD0_A` 340, `K_CONSOLE` 371). Rust:
`rust/client/src/input.rs:12` sets `MAX_KEYS` to 356. Every Rust
site bounding keys by it is in that file: the three state arrays
(bindings, keys_down, key_repeats) at `input.rs:152-154`,
`set_binding` and `binding` guards at `input.rs:358,363`, the
`key_event` early return at `input.rs:455`, and the
`clear_key_states` loop at `input.rs:476`. No other Rust crate
references the constant; `rust/host-web/src/contract.rs:86-104`
maps standard controller buttons to `K_PAD0_*` values including
triggers at 363 and 364, which the Rust input path then drops.

Keys lost today: 356 through 371, which is pad stick-direction
keys (355 is the last one kept), pad triggers (363, 364),
misc/paddle/touchpad keys (365-370), and `K_CONSOLE` (371), the
pseudo-key that brings the console down. Bindings for those keys
cannot be set, read, or fired through the Rust path; retained C
still sees them (`keys[MAX_KEYS]` at `cl_retained.c:216`), so
the two input states disagree exactly on controller and console
keys.

Fix shape for E2.3: change the constant to 372 with the
keycodes.h derivation in a comment, and add tests that pin the
boundary: binding set/get and key event acceptance at 355, 363,
364, and 371; rejection at 372 and below 0; clear-states
releasing a held trigger key; and a controller-snapshot test
asserting every `STANDARD_BUTTON_KEYS` value is below
`MAX_KEYS` so the host-web contract and the client cannot drift
apart again. No layout or ABI change rides along; the arrays
are Rust-internal vectors.

### 6. Proposed slice order

E2.1, UI host guest ownership. Ownership move: the UI guest and
its trap dispatch move into runtime beside the cgame guest,
service traps routing to the retained-services surface, and
`cl_ui.c` plus the shim LAN adapter leave the build. Files:
new `rust/runtime/src/client_host/ui.rs`, `client_host.rs`
service surface, `binder/src/client_host.rs` settle legs,
`engine/code/client/cl_rust.c` (guest creation, screen legs,
LAN adapter deletion), `engine/cmake/client.cmake`,
`binder/seams.toml` retags. Collision: 7.2 closeout owns
`cl_rust.c` and `client_host` until it merges, so E2.1 starts
after that merge or rebases over it file by file; botlib
collision is only the five PC traps, which keep routing to
`botlib_export` until `rust/script` lands, then swap the service
body with no dispatch change. Acceptance: `qvm-traps` ui
transcript and menu smoke unchanged, seeded playback unchanged,
plus a new crates-native check for UI trap dispatch against the
C table for the domain traps and the EXEC_NOW rewrite, expiring
when the corpus observes menus with mouse and server list.
Flip gate: none; the guest move is behind the same screen-call
ordering, deletion of `cl_ui.c` from the build is the verdict
point inside the slice.

E2.2, cinematics. Ownership move: RoQ decode and the cinematic
player move to Rust (`rust/formats` decoder, runtime player),
deleting `cl_cin.c` from the build and the three
`idt3_c_ref_cin_*` crossings. Files: `rust/formats/src/roq.rs`
(new), runtime cinematic player, `rust/render/src/host.rs`
callback answers, `binder/src/renderer.rs` leg deletion,
`cl_rust.c` service codes 14/41/53, `cl_retained.c` command
registration, `engine/cmake/client.cmake`, `binder/seams.toml`.
Collision: none with 7.2 beyond `cl_rust.c` settle codes; none
with botlib. Acceptance: a new differential check is required
before the move, because coverage is UNKNOWN and the pack has
no `.roq` (`docs/coverage.md:95`): synthetic RoQ fixtures
generated in the check, C decoder as reference arm, frame bytes
and audio samples compared, faults for truncated chunks and bad
codebooks, expiring when a corpus scenario plays a cinematic.
Flip gate: none.

E2.3, console drawing, editing, and key delivery. Ownership
move: scrollback, notify, edit field, history, completion
dispatch, key bindings/catcher state, and console/chat key
delivery move to Rust over the existing console engine, deleting
`cl_console.c` from the build and the retained key/field surface
from `cl_retained.c`; the MAX_KEYS fix (section 5) lands here
because key delivery is where the lost keys surface. Files:
runtime console presentation module, `rust/client/src/input.rs`
(constant plus binding state ownership), `cl_retained.c`
extractions, `cl_console.c` build removal, `cl_rust.c` key/char
legs, `engine/cmake/client.cmake`. Collision: completion engine
in `common.c:3610-3900` is E4-owned, so E2.3 either pulls that
one function group forward or routes completion through the
retained body until E4; arbiter call at slice start. 7.2
collision is the key/char shim legs in `cl_rust.c:581-584`.
Botlib: none. Acceptance: `console-chat` check, config round
trip through seeded playback, menu/console screenshots, plus a
new crates-native check for field editing, history, completion
candidates, and catcher rules against the C bodies, expiring
when corpus scenarios drive the console. Flip gate: none;
deletion verdict is `cl_console.c` leaving the build.

### 7. Defect flags

1. The 8.1 tag does not match E2 scope. Only 16 crossings carry
   it, the 36 console/cvar/cmd/cbuf crossings E2 is named for
   are tagged Phase 9, and several 8.1-tagged crossings
   (`idt3_rs_vm_*`, `idt3_rs_snd_*` info, `idt3_rs_md5_hex`,
   `idt3_rs_info_line`, `idt3_rs_pattern_matches`,
   `idt3_rs_sv_host_game_command`) are not E2 deletions. The
   ledger needs a retag pass at E2.1 so `removed_by` names the
   slice that actually deletes each crossing; until then seam
   arithmetic by tag misstates E2.
2. `rust/script` does not exist on this branch, so the five
   `UI_PC_*` traps (and five `CG_PC_*`) cannot move in E2.1;
   they stay on `botlib_export` until the botlib campaign
   merges. Plan scope is right, sequencing depends on that
   merge.
3. Cinematics have no coverage and no fixture: UNKNOWN in
   `docs/coverage.md:95`, no `.roq` in the harness pack. E2.2
   cannot start as a port; it starts as a check with synthetic
   fixtures, or the decoder moves unobserved.
4. MAX_KEYS is worse than the plan states: the lost range
   includes the pad triggers the E0 host contract already emits
   (`contract.rs:94-95` values 363/364 against the 356 bound),
   so controller triggers are dead in the Rust input path today,
   not merely unbindable.
5. CD key is a named cut that still dispatches:
   `UI_GET_CDKEY`, `UI_SET_CDKEY`, and `UI_VERIFY_CDKEY`
   (`cl_ui.c:982-992,1072-1073`) read and write real key state
   (`cl_ui.c:640-682`). The cut needs a guest-visible stub
   decision (empty key, validation result) recorded before
   E2.1 deletes the bodies, or menus that ask will diverge.
6. `cl_retained.c` is 5,111 lines mixing 8.1, 8.3, 8.4, and
   Phase 9 surface (header map at `cl_retained.c:1-28`). E2
   extracts its share; the file itself survives E2, and slice
   diffs there will collide with E3/E4 extractions unless the
   extraction order is agreed.
7. Console completion straddles the E2/E4 boundary: field
   completion engine in `common.c`, name sources in Rust,
   per-command callbacks as C pointers in the binder. E2.3 as
   scoped either pulls `common.c` completion forward or leaves
   a retained completion body behind; the plan does not name
   this.
8. Key state is duplicated today: retained C `keys[]` and
   bindings (`cl_retained.c:216,226-495`) and Rust client
   bindings/down state (`rust/client/src/input.rs:152-154`)
   both exist, fed by the same shim legs (`cl_rust.c:581-584`).
   E2.3 must name the single owner and delete the other copy in
   the same diff, or the MAX_KEYS fix widens the disagreement.

## E2 arbiter decisions

Ledger accepted 2026-12-25. Slice order amended for collisions:
MAX_KEYS fix first (dead pad triggers today, rust/client only),
then E2.2 cinematics check-first (no collision), then E2.1 UI
host after 7.2 merges or scaffolded beside it, E2.3 console
drawing/editing/history/catcher with key state single-owner.
CD key stays a named cut: traps keep answering, with empty
state, no CD-key storage. Console completion engine in
common.c stays E4; E2.3 does not pull it forward across the
7.2 collision. Seam retag pass lands with E2.1 so tags match
ownership. PC traps wait for rust/script from botlib.

## E2 MAX_KEYS fix

Landed 2026-12-25. `MAX_KEYS` in `rust/client/src/input.rs` is
372, with the `keycodes.h` derivation in the comment
(`K_PAD0_A` 340, triggers 363/364, `K_CONSOLE` 371, `MAX_KEYS`
372). Every bounding site reads through the constant (state
arrays, `set_binding`/`binding` guards, `key_event` early
return, `clear_key_states` loop); no other stale bound found.
Pad triggers and the console pseudo-key are live in the Rust
input path.

Tests: `pad_and_console_keys_bind_and_fire` in rust/client pins
binding set/get at 355, 363, 364, 371, rejection at 372,
key down/up at 363 against `keys_down`/`any_key_down`,
`clear_key_states` releasing a held 364, and `key_event` at
372 as a no-op. Drift guard
`standard_button_keys_fit_client_max_keys` in rust/host-web
asserts every `STANDARD_BUTTON_KEYS` value is below the client
bound; the bound is mirrored as a literal there because
`MAX_KEYS` is not re-exported through `runtime` and host-web
must not gain a direct client dependency, with a comment
naming `rust/client/src/input.rs`,
`rust/host-web/src/contract.rs`, and `keycodes.h` as the three
places that change together. No crate dependencies added.

Checks: cargo test idt3-client 37 passed, idt3-host-web 27
passed; clippy both crates all-targets clean under
`-D warnings`; guardrails source ok (300 seams, 106 retired);
sanity --quick clean.

## E2 MAX_KEYS accepted, E2.2 scaffold

MAX_KEYS fix accepted 2026-12-25 at `b2e491b`, independently
reran client tests (37 passed). Drift guard mirrors the bound
as a literal with the three change-together files named;
single-source re-export is a named follow-up. E2.2 scaffold:
`rust/formats/src/roq.rs` decoder API with error values and
frame shape; executor fills decoder, synthetic fixtures, and
the differential check against C before cl_cin.c moves.

## E2.2 cinematics decoder and differential check

Landed 2026-12-25. `rust/formats/src/roq.rs` is filled against
the scaffold API with no signature changes: chunk walk
(signature, quad info, codebook, quad VQ, mono/stereo sound,
packet/hang/jpeg skipping), 2x2 and 4x4 codebooks with the
8x8 entry as the 2x upscale C builds beside it, quad decode
with motion compensation from the previous frame, YUV to
RGBA through tables built with the C float constants and
truncation, and DPCM audio through the square table.
Malformed input returns `RoqError` values, never panics.

C quirks preserved: the first codebook chroma byte is U
(`decodeCodeBook` passes `cr, cb` into `yuv_to_rgb24(y, u,
v)`); frames decode into alternating buffers, so a skip
code shows the frame from two frames ago, not the previous
frame; chunk size is 24 bits and payloads over 65536 bytes
are refused where C ends playback; mono sound decodes to
duplicated stereo pairs. Deliberate divergences, all where
C reads garbage: out-of-frame motion sources clamp to the
frame edge instead of reading adjacent buffer memory;
dimensions that are zero, not whole 16x16 blocks, or over
1024x1024 pixels return `BadDimensions` instead of
desyncing the quad status list or overflowing the fixed
512x512 buffer; truncated and short payloads return errors
instead of reading into the next chunk. Audio chunks
accumulate and attach to the next video frame; audio after
the last video frame is dropped.

Unit tests (7 new, synthetic encoder in test code): solid
frame with known RGBA (Y=128 neutral chroma gives
129,128,129 through the C tables, not gray), codebook
quadrant placement with 2x2/4x4/8x8 blits, motion-compensated
second frame, mean motion offset shift, skip staleness
across the alternating buffers, mono and stereo DPCM with
known PCM, and fault cases for truncated chunk header,
truncated payload, oversize chunk, short codebook, odd
stereo payload, bad dimensions, VQ before info, and unknown
chunk id. Expected values carry file/line pointers into
`cl_cin.c` tables in test comments.

Differential check `harness/checks/cinematics/` (crates
`idt3-formats`, expires 2027-06-30, when a corpus scenario
plays a cinematic): synthetic fixtures generated in
`check.py` (solid, pattern, motion-skip, audio,
packet-hang-jpeg, seeded random 32x32 with four mixed-code
frames) decode through the Rust arm (`drive.rs` over
`rust/formats`, never the binder) and the C arm. Compiling
`cl_cin.c` whole standalone is infeasible (it includes
`client.h`/`snd_local.h` and names renderer, sound,
filesystem, and VM surface), so `check.py` extracts the
decoder region unmodified (tables, types, DPCM, codebook,
quad decode, motion compensation) and `driver.c` stubs the
named engine surface and walks chunks as `RoQInterrupt`
dispatches them. Frame RGBA and PCM compare exactly: 12
frames, 0 differences. Ten fault fixtures run the Rust arm
only and must return the named error. Negative test spoils
the first pixel and is caught.

Flags for the runtime-player slice: the scaffold API has no
frame-rate accessor, so the signature chunk fps is stored
but unreachable; the player slice decides how timing facts
cross. Mono sound submission in C passes `channels` 1 to
`S_RawSamples` for the duplicated stereo buffer; the
decoder returns the buffer as stereo and the player decides
what to submit. `cl_cin.c` does not leave the build in this
slice; the player (handle table, timing, loop/hold/silent/
shader bits, extents, trap and renderer callback answers,
resample and upload legs) and the deletion of `cl_cin.c`
plus the three `idt3_c_ref_cin_*` crossings are next, now
that the check is green.

Checks: cargo test idt3-formats 18 passed plus 2 script
tests; clippy idt3-formats all-targets clean under
`-D warnings`; cinematics check with `--negative-test`
PASS (12 frames exact, 10 faults caught, negative caught);
guardrails source and sanity --quick recorded in the commit
report.

## E2.2 decoder accepted, player scaffold

Decoder accepted 2026-12-25 at `2a38dab`; arbiter reran the
cinematics differential check: 12 frames exact, faults and
negative test caught. Player scaffold in
`rust/runtime/src/cinematics.rs`: handle table, bits, status,
and request values beside the product. Wiring trap answers
and deleting cl_cin.c wait for the 7.2 merge collision in
cl_rust.c to clear.

## E2.2b cinematic player beside the product

Landed 2026-12-25. `rust/runtime/src/cinematics.rs` fills
the scaffold with no signature changes: 16-slot handle
table, first-free allocation, non-system name reuse with
`video/` normalization, system plays always fresh, timing
at C's hardcoded `elapsed*3/100` due frames (declared
`roqFPS` is stored in C and never paces playback; the new
`RoqDecoder::frame_rate` accessor in formats makes the
fact explicit anyway), catch-up decode in one `run`,
shader gap pause over 100 ms, hold before loop at clean
end of stream, decode errors ending or looping without
the hold leg, silent suppressing audio, shader resample
to 256x256 with the `CIN_ResampleCinematic` branch math,
extents and draw info, and request values for upload,
audio, and alter-game-state. One-frame lookahead makes
end of stream settle in the `run` that decoded the last
frame, as C reading the next chunk header does. Formats
also gained `RoqDecoder::from_owned` (owned bytes behind
the same API) so a slot can own its decoder beside the
stream bytes without unsafe code; chunk payloads are
copied out of the stream before processing, capped at
64 KiB by the existing chunk size check.

Scaffold defect flagged and fixed: `CinStatus`
discriminants had Eof and Idle swapped against
`q_shared.h` (`FMV_IDLE` 0, `FMV_PLAY` 1, `FMV_EOF` 2);
values now match, pinned by test. Scaffold gaps recorded
in the module docs: `play` carries no extents or clock,
so extents default to zero until `set_extents` and time
starts at first `run`; the system alter-game-state start
leg queues and drains on first `run` or `stop`; no
`cl_inGameVideo`/`playonwalls` or client-state input, so
the wiring slice owns those guards. Deliberate
divergences, documented in the module: slots decode
independently where C shares one global decoder state and
resets on handle switch; a full table answers -1 where C
raises `ERR_DROP`; bad bytes answer -1 and consume no
slot; stop before the first frame frees the slot; mono
audio submits as the duplicated stereo buffer with
`channels` 2 where C passes 1 to `S_RawSamples`.

Tests: 10 new player tests with synthetic RoQ bytes
(lifecycle and timing boundaries, loop wrap, hold idle,
system request order including stop-before-run, silent
and mono audio shape, shader resample size and gap pause,
resample branch math at 512x512 and 512x256, handle reuse
and exhaustion, extents, decode error end/loop, status
values) plus a formats frame-rate and owned-constructor
test.

Wiring slice still needs, once the 7.2 `cl_rust.c`
collision clears: UI and cgame `CIN_*` trap answers over
this player (play leg reads file bytes through VFS, calls
`set_extents` with trap arguments, drains queued
requests), renderer shader callbacks
(`play_cinematic`/`run_cinematic`/`upload_cinematic`)
settling upload requests, the `cinematic` console command
and screen legs (`CL_PlayCinematic_f`, `SCR_*`) including
hold/loop argument bits and first-frame wait, the
alter-game-state settlement (menu close, key catcher,
sound stop, disconnect and `nextmap` on end), the
`cl_inGameVideo` play-on-walls leg, deletion of
`cl_cin.c` from the build, the three `idt3_c_ref_cin_*`
crossings, and shim service codes 14/41/53.

Checks: cargo test idt3-runtime 57 passed plus 10 and 26
in integration suites (1 ignored), idt3-formats 19 plus 2
script tests; clippy both crates all-targets clean under
`-D warnings`; cinematics check with `--negative-test`
PASS (12 frames exact, faults and negative caught);
guardrails source ok (300 seams, 106 retired); sanity
--quick clean.

## E2.2b accepted, main merged

Player accepted 2026-12-25 at `d535136`; arbiter reran
runtime tests (57+10+26). Scaffold CinStatus swap caught by
executor and pinned. Main merged same day bringing
rust/script (PC parser PR #20) and record v2; conflicts in
seams, stats, workspace members resolved as unions, stats
regenerated, guardrails ok at 311 seams (13 feature-gated).
E2.1 UI host PC leg unblocked; cl_rust.c wiring still waits
for 7.2 merge.

## E2.3 console presentation beside the product

Landed 2026-12-25. `rust/runtime/src/console_ui.rs` fills the
scaffold with no signature changes: scrollback as colored
cells with CL_ConsolePrint word wrap (including the long-word
remainder wrap), [skipnotify], color codes, carriage-return
overwrite, resize truncation, 32768-cell capacity, page and
wheel scroll offset; notify candidates under the C defaults
con_notifytime 3 and con_notifylines 3; edit field with
insert/overstrike, delete, backspace, home/end, ctrl-A/C/E/H,
254-character cap; history ring of 32 with C navigation
(in-progress line overwritten, down past newest clears),
duplicates kept, load keeping the newest 32; chat field with
escape cancel and enter send; catcher toggle with the
disconnected guard and autoclear; condump shape. Thirteen
tests pin wrapping, colors, notify expiry, capacity, paging,
editing, max length, enter/history, navigation bounds, ring
cap, chat, toggle guard, dump, and resize against cl_console.c
and cl_retained.c pointers in comments.

Scaffold gaps flagged in the module docs for the wiring slice:
no modifier input (ctrl-L, ctrl-P/N, shift-wheel history,
shift-insert paste indistinguishable from plain keys), no cvar
inputs (con_autoclear, con_autochat, con_notifytime,
con_notifylines baked at C defaults), no chat open/team/tell
input (chat opens only via set_catcher KEYCATCH_MESSAGE and
always sends say), no clipboard for ctrl-V, no clock on key
for the enter echo, no connection state for the disconnected
slash-prepend and CA_ACTIVE chat legs. Tab completion stays
E4 by arbiter decision.

Wiring slice needs, after the 7.2 cl_rust.c collision clears:
route CL_ConsolePrint, Console_Key, Message_Key, and char
events into ConsoleUi with modifier, cvar, clock, connection,
and clipboard facts added to the contract; messagemode
commands opening chat with team/tell; drawing legs
(Con_DrawSolidConsole, Con_DrawNotify, Con_DrawInput,
Field_Draw) settling line and field values through the
renderer; condump and clear commands; history file save/load
in the C 1024-byte format; key state single owner, deleting
the retained keys[]/bindings copy in cl_retained.c in the
same diff that makes Rust client input the only copy; then
cl_console.c leaves the build and the retained field/key
surface deletes.

## E2.3 accepted, E2.1 scaffold

Console presentation accepted 2026-12-25 at `0910dad`;
arbiter reran runtime tests (70+10+26). Scaffold gaps
(modifiers, cvar inputs, chat open legs, clipboard, clock)
recorded for wiring. E2.1 scaffold: `client_host/ui.rs`
UiCall table beside QvmCgame; executor fills guest holder,
96-trap classification, domain answers, service routing,
PC/cinematic/CD-key legs beside the product.

## E2.1 UI guest ownership beside the product

Landed 2026-12-25. `rust/runtime/src/client_host/ui.rs`
fills the scaffold with no UiCall signature changes:
`QvmUi` guest holder mirroring `QvmCgame` (suspend on
trap, split borrows, transcript), export table pinned
against ui_public.h, and trap classification covering all
96 dispatched traps in ledger groups (misc 22, cvar 9,
command 3, filesystem 6, renderer 15, sound 4, key/input
9, PC 5, cinematics 5, server browser 18). Count
reconciliation: uiImport_t names 97 traps; UI_CM_LOADMODEL
(30) has no C case and drops with the C bad-trap wording
here too. Domain traps answer from Rust state: print,
error, argv, command execute with the EXEC_NOW rewrite
rule preserved (strncmp prefixes, quit exact), key names
(249-entry keynames table with keycodes.h values, hex
fallback quirk for keys above 255), bindings and is-down
from client input, overstrike and catcher from ConsoleUi
with the cannot-close-console rule, glconfig, configstring,
memset/memcpy/strncpy, PunkBuster stub. Service traps
route to the new `RetainedServices::ui_trap`, defaulting
to the C bad-trap drop so nothing returns a silent zero.
PC traps answer from rust/script (runtime gains the script
dependency guardrails already allowed) with pc_token_t
guest layout and warnings as console effects. Cinematic
traps answer from the runtime player, frame and audio
requests collected in order for wiring. CD key traps
answer empty state with no storage, pinned by test.
Eight tests: export table, classification completeness,
domain and CD-key answers, EXEC_NOW rule, key state,
service routing and loud default, PC token leg, cinematic
play/run/stop leg.

Flags for wiring: EXEC_INSERT versus EXEC_APPEND collapses
into the queued RunCommand request, which needs an insert
leg; catcher truth for UI traps is ConsoleUi while the
client core catcher mirrors on set, and wiring names the
single owner; UI_UPDATESCREEN, client state, clipboard,
milliseconds, memory, real time, and math route as service
traps until their owners land beside the product; draw
cinematic settles from draw_info in wiring.

Wiring slice needs, after the 7.2 cl_rust.c collision
clears: QvmUi lifecycle replacing uivm VM_Create/VM_Call
legs (init with in-game-load fact, shutdown clearing the
UI catcher bit, refresh, menu, connect screen, fullscreen
query, key and mouse delivery under catcher rules);
ui_trap settlement for cvar, filesystem, renderer, sound,
and browser groups, including LAN cache seed/save legs and
the shim LAN adapter deletion; seam retag pass so 8.1 tags
match ownership; then cl_ui.c leaves the build.

## E2.1 accepted, E2 beside-product complete

UI guest accepted 2026-12-25 at `fbd64b8`; arbiter reran
runtime tests (78+10+26). All 96 dispatched traps
classified, UI_CM_LOADMODEL drops with C wording as in C.
E2 ownership moves are beside the product: MAX_KEYS live,
cinematics decoder plus player, console presentation, UI
guest. Wiring and C deletions wait for the 7.2 merge.
Next: E3 VoIP, Mumble, AVI, codec dependency spikes
measured for Ryan's per-dependency verdicts.
