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

## E3 boundary ledger and codec measurements

Inventory and spike measurements 2026-12-25 on this branch.
No product dependency added; spike crates lived outside the
workspace and only measurements land here. Every codec crate
below still needs Ryan's individual verdict under
`rust/DEPENDENCIES.md` before it enters a lockfile.

### 1. VoIP surface

Voice is half ported and currently inaudible end to end.
Capture and encode live in retained C, the send leg and the
receive leg left the build with the C client, and the server
relay is already Rust.

- Capture: SDL capture device in `engine/code/sdl/sdl_snd.c`
  (`SNDDMA_StartCapture` and friends, `s_sdlCapture` latch,
  mono 16-bit at 48 kHz), reached through `S_StartCapture`,
  `S_AvailableCaptureSamples`, `S_Capture`, `S_StopCapture`,
  and `S_MasterGain` in `snd_rust.c`. The host contract
  already names the replacement shape: microphone arrivals
  queue host-side and land as step inputs, with an
  `audio_capture` capability bit in
  `rust/host-web/src/contract.rs`. Browser capture is
  permission-gated and asynchronous, so capture start is a
  host request with a queued grant or denial, never a
  synchronous open.
- Encode: `CL_CaptureVoip` in `cl_retained.c` owns the
  whole outgoing state machine. Cvars `cl_voipSend`,
  `cl_voipSendTarget`, `cl_voipGainDuringCapture` (0.2),
  `cl_voipCaptureMult` (2.0), `cl_voipUseVAD`,
  `cl_voipVADThreshold` (0.25), `cl_voipShowMeter`,
  `cl_voip`, and ROM userinfo `cl_voipProtocol` register in
  the retained init leg. Encoder is one
  `opus_encoder_create(48000, 1, OPUS_APPLICATION_VOIP)`;
  packets are 1 to 3 frames of 960 samples (20 ms at
  48 kHz, `VOIP_MAX_FRAME_SAMPLES`, `VOIP_MAX_PACKET_FRAMES`
  in `client.h`), encoded into a 1024-byte outgoing buffer
  with generation and sequence counters, target bitmask,
  and spatial/direct flags (`VOIP_SPATIAL`, `VOIP_DIRECT`
  in `q_shared.h`). VAD drops the packet and bumps the
  generation when power is under threshold. The `voip`
  command (ignore, unignore, muteall, unmuteall, gain) and
  target parsing (`CL_VoipParseTargets`, spatial default)
  are retained C; `+voiprecord`/`-voiprecord` key state is
  already Rust client input.
- Send leg: missing. `cl_input.c` wrote `clc_voipOpus`
  packets (generation, sequence, frames, targets, flags,
  size, payload) and a local loopback fake message; that
  file left the build in M7.3 and no Rust client code
  writes the packet today. Encoded voice accumulates in
  retained state and goes nowhere.
- Receive leg: missing. Rust client parse recognizes
  `svc_voipSpeex` (9) and `svc_voipOpus` (10) and skips
  the payload (`skip_voip` in `rust/client/src/parse.rs`,
  wire shape only, comment says playback is 8.3). The C
  reference in `cl_parse.c` decodes per sender with one
  decoder per client slot (`MAX_CLIENTS` decoders created
  beside the encoder), resets on generation change,
  misordered sequence, or excessive drop, fills sequence
  gaps with packet-loss concealment decodes, applies
  ignore/muteall/gain/own-voice rules, and plays through
  `S_RawSamples` twice: direct at sender gain on stream
  sender+1, spatial at unity gain on stream
  sender+MAX_CLIENTS+1 with the sender as spatial entity.
  Raw stream mixing itself is already Rust
  (`rust/audio/src/stream.rs` raw stream pool, resample,
  spatial legs), so decode output has a home.
- Meter: `SCR_DrawVoipMeter` retained C, settled as
  service code 60; the screen call and its fact bit are
  already Rust client. Voice frame and cleanup are service
  codes 43 and 16, both no-ops in `cl_rust.c` today, which
  means capture never runs in the product either. The
  lifecycle requests (`VoiceFrame`, `VoiceCleanup`) and
  the retained-services `voice_frame` leg already exist
  and name 8.3 as owner.
- Server: done. Seat voice state, ignore/muteall, the
  `voip` user command, packet queue and relay, and
  `cl_voipProtocol` userinfo gating are Rust in
  `rust/server` (`SeatVoice`, `ucmds.rs`, `settings.rs`).
  The server never decodes; it relays opaque packets, so
  no codec is needed server-side.
- Seams: three crossings carry the 8.3 tag today, all raw
  stream legs (`idt3_rs_snd_push_raw`,
  `idt3_rs_snd_reset_raw`, `idt3_rs_snd_raw_end`, called
  from background track code in `snd_rust.c`), plus the
  service-code owner table entries 16, 43, and 60. No seam
  names the codec itself because retained C calls libopus
  directly. E3 deletes the three raw seams when background
  track internalizes with the codec ports, and retires the
  three service codes when voice ownership moves.

### 2. Mumble link surface

`libmumblelink.c` (188 lines) is the upstream MumbleLink
shared-memory writer: `mumble_link` opens the
`MumbleLink` file mapping (Windows) or `/MumbleLink.<uid>`
POSIX shared memory, and update calls write avatar and
camera position, front, and top vectors, version 2, a tick,
and wide-char name, identity, context, and description
into the `LinkedMem` struct. Retained C links on first
active frame when `cl_useMumble` is set, suppresses VoIP
capture while Mumble is in use, and `CL_UpdateMumble`
publishes snapshot origin and view angles with the axis
swap and `cl_mumbleScale` (0.0254) applied. Identity,
context, and description setters have no caller in the
retained surface; only link, islinked, update coordinates,
and unlink are used.

A browser has no shared memory and no Mumble client to
link to, so the pure wasm shape is the fix-plan shape: the
engine computes the same position and identity values and
offers them to the embedder through the host contract, off
by default, and the JS host decides whether anything
consumes them. Nothing in the wasm product may call
`shm_open` or `mmap`; those imports die with the C file.
The native runner keeps a real shared-memory writer behind
the platform contract so the values stay testable, which
is also the acceptance evidence: position and identity
data matches C, checked natively, with the browser leg
asserting the embedder offer is absent when disabled.
`libmumblelink.c` is listed twice in `client.cmake` (once
in client sources, once appended under `USE_MUMBLE`);
the wiring slice removes both entries.

### 3. AVI surface

`cl_avi.c` (669 lines) is a RIFF writer with a temp index
file: header written twice (placeholder, then real counts
and sizes on close), `00dc` video chunks, `01wb` audio
chunks buffered to one frame of PCM, `idx1` index appended
from the temp file, and file-size rollover to a suffixed
name. Open refuses without `cl_aviFrameRate` (default 25),
takes dimensions from glconfig, and records audio only
when sound is initialized, the backend is not OpenAL, and
the format is 16-bit stereo. `cl_aviMotionJpeg` defaults
on. The `video` and `stopvideo` commands are retained C;
video only records during demo playback.

Frame production is already Rust. The renderer captures,
converts, and either hands raw RGB or asks the host to
JPEG-encode at `avi_motion_jpeg_quality` 90, then calls
`write_avi_frame`; binder legs reach C through
`idt3_c_ref_encode_jpeg` and `idt3_c_ref_write_avi` in
`tr_rust.c`, and `CL_TakeVideoFrame` is service code 44.
Audio PCM is already Rust too: the audio engine taps
mixed PCM and `snd_rust.c` forwards it to
`CL_WriteAVIAudioFrame` when `avi_fps` is set. Seams
tagged 8.4: `idt3_rs_snd_avi_pcm`,
`idt3_rs_ref_take_video_frame`, `idt3_c_ref_write_avi`.
Screenshot JPEG shares the encoder: `RE_SaveJPG` and
`RE_SaveJPGToBuffer` in `tr_image_jpg.c` (480 lines) wrap
the jpeg-9f encoder subset, flip rows, set quality with
baseline limiting, and disable chroma subsampling at
quality 85 and above. Screenshot quality defaults to 90,
so the no-subsampling leg is the common path. One JPEG
encoder port serves AVI motion frames and screenshots;
the renderer host trait already separates `save_jpeg`
from `encode_jpeg`.

### 4. Codec needs exactly

- Vorbis decode, for `.ogg` sounds and background music.
  Call sites: `S_OGG_CodecLoad` (whole-file decode into
  the Rust sound bank) and `S_OGG_CodecOpenStream` plus
  read (background track streaming) in `snd_codec_ogg.c`
  (475 lines), dispatched from `snd_rust.c` by the Rust
  probe plan (wav, then ogg, then opus fallback order).
  The stream must be seekable and single-stream; channels
  and rate come from the header, output is signed 16-bit
  interleaved. Music warns unless 22 kHz stereo, so
  content is mono or stereo at arbitrary rates; the bank
  accepts mono and stereo layouts only. Looping reopens
  or seeks the stream. Current C: libogg 1.3.6 (2 files,
  3,227 lines) plus libvorbis 1.3.7 (21 files, 15,062
  lines, encoder included in the glob) plus vorbisfile.
- Opus encode and decode, for VoIP packets. Mono 48 kHz,
  20 ms frames, up to 3 frames per packet, application
  VOIP, default bitrate and complexity (no control calls
  in retained C beyond reset). Decode needs packet-loss
  concealment on empty input and state reset per sender.
  Packets are raw Opus with no container; the wire format
  is the protocol, so any conforming codec interoperates
  with C clients and the Rust server relay unchanged.
- Opus file decode, for `.opus` sounds and music.
  `snd_codec_opus.c` (449 lines) uses opusfile: seekable,
  single stream, 1 or 2 channels, PCM total for sizing,
  16-bit interleaved read. This is Ogg demux plus
  `OpusHead` parsing plus the same decoder as VoIP, with
  pre-skip trimming and granule-position length. Current
  C: opus 1.5.2 (134 files, 37,348 lines in tree) plus
  opusfile 0.12 (6 files, 8,337 lines), shared with VoIP.
- JPEG encode, for screenshots and AVI motion frames.
  Baseline, RGB input, quality parameter, subsampling
  off at quality 85 and above, row flip handled by the
  caller or encoder wrapper. Current C: jpeg-9f encoder
  subset after the decoder filter in `jpeg.cmake`
  (25 files, 15,590 lines) plus `tr_image_jpg.c`.
  JPEG decode is already Rust in `rust/formats` and is
  not part of this need.

### 5. Candidate measurements

Method: one scratch cdylib per candidate outside the
workspace, release profile matching the binder (panic
abort, fat LTO, one codegen unit), built for
`wasm32-unknown-unknown`, exporting an exercise function
that runs the codec so nothing is dead-code eliminated.
Baseline empty cdylib is 482 bytes; deltas below are
module size minus baseline. This is a spike comparison,
not the product measurement `rust/DEPENDENCIES.md`
requires at acceptance; the accepting slice remeasures
on `dist/ioquake3.wasm`. Versions and licenses verified
from the registry metadata of the downloaded crates on
2026-12-25. A no_std system can only use a no_std crate,
so std-only candidates are disqualified for placement in
`rust/formats` or `rust/audio` regardless of size.

Vorbis decode:

| Crate | Version | License | Deps | Delta | Verdict shape |
|---|---|---|---|---|---|
| `rustb-vorbis` | 0.3.0 | MIT OR Unlicense | none | +127,385 | qualifies |
| `lewton` | 0.10.2 | MIT OR Apache-2.0 | `ogg` 0.8.0, `byteorder`, `tinyvec` | +181,256 | std-only, disqualified |
| `symphonia` (ogg+vorbis only) | 0.6.1 | MPL-2.0 | 12 crates incl. metadata | +494,477 | framework, disproportionate |

`rustb-vorbis` is a function-for-function port of
`stb_vorbis` with bit-identical output, `#![forbid(unsafe_code)]`,
no mandatory dependencies, and the full in-memory pull,
push, and packet API in no_std plus alloc, including
seeking and stream length. Floor 0 and Floor 1 both
decode. Known stb limits carry over: output downmixes to
mono or stereo, which matches the bank layouts, and
crafted-input allocation behavior needs fault tests in
the accepting slice. `lewton` is the mature pure-Rust
decoder but is std `io::Read` shaped, unmaintained since
0.10.2, and larger. `symphonia` is excellent and
MPL-2.0, but even minimal features drag a demuxer,
metadata, and registry framework at roughly four times
the size for one codec; it also dictates architecture,
which the dependency test forbids. Newer packet decoders
(`ruvorbis` 0.1.0, `soundkit-vorbis` 0.14.0,
`rusty_vorbis` 0.6.0 Apache-2.0 only) exist; the first
two are very young, and Apache-2.0 alone is not GPLv2
compatible. Writing our own Vorbis decoder is a
4,000 to 6,000 line port at stb scale with high
correctness risk in codebooks, floor curves, and IMDCT;
not recommended.

Opus encode plus decode:

| Crate | Version | License | Deps | Delta | Verdict shape |
|---|---|---|---|---|---|
| `opus-rs` (no_std, libm) | 0.1.42 | BSD-3-Clause | `libm` 0.2.16 | +631,030 | qualifies |
| `kodecs-opus` | 0.3.0 | BSD-3-Clause | `thiserror` | +490,415 | std-only, disqualified for systems |
| `cranpose-opus-pure` | 0.2.2 | BSD-3-Clause | none | +627,070 | std-only, disqualified for systems |
| `audiopus`, `opus` | 0.3.0-rc.0, 0.4.0 | various | `audiopus_sys`, `opusic-sys`, `cc`, `cmake` | n/a | C wrappers, disqualified |

Opus is big in every implementation; the tables are the
codec. `opus-rs` is a pure-Rust port of libopus 1.6,
no_std with no alloc in the measured configuration,
`libm` for float math, and a claimed verified
`wasm32-unknown-unknown` target, which the spike build
confirms. It is the only candidate that fits a no_std
system crate today. Caveats: 0.1.x with rapid releases,
decode output is f32 (conversion to i16 is ours), no
explicit reset call found (recreate the decoder, state
size to confirm), and packet-loss concealment behavior
on empty input must be proven against the C reference,
since the receive leg depends on it. `kodecs-opus` is
smaller and safe-Rust with bit-exact scalar libopus
harness claims, and `cranpose-opus-pure` adds a real Ogg
container layer, but both use std throughout; either
would need an upstream no_std configuration or placement
outside the systems crates, which breaks the audio
ownership shape. Writing our own Opus is not a serious
option: libopus is 37k lines of SILK, CELT, and hybrid
mode logic, and a compatible encoder is a multi-month
correctness project. The `libm` transitive dependency is
already a likely-accepted candidate in
`rust/DEPENDENCIES.md` and would be shared.

Opus file container: no separate crate recommended. Ogg
demux (page parse, CRC, packet reassembly, granule
tracking) plus `OpusHead` parse and pre-skip trim is
roughly 800 to 1,200 lines of our own code in
`rust/formats`, shared shape with nothing else since
`rustb-vorbis` demuxes its own container. The `ogg`
crate (0.9.2, BSD-3-Clause, `byteorder`) measured
+37,430 and is std `io` shaped; writing the demux is
tedious, not hard, so the dependency rules say write it.

JPEG encode:

| Crate | Version | License | Deps | Delta | Verdict shape |
|---|---|---|---|---|---|
| `jpeg-encoder` (no default features) | 0.7.1 | (MIT OR Apache-2.0) AND IJG | none | +61,512 | qualifies |
| `mozjpeg-rs` | 0.10.0 | BSD-3-Clause | 10 crates incl. SIMD stack | +224,961 | disproportionate |

`jpeg-encoder` is the image-rs ecosystem encoder,
no_std plus alloc without default features, unsafe
forbidden without the simd feature, with quality and
sampling factor control including the 1x1 factor the
quality-85 rule needs. The IJG license term is the same
family as the jpeg-9f code it replaces. `mozjpeg-rs`
buys trellis quantization the product does not need at
four times the size and a SIMD dependency stack.
Writing our own baseline encoder is 800 to 1,200 lines
(DCT, quantization, Huffman) at moderate risk; feasible,
but the crate is proportionate and battle-tested, so
measurement favors taking it. Either way the accepting
slice proves decode-back equivalence with our own Rust
JPEG decoder and pixel tolerance against C output, since
encoded bytes will not match libjpeg exactly.

### 6. Proposed slice order

- E3.1 JPEG encode plus AVI writer. Waits on Ryan's
  `jpeg-encoder` verdict. Encoder lands in
  `rust/formats`, renderer host legs settle in Rust, AVI
  RIFF writer ports beside the product with the temp
  index file replaced by in-memory index accumulation,
  then wiring deletes `cl_avi.c`, `tr_image_jpg.c`, the
  jpeg-9f encoder subset, and the three 8.4 seams.
  Acceptance: seeded demo recording gives a valid file
  whose frame count, frame contents, and audio length
  match C (fix-plan 8.4), screenshot decode-back check,
  fault cases for truncated frames and rollover.
- E3.2 Vorbis and Opus file decode. Waits on Ryan's
  `rustb-vorbis` verdict and the `opus-rs` plus `libm`
  verdicts (decoder half). Sound and music load paths
  internalize in `snd_rust.c` replacement shape, Ogg
  demux for Opus files written in `rust/formats`, then
  `snd_codec_ogg.c`, `snd_codec_opus.c`, libogg,
  libvorbis, and opusfile leave the build. Acceptance:
  differential decode against C on synthetic and pack
  files (sample counts exact, PCM within stated
  tolerance, bit-exact for Vorbis), loop and seek legs,
  crafted-header fault cases with bounded allocation.
- E3.3 VoIP and Mumble. Waits on the same `opus-rs`
  verdict (encoder half) and on host capture contract
  work in host-web. Outgoing state machine, send packet
  writing in Rust client, receive decode with PLC and
  per-sender state, meter from Rust power values, Mumble
  values offered to the embedder off by default with a
  native shared-memory writer for tests. Deletes the
  retained VoIP legs, `libmumblelink.c`, libopus, service
  codes 16, 43, and 60, and the three 8.3 raw seams with
  E3.2. Acceptance: capture, encode, channel, decode,
  mix round trip with mute, target, and gain matching C
  (fix-plan 8.3), interop packet decode against C
  libopus vectors, Mumble data match natively.

E3.1 is independent and can go first. E3.2 and E3.3 share
the opus verdict; if Ryan declines `opus-rs`, both wait
on a no_std configuration from `kodecs-opus` or
`opus-pure` upstream, or on a placement decision that
moves voice out of the systems crates, which is a plan
change for Ryan, not a slice detail.

### 7. Defect flags

1. Voice is currently broken in both directions in the
   product, not merely unported: capture service code 43
   is a no-op, the send packet leg left with `cl_input.c`,
   and receive payloads are skipped in Rust parse. E3.3
   restores a feature, so its acceptance must compare
   against C behavior from source and vectors, not
   against current product behavior.
2. The 8.3 seam tags name background-track raw legs, not
   voice; retagging belongs to the E3.2/E3.3 wiring so
   tags match ownership, same shape as the E2.1 retag.
3. `libmumblelink.c` appears twice in `client.cmake`;
   harmless today, removed with the file.
4. `opus-rs` has no explicit decoder reset and f32 decode
   output; per-sender recreate cost and i16 conversion
   rounding must be pinned by test in E3.3, and PLC on
   empty packets proven, before the receive leg trusts it.
5. `rustb-vorbis` inherits stb_vorbis limits: downmix
   beyond stereo and possible large allocations on
   crafted headers. Content is mono/stereo, but the
   accepting slice needs bounded-allocation fault tests
   because packs are untrusted.
6. AVI audio leg depends on `avi_fps` and the Rust PCM
   tap already; the writer port must preserve the
   one-frame audio buffering and rollover naming, or
   seeded-demo frame and audio counts will drift.
7. Codec sizes are spike deltas, not product deltas.
   Opus at roughly +631k against a roughly 3.1 MB product
   wasm is the largest single dependency decision in the
   campaign; the accepting slice remeasures on the
   product artifact with libopus, opusfile, libvorbis,
   libogg, and jpeg-9f removed in the same diff, which is
   the honest net number for Ryan's verdict.

## E3 dependency verdicts

Ryan verdict 2026-12-25: jpeg-encoder 0.7.1 approved,
opus-rs 0.1.42 plus libm approved, rustb-vorbis declined.
Usage checked on crates.io same day: jpeg-encoder 14.3M
downloads since 2021, opus-rs 386k since Feb 2026,
rustb-vorbis 388 downloads, five weeks old. Vorbis decoder
is rolled our own as an stb_vorbis-shaped port in
rust/formats, validated differentially against libvorbis.
Ogg demux also ours. E3.1 JPEG plus AVI first.

## E3.1 JPEG encode and AVI writer beside the product

Landed 2026-12-25. `jpeg-encoder` 0.7.1 exact-pinned, no
default features, in `rust/formats`; row and dependency
audit in `rust/DEPENDENCIES.md`, including Ryan's standing
audit rule recorded in Accepting a crate. Audit summary:
3 of 23 public Encoder methods used (13 percent), 3 of 11
re-exported types (27 percent), baseline encode path is
the bulk of the linked code; reuse approved over rolling
our own; 14.3M downloads since 2021; +61,512 bytes spike
delta, product net at wiring.

JPEG encode API in `rust/formats/src/image/encode.rs`
matches `RE_SaveJPGToBuffer`: RGB, stride padding, quality
clamped to baseline 1..=100, subsampling 2x2 below quality
85 and 1x1 at 85 and above, explicit row order with the
bottom-up renderer flip. Tests decode back through our
Rust decoder with stated tolerance, quality extremes, odd
dimensions, stride padding, faults as values.

AVI writer in `rust/formats/src/avi.rs` (file format
ownership; recording state stays runtime wiring): header
placeholder then rewritten header, `00dc` and `01wb`
chunks, one-frame PCM buffering with capture cap, in-memory
index replacing the temp index file, 2 GiB rollover
predicate and underscore naming, frame that triggers
rollover dropped as in C. One divergence to name at
wiring: C PCM buffer is a function static surviving
close and rollover; the writer instance resets per file,
so leftover sub-frame audio drops at rollover instead of
carrying into the next file.

Wiring needs: renderer host `save_jpeg` and `encode_jpeg`
legs settle in Rust, `video` and `stopvideo` commands and
demo-only gating, audio gate (16-bit stereo, backend),
file legs settling header, chunks, index, and rewritten
header in order, then `cl_avi.c`, `tr_image_jpg.c`, the
jpeg-9f encoder subset, and the three 8.4 seams delete.
Net size method: product wasm size before and after that
diff, same build shape, reported in the wiring entry.
Acceptance there: seeded demo recording frame count,
contents, and audio length match C, screenshot decode-back.

## E3.1 accepted

JPEG encode and AVI writer accepted 2026-12-25 at
`18e1635`; arbiter reran formats tests. Dependency audit
landed as standing rule with jpeg-encoder utilization at
13 percent of Encoder methods. Next E3.2: our Vorbis
decoder, Ogg demux, Opus file decode.

## E3.2 Ogg demux and Vorbis decoder

Landed 2026-12-25 beside the product. `rust/formats/src/ogg.rs`
is an RFC 3533 page walk with CRC validation and packet
reassembly; `rust/formats/src/vorbis.rs` is our stb-shaped
Vorbis decoder: headers, codebooks, floor 1, residue types
0/1/2, channel coupling, naive unscaled IMDCT, window and
overlap-add with center-advance block spacing, seek by
redecode. No dependency added; rustb-vorbis stays declined.

Differential check `harness/checks/vorbis/` (expires
2027-06-30) decodes six committed ffmpeg/libvorbis fixtures
(mono and stereo tones at two rates and block shapes, pink
noise, chirp, silence) against in-tree libvorbis through
vorbisfile: PCM within 3 LSB observed, 8 LSB tolerance for
float trig and rounding, fault fixtures and negative test
caught. Floor type 0 setup parses but packet decode returns
Unsupported, named remainder: encoders have emitted floor 1
exclusively since libvorbis 1.0. Seek redecode is exact and
simple; granule-guided skipping is a later optimization.

Opus file decode next needs from ogg demux: packet granule
positions for total length and pre-skip trimming, which
OggPacket already carries, plus OpusHead parsing in formats
and the approved opus-rs decoder leg.

## E3.2 accepted

Our Vorbis decoder and Ogg demux accepted 2026-12-25 at
`a599e91`; arbiter reran differential check, max 3 LSB
against libvorbis across six fixtures. Floor 0 packet
decode is named remainder returning Unsupported; encoders
emit floor 1 exclusively since libvorbis 1.0. Next E3.3:
Opus file decode, VoIP restoration, Mumble host values,
with opus-rs and libm dependency audit.

## E3.3 Opus file, VoIP legs, Mumble values beside the product

Landed 2026-12-25. `opus-rs` 0.1.42 exact-pinned, no
default features, `libm` feature on, in `rust/formats`;
`libm` resolved 0.2.16. Rows and dependency audit in
`rust/DEPENDENCIES.md`. Audit summary: 4 of 22 public
encoder/decoder methods used (18 percent), 3 of 10 root
types (30 percent), 0 of 15 submodules named; libm 0
direct calls, 50 of roughly 229 functions named through
opus-rs compat (22 percent); reuse because own Opus is
not serious at 37,348 C lines with wire compatibility as
contract; 386,711 downloads, 211,042 recent, since Feb
2026, 40 versions; +631,030 bytes spike delta, product
net at wiring. Codec state boxed: encoder 324,888 bytes,
decoder 178,824 bytes by value; dev profile optimizes
just opus-rs so unoptimized construction frames do not
overflow test stacks, product wasm stack is 5 MB.

Opus file decode in `rust/formats/src/opus.rs` over our
Ogg demux: OpusHead parse, mapping family 0 only,
mono/stereo, pre-skip trim, granule total length,
OpusTags skipped, chained streams rejected, faults as
values. Encoder-made fixture proves trim counts exact.

VoIP legs in `rust/audio/src/voip.rs` (audio ownership;
codec wrapper stays formats): capture intake values,
VAD with generation bump on drop, target parsing
matching CL_VoipParseTargets including all-returns-early
clearing spatial, encode 1 to 3 frames of 960 mono
48 kHz samples, meter stars, gain during capture.
Receive: one decoder per sender created lazily, reset by
recreate on generation change, misorder, or excessive
drop, PLC gap fill one concealed frame per missing
frame (C requests a full packet per iteration and
overfills; sample-accurate fill is the named divergence),
ignore/muteall/gain/own-voice rules, direct stream
sender+1 at sender gain and spatial stream
sender+MAX_CLIENTS+1 at unity as playback values.

Mumble values in `rust/runtime/src/mumble.rs`: off by
default, scale 0.0254, y/z axis swap on position,
forward, and up, avatar equals camera, version 2,
VoIP capture suppression flag. AngleVectors leg included
with a self-contained trig polynomial; wiring may pass
forward and up in instead.

Wiring needs: host capture contract (permission-gated
microphone arrivals as step inputs), send packet writing
in Rust client plus demo fake-message leg, receive parse
replacing skip_voip, raw-stream settlement of playback
legs, meter drawing from power, voip command and cvar
registration, Mumble embedder offer plus native
shared-memory writer for acceptance, 8.3 seam retag so
tags name voice rather than background-track raw legs,
duplicate libmumblelink.c cmake entry removal, then
retained VoIP legs, libmumblelink.c, snd_codec_opus.c,
libopus, and opusfile leave the build with net size
measured in that diff.

## E3.3 accepted, E3 beside-product complete

Opus file, VoIP legs, Mumble values accepted 2026-12-25
at `312e544`; arbiter reran audio tests. Audit: opus-rs
utilization 18 percent of encoder/decoder methods, libm
22 percent through compat. Main merged bringing botlib
M2 bots crate. Next E4 platform and shim internalization
ledger.

## E4 boundary ledger

Inventory 2026-12-25 at `27ffe72`. E2 and E3 ownership moves
are beside the product; nothing from them is wired into the
shipped build yet. E4 is where platform, common, files, VM,
sound, and renderer shims internalize and SDL leaves the
wasm product. The wiring legs for E2/E3 land inside E4
slices, because every one of them settles through a shim
this milestone deletes. Line counts are this branch, product
build only: `engine/cmake/client.cmake`,
`shared_sources.cmake`, `renderer_gl2.cmake` with
`IDT3_C_RENDERER` off, `platforms/emscripten.cmake`,
`platforms/unix.cmake`. Botlib C and `sv_bot_rust.c` are
excluded as botlib-owned. `pc_rust.c` (81 lines) compiles
only in `IDT3_RUST_PC` builds.

### 1. Retained C inventory by subsystem

Product C outside botlib totals 37,717 lines in 35 files.
That number overstates remaining ownership: most files are
adapters whose bodies are already Rust behind crossings.
The honest split is C-owned behavior versus shim.

Common and platform, the largest C-owned remainder:

- `qcommon/common.c` 4,091. Still C-owned: `Com_Init`,
  `Com_Frame`, `Com_Shutdown`, command line and startup
  variables, error capture and pending-error legs around
  `Com_Error`, print and redirect, event queue
  (`Com_QueueEvent`, `Com_GetSystemEvent`, `Com_EventLoop`),
  zone and hunk memory, journaling, game restart, CD key
  file legs (named cut, bodies still dispatch), harness
  hooks (virtual clock inputs, seed, ledger, frame pause
  export). Already Rust behind crossings: cvars, commands,
  command buffer, console engine (36 crossings through
  `console_rust.c`), token parsing, pattern matching, info
  strings, MD5. `Com_Frame` is the step the pure wasm host
  must replace with an explicit engine step; today
  `sys_main.c` drives it through
  `emscripten_set_main_loop(Com_Frame, 0, 1)`.
- `qcommon/files.c` 4,423. Still C-owned: search path
  assembly, OS path building, home config/data/state legs,
  file handles over stdio, write and append paths, rename,
  remove, pipe files, `FS_FindVM`, pure list bookkeeping
  around the Rust checksums. Already Rust: `rust/vfs`
  (1,596 lines) owns pack mounting, packed file reads,
  listing, identity, pure checksum and server pack order
  behind 29 `idt3_rs_fs_*` and list crossings. Files is a
  C shell around a Rust core; the shell is the port.
- `qcommon/vm.c` 1,053 plus `vm_transcript.c` 1,119 plus
  `vm_rust.c` 101. Interpreter is Rust (`rust/qvm` 1,303
  lines) behind 4 contract crossings. C still owns VM
  lifecycle: `VM_Create`, `VM_Restart`, `VM_Free`,
  `VM_LoadQVM`, symbol loading, `VM_Call` argument
  marshaling, DLL syscall leg (named cut), profile and
  info commands. Transcript is harness instrumentation,
  not product behavior; it belongs to the E6
  release/harness split, not the port.
- `qcommon/net_retained.c` 2,025. Socket, loopback, OOB,
  and address surface plus two retained `msg_t` legs.
  Netcode is Rust (`rust/netcode` 2,382 lines); transport
  contract survives unchanged per plan. This file is the
  POSIX socket emulation target: in the pure shape it
  becomes the DataChannel adapter on web and UDP in
  `host-native` (784 lines today).
- `qcommon/q_shared.c` 1,491 and `q_math.c` 1,056.
  String, parse, and math helpers. Token parse already
  routes to `rust/formats`; the rest is libc-shaped utility
  surface that Rust callers stop needing as their C
  callers leave. These die by attrition, not by port.
- `qcommon/cm_rust.c` 460 and `console_rust.c` 454.
  Pure adapters: collision is `rust/collision` (4,135
  lines) behind 13 crossings, console/cvar/cmd is
  `rust/runtime`. Both files delete when their last C
  caller internalizes.
- `sys/sys_main.c` 900, `sys/sys_unix.c` 1,414,
  `sys/con_log.c` 129, `sys/con_passive.c` 68,
  `sys/sys_autoupdater.c` 80 (named cut). Still C-owned:
  `main`, argument and protocol URI parsing, clipboard
  read, PID file (named cut), DLL loading (named cut),
  signal handling, home path and XDG migration, directory
  listing, millisecond clock, random bytes, sleep, error
  dialog. This is the libc and POSIX surface in one place:
  every function here either becomes a host contract
  capability, a named cut, or engine-internal Rust.

SDL, 3,114 lines in four files, all leaving the wasm
product with no port:

- `sdl/sdl_input.c` 1,364. Keyboard translation, text
  input, mouse grab and relative mode, game controller and
  joystick polling, drop file, window focus events.
  Replacement is DOM events plus Gamepad API snapshots
  through the E0 contract, which already models keys,
  text, mouse, wheel, controllers, focus, and drop files.
- `sdl/sdl_snd.c` 440. Audio device open, queue, capture.
  Replacement is AudioWorklet output and microphone
  capture arrivals; neither exists in the contract yet
  (section 2).
- `sdl/sdl_glimp.c` 1,225. Window and GL context creation,
  mode enumeration, fullscreen, swap, extension proc
  addresses, GLES compatibility shims. Replacement is one
  canvas and one WebGL2 context owned by the JS host;
  mode enumeration collapses to canvas size and device
  pixel ratio, already in the contract as `CanvasSize`.
- `sdl/sdl_gamma.c` 85. Gamma ramp through SDL. No WebGL
  equivalent exists; gamma becomes a shader or
  postprocess concern in `rust/render`, which already owns
  brightness curves. The ramp leg is a cut with a named
  replacement, not a port.

Sound glue: `client/snd_rust.c` 936 plus codec shims
`snd_codec_ogg.c` 475 and `snd_codec_opus.c` 449. Mixing,
spatialization, streaming, and raw legs are Rust
(`rust/audio` 3,258 lines) behind 21 `idt3_rs_snd_*`
crossings plus 3 raw legs tagged 8.3. C still owns
registration flow, codec dispatch by probe order, sound
info and list commands, and the DMA step call into SDL
audio. E3 decoders beside the product (our Vorbis, Opus
file) delete the two codec shims at wiring; the DMA leg
deletes with SDL audio.

Renderer shim: `renderergl2/tr_rust.c` 979 plus
`renderercommon/tr_image_jpg.c` 480. Renderer is Rust
(`rust/render` 22,541 lines) behind 32 `idt3_rs_ref_*`
contract crossings and 14 `idt3_c_ref_*` service legs
(file read/write/list, log, milliseconds, random, gamma,
swap, JPEG encode and save). The 56 `gl*` crossings in
`binder/src/gl.rs` (773 lines) are the GL import surface
in embryo. JPEG writer deletes at E3.1 wiring. What
remains is host service settlement, which is exactly the
host contract.

Client retained adapters: `client/cl_rust.c` 764 (entry
points, endpoint table, service definitions, answer
mirror), `client/cl_retained.c` 5,111 (mirror globals,
key bindings and fields, input registration, screen draw
helpers, cgame trap service and VM lifecycle, retained
services; owners 8.1/8.3/8.4/Phase 9 per its header),
`client/cl_harness.c` 151 (harness scenes). E2 beside
product already owns console presentation, UI guest, and
cinematics; E3 owns VoIP legs, Mumble values, AVI, and
codecs. Wiring those deletes most of `cl_retained.c` by
section. The mirror globals die last, when no retained
reader remains.

Server retained adapters: `server/sv_rust.c` 856 (shim;
server is `rust/server` 23,032 lines behind 9 host
crossings and 15 service legs), `sv_harness.c` 555 and
`sv_net_harness.c` 389 (harness observers, E6 split).
`sv_bot_rust.c` 888 is botlib-owned and out of scope.

E2/E3 C bodies still in the build awaiting wiring:
`cl_ui.c` 1,168, `cl_cin.c` 1,704, `cl_console.c` 865,
`cl_avi.c` 669, `libmumblelink.c` 188 (listed twice in
`client.cmake`, once unconditional and once under
`USE_MUMBLE`). Their Rust replacements exist; deletion is
wiring work inside E4 slices, not new ports.

### 2. Host contract gaps

The E0 contract (`rust/host-web/src/contract.rs`, 671
lines) plus E1 shell (`web/host.js`, 150 lines: load,
alloc/free, key queue, drain, dropped count, log/clock/
random import groups declared but unexercised) cover:
canvas size with scale, capabilities, key and text input,
mouse motion/buttons/wheel, controller snapshots with
standard layout, focus, visibility, drop file, paste
delivery, named-blob storage requests with completions,
pointer lock and fullscreen requests, rumble, clipboard
write, exit. Gaps against the pure wasm shape:

- GL context and imports. Nothing in the contract creates
  a WebGL2 context, reports its capabilities, or carries
  GL calls. The renderer needs the 56 `gl*` functions the
  binder already names, plus context creation attributes
  (depth, stencil, antialias, preserve drawing buffer for
  screenshots), context loss and restore events, and
  extension availability as explicit capabilities. Swap is
  implicit in requestAnimationFrame; the contract needs a
  frame boundary definition so present, input drain, and
  step order are one rule.
- Audio output. No output stream in the contract. The
  engine mixes PCM in Rust and needs a pull or push leg
  into AudioWorklet with sample rate, channel count,
  latency reporting, and underrun behavior. SDL queued
  audio today hides all four.
- Audio capture. Capability flag exists; no arrival type.
  VoIP needs permission-gated microphone frames as step
  inputs with rate and channel facts, plus denial and
  device-change events. E3.3 wiring already named this.
- Storage persistence. Request/completion shape exists;
  no semantics: which paths persist, quota and eviction
  reporting, atomic write expectations for config and
  saves, list ordering, or the fetch cache policy for
  packs. Section 4.
- Fetch. Storage `Fetch` kind exists; no progress,
  cancellation, range, or failure taxonomy beyond
  `StorageError`. Missing-pak staged download needs
  progress at minimum for the connect screen.
- Clipboard read. Paste event exists; no request leg with
  permission outcome. SDL and `Sys_GetClipboardData` read
  synchronously today; browser read is async and gated.
- Fullscreen and pointer lock. Requests exist; no
  outcome events. Browser requests can be denied or
  exited by the user; engine state (catcher, mouse grab)
  must reconcile from events, not assume success.
- Gamepad. Snapshots exist; rumble request exists.
  Missing: non-standard mapping reporting (empty mapping
  controllers), and the press-to-reveal absence signal so
  menus do not claim no controller is attached.
- Drag-drop. Drop file event exists with bytes. Missing:
  size limits and directory drops; a dropped pk3 is the
  real use case and can be tens of megabytes.
- Visibility and focus. Events exist. Missing: the
  engine-side rule for clock behavior across hidden tabs
  (rAF stops, timers throttle), which interacts with the
  S8 virtual-clock carried item.
- Timing. `FrameInput.now_ms` is u32 milliseconds. Needs
  a stated epoch, monotonicity promise, and wrap rule;
  `Com_Milliseconds` and `Sys_Milliseconds` semantics
  differ today, and the virtual clock overrides both.
- Random. Import group declared in the shell; no contract
  surface. `Sys_RandomBytes` and renderer rand legs need
  one host random source with a seeding rule for harness
  determinism.
- Datagrams. Transport contract exists in runtime and
  host-web datagram adapter; missing embedder-facing
  pieces are signaling, endpoint identity display, and
  connection state events. Those stay outside the engine
  per plan, but the shell API must name them.
- Log and error surface. `HostRequest::Log` exists; no
  fatal error presentation leg. `Sys_Error` and
  `Com_Error` fatal paths need an embedder-visible fault
  value, since `EXIT_RUNTIME` and longjmp both leave.
- Window title, cursor shape, and text input activation
  (IME) have no contract surface. SDL provides all three
  today; console and chat editing on mobile need the IME
  leg named even if deferred.

### 3. Wasm import surface

`rust/wasm-imports.txt` now lists 444 imports (plan said
445 at approval; one left since). Grouped:

- 274 `_emscripten_gl*`: the full Emscripten GL library,
  far beyond the 56 `gl*` functions the binder calls.
  Dies with Emscripten. Replacement is an explicit GL
  import module naming only what `rust/render` calls.
- 56 direct `_gl*` in the other group: the binder GL
  surface. These survive in shape, renamed into the host
  contract GL module with exact allowlist.
- 17 `_egl*`: context creation through EGL emulation.
  Dies with SDL/Emscripten; canvas context creation is
  JS-side, no wasm import needed.
- 44 other `_emscripten_*`: main loop, callback
  registration (key, mouse, touch, resize, focus,
  visibility, fullscreen, pointer lock, gamepad),
  fullscreen and pointer lock requests, canvas and CSS
  sizing, device pixel ratio, gamepad sampling, heap
  resize, sleep, asyncify probe, window title, date and
  now clocks. Callback registration dies entirely: the
  shell owns listeners and delivers step inputs. Requests
  and facts survive as contract values. Heap resize dies
  with the E1 allocator owning `memory.grow`. Sleep and
  asyncify probe die with the stepped engine.
- 10 `invoke_*` trampolines and `__emscripten_throw_longjmp`:
  setjmp/longjmp machinery. Dies when `Com_Error` becomes
  values and requests; nothing may reintroduce it.
- Syscall and libc surface, about 40: `___syscall_*`
  (sockets, openat, stat, mkdir, rename, unlink, poll,
  ioctl, getcwd, getuid), `_fd_*`, `_environ_*`,
  `_clock_time_get`, `_proc_exit`, `_exit`, `_getaddrinfo`,
  `_getnameinfo`, `__emscripten_lookup_name`, mmap, gmtime
  and localtime JS legs, abort. Dies with libc. Survivors
  as contract: clock, random, log, storage, datagrams.
  DNS dies as a concept; endpoint resolution is the
  embedder and signaling layer.
- `___call_sighandler`: signal emulation. Dies; browser
  has no signals and the stepped engine handles exit as a
  request.

Target allowlist shape: grouped import modules matching
the shell groups already declared (`log`, `clock`,
`random`) plus `gl`, `audio`, `storage`, `net`, and
`host` for capability requests. Every import named in
guardrails with exact-match enforcement, the way
`wasm-imports.txt` works today, so the list only shrinks
by reviewed diff. Expected order of magnitude is the 56
GL functions plus roughly 20 host functions, against 444
today. SDL-attributable imports are the EGL set, most
callback registration, gamepad sampling, and canvas
sizing; libc-attributable are syscalls, fd, environ,
invoke trampolines, and longjmp; the GL library bulk is
Emscripten-attributable. Exact per-import attribution is
E4.1 work with the allowlist scaffold, because several
imports serve both SDL and retained C callers.

### 4. Filesystem persistence design inputs

Today the shell fetches packs listed in
`ioquake3-config.json` (baseoa 8 files, baseq3 9 files)
and writes them into MEMFS before `main`; everything the
engine writes (config, saves, demos, screenshots, logs,
journal) lives in MEMFS and dies on reload. Harness smoke
and playback read screenshots and inject demos through
exported `FS`. Design inputs for the replacement:

- Two storage classes with different rules. Pack bytes
  are large, immutable, content-addressed by checksum,
  and refetchable: cache storage or OPFS with checksum
  keying, eviction acceptable. User state is small,
  mutable, and irreplaceable: config, saves, demos,
  screenshots, key bindings, server cache. IndexedDB or
  OPFS with explicit flush points. The contract storage
  blob shape serves both; policy differs by path class
  and must be stated in the shell, not inferred.
- Write durability points. Config writes on shutdown and
  cvar archive; saves and demos are streamed writes today
  through stdio handles. Blob storage forces a decision:
  buffer whole file in engine memory and write on close,
  or chunked append requests. Demo recording length makes
  whole-file buffering a memory decision, not a detail.
- Atomicity. Config and save writes must not corrupt on
  tab close mid-write. Blob replace is atomic per key in
  IndexedDB transactions; OPFS needs write-temp-rename.
  Pick per backend and state it.
- Quota and denial. Persistent storage can be denied or
  evicted under pressure; `navigator.storage.persist`
  outcome is a capability fact the engine should surface
  in console, not discover by losing a config.
- Pak fetch and cache. Fetch-on-demand by game directory
  from embedder config, checksum-verified before mount,
  pure checks unchanged in `rust/vfs`. Cache key includes
  checksum so a changed pack never serves stale bytes.
  Missing-pak staged download (carried item) needs fetch
  progress into the connect screen and a defined failure
  path back to menu.
- Pure checks. Server pure list compares pack checksums;
  cached packs must report the same checksum as fetched
  bytes, and user-state files must never enter the pure
  set. `q3config.cfg` load rules (outside pk3 only, safe
  mode skip) carry over as VFS rules, not filesystem
  accidents.
- Listing. `FS_ListFiles` and directory scans become
  storage `List` over named prefixes; ordering and case
  sensitivity must match what menus and map lists expect
  today from MEMFS.
- Harness leg. Smoke and playback MEMFS access becomes
  shell storage seeding and readback through the same
  contract, so harness and product share one path. This
  is E6-adjacent but the storage slice must not design it
  out.

### 5. Seam ledger

311 crossings: 199 contract, 112 seam; 181 c-to-rust, 130
rust-to-c; 13 feature-gated (11 rust-pc, 2 cbot). By
`removed_by` tag: 265 Phase 9 Emscripten removal, 24
botlib 8.2 (13 always-present plus 11 rust-pc), 14 long
8.1 tag, 2 short 8.1 tag, 3 VoIP 8.3, 3 AVI 8.4. The
Phase 9 tag is a bucket, not a plan: it holds everything
from GL imports to console crossings whose bodies are
already Rust. E4 deletes by subsystem, and the retag pass
named in E2 decisions belongs at E4.1 so tags name the
deleting slice.

Phase 9 crossings by subsystem group: filesystem and list
29, collision 13, sound 21, renderer contract 32 plus
service legs 14, GL 56, libc and math 17 (malloc family 5,
sin/cos/sqrt/acos/pow family 9, tan/log2/exp2f/__multi3
3), console/cvar/cmd/cbuf 36, server host 9 plus service
legs 15, client host 6 plus service legs 13, rewrite
stats 2, token parse 1, block checksum 1, cbot 2
feature-gated. Counts overlap the tag total by design of
the grouping; the ledger file is authoritative per symbol.

Deletions per proposed slice are in section 6. Survivors
after E4, with reasons: botlib 24 until botlib lands
(final flip gate); contract crossings that become host
contract imports rather than deletions (GL 56 renamed,
renderer and filesystem contract shapes internalize as
Rust-to-Rust calls and their crossings delete, but the
underlying host surface remains); harness observers and
transcript legs until E6 split; cbot feature seams while
the instrument exists. E5 then deletes binder outside
botlib, which is mostly removing adapter code whose
crossings E4 already zeroed.

### 6. Proposed slice order

E4.1 Host contract completion and import allowlist
scaffold. Ownership move: contract gains GL context and
imports, audio output and capture arrivals, storage
semantics, request outcome events, timing and random
rules, fatal fault value. Files: `rust/host-web`,
`web/host.js`, guardrails import allowlist, seam retag
pass. Collisions: none with 7.2 or botlib; perf campaign
reads renderer host calls, so GL import shape is
announced there. Acceptance: fake-host tests per new
surface, Node shell tests, allowlist negative tests
proving an unlisted import fails. No flip gate.

E4.2 Files and storage internalization. Ownership move:
`files.c` shell and home-path legs become VFS plus
storage contract; shell implements pack cache and user
state persistence; E2/E3 file legs (config, history,
screenshots, AVI, demos) settle here. Files:
`rust/vfs`, `rust/host-web`, `web/host.js`, delete
`files.c` from build. Collisions: botlib reads files
through its adapter; keep its read path working.
Acceptance: config round trip across reload, save and
demo write/readback, pure check against cached and
fetched packs, missing-pak staged download against a
staged server (carried item pulled forward if cheap,
else E6). Deletions: 29 filesystem crossings, server and
renderer file service legs. Flip gate: storage policy
choices (backend, durability) reported to Ryan with
measured behavior; no silent policy.

E4.3 Common and VM lifecycle internalization. Ownership
move: `Com_Init`/`Com_Frame`/`Com_Shutdown` become engine
step in runtime; event queue becomes FrameInput delivery;
zone/hunk become allocator policy; VM lifecycle joins
`rust/qvm` hosts; `Com_Error` becomes fault values, no
longjmp. Files: `rust/runtime`, `rust/qvm`, delete
`common.c`, `vm.c`, `vm_rust.c` from build; transcript
moves behind harness feature. Collisions: 7.2 PR #23 is
open and unmerged; this campaign branched from its tip,
so common and client_host edits merge main-first when it
lands. Acceptance: corpus seeded playback, qvm-traps,
console-chat, config round trip, error fault tests.
Deletions: console 36 crossings internalize, VM 4, token
and pattern and info legs, rewrite stats product leg.

E4.4 SDL exit: input, window, GL context. Ownership
move: DOM input, Gamepad snapshots, canvas WebGL2
context, fullscreen and pointer lock outcomes, gamma as
render postprocess. E2 UI/console/cinematics wiring
settles here because key delivery and draw legs need the
real host. Files: `rust/host-web`, `web/host.js`,
`rust/render` gamma leg, delete `sdl_input.c`,
`sdl_glimp.c`, `sdl_gamma.c`, `cl_ui.c`, `cl_cin.c`,
`cl_console.c` from build. Collisions: perf campaign GPU
sampler reads context shape; coordinate before flip.
Acceptance: menu smoke with mouse and controller, seeded
playback screenshots, cinematics check in product,
input latency sanity. Deletions: 3 cinematics crossings,
client service legs for UI/console/cinematic codes,
renderer swap and gamma legs. Flip gate: SDL leaving
the product build is a named verdict point for Ryan.

E4.5 Sound and codec wiring. Ownership move: AudioWorklet
output, microphone capture arrivals, E3 decoders and
VoIP/Mumble/AVI wiring, delete `snd_rust.c` glue legs,
`snd_codec_ogg.c`, `snd_codec_opus.c`, `sdl_snd.c`,
`cl_avi.c`, `libmumblelink.c` from build. Files:
`rust/audio`, `rust/host-web`, `web/host.js`. Collisions:
none known. Acceptance: sound check, voice round trip
capture-encode-channel-decode-mix, AVI seeded demo frame
and audio match, net size measured with C codec libraries
removed in the same diff. Deletions: sound 21 plus raw 3,
AVI 3, VoIP service codes. Flip gate: net size report
for opus-rs lands here.

E4.6 Renderer and server/client shim internalization.
Ownership move: `tr_rust.c`, `cl_rust.c`, `cl_retained.c`
remainder, `sv_rust.c`, `net_retained.c`, `sys_*` delete
from build; entry point becomes host-web step; libc
crossings zero. Files: `rust/runtime`, `rust/render`,
`rust/host-web`, `rust/host-native`. Collisions: botlib
adapter still crosses binder; binder holds only botlib
plus harness after this slice. Acceptance: full sanity,
corpus, bot-match through retained botlib path, artifact
guardrails showing import allowlist only. Deletions:
renderer 46, GL crossings become host imports, client 19,
server 24, libc/math 17, collision 13, cm/console
adapters. Flip gate: this is the E5 entry condition;
binder deletion outside botlib starts after.

Order rationale: contract before consumers, storage
before common (init reads config and packs), common
before SDL exit (step shape decides input delivery),
sound after input (capture permission UX shares the
gesture path), shims last because everything settles
through them.

### 7. Defect flags

1. Plan scope understates E4. The plan line reads as shim
   internalization, but E2/E3 wiring, storage persistence
   design, GL context ownership, and audio device legs
   all land here because they settle through deleted
   shims. E4 is the largest milestone, not a cleanup.
2. Seam tags do not name deleting slices. 265 crossings
   share one Phase 9 tag, including 36 console crossings
   whose bodies landed in earlier phases. Retag at E4.1
   or slice deletion accounting stays fiction.
3. Import count moved: 444 today against 445 in the plan.
   One import left without a ledger entry naming it;
   allowlist scaffold should diff against plan inventory.
4. `libmumblelink.c` is listed twice in `client.cmake`.
   Harmless today, deletes at E4.5, named here so the
   wiring diff does not rediscover it.
5. Gamma has no browser equivalent and the plan does not
   name the replacement. Shader postprocess in render is
   the proposal; brightness behavior change needs
   screenshot evidence at E4.4, not assumption.
6. Storage semantics are undecided where it matters:
   demo streaming writes, config atomicity, quota
   surfacing. Contract shape exists, policy does not.
   E4.2 must bring measured options, not pick silently.
7. 7.2 PR #23 is open; this branch carries its tip.
   E4.3 and E4.6 edit files 7.2 owns. Merge order is
   main-first per plan, but slice timing should assume
   conflict work, not clean merges.
8. Harness MEMFS coupling (smoke, playback, virtual-clock,
   cbot-match checks) means storage and step-shape slices
   break harness legs before E6. Each E4 slice must name
   its harness settlement or the corpus goes dark
   mid-milestone.
9. `q_math.c` and `q_shared.c` have no deleting slice in
   any plan. Attrition is the mechanism; E4.6 should
   verify zero callers rather than assume it.
10. Audio output latency and underrun behavior have no
    current measurement. SDL queue depth hides it;
    AudioWorklet slice needs a latency budget stated
    before flip, tied to perf campaign frame metrics.

## E4.1 host contract, import allowlist, seam retag

Landed 2026-12-25 beside the product; nothing wired into
the shipped build, current imports unchanged.

Contract (`rust/host-web/src/contract.rs`) now carries
every gap the E4 ledger section 2 named, as values and
requests only: GL context attributes, capabilities,
created/lost events (GL calls stay imports, not values);
audio output open/submit/close with granted shape, latency,
and underrun events; microphone capture arrivals as step
inputs with started/ended outcomes; storage classes
(pack cache versus user state), durability and flush
points, append for streamed demos, atomic write and sorted
list semantics, quota query and `QuotaExceeded`, fetch
progress coalesced latest-per-id in the queue, cancellation,
and a failure taxonomy (`Network`, `HttpStatus`,
`Cancelled`, `TooLarge`); clipboard read by request id with
denial as a value; fullscreen and pointer-lock outcome
events; non-standard controller mapping with raw counts and
a gamepads-revealed frame flag for the press-to-reveal
absence signal; drop size limit at 64 MiB with whole-drop
rejection; hidden-tab time reported once as `hidden_ms`
with the clock itself never freezing; timing epoch,
monotonicity, and wrap stated; random by request with
completions as step inputs and the harness seeding rule;
datagram endpoint identity and state events (bytes stay on
the transport contract); fatal `Fault` presentation
distinct from clean `Exit`; window title, cursor shape,
and text-input (IME) activation with composition events.
Frame boundary is one rule: drain input, step once,
`Present` ends a drawn step. Fake-host and queue tests
cover each new surface.

Import allowlist scaffold: `rust/host-imports-target.txt`
names 80 target imports in grouped modules (`log`,
`clock`, `random`, `gl`, `audio`, `storage`, `net`,
`host`): the 56 GL functions under their C names plus 24
host functions, against 444 current imports.
`check_target_imports` in guardrails source mode enforces
known groups, no duplicates, and exact agreement of the
`gl` group with both the binder GL seams and today's
direct `_gl` imports, so the rename can neither drop nor
invent renderer calls. Seeded-violation tests cover bad
shape, unknown group, duplicate, GL drift both ways, and
a missing file. Exact per-import attribution of the
current 444 is therefore: 56 survive renamed into `gl`,
the rest have no target entry and die with Emscripten,
SDL, or libc per ledger section 3; the 444 versus plan
445 drift is one unnamed import already gone before this
inventory, and the target list now makes any future drift
a reviewed diff.

Seam retag: all 311 crossings now name their deleting
slice. The 265 Phase 9 bucket retagged, and the 46
already-tagged crossings (8.1, 8.2, 8.3, 8.4) translated
to the same E-slice names so accounting is uniform; no
crossing added or removed, rewrite stats regenerated with
no change. Counts: E4.2 files/storage 44 (filesystem and
list 30, server file legs 8, renderer file legs 6), E4.3
common/VM 43 (VM 4, console/cvar/cmd/cbuf 36, token,
info, pattern 3), E4.4 SDL exit and E2 wiring 8
(cinematics 3, swap, gamma, client command, input event,
client cvar), E4.5 sound/codecs 32 (sound 28, video
frame, AVI write, JPEG encode and save), E4.6 renderer
and shims 149 (renderer contract 31, GL 56, collision 13
plus block checksum, server 13, client 13, renderer host
services 4, libc and math 17, MD5 1), E6 release/harness
split 11 (server harness 5, netchan observers 2, rewrite
stats 2, cbot 2), botlib 24. No crossing is tagged E5:
binder deletion removes adapter code whose crossings E4
already zeroed, so E5 entry is E4.6 completion, not a
crossing count. Multiplexed client service symbols name
the last owner to leave (E4.6), with per-code owners in
the seams.toml owner table updated to E-slice names.

Flags: storage backend and durability policy remain E4.2
decisions for Ryan; the contract states semantics, not
the backend. Audio latency budget still needs a number
before the E4.5 flip; the contract now reports latency
and underruns so it can be measured. GL import shape is
announced for the perf campaign by this entry: 56 `gl`
imports, C field names, context lifecycle in the contract.

## Main merged with 7.2, E4.1 accepted, wiring unblocked

Main at `8d137d5`, including 7.2 PR #23 merge `7aa2199`
(Rust client only product client, ten C client and
transport files out of build, source retained), merged
into the campaign branch 2026-12-25. E4.1 host contract
completion, import allowlist, and seam retag accepted.
E2 and E3 wiring legs that collided in `cl_rust.c` are
unblocked.

Conflict resolutions: `binder/seams.toml` keeps main's
crossing set and caller truth (including the GUID leg
callers in retained and Rust client code) with campaign
E4.1 `removed_by` retags and owner-table comments on all
311 surviving crossings; rewrite stats regenerated in
the merge commit. `rust/guardrails.toml` unions both
sides, collision shim deps gain `vfs` beside campaign
codec and host-web rules. Collision shim lockfile
regenerated rather than hand-merged.

## E2 wiring beside C bodies, deletions pending verdict

Ryan verdict 2026-12-25: wire E2 beside the build first,
deletions after evidence. `cl_ui.c`, `cl_cin.c`, and
`cl_console.c` stay in the build as fallback and reference.
Their public entry points rename to `*_C` in
`engine/cmake/client.cmake`; the shim in `cl_rust.c` defines
the product entry points over the Rust subsystems. Seam
count 311 to 316 with five new crossings, each naming its
deleting slice in `binder/seams.toml`.

UI host. The guest stays C-loaded (`uivm` from `VM_Create`)
in this slice; trap dispatch is Rust. `CL_UISystemCalls`
keeps the LAN adapter and cache seed and save legs in the
shim, then routes every other trap to
`idt3_rs_client_ui_trap`. Domain, PC parser, cinematic, and
CD-key traps answer from `UiDispatch` over host-owned
`ConsoleUi`, `Cinematics`, and `script::SourceSet` state.
Cvar, filesystem, renderer, sound, and misc service traps
settle through `idt3_c_client_ui_service_trap` into the
retained `CL_UISystemCalls_C` handler under error capture.
Argv and key binding and key down and clear-states traps
service to retained state, because key state has one owner
only at the deletion slice; overstrike and catcher answer
from `ConsoleUi`, synced from retained facts on entry and
settled back through service 103 on change. `EXEC_INSERT`
is a real leg on `Request::RunCommand` and settles through
`Cbuf_InsertText`; the `EXEC_NOW` rewrite rule lands as
insert. Key and mouse delivery stay in retained routing
under the existing catcher rules, which now read the
settled catcher. Remainder: `QvmUi` guest lifecycle
replacing `VM_Create` and `VM_Call`, argv and binding
single-owner move, LAN adapter deletion with `cl_ui.c`.

Cinematics. UI traps 75 to 79 and cgame traps 74 to 78
answer over the Rust player, loading RoQ bytes through
`idt3_c_client_read_file`. Upload, draw, audio, and
alter-game-state requests settle synchronously through
`idt3_c_client_cin_settle`; alter start closes the console
in Rust and queues the menu close as an answer action, so
no guest call re-enters a live host borrow. The
`cinematic` command, `SCR_RunCinematic`,
`SCR_DrawCinematic`, `SCR_StopCinematic`, close-all
service 14, run service 41, and draw service 53 route to
the player. Renderer shader callbacks keep the
`ri.CIN_*` shape; the shim `CIN_PlayCinematic` returns a
provisional handle and queues the play when it arrives
under a Rust frame, flushing to a player handle at settle,
so shader registration inside a service trap cannot
re-enter the host. Upload settlement carries the
play-on-walls countdown and `cl_inGameVideo` leg. System
run and stop refuse outside `CA_CINEMATIC`, as C does.
Remainder: `cl_cin.c` deletion, the three
`idt3_c_ref_cin_*` crossings, provisional-handle queue.

Console. `ConsoleUi` is authoritative for scrollback,
notify, edit field, chat field, history, and catcher.
Print queues in the shim when it arrives under a Rust
frame and flushes at settle; the C scrollback body still
receives every line as fallback. Key and char routing in
retained C calls the shim with modifier, clipboard,
connection, cvar, and clock facts; ctrl-L, ctrl-P and
ctrl-N, shift-wheel history, ctrl-wheel scroll, ctrl-home
and ctrl-end, shift-insert and ctrl-V paste, disconnected
slash prepend, the `]line` echo, and autochat all run in
Rust. `toggleconsole`, `messagemode` through
`messagemode4` with team and tell targets, `clear`, and
`condump` are shim commands over Rust state. Drawing
settles Rust lines, field, notify, and chat values through
the C renderer helpers, with background shader, red rule,
version string, backscroll arrows, and display fraction
animation in the shim. History loads and saves the C
1024-byte `q3history` format. Tab completion syncs the
Rust field through retained `Field_AutoComplete` until
`common.c` moves at E4. Key state single owner is named:
retained `keys[]`, bindings, and catcher storage stay the
owner until the deletion slice, with `ConsoleUi` catcher
and overstrike synced both ways; the duplicate retained
field bodies (`Console_Key`, `Message_Key`, field char
legs) are deleted from `cl_retained.c` in this slice
because routing no longer reaches them. Remainder:
`cl_console.c` deletion, retained key and binding move,
completion engine at E4.

Evidence, all 2026-12-25 in this worktree. Product build
`./tools/build.sh` green; wasm 3,000,357 bytes and JS
228,064 bytes, report-only. Menu smoke pass, non-black
fraction 0.086, menu screenshot at
`docs/images/e2-wiring-menu.jpg`. Console evidence from
bot-status smoke pass with status screenshot at
`docs/images/e2-wiring-console.jpg`, showing Rust
scrollback, prompt, red rule, and version string over a
live bot match. Seeded playback pass: two runs, 10 state
samples, 2943 sound events each, ledger diff 0, screenshot
pairs identical. `qvm-traps` UI scenario with debug hashing
and repeat 2 pass: 6,777 traps, 28 unique, 0 unpredicted
guest writes, transcripts identical across runs; this
exercises menu navigation key delivery and UI trap
dispatch end to end. Cinematics differential check pass,
12 frames compared exactly. Console-chat check pass,
13,761 lines and 0 differences; that check covers server
console and chat, not console presentation, which the
status screenshot and runtime tests cover. Runtime tests
82 plus 10 plus 26 pass, 1 ignored. Guardrails source ok,
316 seams. Sanity quick clean. One defect found and fixed
by the UI scenario: catcher settlement compared console
against core catcher, both already updated by dispatch, so
the retained catcher never moved and the menu never took
keys; settlement now tracks the last settled catcher.

Deletion readiness. `cl_ui.c`: ready pending guest
lifecycle move and LAN adapter deletion in the same diff;
service traps still land in its handler by design until
E4.6 internalizes cvar, filesystem, renderer, and sound
groups. `cl_cin.c`: ready; no product path reaches its
bodies except the renamed fallback symbols. `cl_console.c`:
ready; print, draw, close, run, and clear-notify shim legs
cover its entry points, commands are replaced, and only
the fallback scrollback copy and `Con_Init` registration
remain. Retained key state: not ready; bindings and
`keys[]` move with the deletion slice or E4.4, stated
plainly rather than half-moved here.

## Main merged bringing botlib M3/M4

Main merged 2026-12-25 bringing botlib M3 decision layer
and M4 evaluation (PRs #26 and #27), perf campaign marks,
and tutorials. Sole conflict was binder/seams.toml: main
added four crossings (botlib file read/free, renderer perf
mark and clock), deleted none; campaign retags kept on all
surviving crossings, new botlib crossings tagged botlib
campaign, perf crossings tagged E4.6 with sibling renderer
shim entries. Rewrite stats regenerated. E2 wiring
evidence is in and awaiting Ryan deletion verdict before
cl_ui.c, cl_cin.c, and cl_console.c leave the build.

## E2 deletion: cl_cin.c and cl_console.c out, UI lifecycle remainder

Ryan verdict 2026-12-25 executed for cinematics and console.
`cl_cin.c` and `cl_console.c` left the build (source stays as
reference, retired entries added, 106 to 108 retired). Their
rename properties and the `cl_console.c` git dependency left
`engine/cmake/client.cmake`; every `*_C` declaration and call
left `cl_rust.c`. The shim now defines the full entry surface:
cinematic play/run/stop/draw/upload/extents/looping/close-all
and the `cinematic` command over the Rust player (extents on a
real handle and `CIN_SetLooping` were shim gaps, now command
kinds 48/49 over `Cinematics::set_extents`/`set_looping`), and
console print/close/clear-notify/run/draw plus `Con_Init` and
`Con_Shutdown` over `ConsoleUi`. `Con_Init` registers the
console cvars (`con_notifytime`, `con_notifylines` with range,
`scr_conspeed`, `con_autoclear`, `con_scale` with range), the
retained field and history copies, history load, and the
console commands with the shim handlers including `togglemenu`
and the `condump` txt completion; `CL_Init` replace_command
re-registers the same handlers preserving completion. The
fallback scrollback copy is gone: print queues in the shim
even before `CL_Init`, so boot prints reach the Rust
scrollback at the first settle. Service codes 11, 14, 41, 42,
53, and 61 now land in shim legs over Rust state with no C
body behind them; the seams owner table retags them E4.6.

Renderer cinematic crossings remainder, plainly: the three
`idt3_c_ref_cin_*` crossings stay, retagged E4.6 in
`binder/seams.toml`. They now land in the shim over the Rust
player, not in `cl_cin.c`. Direct sharing was not done
safely in this slice: renderer entries carry no console
Engine pointer, the player state is borrowed by the client
host across service traps, and shader registration can play
a cinematic inside a trap, so a shared player would need an
interior-mutable static (guardrail-banned) or would alias
the live host borrow. The shim provisional-handle queue now
also refuses to flush under a Rust frame (frame depth tracked
in the capture wrappers), so a play inside a service trap
stays provisional until settle, as the wiring design stated.
E4.6 owns the shared-queue or ownership move that deletes
the three crossings. Seam count 320 before and after; no
crossing was added or deleted in this slice.

UI guest lifecycle progress, remainder plainly: `cl_ui.c`
stays in the build. Landed in runtime: `UiCall::GetApiVersion`
(export 0), `ClientHost::load_ui`/`ui_loaded`/`unload_ui`/
`call_ui` running the `QvmUi` guest with trap dispatch over
host state and the same outcome shape as external trap
dispatch, and LAN traps answering from the Rust browser
domain in dispatch (count, ping queue, add/remove, status,
compare, visibility, update-visible with effects), with
cache seed/save traps 71/72 still service-routed to the
retained cache legs. Product wiring did not land because
three pieces must move together and none is safe alone:
the retained service trap handler (`CL_UISystemCalls_C`)
dereferences guest pointers through the C `uivm`, so it must
take an explicit guest base and mask before the guest can be
Rust-owned; the LAN cache seed/save legs read and write
`servercache.dat` through retained `cls` arrays and must
internalize or stay a named adapter; and the qvm-traps
transcript recorder hooks the C VM (`vm_transcript.c`), so
it must re-root onto the Rust guest path or the UI scenario
records nothing. Key/mouse delivery, menu, refresh, connect
screen, fullscreen, and console-command entries still call
the C-loaded guest through the shim and retained routing.
That is the next E2 slice; nothing here fakes it.

Evidence, all 2026-12-25 in this worktree. Product build
green; wasm 3,011,897 bytes (net +11,540 against the E2
wiring 3,000,357; LAN domain dispatch and the lifecycle
entries are the growth, size report-only) and JS 228,166
bytes. Menu smoke pass, non-black fraction 0.086. Seeded
playback pass: two runs, 10 state samples, 2943 sound events
each, ledger diff 0, screenshot pairs identical. qvm-traps
UI scenario with debug hashing and repeat 2 pass: 6,777
traps, 28 unique, 0 unpredicted guest writes, transcripts
identical across runs. Cinematics differential check pass,
12 frames compared exactly. Console-chat check pass, 13,761
lines and 0 differences. Runtime tests 82 plus 10 plus 26
pass, 1 ignored. Guardrails source ok, 320 seams, 108
retired. Sanity quick clean. No visual change, so no new
screenshots.

## E2 deletion: UI guest lifecycle, cl_ui.c out

Ryan verdict 2026-12-25 executed. `cl_ui.c` left the build
(source stays reference, retired 108 to 109); the UI guest
is Rust-owned (`QvmUi`) end to end. The three pieces moved
together. The retained service handler extracted to
`cl_retained.c` as `CL_UISystemCalls_Retained` taking
explicit guest base and mask from the binder, which reads
them from the Rust guest memory; no C `uivm` remains in
built files. LAN cache seed/save internalized as Rust
values: the binder parses and serializes `servercache.dat`
in the preserved format (counts, size, 4096 global and 128
favorite 220-byte serverInfo records) and the shim moves
bytes through the new `idt3_c_client_cache_file` storage
leg, off the retained cls arrays. The qvm-traps transcript
recorder re-rooted onto the Rust guest path through
`idt3_c_client_ui_transcript` hooks at load, call enter and
exit, trap before and after, and unload, with a vm_t shell
carrying name, base, mask, code length, and call level;
the enter hook fires before Activation writes the frame
header, matching VM_Call snapshot order.

Product wiring: command kinds 50 to 54 (load with API
version check and UI_INIT in CL_InitUI order, call, unload,
loaded, cache seed) over `load_ui`/`call_ui`/`unload_ui`;
key, mouse, menu, refresh, connect screen, fullscreen, and
console command entries call `CL_UiCall` in the shim and
retained routing. Nested guest entry (UI_UPDATESCREEN
refresh) enters below the suspended activation stack top,
as VM_Call nesting did. Argv and key-state traps route as
service traps to retained state until the key-state
single-owner move at E4.4, named remainder. The LAN shim
adapter and `idt3_rs_client_ui_trap` entry deleted; seams
320 before and after (ui_data and ui_trap out, cache_file
and ui_transcript in, stats regenerated).

Evidence, 2026-12-25 in this worktree. Product build green;
wasm 3,021,547 bytes (net +9,650 against 3,011,897, size
report-only), JS 228,166 bytes. Menu smoke pass, non-black
fraction 0.085, screenshot
`docs/images/e2-ui-lifecycle-menu.jpg`. Seeded playback
pass, screenshot pairs identical. qvm-traps UI scenario
debug repeat 2 pass: 6,777 traps, 28 unique, 0 unpredicted
guest writes, transcripts identical across runs. Runtime
tests 82 plus 10 plus 26 pass, 1 ignored. Guardrails
source ok, 320 seams, 109 retired. Sanity quick clean.
Remainder: retained service handler bodies internalize at
E4.6, key state single owner at E4.4, cache storage backend
policy at E4.2.

## E4.3 common step, fault values, VM lifecycle beside product

Landed 2026-12-25 beside the product; `common.c`, `vm.c`,
and `vm_rust.c` stay in the build and no seam was added or
deleted. Runtime and host-web only, plus this entry.

Engine step (`rust/runtime/src/engine_step.rs`):
`EngineStep` owns phase, the system event queue, frame
clock, fault policy, and arena policy, and answers init,
step, and shutdown as ordered `StepLeg` values mirroring
`Com_Init`, `Com_Frame`, and `Com_Quit_f`/`Com_Shutdown`
order, including the second event drain and command buffer
execution before the client leg so loopback packets keep
their no-frame-latency property. Pacing is a wait value,
not a sleep loop. The event queue preserves mouse-motion
coalescing, 256-event drop-oldest overflow, zero-time
stamping, and the 1024 pushed-back queue `Com_Milliseconds`
used. Timing preserves `Com_ModifyMsec` exactly: fixedtime
wins, timescale truncates, never below 1 while scaled,
200 ms clamp only for a local listen server, 5000 otherwise;
pacing bias and dedicated, minimized, unfocused, timedemo,
and virtual-clock minimums are values from cvar facts.

Faults are values with recovery legs. `FaultPolicy`
preserves `Com_Error` publication (`com_errorCode` before
escalation, `com_errorMessage` withheld for disconnect and
need-CD), build-script escalation to fatal, the drop-stream
rule (more than three errors inside 100 ms windows becomes
fatal, so the fifth rapid drop escalates), and the recursive
error naming the earlier message. Recovery legs settle in C
order: forced VM unload, server shutdown with the C reason
strings, optional client restart, disconnect, memory flush,
forced unload done, pure-list clear, CD dialog, and on the
fatal path client and server shutdown, common shutdown, and
embedder presentation. No longjmp crosses a Rust frame; the
step that raised the fault has already returned.

Zone and hunk are allocation policy over the host heap
(`ArenaPolicy`): Rust `alloc` owns bytes, so what survives
is observable accounting and lifetime. Tags, small-zone
512 KiB budget, main-zone 48-meg floor, hunk floors (128
megs client, 1 dedicated), zone tokens with double-free
refusal, free-by-tag, per-tag bytes for `meminfo`, hunk
low/high permanent and temp banks with preference, mark,
clear-to-mark, remaining, and C failure kinds (zone fatal,
hunk drop). Pointer-returning C callers still need the
wiring slice to move them onto owned Rust allocations or a
token-to-allocation table; the policy alone does not give
C a pointer, stated plainly.

VM lifecycle (`rust/runtime/src/vm_lifecycle.rs`):
`VmRegistry` owns the three guest slots with generation
handles, existing-name reuse without regard to case,
no-free-slot and bad-parms fatals, restart in place with
the drop message, call-level tracking with current/last
guest restoration matching `VM_Call`, forced unload during
recovery with call levels cleared for survivors, running
guest free refusal, symbol loading from `.map` text
(code segment only, developer-gated), and transcript hook
values for load, free, call enter and exit, and traps.
Call frames zero-pad unused arguments. DLL guests stay a
named cut. The guest hosts still own their modules
directly; routing them through the registry is wiring.

Console completion (`rust/runtime/src/completion.rs`):
`Field_AutoComplete` as a pure function over field text,
command and cvar registries, registered argument kinds,
and caller-supplied file, key, and player candidates.
Preserved behavior: case-insensitive prefix match, shortest
common prefix, trailing space on a unique match, `]field`
echo with match list, cvar values in the list, compound
commands after `;`, autochat backslash insertion, config
and cvar argument kinds from the C registrations, foreign
callbacks returned as dispatch values, and player-name tab
cycling with `\0xXX` field escaping. Console presentation
tab wiring is a following leg; candidates for files wait
on E4.2 listing.

Host adapter (`rust/host-web/src/engine_adapter.rs`):
`FrameInput` system events translate to engine events
(keys, text as chars, mouse motion, buttons as
`K_MOUSE1`..`K_MOUSE5`, wheel as press and release), other
host events pass through untouched for their owning
subsystem, fatal faults become `HostRequest::Fatal`, and
exit legs become `HostRequest::Exit`. Pacing stays a value
for native hosts; animation frames pace the browser.

Wiring and deletion slice needs, in order: settle step
legs against live subsystems (console, filesystem after
E4.2, server host, client host) from the host-web entry
point; route the three guest hosts through `VmRegistry`
and re-root the transcript recorder onto its hook values;
wire console tab to `complete` with file candidates from
storage listing; move zone and hunk C callers onto owned
allocations; then delete `common.c`, `vm.c`, and
`vm_rust.c` from the build with transcript behind the E6
harness split. Expected seam deletions are the 43 tagged
E4.3: VM 4 (`idt3_rs_vm_load/free/enter/run`), console,
cvar, command, and command-buffer 36, and token, info, and
pattern 3. Acceptance for that slice stays corpus seeded
playback, qvm-traps, console-chat, config round trip, and
error fault tests, per the E4 ledger.

Flags: journaling, pipe file, CD key file legs, and
harness hooks in `common.c` have no beside-product values
yet beyond named legs; journal and pipe settle with E4.2
storage, CD key stays a named cut, harness clock and seed
facts arrive through `StepFacts` and init legs. Startup
variable and command-line parsing legs are named in order
but their parsers stay with the console and cvar wiring.

Evidence, 2026-12-25 in this worktree: runtime tests 98
plus 10 plus 26 pass, 1 ignored; host-web tests 36 pass;
clippy clean for both crates with warnings denied;
host-web checks for wasm32-unknown-unknown; guardrails
source ok at 320 seams, 109 retired; sanity quick clean.
No product build change, so no screenshots.

## E4.5 sound and codec wiring beside C bodies

The E3 codec legs now settle the product paths beside the C
bodies, which stay in the build until Ryan's deletion verdict.

Sound bank and background track: Ogg Vorbis and Ogg Opus files
decode in Rust. The sound-bank leg reads the file and installs
decoded PCM through idt3_rs_snd_install_encoded; the background
track opens through idt3_rs_snd_bg_open_encoded and serves PCM
through idt3_rs_snd_bg_read. The background decode is whole-file
into owned PCM for now; a streaming packet window is a later
optimization, named here so the memory shape is not a surprise.
snd_codec_ogg.c and snd_codec_opus.c are unreachable from these
paths and deletion-ready pending the verdict, with libvorbis,
libogg, libopus, and opusfile leaving with them.

JPEG: screenshot save and the AVI frame encode leg now encode in
Rust through the formats crate and settle bytes through the
existing write leg. tr_image_jpg.c is unreachable from these
paths and deletion-ready pending the verdict. The AVI container
writer session is the named remainder: the Rust AviWriter exists
from E3, but open, close, audio, and header file legs are still
owned by retained commands and sound, and no shared session
handle crosses the renderer, sound, and command hosts yet.
cl_avi.c therefore stays reachable and is not deletion-ready.

VoIP: the Rust client parses svc_voipOpus into a voice effect
replacing the skip, and writes clc_voipOpus from a queued voice
packet with the C target and spatial rules. The binder settles
receive through the audio VoipReceive leg into raw-sample
playback, and capture through the VoipCapture leg fed by the
retained capture device. The demo fake-message voice leg is a
named remainder; it is host settlement of the same packet value.
Capture settings facts (attacker, crosshair) are approximated
from cvars until the client host owns them.

Mumble: values compute in Rust and publish through the retained
shared-memory writer beside the host values offer in the JS
shell, off until a listener registers, with the suppression flag
when a listener is present. libmumblelink deletion waits for the
host offer to become the product path.

Audio host values: the JS shell gains AudioWorklet output with a
ring and underrun counting, capture arrivals queued as values
with drain, and a latency measurement method: queued frames over
sample rate plus baseLatency plus outputLatency. No latency
budget is set; Ryan sets it at the flip with measured numbers.
The shell is beside the product entry, not yet the product
entry.

Size, report-only: product wasm 3,021,547 to 2,962,906 bytes,
net minus 58,641 with the C codec libraries still in the build
and the Rust Vorbis, Opus, and JPEG legs now linked; the C codec
bodies became unreachable and linker garbage collection already
reclaims part of their weight. JS unchanged at 228,166 bytes.
Deletion diff method, recorded for the verdict: same build
shape before and after a deletion diff removing snd_codec_ogg,
snd_codec_opus, libvorbis, libogg, libopus, opusfile,
tr_image_jpg and its JPEG encoder subset, and the duplicate
libmumblelink cmake entry, reporting wasm and JS sizes. No size
budget is set, so these numbers gate nothing.

Evidence: product build green; sound check pass with negative
tests (180 lines, 10 sections, 60 of 60 real wavs mixed, 0
differences, silent-mixer stub caught 10 of 10, faults 20 of
20); seeded playback pass (10 samples, 2943 sound events, ledger
diff 0, 10 screenshot pairs identical); client, audio, and
formats tests pass including the new VoIP packet test; node host
tests 6 pass; guardrails source ok at 326 seams, 15
feature-gated, 109 retired, target host imports 80 with 56 gl;
sanity quick clean. Six binder warnings for now-unused C JPEG
extern declarations remain until the deletion slice removes the
declarations with the bodies.

## E4.4 SDL exit wiring beside SDL bodies

Ryan held sound deletions with the SDL verdict, so this
slice wires beside the bodies and deletes nothing from the
build. SDL and sound codec C stay reachable until the
combined verdict below.

Browser host legs (`web/host.js` `attachBrowserHost`):
keyboard by physical code to engine key numbers with layout
text separate, mouse relative motion, buttons in K_MOUSE
order, wheel whole steps with remainder, pointer lock and
fullscreen outcomes as values, resize and device pixel
ratio with the host owning the backing store, focus and
visibility with hidden time reported once, standard-layout
gamepad snapshots with non-standard counts and rumble,
drag-drop whole-file acceptance at 64 MiB with rejection
reasons, clipboard read and write by request id, cursor,
title, and IME composition through a hidden text surface,
and WebGL2 context creation, capabilities, loss, and
restore. Arrivals queue bounded with dropped counting and
synthesized key and button releases, mirroring the Rust
EventQueue; drain returns the FrameInput shape. One
contract gap is named: there is no GL creation-failure
variant, so refused creation queues GlContextLost and the
executor resolves false until the flip decides the variant.

Key state single owner: Rust client input owns bindings,
down state, and catcher. Config bindings seed into Rust at
CL_Init, bind, unbind, unbindall, bindlist, and
Key_WriteBindings route through command kind 55 to the Rust
owner, and retained keys[] plus keyCatchers mirror for trap
readers. The duplicate retained copy is named for deletion
in the combined verdict; trap readers that run under a Rust
frame still read the mirror, which is the blocker for
deleting it before the shim internalizes at E4.6.

Gamma is render postprocess values
(`gamma_postprocess`: exponent, intensity, enabled) for the
final shader pass, since WebGL has no gamma ramp. The ramp
table remains for screenshot correction and native hosts.
Brightness evidence at flip still needs a left and right
screenshot pair at a non-neutral r_gamma; this slice does
not claim it.

Deletion readiness per SDL file:
- sdl_input.c (1364 lines): browser legs cover keyboard,
  text, mouse, wheel, gamepad, drop, focus, and visibility.
  Blockers: product entry still Emscripten main loop, key
  delivery still enters through retained routing, protocol
  URI drop handling and vid-restart-on-resize legs need
  host settlement.
- sdl_glimp.c (1225 lines): context creation, capabilities,
  loss, resize, fullscreen, and pointer lock legs exist in
  the shell. Blockers: GL import module wiring, mode list
  and r_mode settlement, swap as Present at the host entry.
- sdl_snd.c (440 lines): AudioWorklet output and capture
  legs landed at E4.5 beside it. Blocker: product entry
  and DMA position shape settlement in the sound host.
- sdl_gamma.c (85 lines): postprocess values exist.
  Blocker: final-pass shader wiring and brightness
  screenshot evidence at non-neutral gamma.

Combined verdict package, held for Ryan: delete
sdl_input.c, sdl_glimp.c, sdl_snd.c, and sdl_gamma.c from
the build with the E4.5 sound deletions (snd_codec_ogg.c,
snd_codec_opus.c with libvorbis, libogg, libopus, and
opusfile, tr_image_jpg.c with the JPEG encoder subset, and
the duplicate libmumblelink cmake entry). cl_avi.c stays
until the AVI writer session handle lands. Deletion diff
method: same build shape before and after, wasm and JS
sizes reported, menu and seeded evidence rerun, SDL and
codec strings absent from the artifact.

Evidence: product build green, wasm 2,968,804 bytes and JS
228,166 bytes report-only; menu smoke pass, non-black
fraction 0.087, screenshot docs/images/e4-sdl-menu.jpg;
node host tests 24 pass including 18 input and window
fake-target tests; client, runtime, and render tests pass;
seeded playback pass, two runs, 10 samples, 2943 sound
events each, ledger diff 0, screenshots identical;
guardrails source ok at 326 seams, 109 retired; sanity
quick clean after formatting.

## E4.6 shim internalization beside C bodies

Ryan verdict: combined SDL and sound deletions hold until
E4.6 shims. This slice internalizes beside the C bodies and
deletes nothing from the build. Seam count stays 326; no
crossing was added or deleted.

Trap readers off the retained key mirror, product-wired.
UI traps 10, 11, 34, 35, 36, and 39 and cgame traps 60,
61, and 63 answer from the Rust input owner and
`command_argv`; the shim seeds argv before the UI
console-command call so UI_ARGC and UI_ARGV read current
values. The retained `keys[]` copy is now write-only from
Rust: the binder diffs bindings each answer and settles
changes through service 110, clear-states zeroes the
mirror down and repeat copy through service 111 without
re-entering key routing, and bind, unbind, and unbindall
no longer write the mirror in the shim. Retained key
routing still reads the mirror, so the mirror itself
deletes with the combined SDL verdict, not here. Cgame
trap 62 keeps its retained setcatcher leg, because
Key_ClearStates re-enters CL_KeyEvent.

Retained service handler bodies, named and pinned.
`runtime::shim` carries the settlement table for every UI
and cgame service trap the retained handler still
answers: cvars, filesystem, renderer, collision, sound,
cinematics, host clock and clipboard, client state, arena
accounting, browser cache, PC parser, and platform math.
Coverage tests pin both tables to the dispatch
classification, so a service trap cannot lose its owner
silently. Math traps settle through injected platform
facts at deletion, like the server trap facts, so guest
float bits match the C libm exactly; the beside trig
values are not the guest path.

Cinematic renderer crossings, direct sharing shape.
`CinQueue` in `runtime::shim` is the provisional-handle
queue as a Rust value: ring of 64, base 100, pending
plays with extents, flush refusal under a live Rust frame
or a running flush, resolve to player handles, failed
plays refuse, close-all clears. The three
`idt3_c_ref_cin_*` crossings stay in this slice. The flip
gives the binder renderer handle and the client host one
shared queue instance and deletes the crossings and the C
queue in `cl_rust.c`; no interior-mutable static is
involved, and the player borrow rules do not change.

AVI writer session handle across hosts. `AviSession` in
`runtime::shim` wraps the formats writer behind a
generation-stamped handle the command, renderer, and
sound hosts share: open, video, audio, and close settle
file legs as values in C order, rollover closes and
reopens under the suffixed name dropping the triggering
frame, a stale generation refuses, and the frame-count
line keeps C wording. `cl_avi.c` stays reachable in this
slice. Flag: the C audio capture buffer is a static that
survives close and reopen, while the Rust writer buffers
per session; the flip must decide whether that residue is
behavior or accident, with a seeded AVI comparison.

`q_math.c` and `q_shared.c` deleting slice, named and
landed beside. Linker-map audit: 34 symbols survive in
the product link. `SHARED_SURVIVORS` in `runtime::shim`
names each with its deleting slice: shim, botlib, E4.2
files, E4.3 common, or already Rust-owned with the C body
as differential reference. The pure values land beside
the C bodies in `shim::shared` with C quirks preserved,
including suffix extension comparison, strtod-shaped
number judgment, the 64-byte truncate elision, and
vectoangles pitch sign. Guest QVM sources compile their
own copies; that is guest code, not engine code, and
stays. `Com_sprintf` and `va` delete at E4.3 with common
formatting; no beside value pretends to replace them.

Deletion readiness for the combined SDL and sound
package, updated: the E4.4 and E4.5 blockers stand as
recorded there (product entry, GL import wiring, DMA
position shape, gamma final-pass wiring with brightness
evidence, Mumble host offer as product path). This slice
removes the key-mirror trap-reader blocker and lands the
AVI session handle and cinematic queue shapes the
deletion diff wires. `cl_avi.c` joins the package only
when the session wiring lands in the same diff; until
then it stays, as E4.5 recorded.

Evidence, all 2026-12-25 in this worktree. Product build
green; wasm 2,972,036 bytes (net +3,232 against the E4.4
2,968,804, size report-only), JS 228,166 bytes unchanged.
Menu smoke pass, non-black fraction 0.102. Seeded
playback pass: two runs, 10 state samples, 2943 sound
events each, ledger diff 0, screenshot pairs identical.
Renderer scenes with negative tests: 56 scenes drawn
twice identical to the bit and every injected fault
noticed, but 0 of 56 golden pictures match. That failure
is pre-existing at the E4.4 tip: one scene rerun on a
clean ce04f2c build fails with identical numbers
(aggressor-hall mean 1.83, 4.69 percent off), so this
slice neither caused nor fixed it; golden refresh is a
separate decision, not a silent re-record here. Runtime
tests 106 pass, 1 ignored, including 8 new shim tests;
client tests 38 pass; clippy clean for both crates with
warnings denied. Guardrails source ok at 326 seams, 109
retired. Guardrails artifact reports the two known
items: unused C JPEG and capture seam declarations from
E4.5 and a missing reference map; host imports 444, size
report matches the build. Sanity quick clean.

## Renderer goldens side by side (2026-12-26)

Stored golden left, current render right. The golden is the 64x48 picture in `harness/checks/renderer-scenes/golden.json`, upscaled with nearest neighbor. The current render is the 640x480 product screenshot at this branch tip, downscaled for the representative sheet and reduced to 64x48 for the contact sheets. Goldens were not refreshed; that remains a separate decision.

Classification: localized structural difference, not a uniform shift and not scene geometry. Current screenshots carry console notify text in the top band (screenshot and harness scene lines) that the stored goldens do not. Origin traced 2026-12-26: commit ea69183 (E2 wiring) made the cl_rust.c CL_ConsolePrint shim queue every print into Rust ConsoleUi without the cl_noprint early return C CL_ConsolePrint had at cl_console.c:462, and the scene check sets cl_noprint 1, so prints the goldens never saw now enter notify. The visible lines are the previous scene's Wrote screenshots line, the HARNESS_SCENE line, and the current Wrote line, with map-change prints such as UnnamedPlayer entered the game on first scenes of a map. Excluding the top 6 of 48 reduced rows, every scene has 0.00 percent of cells off by more than 8. The scene content below the notify band matches the goldens within tolerance.

![Representative scenes, golden left and current right](images/renderer-goldens-sbs-representative.jpg)

All 56 scenes, golden left and current right, in four contact sheets:

![Scenes 1 to 14](images/renderer-goldens-sbs-1.jpg)

![Scenes 15 to 28](images/renderer-goldens-sbs-2.jpg)

![Scenes 29 to 42](images/renderer-goldens-sbs-3.jpg)

![Scenes 43 to 56](images/renderer-goldens-sbs-4.jpg)

Diff statistics at 64x48. Mean is mean absolute channel delta, max is the largest channel delta in any cell, and the percent column is cells whose worst channel differs by more than 8, the check tolerance threshold. Signed means are current minus golden per channel and are positive throughout because the added notify text is light on darker scenes.

| Scene | Mean | Max | Cells > 8 | Signed R/G/B |
|---|---:|---:|---:|---|
| aggressor-bridge | 1.76 | 97 | 5.14% | +1.64/+1.73/+1.91 |
| aggressor-corner | 1.69 | 88 | 5.05% | +1.58/+1.66/+1.83 |
| aggressor-fight | 1.69 | 97 | 4.75% | +1.61/+1.69/+1.76 |
| aggressor-gallery | 1.88 | 99 | 5.14% | +1.81/+1.85/+1.98 |
| aggressor-hall | 1.79 | 98 | 4.69% | +1.70/+1.83/+1.83 |
| aggressor-ledge | 1.83 | 96 | 5.05% | +1.72/+1.80/+1.97 |
| aggressor-lower | 1.97 | 99 | 5.14% | +1.91/+1.96/+2.03 |
| aggressor-passage | 1.87 | 99 | 5.11% | +1.76/+1.89/+1.96 |
| aggressor-pit | 1.76 | 97 | 4.92% | +1.69/+1.73/+1.86 |
| aggressor-roof | 1.41 | 88 | 4.85% | +1.21/+1.39/+1.63 |
| aggressor-teleporter | 2.00 | 95 | 5.57% | +1.85/+2.04/+2.11 |
| beam | 0.72 | 65 | 3.68% | +0.42/+0.69/+1.01 |
| beams | 1.59 | 95 | 4.04% | +1.58/+1.62/+1.57 |
| curve | 0.48 | 61 | 3.55% | +0.13/+0.38/+0.82 |
| deform | 0.50 | 39 | 2.96% | +0.43/+0.50/+0.57 |
| deform-aside | 0.90 | 90 | 4.33% | +0.85/+0.85/+0.96 |
| deform-later | 0.53 | 39 | 3.22% | +0.45/+0.52/+0.60 |
| detail-levels | 0.60 | 52 | 4.33% | +0.22/+0.61/+0.86 |
| explosions | 1.61 | 95 | 4.20% | +1.59/+1.63/+1.60 |
| flares | 0.48 | 46 | 2.96% | +0.40/+0.46/+0.58 |
| fog-above | 0.67 | 55 | 3.94% | +0.47/+0.69/+0.85 |
| fog-inside | 0.81 | 62 | 4.17% | +1.04/+0.82/+0.58 |
| health-bubbles | 0.73 | 46 | 3.84% | +0.67/+0.73/+0.77 |
| items | 0.63 | 46 | 3.32% | +0.58/+0.63/+0.68 |
| lightmap | 1.00 | 69 | 4.13% | +0.75/+0.98/+1.25 |
| lights | 1.07 | 82 | 3.84% | +0.89/+1.05/+1.25 |
| marks | 1.21 | 87 | 4.07% | +1.01/+1.22/+1.39 |
| material | 0.53 | 42 | 3.39% | +0.46/+0.53/+0.60 |
| material-later | 0.56 | 42 | 3.52% | +0.48/+0.56/+0.63 |
| menu-model | 0.59 | 41 | 3.45% | +0.51/+0.58/+0.67 |
| mirror | 0.56 | 40 | 3.19% | +0.50/+0.56/+0.61 |
| no-material | 0.56 | 41 | 3.26% | +0.48/+0.55/+0.63 |
| oa_shouse-armor | 1.74 | 84 | 5.01% | +1.70/+1.73/+1.79 |
| oa_shouse-east | 1.94 | 102 | 5.08% | +1.89/+1.93/+2.00 |
| oa_shouse-inside | 1.98 | 99 | 5.11% | +1.94/+1.98/+2.00 |
| oa_shouse-lava | 1.88 | 100 | 5.14% | +1.81/+1.87/+1.95 |
| oa_shouse-overview | 1.92 | 99 | 5.01% | +1.83/+1.90/+2.02 |
| oa_shouse-rocket | 1.94 | 99 | 5.08% | +1.88/+1.93/+2.02 |
| oa_shouse-stairs | 1.94 | 100 | 5.14% | +1.84/+1.94/+2.05 |
| oa_shouse-top | 1.91 | 100 | 4.95% | +1.86/+1.91/+1.97 |
| oa_shouse-wall | 1.94 | 101 | 5.08% | +1.88/+1.92/+2.01 |
| oa_shouse-yard | 1.93 | 101 | 5.31% | +1.85/+1.91/+2.04 |
| players | 0.56 | 53 | 3.35% | +0.31/+0.57/+0.75 |
| polys | 0.38 | 38 | 2.54% | +0.28/+0.35/+0.46 |
| portal-far | 0.43 | 44 | 2.96% | +0.30/+0.40/+0.56 |
| portal-near | 0.67 | 59 | 3.39% | +0.64/+0.68/+0.68 |
| portal-spinning | 0.77 | 59 | 4.07% | +0.73/+0.78/+0.78 |
| portal-turned | 0.73 | 59 | 3.81% | +0.69/+0.74/+0.74 |
| powerup-shells | 0.64 | 53 | 4.00% | +0.35/+0.65/+0.86 |
| rail-rings | 1.58 | 95 | 4.23% | +1.57/+1.61/+1.56 |
| sky-box | 0.23 | 45 | 0.94% | +0.20/+0.19/+0.07 |
| sky-box-up | 0.73 | 45 | 3.97% | +0.79/+0.81/+0.56 |
| sky-clouds | 1.17 | 74 | 4.43% | +1.30/+1.25/+0.97 |
| terrain | 1.22 | 83 | 4.10% | +1.31/+1.28/+1.07 |
| vertex-light | 0.79 | 81 | 4.17% | +0.28/+0.81/+1.18 |
| view-weapon | 0.70 | 47 | 3.81% | +0.61/+0.71/+0.76 |

### cl_noprint gate restored

Ryan approved restoring the gate over refreshing goldens or
suppressing notify in the harness. `CL_ConsolePrint` in
`cl_rust.c` now returns early when `cl_noprint` is set,
faithful to `cl_console.c:462`. The renderer-scenes check
gained `--noprint-negative`: a `cl_noprint 0` draw must
differ from golden on most scenes, proving notify still
shows when the gate is off.

Evidence: product build green, wasm 2,972,061 bytes
report-only. Renderer scenes drawn twice, 56 of 56
identical to the bit, golden pictures 56 of 56 match.
Negative: `cl_noprint 0` differs on 56 of 56 scenes.
Menu smoke pass, non-black fraction 0.104. Seeded
playback pass, samples identical. Guardrails source ok,
326 seams, 109 retired. Sanity quick clean. Goldens were
not refreshed; they match again because the overlay is
gone.

### Host-entry flip slice: sound and JPEG deletions, SDL held by entry

Ryan verdict 2026-12-26: delete the combined SDL and sound
package in the host entry flip. This slice merged origin/main
(botlib M5, perf PRs 28/30/31/32; one union conflict in
binder client_host, mirrored bindings plus configstring
generation both kept) and landed the deletions that are ready
without faking the flip.

Deleted from the product build, source retained:
snd_codec_ogg.c and snd_codec_opus.c with libvorbis, libogg,
libopus, and opusfile; tr_image_jpg.c with the JPEG encoder
subset (C-renderer baseline still builds both); the duplicate
libmumblelink.c cmake append; the idt3_c_ref_save_jpeg and
idt3_c_ref_encode_jpeg seams. Retained VoIP C no longer
creates libopus codecs: Rust audio::voip owns encoder and
decoder state, retained fields are opaque, and the dead
retained capture encode leg is removed. Retired entries
109 to 112, seams 327 to 325 after the merge.

Not deleted, blockers named: sdl_input.c, sdl_glimp.c,
sdl_snd.c, sdl_gamma.c, and cl_avi.c. Product entry is still
the Emscripten main loop and SDL still provides the actual
input, GL context, and audio device in the shipped product;
the host-web legs are beside the product, not its entry.
Deleting SDL now would stub input, context, and sound rather
than flip them. The flip still needs engine step wiring
(E4.3 legs settled live), files/storage (E4.2 backend choice
still Ryan's), GL import module wiring with swap as Present,
DMA position shape, gamma final-pass wiring with a brightness
screenshot pair at non-neutral r_gamma, Mumble host offer as
product path, and AVI session wiring with a seeded AVI
comparison for the audio residue decision.

Evidence, same build shape before and after the deletions on
the merged tree: wasm 3,300,361 to 3,281,259 bytes
(-19,102), JS 228,166 unchanged, report-only. Artifact
strings: snd_codec_ogg, snd_codec_opus, tr_image_jpg,
libvorbis, opusfile, jpeg-9f all absent; SDL strings remain,
as expected until entry flips. Menu smoke pass, non-black
fraction 0.096, side by side in
docs/images/host-flip-menu-sbs.jpg (left E4.4 menu, right
after deletions). Seeded playback pass, samples identical.
Renderer scenes drawn twice 56 of 56 identical, golden
pictures 56 of 56 match. Sound check pass with negative
tests. Picture brightness check pass. Guardrails source ok,
325 seams, 112 retired. Sanity quick clean.

### E4.2 files and storage internalization beside files.c

Ryan verdict 2026-12-26: OPFS for both classes,
revisitable behind the contract interface, which is
permanent surface and not seam debt. A native refactor
later implements the same requests over a directory and
the engine does not change. Pack bytes are checksum-keyed
cache with eviction acceptable. User state gets explicit
flush and write-temp-rename atomicity for config and
saves. Persist denial is a console capability fact.
Demos stream during recording into a browser download on
completion and are not retained in OPFS; playback reads a
user-supplied file. Flag: whether an import-into-storage
step for supplied demos exists later is an open decision;
today bytes go straight to the engine.

Legs landed beside the product. `web/host.js` gains one
storage executor over two backends: OPFS
(`createOpfsStorageHost`, packs/ and user/ under one
origin-private root, temp-sibling rename for whole-blob
writes, append by seek-to-end, flush as writable close,
quota and persist from `navigator.storage`) and an
in-memory backend (`createMemoryStorageHost`) with the
same semantics, which is the harness seeding and readback
path through the same requests. Fetch checks the pack
cache first, streams progress as latest-per-id state,
cancels through AbortController including cancel before
the fetch starts, and reports HttpStatus, Network, and
Cancelled as values. Listing is bytewise exact case.
Path escape (`..`, `::`) is Denied. `attachBrowserHost`
executes Storage and CancelStorage requests, drains
completions and progress as FrameInput legs, and queues
the StoragePersistence fact. Demo legs:
`createDemoDownloadSink` streams chunks to a download on
finish, `readSuppliedDemo` reads the user file.

Rust policy values land in `vfs::storage`: per-path class
and write rule (packs cache, config and saves atomic
replace with flush on completion, demos download, the
rest append with flush point), checksum pack cache key,
home-before-base search order, bytewise listing sort.
Contract wording in host-web records the verdict.

`files.c` is not deleted in this slice. It is not ready:
product entry is still the Emscripten main loop, C callers
still take synchronous FS handles, and the binder
filesystem crossings still settle through it. Deleting it
now would stub file access rather than flip it. It
deletes with the host entry flip, when engine step wiring
settles storage completions as step inputs and the search
path and handle legs above become the product path. No
seam was added or deleted.

Evidence: Node host tests 32 pass, including the same
storage suite against memory and fake-OPFS backends
(atomic replace roundtrip, append and flush, bytewise
listing, escape denial, quota, delete), pack fetch with
progress then cache hit, missing-pak HttpStatus, cancel
as Cancelled, quota refusal with sizes, persist denial
fact, demo download and supplied readback, and browser
host drain of completions. That is the cache roundtrip
and missing-pak evidence feasible beside the product; a
staged-server missing-pak download in the shipped page
still needs the entry flip. VFS and host-web Rust tests
pass, fmt clean.
Product evidence on this tree: build green, wasm
3,281,259 bytes and JS 228,166 report-only, unchanged
from the flip slice because the legs are beside the
product. Menu smoke pass, non-black fraction 0.096.
Seeded playback pass, samples identical. Renderer scenes
pass with negative tests. Sound check pass with negative
tests. Guardrails source ok, 325 seams, 112 retired,
target imports 80 with 56 gl. Sanity quick clean.

### E4.3 wiring beside C bodies

Legs settle live in `rust/runtime/src/engine_wiring.rs`:
`EngineWiring` owns EngineStep, VmRegistry, completion
registry, and arena token table. Init, step, and shutdown
legs settle in order against a `Subsystems` settlement; a
leg fault becomes a fault value with recovery legs settled
(forced VM unload through the registry), no longjmp crosses
a Rust frame, pacing stays a wait value. Guest load, call,
trap, free, and transcript drain route through VmRegistry.
Console tab completion takes file candidates from the E4.2
storage listing (bytewise exact case, directory and
extension filtered). Zone and hunk tokens own their bytes
in the token table with double-free refusal and free-by-tag.
Host-web `settle_frame` composes FrameInput translation,
wiring settlement, and host requests.

`common.c`, `vm.c`, and `vm_rust.c` are not deleted: product
entry is still the Emscripten main loop, C callers still take
synchronous pointers and handles, and transcript re-rooting
waits on the E6 harness split. They delete with the host
entry flip. No seam added or deleted (325 seams, 112
retired).

Evidence: runtime tests 110 plus 10 plus 26 pass, host-web
36 pass, clippy clean with warnings denied, console-chat
check pass (13,761 lines, 0 differences, negative tests
caught), guardrails source ok, sanity quick clean. Product
build, menu, seeded, scenes, and sound evidence could not
rerun in this environment: emsdk is not installed here
(`emcmake not found`), so those legs rest on the E4.2 tree
evidence until the entry flip reruns them.

### Host-entry flip legs beside SDL

Environment correction: emsdk 6.0.12 is installed at
`~/workspace/emsdk`; sourcing `emsdk_env.sh` puts emcc and
emcmake on PATH. The E4.3 note that emsdk was missing was
wrong, and this slice reran product evidence on this tree.

Legs landed beside the product in `web/host.js`. The GL
import module (`createGlImportModule`) provides exactly
the 56 `gl.*` names in the target allowlist, C-shaped with
integer handle tables per kind and pointers into module
memory, over the WebGL2 context the browser host created.
Swap is Present: the executor counts presents and the
browser composites, with no SDL_GL_SwapWindow and no
glFinish. DMA position shape: the AudioWorklet reports
played frames, and `dmaPosition` folds them into the ring
as dma_pos in samples (frames times channels), the exact
`SNDDMA_GetDMAPos` shape the mixer clock takes. Gamma
final pass (`createGammaFinalPass`) applies
pow(color, exponent) times intensity in shader over the
scene texture, values mirroring `render::gamma_postprocess`,
skipping the draw at neutral; this replaces `sdl_gamma.c`
at flip. Mumble host offer is the product path shape:
`MumbleValues` requests settle through the browser host
offer, off until an embedder listener registers, with the
VoIP suppression fact on the offer. AVI session wiring:
seeded session legs assembled as a file equal direct
`AviWriter` bytes over 30 deterministic frames, and the
audio residue decision is per-session buffering: leftover
PCM below one frame at close is dropped, not carried into
the next session as the C static buffer did.

Brightness evidence: menu pair at r_gamma 1.0 and 1.6 in
`docs/images/flip-gamma-pair.jpg`, mean luminance 12.01 to
33.54. The shipped product still applies gamma through
pictures; the pair pins direction and magnitude the final
pass must reproduce at flip.

Deletion readiness: sdl_gamma.c ready once the final pass
settles live at entry; cl_avi.c ready once session legs
settle through storage at entry, residue decided above.
sdl_input.c, sdl_glimp.c, and sdl_snd.c still delete only
with product entry itself: input delivery, GL context
creation, and audio device open must become the host legs
above instead of SDL, in the same diff that flips entry.
No seam added or deleted (325 seams, 112 retired).

Evidence on this tree: product build green, wasm
3,281,264 bytes and JS 228,166 report-only. Menu smoke
pass, non-black fraction 0.096. Seeded playback pass,
10 samples, screenshot pairs identical. Renderer scenes
56 of 56 identical, goldens 56 of 56. Sound check pass,
180 lines, 0 differences. Node host tests 35 pass,
including allowlist-exact GL imports, DMA folding, gamma
neutral skip. Runtime AVI tests pass including seeded
comparison. Guardrails source ok, target imports 80 with
56 gl. Sanity quick clean.

### Host entry beside, sdl_gamma.c deleted

Full entry flip is not coherent in one diff today, and this
slice does not claim it. The shipped product still enters
through the Emscripten main loop in sys_main.c, SDL still
provides input, GL context, and audio device, and retained
C shims still compose client, server, renderer, and sound
hosts through the binder. Deleting sdl_input.c,
sdl_glimp.c, sdl_snd.c, cl_avi.c, files.c, common.c, vm.c,
or vm_rust.c now would stub live behavior or break the
link. Exact remaining blockers: compose render, audio,
client, server, vfs, and bots into the raw module (today
host-web depends only on runtime; binder composes the
rest); encode FrameInput and HostRequest across the JS
boundary beyond key queue and step counts; settle storage
completions, GL imports, DMA position, AVI session legs,
and Mumble offer live in that composition; internalize
retained shims (cl_rust.c, cl_retained.c, snd_rust.c,
tr_rust.c, sv_rust.c, net_retained.c, sys and q_shared
and q_math survivors); split harness C out of release;
resolve C botlib, kept per Ryan with escape hatch, which
cannot join a raw wasm32-unknown-unknown module as C.
Binder remainder is therefore not only botlib plus
harness yet: 325 seams stand, named by deleting slice in
binder/seams.toml.

What landed: raw entry beside the product.
idt3_engine_step in host-web settles init legs on first
call, then drains queued host events as FrameInput and
settles one engine step through EngineWiring, with
idt3_engine_requests and idt3_engine_rest reporting host
requests and non-system events for owning subsystems.
web/host.js loadHost exposes stepEngine, engineRequests,
and engineRest. Subsystem settlement is still unit
settlement, named in the export docs; this proves entry,
input delivery, and step ordering, not a flipped product.
host_web.wasm is 60,339 bytes report-only, imports
nothing, Node host tests 36 pass including raw entry step.

Deletion landed: sdl_gamma.c left the product build,
source retained, C-renderer baseline still builds it.
WebGL has no hardware gamma ramp; the binder gamma leg
settles as no-op in tr_rust.c, gamma stays software in
render::Brightness with the gamma final pass at entry.
Retired entries 112 to 113, seams unchanged 325.
Artifact strings sdl_gamma, GLimp_SetGamma, and
SDL_SetWindowGammaRamp absent; SDL and Emscripten strings
remain, as expected until entry flips.

Evidence: product build green, wasm 3,281,264 to
3,280,630 bytes (-634), JS 228,166 unchanged,
report-only. Menu smoke pass, non-black fraction 0.096,
side by side in docs/images/entry-flip-menu-sbs.jpg
(left E4.4 menu, right after gamma deletion). Seeded
playback pass, 10 samples, 2943 sound events, ledger
diff 0, screenshot pairs identical. Renderer scenes
56 of 56 identical, goldens 56 of 56. Sound check pass,
180 lines, 0 differences. Guardrails source ok, 325
seams, 113 retired, target imports 80 with 56 gl.
Sanity quick clean.

### Composition into the raw module

The raw host-web module now composes every subsystem, not
runtime alone. Runtime depends on audio, render, and bots
beside client, server, vfs, collision, qvm, script,
formats, netcode, and abi, and re-exports the subsystem
crates so host-web keeps depending only on runtime:
host to runtime to every subsystem. EngineComposition in
rust/host-web/src/composition.rs owns EngineWiring, the
renderer over a Gpu, the audio mixer and DMA ring,
ClientCore input, the server domain and clocks, VFS
mounts, the Rust BotLibInstance, the Mumble link, the
storage pending table, and the AVI session host.

Settlement is live, not unit settlement. Host events
settle before engine legs: resize syncs canvas and
renderer config, GL context created opens the real
Renderer over imported gl functions, context lost shuts
it down, audio opened enables the mixer session, audio
closed suspends it, key, mouse, wheel, and controller
legs settle into ClientCore input, dropped files enter
the storage cache. Engine init and step legs settle
through EngineWiring and advance server and client msec
totals and server clocks. The mixer paints the DMA ring
from the host DMA position (idt3_note_dma, samples, the
SNDDMA_GetDMAPos shape) and painted frames submit as
SubmitAudio, one 1024-frame chunk per step, with AVI PCM
riding the same painted bytes while recording. The
renderer begins and ends the frame; end-frame swap is
Present, and gamma values cross as a Gamma host request
for the final pass. Mumble values cross as a
MumbleValues request when the link is enabled. Storage
completions settle by request id: fetched bytes enter
the file cache, pack-cache completions record an
unpacked VFS mount by name, write and append completions
update the cache only after completion so a quota
refusal cannot fake a config. AVI create, append,
header rewrite, close, and print legs settle to storage
write, append, spliced whole-blob write, flush, and log
requests.

FrameInput and HostRequest cross the JS boundary whole.
rust/host-web/src/wire.rs and the web/host.js mirror
encode little-endian, tag-prefixed, length-prefixed
values under magic IDT3 version 1; tags are append-only
and unknown tags, bad magic, truncation, and trailing
bytes refuse loudly. idt3_queue_frame settles one
encoded frame, idt3_take_requests and idt3_requests_ptr
return encoded requests, loadHost exposes queueFrame,
takeRequests, noteDma, and setGlImports. The GL leg is
rust/host-web/src/gl_imports.rs: Gpu over imported gl
functions, adapted from the binder GL leg. Four Gpu
methods have no import because the renderer body never
calls them today (color_mask, uniform_2f, uniform_1fv,
disable_vertex_attrib); they are recorded no-ops and
adding their imports is an allowlist decision if a
renderer leg starts calling them. The shell GL table
binds late through setGlImports because it needs the
instance memory; until bound, calls are counted no-ops.

C botlib shape, named: the escape hatch kept by Ryan
cannot join the raw wasm32-unknown-unknown module as C.
Composition carries BotlibSelection; Rust is the raw
module selection, and selecting C faults at server init
with that message rather than silently substituting
Rust. The shipped Emscripten product keeps the C escape
hatch until the entry flip decision: drop the hatch in
the raw product, keep a second Emscripten build for it,
or delete C botlib by verdict. That decision is Ryan's
at flip, not made here.

Evidence: host-web wasm builds at 687,899 bytes
report-only, up from 60,339 with runtime alone, and
imports 53 gl functions, every one inside the 80-name
target allowlist (56 gl plus 24 host), none outside it;
three allowlisted gl names and all host-group names are
not imported yet because those legs cross as requests,
not imports. Rust host-web and runtime tests pass,
including composition live settlement, storage
completion cache and pack mount, C botlib fault, and
wire round-trip of every leg. Clippy clean with warnings
denied. Node host tests 38 pass, including queueFrame
settling GL, audio, key, mouse, controller, storage,
and random legs and takeRequests decoding Present,
Gamma, and a 2048-sample SubmitAudio chunk. Product
build green, wasm 3,280,630 bytes and JS 228,166
unchanged, report-only. Menu smoke pass, non-black
fraction 0.096. Seeded playback pass, 20 samples,
screenshot pairs identical. Renderer scenes pass with
negative tests. Sound check pass, 180 lines, 0
differences, negative tests caught. Guardrails source
ok, 327 seams (fmod and fmodf declared as contract math
crossings now that runtime composes audio and bots into
the binder), 113 retired, target imports 80 with 56 gl.
Guardrails artifact still reports two pre-existing
gaps in this worktree: idt3_c_client_capture declared
but not imported in this configuration, and
build/reference.map missing. Sanity quick clean.

Exact remainder to entry flip: guest-host composition
(cgame, UI, and game trap dispatch and scene submission
through cgame traps, server game host and bot dispatch,
transcript re-rooting); retained shim internalization
(cl_rust.c, cl_retained.c, snd_rust.c, tr_rust.c,
sv_rust.c, net_retained.c, sys and q_shared and q_math
survivors); pack central-directory parsing into a real
vfs Pack (today the mount records by name with bytes
cache-resident); JPEG encode host leg through formats
(today RGB bytes cross); cinematic host legs; client
effects beyond console and file legs, transport and
fault legs; audio capture into VoIP encode; JS request
settlement for OpenAudioOutput, SubmitAudio,
CloseAudioOutput, SetAudioCapture, Random, and
CloseEndpoint in the flip page; files.c, common.c,
vm.c, and vm_rust.c deletion when storage and guest
lifecycle are the product path; sdl_input.c,
sdl_glimp.c, sdl_snd.c, and cl_avi.c deletion in the
same diff that makes input, GL context, audio device,
and AVI storage host legs in the shipped page; harness
C split out of release; C botlib flip decision above.
The shipped product still enters through Emscripten and
SDL; this slice does not claim the flip.

### Guest-host composition

The raw module now composes the guest hosts, not only
the subsystems. EngineComposition owns a ClientHost
(cgame and UI QVMs, trap dispatch, console, cinematics,
script set) whose retained services are GuestServices:
renderer, composition host, and mixer settled live in
trap order. Scene submission through cgame traps is
real: clear scene, add ref entity (140-byte guest layout
parsed), add poly and polys, add light and additive
light, render scene (368-byte refdef parsed), set
color, draw stretch pic, register model, skin, shader,
shader-no-mip, and font, load world, remap shader,
model bounds, lerp tag, light for point, and entity
token. UI renderer traps normalize onto the same scene
table. Sound traps settle on the mixer bank and voices:
register installs WAV, Ogg Vorbis, and Ogg Opus from
cache and packs through the formats decoders, start,
local, looping, ambient, stop, clear, update entity,
respatialize, and background track values. Filesystem
traps settle on the storage cache and mounted packs
with open, read, write, close, seek, and get-file-list.
Cvar traps settle on the runtime cvar store with the
vmCvar_t guest copy written back. Cinematic traps
settle on the composition player. Math traps settle on
the host series. Collision traps (cgame 18-27, 82-84,
88) and cgame PC traps (64-68) drop loudly with the
bad-trap wording; no composed collision world exists
yet, and the PC set lives on ClientHost for UI
dispatch. Those are named remainders, not silent zeros.

Server game host composition: EngineComposition owns a
ServerHost over CompositionEngine and QvmGame. The
engine services settle filesystem over the synced cache,
packets and netchan transmits queue as values, and bot
traps serve through BotDispatch with an all-Rust seat
assignment over a BotHost built on the server world
view (trace, entity trace, contents, PVS, entity data,
model bounds, client commands captured). The C backend
dispatch still names is a stub: lifecycle fan-out
answers success-shaped zero, traps answer 0 and count.
PC parser traps routed there are the bot dispatch
remainder. Load and call entries exist for cgame
(init, draw), UI (load, call with composition loader),
and game (load, call) reading guest images from cache
or packs.

Pack central-directory parsing is real: storage pack
completions parse the zip directory, mount a vfs Pack
in search order, and keep bytes cache-resident;
read_named settles loose cache first, then pack
candidates through PackedFile supply, stored and
deflated entries alike, with the game-directory prefix
stripped as a second spelling. JPEG encode settles
through formats encode_rgb with the bottom-up flip;
save writes encoded bytes, never raw RGB. Cinematic
host legs are real: play reads RoQ bytes from cache or
packs into the player, run and upload advance it,
frames, audio, and alter-game-state requests settle
into composition values. Audio capture into VoIP
encode is real: capture started begins a generation,
frames downmix to mono and encode opus packets queued
as VoipPacket values, capture ended flushes and ends.

JS request settlement is complete for the named legs:
OpenAudioOutput opens the AudioWorklet output and
queues AudioOutputOpened with granted shape and
latency, SubmitAudio converts i16 to float, submits,
reports underrun growth and DMA position, CloseAudioOutput
closes and queues the outcome, SetAudioCapture starts
and stops getUserMedia capture with arrivals queued as
AudioCaptureFrames i16 values and started and ended
outcomes, Random fills through crypto (chunked at the
65536 cap) into the next drain, and CloseEndpoint
settles through the embedder handler and queues the
closed state, refusing when no handler exists. No
request type resolves false as an other-leg placeholder
any more.

Evidence: host-web Rust tests 43 pass including real
stored-pack mount and PackedFile read, JPEG SOI and EOI,
VoIP capture packet (3 frames), and guest service traps
(cvar register guest copy, scene clear, light, render,
collision loud drop). Runtime tests pass. Clippy clean
with warnings denied, fmt clean. Host-web wasm builds
and imports 53 gl functions, every one inside the
80-name target allowlist, none outside it. Node host
tests 39 pass including audio, capture, random, and
endpoint settlement. Product evidence is recorded with
the commit below.

Exact remainder to entry flip: retained shim
internalization (cl_rust.c, cl_retained.c, snd_rust.c,
tr_rust.c, sv_rust.c, net_retained.c, sys and q_shared
and q_math survivors); collision world composition for
cgame collision traps and in-PVS; cgame PC traps on
the shared script set; bot dispatch PC parser route
off the C stub; client effects beyond console and file
legs, transport and fault legs; background track
streaming into the mixer music leg; files.c, common.c,
vm.c, and vm_rust.c deletion when storage and guest
lifecycle are the product path; sdl_input.c,
sdl_glimp.c, sdl_snd.c, and cl_avi.c deletion in the
same diff that makes input, GL context, audio device,
and AVI storage host legs in the shipped page; harness
C split out of release; C botlib flip decision. The
shipped product still enters through Emscripten and
SDL; this slice does not claim the flip.

## Guest-host composition (2026-12-26, this slice)

The raw module now owns the guest hosts themselves, not just the
subsystems around them. `EngineComposition` owns a
`ClientHost<CallbackTransport, QvmCgame, GuestServices, NoInput>` and a
`ServerHost<CompositionEngine, QvmGame>`; the renderer, mixer, and host
state live inside `GuestServices`, the `RetainedServices` the cgame and
UI trap dispatch settles against. Guest entry points on the composition
read `vm/cgame.qvm`, `vm/ui.qvm`, and `vm/qagame.qvm` through the
storage cache and mounted packs and initialize each guest in the raw
module. The shipped page still enters through the Emscripten main loop;
this slice composes the hosts beside the product, it does not flip
entry.

What settled in this slice:

- **Scene submission through cgame traps.** Clear scene, add entity
  (the 140-byte guest `refEntity_t` layout), add poly and polys
  (24-byte `polyVert_t`), add light and additive light, render scene
  (the 368-byte guest `refdef_t`), set color, draw stretch pic,
  register model, skin, shader, shader-no-mip, and font, load world,
  remap shader, model bounds, lerp tag, light for point, and entity
  token all settle live against the composed renderer. UI renderer
  traps normalize onto the same table. Sound traps settle on the mixer
  bank and voices: register sound installs WAV directly and Ogg
  Vorbis and Ogg Opus through the formats decoders from cache or
  packs, start spatial and local, looping, ambient, stop and clear
  looping, entity position update, and respatialize. Filesystem traps
  settle on the storage cache and mounted packs, cvar traps on the
  runtime cvar table with the guest `vmCvar_t` copy written back, and
  cinematic traps on the composition cinematic player. Collision
  traps (18-27, 82-84, 88) and cgame PC traps (64-68) drop loudly
  with named remainders: no composed collision world exists yet, and
  the script set lives on the client host for UI dispatch.
- **Server game host and bot dispatch.** `CompositionEngine` settles
  the server host engine contract: milliseconds from the composition
  clock, send packet and netchan transmit as queued values, netchan
  process stripping the 6-byte sequence and qport prefix, filesystem
  over the synced cache, pak checksums as stored values, and bot
  setup, shutdown, load-map, trap, and spoil-goal through the bot
  dispatch with all-Rust seat assignment. `WorldBotHost` supplies
  trace, entity trace, point contents, PVS, BSP entity data, model
  bounds, and file loads from the server world. The C backend is an
  explicit stub: lifecycle fan-out answers success-shaped zero, traps
  answer zero and count, and PC parser traps routed there are a named
  remainder, not a settlement. Selecting C botlib still faults at
  server init, per the keep-C escape hatch decision.
- **Pack central-directory parsing into a real VFS Pack.** Storage
  pack completions now locate the zip end record, parse the central
  directory into `vfs::Pack`, and mount it in the composition mounts;
  pack bytes stay cache-resident by mount id and `PackedFile` supply
  requests read stored and deflated entries out of them. Named reads
  resolve loose cache first, then mounted packs in search order.
- **JPEG encode host leg.** `encode_jpeg` runs the formats encoder
  over packed RGB with bottom-up row order, and `save_jpeg` writes
  encoded JPEG bytes, never raw pixels.
- **Cinematic host legs.** Play reads RoQ bytes from cache or packs,
  extents, stop, run, draw, and set extents settle on the player, and
  upload frame, upload audio, and alter-game-state requests settle
  into composition values. The renderer host cinematic legs call the
  real player instead of returning -1.
- **Audio capture into VoIP encode.** Capture start enables the
  capture generation and sets the Mumble suppression fact, captured
  frames downmix to mono and encode through the VoIP capture into
  queued packets, and capture end flushes the final frame.
- **JS request settlement.** `web/host.js` no longer carries a
  placeholder request set. `OpenAudioOutput`, `SubmitAudio`,
  `CloseAudioOutput`, `SetAudioCapture`, `Random`, and
  `CloseEndpoint` settle in the browser host: audio output opens the
  real device or an injected fake and reports granted rate, channels,
  and latency, submit converts samples and reports underrun growth
  and DMA position, capture converts device frames to i16 and queues
  them as capture events, random fills from `crypto.getRandomValues`
  in 64 KiB chunks, and endpoint close requires a host handler and
  queues the closed state. Denials queue the denied outcome and
  return false. Detach closes output and capture.

Evidence this slice: host-web tests 43 passed including a real
stored-pack mount and packed read of `vm/cgame.qvm`, JPEG SOI and EOI
bytes, a VoIP capture packet with three frames of non-empty opus
data, and guest service traps (cvar register guest copy, scene clear,
light, and render counted, collision trap loud drop). Runtime tests
passed in the same run. Clippy clean for host-web and runtime with
warnings denied. Node host tests 39 passed including the new audio,
capture, random, and endpoint settlement test. The raw module builds
at 1,489,188 bytes, report-only; the growth from 687,899 is the guest
hosts, server host, bot dispatch, and codecs linking in. Its 53
imports are all `gl.*` and every one is inside the 80-name target
allowlist. Product build passed with wasm 3,280,630 bytes and JS
228,166 bytes, report-only. Menu smoke passed, seeded playback passed
with zero ledger differences and zero screenshot differences across 10
pairs, the sound check passed with its negative tests, guardrails
passed at 327 seams and 113 retired, and sanity quick was clean.
Renderer scenes passed with negative tests. No new third-party library entered in this slice; the
composition links subsystems already audited in
`rust/DEPENDENCIES.md`.

Exact remainder after this slice: retained shim internalization
(`cl_rust.c`, `cl_retained.c`, `snd_rust.c`, `tr_rust.c`, `sv_rust.c`,
`net_retained.c`, sys and `q_shared`/`q_math` survivors), collision
world composition for the cgame collision traps and in-PVS, cgame PC
traps on the shared script set, the bot dispatch PC parser route off
the C stub, client effects beyond the console and file legs, transport
and fault legs, background track streaming into the mixer music leg,
`files.c`, `common.c`, `vm.c`, and `vm_rust.c` deletion when storage
and guest lifecycle are the product path, `sdl_input.c`,
`sdl_glimp.c`, `sdl_snd.c`, and `cl_avi.c` deletion in the same diff
that makes input, GL context, audio device, and AVI storage host legs
in the shipped page, harness C split out of release, and the C botlib
flip decision. Then E5 binder deletion outside botlib and check
re-rooting, E6 release and harness split with size options for a
budget decision, and E7 final flip after the botlib disposition is
clear.

## Shim internalization slice (2026-12-26, this slice)

The raw composition now settles the named guest remainders
live instead of dropping them. Collision traps 18-20,
22-27, 82-84, and in-PVS 88 settle on a composed
`collision::Space`: load map reads BSP bytes from cache or
packs, inline model handles, temp box and capsule, point
contents plain and transformed (pose basis from the
`q_math` AngleVectors values in `runtime::shim::shared`),
box and capsule traces plain and transformed writing the
56-byte guest `trace_t`, mark fragments on the renderer
world, and in-PVS from the map visibility clusters. No
map loaded answers empty contents, zero inline models,
visible, and a clear trace, the no-map shape. Load model
(21) has no C case in the retained dispatch and drops
loudly here too.

Cgame PC parser traps 64-68 settle on a shared script
`SourceSet` fed by the composition cache and packs, the
same contract the UI dispatch settles. Bot PC traps 204
and 578-581 settle through the same set over the synced
composition files in the dispatch C backend slot, so the
bot dispatch PC route is off the C stub; lifecycle fan-out
still answers success-shaped zero and any other trap
routed there answers 0 and counts.

The background track streams: start decodes intro (WAV
directly, Ogg Vorbis and Opus through the formats
decoders; empty intro stops, empty loop loops the intro),
the composition step feeds mixer raw stream 0 at music
volume before the DMA paint, rolling intro into loop and
loop into itself, and stop closes and resets the stream.
Whole-file decode beside the product, the background
install shape; streaming packet windows remain a later
optimization.

Evidence: host-web tests 45 passed including collision
settlement (contents, inline models, in-PVS, temp box
handle, clear trace fraction, load-model loud drop), PC
load, read token, and free from cache files, background
WAV feed into raw stream 0 and stop, and bot PC load and
read token from the script set. Runtime tests passed.
Clippy clean for host-web and runtime with warnings
denied, fmt clean. Raw module 1,692,550 bytes report-only,
up from 1,489,188 with the collision world and script set
linking in; its 53 imports are all `gl.*` inside the
80-name target allowlist. Node host tests 39 passed.
Product build passed, wasm 3,280,630 bytes and JS 228,166
bytes report-only, unchanged. Menu smoke passed non-black
0.096, seeded playback passed with zero differences,
renderer scenes passed with negative tests, sound check
passed with negative tests (60 of 60 real wavs, C against
Rust zero differences), guardrails source ok at 327 seams
and 113 retired, sanity quick clean. No new third-party
library entered; no dependency audit row needed.

Exact remainder after this slice: retained shim
internalization proper (`cl_rust.c`, `cl_retained.c`,
`snd_rust.c`, `tr_rust.c`, `sv_rust.c`, `net_retained.c`,
sys and `q_shared`/`q_math` survivors) as product-path
deletion at the entry flip; client effects beyond console
and file legs, transport and fault legs; server file sync
pack-only reads and the two cinematic players soft spots
from the guest-host slice; `files.c`, `common.c`, `vm.c`,
and `vm_rust.c` deletion when storage and guest lifecycle
are the product path; `sdl_input.c`, `sdl_glimp.c`,
`sdl_snd.c`, and `cl_avi.c` deletion in the same diff that
makes input, GL context, audio device, and AVI storage
host legs in the shipped page; harness C split out of
release; and the C botlib flip decision. Then E5 binder
deletion outside botlib and check re-rooting, E6 release
and harness split with size options, and E7 final flip.

## Flip page slice (2026-12-26, this slice)

The raw page exists beside the Emscripten page and draws
the OpenArena main menu. `web/raw.html` loads
`host_web.wasm` through `web/host.js`, attaches the
browser host (input, GL context, audio device, OPFS
storage), and steps the composition per animation frame:
drain FrameInput, queue it, take host requests, settle
them. `tools/build-host-web.sh` copies the page and shell
into `dist-host/` beside the module; `web/index.html`
links it as the flip page, not the default entry.

Composition legs that make the page live: first step
requests the GL context, audio output, and the baseoa
pack set through storage fetch (OPFS cache-first,
same-origin URL on miss, paths mirroring
`web/ioquake3-config.json`). Pack completions mount real
packs and log mount or failure. A pack landing after
renderer open marks the renderer stale; the menu leg
reopens it so shader scripts load from the pack, which
needed pack-aware `list_named` through the VFS listing
collector (shader scripts live inside packs, not the
loose cache). Once `vm/ui.qvm` is readable and a renderer
exists, the UI guest loads, inits, and sets the main
menu; UI_REFRESH settles between begin and end frame,
and key and mouse events route to the guest while the
menu is active. Guest glconfig bytes settle from canvas
and capability facts, without which the menu drew at
0x0. The UI loader snapshot is cached and rebuilt only
when the file cache shape changes, because refresh
settles every frame.

Guest service traps completed for the menu path: UI
milliseconds, the cvar table 3-9 (set, variable value,
string buffer, set value, reset, create, info string)
against the runtime cvar table, clipboard and
configstring empty until their legs settle, real time
zeroed, LAN cache load/save no-op until the server cache
storage leg. Server pack-only reads settle: the server
engine carries mounted packs and `fs_open_read` and bot
file loads fall back to pack reads. Large composition
fields are boxed (client host, server host, VoIP
capture, UI snapshot, server packs) after the debug
test stack overflowed.

Evidence: `harness/raw-page-smoke.py` serves `dist-host`
with the minimal harness pack as pak0, boots raw.html
in Firefox, and passes on the main-menu log at frame
120 with the menu screenshot in
`docs/images/raw-page-menu.jpg`. Host-web tests 46
passed including pack listing of shader scripts, runtime
tests 111 passed, Node host tests 39 passed, clippy and
fmt clean. Raw module 2,737,985 bytes report-only.
Product build unchanged at wasm 3,280,630 and JS
228,166 bytes report-only, menu smoke pass non-black
0.096, guardrails source ok at 327 seams and 113
retired, sanity quick clean. Seeded playback pass with zero screenshot differences,
renderer scenes pass with negative tests, sound check
pass with negative tests.

Flip state: not flipped. The shipped default still
enters through Emscripten and SDL; the raw page is
beside it and proves menu entry, pack fetch and mount,
storage, GL, audio request, and UI guest settlement in
the shipped-page shape. No deletions this slice:
`sdl_input.c`, `sdl_glimp.c`, `sdl_snd.c`, `cl_avi.c`,
`files.c`, `common.c`, `vm.c`, and `vm_rust.c` delete
only when the raw page is the default entry with
seeded and scenes evidence in that page, which is not
yet true: demo playback, map load, and connect legs in
the raw page are unproven, and the full 366MB pack set
fetch plus OPFS write path is unmeasured end to end
(the smoke uses the minimal harness pack).

Exact remainder: raw-page demo/map/connect legs and
seeded plus scenes evidence in the raw page; client
effects beyond console and file legs, transport and
fault legs; config and command execution at raw entry;
harness C split out of release; retained shim deletion
as product path at the flip; the C botlib flip decision
(drop the hatch in the raw product, keep a second
Emscripten build, or delete C botlib by verdict, Ryan
at flip). Then E5 binder deletion outside botlib, E6
release/harness split with size options, E7 final flip.

## Raw-page legs slice (2026-12-26, this slice)

Config and command execution at raw entry: the page
passes `?exec=` lines and embedders call
`queueCommand`; `idt3_queue_command` queues into the
composition, which executes `set` (cvar table plus
timedemo/fixedtime settings), `exec` config files
through cache/packs, `echo`, `demo`, `disconnect`,
`connect`, and `map`. Demo/map/connect queued before
packs land wait while pack fetches are pending instead
of failing not-found.

Demo leg live in the raw page: `demo demo088-test1`
reads `demos/demo088-test1.dm_71` from the mounted
pack, starts domain playback, feeds one demo record
per step (feeding faster parses the file in a few
frames and eof ends it), settles LoadLevel by loading
the BSP into collision and initializing the cgame
guest, and runs the client frame so cgame draws the
scene through the composed renderer. Map leg loads
the BSP and game guest; loopback client connect is
the named remainder. Connect leg settles honestly as
unresolved until a transport endpoint leg exists in
the page; it does not fake a connection.

Evidence: `harness/raw-page-smoke.py --exec "set
fixedtime 50; set timedemo 1; demo demo088-test1"
--wait-log "raw demo: frame 120"` passes twice;
server_time at demo frame 60/120 is 140250/143250 in
both runs (seeded determinism in domain time;
screenshot capture is rAF-timed, not frame-locked, so
pixel identity across runs is not claimed). In-game
screenshot `docs/images/raw-page-demo.jpg`. Host-web
tests 47 passed including raw commands, Node host 39,
clippy clean, raw module 3,108,654 bytes report-only.
Product build unchanged wasm 3,280,630 JS 228,166
report-only, menu smoke pass non-black 0.096,
guardrails source ok 327 seams 113 retired, sanity
quick clean.

Flip state: not flipped. Seeded demo playback now
runs in the raw page, but renderer-scenes goldens
have not run in the raw page, seeded screenshots are
not frame-locked, connect has no transport endpoint,
map has no loopback connect, and the full pack set
fetch plus OPFS path is still unmeasured. No
deletions: SDL, cl_avi, files, common, and vm delete
only at default flip. Harness C split shape: raw-page
smoke beside Emscripten smoke is the split seam;
release carries raw page, harness carries both.

## Raw scenes, loopback connect (2026-12-26)

Harness scene leg ported to the raw composition:
`draw_harness_scene` in guests.rs settles the
cl_harness.c record format (media, entity, poly, light,
mark, render) against the composed renderer, reusing
the guest layout parsers. Composition gained `wait`
(command order preserved: a waiting leg defers the rest
of the script), `screenshotJPEG` (frame-locked capture
through the renderer pending-screenshot leg, bytes
collected by raw.html from storage writes), renderer
cvar sync into RenderConfig, map `load_world` with
renderer reopen after pack mount, and loopback connect:
`connect localhost` settles endpoint facts through the
transport contract; remote connect still settles
unresolved, datagram exchange with the composed server
host is the remainder.

Evidence: `harness/raw-scenes.py` draws all 56 scenes
in the raw page (598 frames, 56 screenshots, marks
reported), but only 1 of 56 matches golden.json. The
pictures are geometrically correct and systematically
darker than golden (aggressor-hall mean 20.5/12.6/11.2
against golden 59.3/39.8/31.9); gamma, intensity,
overbright, and vertex-light variants do not close it,
so the lighting delta is a named remainder, not a
golden refresh. Host-web tests 48 passed, Node host
39, clippy clean, raw module 3,130,591 bytes
report-only.

Flip state: not flipped, no deletions. Flip gate now
is the raw-page lighting delta against goldens, then
seeded frame-locked screenshots, server datagram
exchange, and the C botlib decision.

## Raw lighting root cause (2026-12-26)

The systematic darkness was host math, not lightmaps,
blend, framebuffer, or config sync. The composition
host approximated `pow` by treating a fractional
exponent as a square root, so `powf(c, 2.2)` computed
`c^2.5` and `powf(c, 1.0 / 2.2)` computed `sqrt(c)`.
Texture mip generation (`shrink::Halver`) raises pixels
through the 2.2 curve and back at every level, so each
mip level darkened again; detail stages sampled deep
mips and multiplied the error in. Generated scenes with
bright textures stayed near golden, real maps with mid
tones went dark by up to about 3x, which is the shape
the scene ratios showed. Gamma, intensity, overbright,
and vertex-light variants could not close it because
the error was in uploaded texture bytes.

Fix: accurate series math (`sin_f64`, `cos_f64`,
`tan_f64`, `acos_f64`, `sqrt_f64`, `pow_f64`,
`powf_f32`, `log2_f64`) lives once in
`rust/render/src/host.rs` beside the `Host` contract,
with accuracy named as part of that contract. The
composition host and the test host both delegate to it;
the product host still answers with C libm through the
binder. `Device::open` also resets the active texture
unit to the shadow default, closing a reopen hole in
the same GL context. Negative tests pin the faithful
values: `pow_f64(0.5, 2.2)` and `pow_f64(0.25, 1.0 /
2.2)` against libm, the halver roundtrip as identity
within a byte over all 256 bytes in both the render
crate and at the composition seat, and device open
driving a preset nonzero active unit back to zero. No
golden refreshed, no tolerance loosened.

Evidence: `harness/raw-scenes.py` now matches 38 of 56
golden pictures, up from 1 of 56, with all 56 drawn.
Per-scene mean brightness ratio product/raw is 0.994 to
1.010 across all 56 scenes (median 1.000), so the
systematic lighting delta is closed; aggressor-hall
raw mean is 59.4/40.0/32.0 against golden
59.3/39.8/31.9 and matches. The 18 remaining
mismatches are small (mean delta 0.18 to 5.91, against
38.90 for hall before) and cluster in time, noise, and
sky scenes plus two aggressor views; they are the next
named remainder, not lighting. Side by side:
`docs/images/raw-lighting-delta-sbs.jpg` (before),
`docs/images/raw-lighting-fixed-sbs.jpg` (after), and
`docs/images/raw-scenes-contact.jpg` (all 56, product
over raw). Product renderer scenes still 56 of 56
single run. Render, host-web (49 tests), and runtime
tests pass, clippy clean, guardrails source ok 327
seams 113 retired, sanity quick clean. Raw module
3,129,087 bytes, product wasm 3,280,732, JS 228,166,
all report-only.

Flip state: not flipped, no deletions. Flip gate now
is the 18 remaining raw scene mismatches, then seeded
frame-locked screenshots, server datagram exchange,
and the C botlib decision.

## Raw scenes remainder (2026-12-26)

The 18 remaining mismatches were two classes, not pack
precedence. Pack order was checked and ruled out: the
generated scenes pack searches before the harness pack
in both builds, and the deform cloud texture exists
only in the generated pack.

Class one, shader-time phase, 14 scenes. `Cmd_Wait_f`
counts command-buffer executions and `Com_Frame`
executes the buffer twice per frame, so the scenes
script `wait 6` captures scene frame 3 in the product.
The raw composition settled commands once per step and
captured frame 4, one 50 ms phase step late. That is
the whole time, sky, material, portal, explosion, beam,
item, health, view-weapon, and aggressor cluster.
`settle_commands` now runs both Cbuf passes with the
loop-top decrement, and a negative test pins wait 1, 2,
and 6 release steps. Count went 38 to 52 of 56.

Class two, noise stream position, deform x3 and
menu-model. The raw host rand was a fixed-seed LCG with
`RAND_MAX` 0x7fff and `harness_seed` never seeded it.
It now carries the product stream exactly: musl rand,
`RAND_MAX` 0x7fffffff, seeded by `harness_seed`, with
the Com_Init consumers modeled in order (qport 4 draws,
qkey 2048 draws on a fresh home) before the first
renderer open draws its 512-value noise table. The
remaining offset was renderer lifetime: CL_FlushMemory
shuts the renderer down on every map load and
CL_StartHunkUsers reopens it, so the noise table
redraws at each map, after SV_SpawnServer draws the two
checksum-feed values, and CL_FirstSnapshot reseeds the
harness seed at first active play on each map. The raw
map leg now mirrors those three legs in that order; the
pack-arrival reopen carries the table instead, since it
is not a product restart. Evidence for the shape:
product deform filtered to one map also misses golden,
because the golden table is the fifth open in the full
corpus, and a stream-offset sweep found exactly one
matching offset, the two checksum draws. A negative
test pins the musl sequence against emcc-compiled
`srand(1337)` output. No golden refreshed, no tolerance
loosened.

Evidence: `harness/raw-scenes.py` matches 56 of 56
golden pictures, 56 drawn. Product renderer scenes
56 of 56 single run on a rebuilt product. Host-web
51 tests, render tests, Node host tests 39, clippy and
fmt clean, guardrails source ok 327 seams 113 retired,
sanity quick clean. Side by side product over raw for
deform, deform-aside, menu-model, and sky-clouds:
`docs/images/raw-scenes-fixed-sbs.jpg`. Raw module
3,135,015 bytes, product wasm 3,280,779, JS 228,166,
all report-only.

Flip state: not flipped, no deletions. The raw scene
gate is closed. Flip gate now is seeded frame-locked
screenshots, server datagram exchange for loopback
connect, and the C botlib decision.

## Flip gate: seeded pairs, loopback seat, effects (2026-12-26)

Seeded frame-locked screenshots pass in the raw page.
`harness/raw-seeded.py` runs the demo twice under
`harness_seed 1337`, `fixedtime 50`, and `timedemo`,
captures `screenshotJPEG` at two wait-locked demo
frames, and the pairs are byte-identical across runs
(92,942 and 97,281 bytes), nonblank, and different
from each other. Side by side:
`docs/images/raw-seeded-pairs.jpg`.

Server datagram exchange passes for loopback connect.
The map leg spawns the composed server (SV_Init once,
SV_SpawnServer with lifecycle settlement: CM_LoadMap
into collision space, operator commands, console
lines), reopens the renderer, loads the world, and
connects the loopback seat. Client datagrams drain
into the server packet leg, one server frame settles
per composition step, server datagrams drain into the
client packet leg, and the client frame writes the
usercmd. Seat netchans are real netcode Sending and
Receiving values in the composition engine, the
binder SeatChannel shape. The seat reaches Active:
gamestate, cgame guest initialized, first snapshot
seat active, and the harness reseed now rides that
first snapshot (CL_FirstSnapshot) instead of the map
leg, for demo and loopback alike. Screenshot:
`docs/images/raw-loopback-seat.jpg`. Three legs had
to land for the seat to activate: the client core
initializes on connect, userinfo carries a cl_guid
from a persisted qkey (generated off the host rand
stream, since Com_Init already modeled the fresh-home
qkey draws), and cp names the current server
generation (init_cgame stamps fresh server_id and
checksum_feed into the pak facts, as the binder does).
The raw local server runs `sv_pure 0` until the
referenced-pack checksum report joins the mount
table; that report is a named remainder, not a
product default change.

Client effects remainder settles in the composition:
file rename and close flush through storage, redirect
output logs, error faults drop demo and loopback legs
as values, filesystem restart re-syncs the server
file view, voice decodes through VoipReceive into
the mixer, sends queue to the loopback seat or log
unresolved, and client requests for renderer restart,
sound restart, and local server start/stop settle.
Harness scene draw suppresses the cgame screen leg,
as cl_harness does in CL_DrawScreen.

Raw scenes regressed to 49 of 56 golden matches with
loopback gameplay in the corpus sequence. The seven
mismatches are deform x3, sky-box, sky-box-up,
sky-clouds, and terrain, all in the scenes map, all
deterministic across runs, scene frame 3 at capture.
Filtered to sky and deform the sky scenes match, so
the offset rides prior-map state (noise table stream
position and sky texture registration across maps),
not scene timing. No golden refreshed, no tolerance
loosened. This is the flip-blocking remainder from
this slice, beside the C botlib decision, the pure
checksum report, full pack fetch and OPFS proof, and
the harness split.

Flip state: not flipped, no deletions. Seeded pairs
and the loopback snapshot seat pass; raw scenes at
49 of 56 and the C botlib decision hold the flip.

Evidence: raw seeded pairs identical, raw loopback
map smoke passes with first snapshot seat active,
raw scenes 49 of 56 (above), product build green,
product menu smoke pass, product seeded playback
pass, product renderer scenes 56 of 56 single run.
Host-web 51 tests, runtime 111, render 80, clippy
and fmt clean, guardrails source ok 327 seams 113
retired, sanity quick clean. Sizes report-only:
raw module about 4.05 MB (server lifecycle and
netchan now link into the composition), product
wasm 3,280,853, JS 228,166. No new third-party
library, so no new dependency audit row.

## Scenes offset, pure report, C botlib deletion (2026-12-26)

Merged origin/main (through PR #41). Raw scenes are back
to 56 of 56 golden matches, no golden refreshed, no
tolerance loosened. Two faithful fixes: the map leg
settles connect in place as CL_MapLoading does inside
SV_SpawnServer instead of queueing it behind the scenes
script, and on a map change the loopback seat stays
connected for the new gamestate instead of reconnecting
(rejected as too soon, seat never re-activated, the
first-snapshot harness reseed missed every later map,
and its noise table drew at a shifted stream position:
deform, sky, and terrain scenes). Side-by-side pictures
for every divergent scene (deform x3, sky-box,
sky-box-up, sky-clouds, terrain, oa_shouse-overview):
`docs/images/raw-divergencies-sbs-1.jpg` and
`docs/images/raw-divergencies-sbs-2.jpg`, left golden,
middle raw before, right raw after.

Referenced-pack pure checksum report joins the mount
table: pack reads mark references, FS_Restart remounts
under the checksum feed, pak facts carry cgame/ui/general
pure checksums and the proof, and the cp judge compares
against loaded pure checksums. The raw local server runs
sv_pure at its product default (the scenes harness sets
sv_pure 0, as it does for the product); the loopback seat
reaches Active under pure with no unpure drop. Negative
test: pure report names referenced packs under the feed
and changes across server generations.

C botlib deleted from the product build (Ryan verdict
2026-12-26): BOTLIB_SOURCES empty, source retained in
engine/code/botlib as reference, C-only golden buildable
from history. Dispatch all-Rust assignment never calls
the C backend for lifecycle, world, or character traps
(negative test); PC parser traps settle on rust/script.
The sv_bot_rust.c adapter is stripped to debug polygon
storage and botlib file bytes. IDT3_RUST_BOTLIB=0 escape
hatch removed. Seams 327 to 316, retired 113 to 141.
Forced AAS reachability derivation remains the named
unported remainder.

Evidence: raw scenes 56 of 56, raw seeded pairs
identical, raw loopback seat Active under sv_pure,
product build green, product menu smoke pass, product
seeded playback pass, product renderer scenes 56 of 56,
sound check pass. Host-web 52 tests, bots 139, runtime
111. Guardrails source ok, 316 seams, 141 retired.
Sizes report-only. No new third-party library, so no
new dependency audit row.

Flip state: not flipped. Remainder: full pack fetch and
OPFS proof, harness split out of release, retained shim
and SDL/cl_avi/files/common/vm deletion in the diff that
makes the raw page the default entry.

## Entry flip (2026-12-26)

The raw page is the default entry. `tools/build.sh` builds
the product: raw wasm32-unknown-unknown host-web module
plus hand-written shell into `dist/` (index, raw.html,
host.js, host_web.wasm, packs preserved, old Emscripten
entry removed from dist). `web/index.html` links raw.html
as OpenArena. The Emscripten/CMake build is the harness
and reference build now (`tools/build-harness.sh` into
`dist-harness/`); CI builds both, smokes the harness
build, and uploads the raw dist. Harness C is out of the
release artifact by construction.

Deleted from the product build, source retained, listed
in binder/retired.toml (155 retired): sdl_input.c,
sdl_glimp.c, sdl_snd.c, cl_avi.c, files.c, common.c,
vm.c, vm_rust.c, and retained shims cl_rust.c,
cl_retained.c, snd_rust.c, tr_rust.c, sv_rust.c,
net_retained.c. They still compile in the harness build
so corpus and differential checks keep their reference;
binder remainder is harness-only (316 seams), deleted
when checks re-root (E5). Product artifact strings for
emscripten/sdl_ are absent; imports are 53 gl.* inside
the 80-name allowlist.

Full pack fetch and OPFS proof
(`harness/raw-opfs-proof.py`): dist served with the real
baseoa set, two boots in one persistent profile both
reach main menu (18.0s first, 16.4s second), OPFS usage
141MB against a 214MB test-profile quota. Two fixes
landed for it: pack cache write is best effort (quota
refusal does not fail the fetch, eviction-acceptable per
the storage verdict) and a cache read failure is a miss.
Remaining named limit: browser quota below the 366MB
pack set means part of the cache refetches per boot
until persist grants more; menu still boots.

Side-by-side: `docs/images/flip-menu-sbs.jpg`,
`docs/images/flip-demo-sbs.jpg`, plus every divergent
scene in `raw-divergencies-sbs-1/2.jpg` (recompressed
under the 256KB screenshot limit).

Flip state: flipped. Remainder: E5 binder/check
re-rooting, E6 size options for a budget decision,
forced AAS reachability, quota/persist behavior on real
origins. Merge readiness: Ryan verdict on PR #33.

## E5 binder/check re-rooting, first slice (2026-12-26)

PR #33 merged at 1764ba1. Binder is not deleted whole in
this slice, and claiming otherwise would be false: it still
links the harness/reference build (316 seams) and 45
differential checks still link libidt3_binder.a for their
Rust arm. What re-rooted here, with no case, fault, or
negative test removed and no tolerance loosened:

- Raw harness evidence serves the product dist, not the
  beside-product dist-host build: raw-page-smoke.py,
  raw-seeded.py, raw-scenes.py. CI now runs all three
  after the harness smoke, so menu, seeded pairs, and
  56-scene goldens judge the shipped artifact.
- texture-size check re-rooted to the native drive.rs
  pattern (cinematics/vorbis shape): C arm unchanged
  (driver.c against tr_extramath.c), Rust arm calls
  render::next_power_of_two natively, case generation
  mirrors driver.c exactly, faults 1-6 keep faults.c
  semantics, fault 7 keeps the stub.c does-nothing
  negative. Evidence: 100000 cases, 0 differences,
  negative caught, faults 6 of 6 caught. This is the
  template for the remaining binder-linked checks.

Exact binder remainder: harness/reference build linking
retained C to Rust subsystems (tools/build-harness.sh,
build-profile.sh, build-c-renderer.sh), corpus sessions
driving that dist (harness/corpus/session.py via
smoke.py/playback.py), guardrails seam/retired manifests,
gen-rewrite-stats, and 45 checks: box-side, box-view,
client-guid, cube-face, door-lights, door-visibility,
entity-culling, entity-placement, far-clip, flare-sight,
fog-coords, fog-fade, fog-holding, fog-vectors, half-float,
image-files, image-jpeg, image-pvr, impact-marks,
info-listing, light-grid, light-probe, map-checksum,
material-scripts, model-culling, model-detail, model-tags,
overbright, patch-grid, pattern-match, picture-brightness,
picture-shrink, pk3-files, portal-carry, qvm-runtime,
skeletal-culling, snapshot-codec, sound, sphere-tests,
tangent-frame, view-frustum, view-matrix, view-projection,
view-pvs, world-visibility. Each re-roots by the
texture-size template or a raw-artifact arm; binder/
deletes whole only when that list and the corpus reach
zero. Forced AAS reachability and real-origin quota
behavior remain named remainders.

## E6 size, measured options (2026-12-26, report-only)

No budget is set and none is proposed as a gate. Measured
product dist: host_web.wasm 4,221,622 bytes (gzip
1,204,700), host.js 101,926 (gzip 28,924), raw.html 2,992,
index.html 1,094. Total shipped code 4,327,634 bytes,
gzip about 1,235,774. Options for a later budget call,
each measured before adoption: strip name section and
custom sections, wasm-opt -Oz pass, split rarely used
subsystems (codecs, AVI) into lazy modules, compress
host.js. Size stays report-only until Ryan sets a budget.

## E5 check re-rooting, second slice (2026-12-26)

All 45 binder-linked differential checks from the first
slice list are re-rooted. No check.py builds or links
libidt3_binder.a (grep verified). 41 checks use a native
drive.rs calling the subsystem crate directly, C arm
printing per-case answers bit-exact (float bits, NaN one
token as the old comparison had it), generation mirrored
including C evaluation-order quirks, faults.c semantics
in drive.rs, stub.c does-nothing as the next fault,
negative reference a fresh C run at fault-case count so
seen counters cannot mask a missed fault. Three checks
(world-visibility, qvm-runtime, sound) use check-local
shim crates over the subsystem crate, snapshot-codec
pattern, drivers and reference shims byte-unchanged,
faults wrapping the same seam symbols; a native drive
there would replicate BSP/draw-list, JS differential
host, or mixer driver with loosening risk. snapshot-codec
was already binder-free; docs only. Every check passed
--negative-test, 0 differences, all faults and stubs
caught, no case, fault, coverage gate, or negative
removed, no tolerance loosened. qvm-runtime differential
18,597 cases 0 failures, mutants 56 of 56, replay
identical; its recording leg failed under parallel load
and /tmp exhaustion in one run, untouched by this change.

Corpus sessions do not move to the raw artifact in this
slice, honestly: harness/smoke.py requires ioquake3.html
and the in-engine harness_ledger taps, and bot-match,
ctf, lifecycle, netsched, scenes, and synthvm sessions
drive the harness dist through those taps. Raw equivalents
exist for menu, seeded pairs, and scenes only. Corpus
re-rooting needs ledger/tap equivalents in the raw
composition or session rewrites against raw evidence;
that is the named remainder with the harness/reference
build itself (316 seams), guardrail manifests, and
gen-rewrite-stats. Binder deletes whole only when those
reach zero. Forced AAS reachability and real-origin
quota behavior remain named remainders.

Divergencies: none new. Side-by-side sheets for all
prior divergencies stand: raw-divergencies-sbs-1.jpg,
raw-divergencies-sbs-2.jpg, flip-menu-sbs.jpg,
flip-demo-sbs.jpg.

## E5 corpus re-rooting, final slice (2026-12-27)

Corpus sessions now drive the raw product artifact. The
composition carries runtime cvar-gated ledger taps
(match, net impairment, demo, transcript) equivalent to
the C harness taps, the shared runner serves the raw
dist with the harness pack as pak0 plus overlay packs,
and synthetic guests inject as overlay files. No case,
fault, or negative test was removed and no tolerance
was loosened. Two fault definitions changed shape with
evidence, neither loosened: the network predict fault
now turns and drives the loopback player (scripted
movement is exhausted before settle in raw and baseline,
so yaw alone rotated a stationary player), and the
transcript table bot_goal_t size is 56, not 52
(iteminfo is an int).

Binder is not deleted whole. Deleting it now would be
incoherent: corpus golden equivalence is not proven
(below), so the harness/reference build stays as the
comparison arm. What retired in this slice: artifact
guardrails split into product mode (raw imports subset
of the 80-name target, cbot markers absent, size pair
report-only) and harness mode (316 seams, 155 retired,
444 imports, unchanged strictness), cbot re-rooted to
an off-by-default host-web feature (`IDT3_CBOT=1`
profiling build only, guardrails prove distribution
absence and default-off in source), and the packet
external shim test repointed at raw composition.

Evidence on dist/host_web.wasm 4,474,251 bytes
(report-only, host.js 101,851): host-web tests 61/61
(default and cbot feature), Node tests 39/39,
guardrails source and product ok, sanity quick clean,
raw menu PASS, raw seeded identical pairs PASS,
qvm-opcodes 49/49 + 46/46 + 5/5 faults, negatives 6/6,
virtual-clock PASS all legs including negative,
network-schedule PASS single-run plus all six faults
caught (predict by misses_settle and ref_match),
playback record 10 samples, 1116 sound events, 10
screenshots, renderer scenes 56/56 both runs against
goldens, cbot-match PASS on the IDT3_CBOT=1 profiling
build (4,545,033 bytes, nav loaded 894 areas, 84
visited, combat counters firing; cbot-off clean). QVM traps PASS: UI, cgame, and game
unpredicted 0 in debug, negative caught. Bot-match, bot-match-maps, lifecycle, and CTF
run to completion raw with faults noticed, but golden
milestones differ: bot-match entities at tick 200,
shouse and aggressor-4242 entities, lifecycle
map_change_tick 595 vs golden 667 and tick30 entities,
CTF carry spans and BLUE flag events. The current
binder baseline also fails the bot-match check golden
with the identical milestone diff, and the check
goldens do not match corpus goldens.lock hashes, so
part of this is stale goldens; corpus locked goldens
are not in this worktree (loop/.gate-cache absent).
Refreshing goldens or bumping corpus version is an
operator decision and was not done here.

Defects found and fixed by the raw corpus, each with
check evidence: loopback FIFO inversion dropping
gamestate, duplicate client sends, virtual-clock boot
phase, missing timescale cvar, double server clock,
userinfo/qport shape, systeminfo configstring settle
(map_restart serverId never reached the client),
guest console commands dropped (ExitLevel vstr
nextmap stranded intermission; lifecycle now runs
restart, intermission, map change, direct and vote
kicks), nullable FS handle pointer written at guest
0, transcript vmMain frame counted as host writes.

Exact remainder before binder deletes whole:
1. Golden equivalence or operator corpus re-record:
   bot-match/maps/lifecycle/CTF milestone diffs above,
   tiny bot float divergence from tick 40, CTF BLUE
   carry/events. Locked corpus goldens unavailable
   locally, so S1-S8 equivalence is unproven.
2. Renderer scenes cl_noprint negative: console notify
   text is not drawn in the raw composition
   (ConsoleUi draw leg unwired), so cl_noprint 0 shows
   no notify text. Scenes themselves match goldens.
3. Cbot correction leg: vendored cgame.qvm in dist and
   build/Release lacks CBOT_CORRECTION; guest QVM build
   shape for the instrumented cgame is undefined.
4. Harness/reference retirement shape: build-harness,
   profile, C-renderer, reference map, gen-rewrite-stats,
   seams/retired manifests, toolchain pin move out of
   binder/, loop gate/evaluate raw artifacts, legacy
   smoke runner fate. Emscripten stays for differential
   check C arms and the frozen reference regardless.
5. Forced AAS reachability and real-origin OPFS quota
   behavior, carried from earlier slices.

Side-by-side: docs/images/e5-corpus-raw-sbs.jpg
(demo frame 300 golden vs raw, corpse pose differs;
scene run1 vs run2; menu prior vs raw), plus prior
raw-divergencies and flip sheets. Dependency audit:
no new library; cbot feature enables existing runtime
code only in profiling builds. Size report-only, no
budget set. Merge readiness: ready as the largest
coherent slice with the remainder above named; not a
binder deletion.

## Equivalence investigation (2026-12-27)

Ryan verdict: merge PR #45 (41c48f8), investigate
equivalence first, no golden re-record yet. Verdict per
session, raw product against binder baseline against
locked corpus v4 (harness/corpus/goldens.lock):

Root cause of the raw divergence was host math accuracy,
not bot or flag logic. The raw atan2 settled through an
Abramowitz and Stegun acos approximation (about 2e-4
rad, 0.011 degrees) and sin truncated at t^9, where the
binder answers with C libm. First semantic divergence:
bot-match snapshot tick 40, bot angles off by about
0.011 degrees, chaotically amplified into score and
CTF carry differences. Fix in rust/render/src/host.rs:
atan by half-angle reduction to Taylor, acos through
atan2, sin Taylor through t^17, tests tightened to
1e-12 against libm values. No new library.

After the fix, raw equals binder baseline and, where
the lock covers the session, equals locked corpus v4
by hash:

- bot-match (ffa): raw and baseline ledgers identical
  on players, entities, and botRng at every tick, all
  120 snapshots identical. Milestone file hash
  c88b07d9... equals goldens.lock ffa. The committed
  check golden was stale (pre-v4, never synced when
  v4 locked); synced to the locked hash. That is a
  restore of the locked golden, not a re-record.
- bot-match-maps shouse: raw and baseline identical
  diff against the stale check golden; candidate hash
  11ee69f0... equals goldens.lock ffa-shouse; check
  golden synced to the locked hash.
- ctf: raw PASS against golden-ctf.json, whose hash
  already matched goldens.lock. BLUE carry
  [[5,1160,1460]], capture tick 1480, identical to
  baseline. The no-BLUE-carry failure was the math
  divergence amplified, nothing team or flag shaped.
- lifecycle tick30: candidate hash 49e8e79c... equals
  goldens.lock; check golden synced to locked hash.
- lifecycle: raw and baseline identical to each other
  (map_change_tick 606 both, was 595 raw before the
  math fix) but both differ from the locked corpus
  (667) and the stale check golden. Transitions all
  shift by 60 ticks. This is a shared-subsystem
  behavior change after the v4 record, present in
  both arms, not a raw equivalence defect. Not
  re-recorded here per Ryan verdict.
- bot-match-maps aggressor-4242: raw and baseline
  identical to each other, both differ from the
  pre-v4 check golden at milestones[0].entities. No
  locked hash covers this match, so syncing it would
  be a re-record; not done.

Console notify draw leg wired: console prints enter
ConsoleUi through a cl_noprint-gated sink (client
effects, echo, HARNESS_SCENE), config refreshes from
con_notifytime/con_notifylines, and Con_DrawNotify
settles in the present leg before end_frame with the
gfx/2d/bigchars charset. Renderer scenes 56/56
against goldens with cl_noprint 1, and the
cl_noprint 0 negative now shows notify text in
56/56 scenes. Side-by-side:
docs/images/equivalence-notify-sbs.jpg, plus prior
raw-divergencies, flip, and e5-corpus sheets.

Re-record recommendation, with evidence: no corpus
re-record is needed for ffa, ffa-shouse, ctf, or
tick30; they match locked v4 by hash after the math
fix, and the check goldens now carry those hashes.
Lifecycle and aggressor-4242 need an operator
decision: either investigate the post-v4 shared
change that moved lifecycle transitions by 60 ticks
in both arms, or bump corpus version and re-record
whole-corpus from the current tree. Binder deletion
still waits on that decision plus the harness
retirement shape, cbot correction leg, forced AAS
reachability, and real-origin OPFS quota behavior.

## CI repair (PR #46)

Two red jobs traced to the flip and E5, fixed without
loosening any check:

- rust-guardrails: the three E5 shim crates
  (world-visibility, qvm-runtime, sound) lacked the
  rust-toolchain.toml symlink their snapshot-codec and
  collision siblings carry, so cargo in those directories
  resolved the runner default toolchain, which has no
  wasm32-unknown-unknown target. Symlinks added; source
  guardrails build all 28 no_std crates for the target.
- wasm guardrails: retired.toml judged the harness map
  with pre-flip semantics. The 14 entry-flip entries are
  now scope = "product": harness mode proves they are
  still linked into the harness reference, product mode
  proves absence from the shipped product through its
  linker map (build/host_web.map, written by
  tools/build.sh), where every linked object must be a
  Rust codegen unit. Negative tests seed a C object into
  the product map and a missing product-scoped file in
  the harness map; both are caught.
- Seam ledger drift from C botlib deletion: the five
  PC_Rust crossings from binder dispatch to the pc_rust
  shim are now declared (318 seams, 155 retired). Three
  dead c-to-rust seams whose callers left
  (snd_install_pcm, pc_remove_all_global_defines,
  pc_check_open_handles) are deleted with their binder
  exports and C declarations, not excused. The capture
  seam was dead because VoiceFrame routed to the no-op
  C service 43; it now routes to the Rust voice leg in
  both binder paths, as E4.5 intended.

Evidence: guardrails source, product (155 retired
absent, 160 objects), and harness all ok; guardrail
unit tests pass with the new negative tests; sanity
quick clean; raw menu PASS, raw seeded identical pairs
PASS, raw scenes 56/56 PASS; harness smoke PASS; sound
check negative PASS. No new divergencies; side-by-side
sheets for all prior divergencies are linked in the PR.

## Lifecycle shift investigation

Ryan verdict: merge PR #46 (00a1d2c), investigate the
lifecycle shift. Finding: there is no 60-tick shift
against locked corpus v4. The 667 map_change_tick came
from the committed golden-lifecycle.json, which was
still the pre-v4 file; the equivalence slice read it as
the locked golden. The locked payload itself
(goldens.lock lifecycle hash 34485429...) has
map_change_tick 606, intermission 520..600, kick last
cmd 709, vote kick last cmd 801. Proof: the current
binder baseline lifecycle payload hashes exactly to
the lock, and the v4-record wasm (sha256 bb23dd31...,
the lock's main_wasm_sha256, still in the botlib-m5
worktree dist) run through its own tree's check
produces the identical payload hash. No post-v4 shared
change moved lifecycle transitions; nothing to bisect
and no corpus re-record is needed for lifecycle.

Fix: the committed golden-lifecycle.json is synced to
the locked payload, the same restore the equivalence
slice applied to ffa, ffa-shouse, and tick30. A new
guard test (tools/tests/test_committed_goldens.py)
hashes every committed copy of a locked golden against
goldens.lock, so a future re-record that forgets to
sync a copy fails in CI instead of masquerading as a
behavior change. Negative shape: the pre-fix committed
file hashes 76f24e53..., not the lock, so the test
would have caught exactly this.

Aggressor-4242, same shape: no locked hash, but raw,
binder baseline, and the v4-record wasm all produce
identical milestones (payload hash 197befa1...). The
committed golden-aggressor-4242.json was stale pre-v4;
syncing it restores v4-era behavior proven by the
locked wasm, it does not record new behavior. Raw
aggressor-4242 now passes against it.

Raw lifecycle remainder, named honestly: raw
transitions match locked v4 on restart (347),
intermission (520..600), and map change (606), but
the raw payload is not the locked payload. First
semantic divergence from baseline is tick 352, just
after map_restart, in the local player's movement
(players hash; first snapshot diff tick 400, origin
off by 0.057, velocity by 1.8), amplified through
milestones 500 onward, with kick last cmd 710 and
vote kick 802 against 709 and 801. Usercmd times
jitter by 1 to 2 ms between arms around the restart.
That is a raw composition equivalence defect to chase
in its own slice, not a corpus problem: no re-record,
the locked golden stays the target.

Evidence: product build green (host_web.wasm
4,484,571 bytes report-only, Node 39/39); lifecycle
baseline PASS against the synced golden (golden match
same); tick30 raw PASS; aggressor-4242 raw PASS
against the synced golden; raw menu PASS, raw seeded
identical PASS, raw scenes 56/56 PASS. Side-by-side:
docs/images/lifecycle-transitions-sbs.jpg, plus prior
equivalence-notify, raw-divergencies, flip, and
e5-corpus sheets in the PR.

Re-record recommendation: none. Lifecycle and
aggressor-4242 both resolve as stale committed
goldens; locked corpus v4 stands. Binder deletion
still waits on the raw lifecycle movement divergence
above, harness retirement shape, cbot correction leg,
forced AAS reachability, and real-origin OPFS quota.
