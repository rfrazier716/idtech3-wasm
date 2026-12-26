# Architecture notes

## The QVM boundary

Three sandboxed modules (game, cgame, ui), ANSI C compiled by
q3lcc + q3asm to stack-machine bytecode. One entry point,
`vmMain(command, ...)`; host services via `trap_*` syscalls.
Memory is a masked data segment; guest code cannot touch host
memory. Same source can build native DLLs, but bytecode is the
portable, safe form and the one content packs ship.

In Wasm this is a VM in a VM: browser runs Wasm, Wasm runs the QVM
interpreter. Acceptable: interpreted code is only game logic;
rendering, collision, netcode, botlib are engine-native (Wasm).
Escape hatches if profiling ever demands: compile modules to Wasm
side modules, AOT-translate QVM to Wasm, or link statically.
Interpretation preserves "new shooter = new pk3".

## Engine responsibilities

Rendering (scene submission traps, engine draws), BSP collision,
snapshot netcode, sound, filesystem, input. Game modules decide
what exists; the engine decides how pixels get made.

## Known limits (extension targets)

- 1,024 entity cap, woven through snapshot encoding
- MD3 vertex animation (8,192 tris / 4,096 verts per surface,
  32 surfaces, 1,024 frames), no skeletal blending in stock Q3
- Fixed-function materials: diffuse + lightmap + blend stages,
  no PBR, no dynamic shadows
- BSP indoor visibility; outdoor maps fake it with fog/zoning
- Brush collision only; no rigid-body physics
- Botlib AAS tuned for humanoid arena agents

## Embedding API (contract with consumers)

- Create engine instance on a canvas
- Load content pack (pk3 URLs / bytes)
- Input: pointer lock, keyboard; gamepad later
- Transport: datagram send/receive callback (unordered/unreliable
  WebRTC DataChannel; signaling pluggable and outside the engine,
  no portal coupling)
- Lifecycle: start/stop, resize, console command injection

## Rust port note

The Rust reimplementation rebuilds the needed function calls
directly (renderer, filesystem, netcode, VM) rather than relying on
the Emscripten bindings/POSIX emulation layer long-term. Emscripten
is Phase 0 scaffolding for the C engine; the Rust runtime targets
Wasm natively with explicit host imports (canvas/WebGPU, fetch,
datagram transport) behind the embedding API.

## Cbot instrument

Cbot is a client-side bot used as a test instrument, not a player
replacement and not botlib dragged client-side. It connects like a
player, decides from client-visible snapshot state only, and emits
usercmds through the Rust client host's injection point
(`ClientCore::queue_injected_usercmd`, M7.3 interlace), where
the engine stamps `serverTime`; packet encoding, server intake, and cgame prediction
all see the same intent a human would have produced. It never reads
cgame guest memory, server-only state, or out-of-PVS entity truth,
and the QVM trap contract does not change for it. The full plan,
slice acceptance, and removability contract are in
`docs/cbot-campaign-plan.md`.

The runtime additions are the complete list: `runtime::cbot_host`
(sibling to `server_host`) owns the instance, seeded RNG, lifecycle,
and diagnostics; a runtime adapter implements cbot's narrow `World`
trait (sweep, visibility) over `collision::Space`, caller-owned
scratch, collision rules, and that frame's snapshot solids, passed
per call as a capability; one per-frame call from the client input
path builds the client-visible frame view and stamps intent into the
normal usercmd path; default-off controls `cl_cbot`,
`cl_cbot_seed`, `cl_cbot_debug`, `harness_cbot_fault`, read by name
and never pre-registered, so guest cvar handles do not shift in
default-off runs; guardrails allowing `cbot` to depend only on `abi`
and `formats` and `runtime` to name `cbot`. There is no
`cbot -> collision` edge: sensory scope decides dependency shape,
and a player-scoped bot goes through runtime like a client.

Build flag, and who can turn it on: cbot is compiled in only with
`IDT3_CBOT=ON`, which `tools/build.sh` sets solely from the explicit
opt-in `IDT3_CBOT=1` for local profiling and harness runs. The
default build is the distribution build and excludes the instrument
entirely: no `cl_cbot.c` shim, no frame hook in `cl_rust.c`, no
binder crossing, no `runtime::cbot_host`, no `CBOT_CORRECTION`
print in the vendored cgame. A shipped client therefore has no
`cl_cbot` to enable, by cvar, URL, or console; setting it creates an
inert user cvar that nothing reads. Even in a profiling build
`cl_cbot` defaults off and must be set explicitly
(`IDT3_CBOT=1 ./tools/build.sh`, then `+set cl_cbot 1`). The seam
ledger records the two crossings as `feature = "cbot"` seams, and
artifact guardrails require them absent from a default build and
present in a `--feature cbot` build, so the exclusion is checked,
not just intended. Trust model, stated plainly: the build flag
controls the shipped binary only. It is not anti-cheat against a
modified client rebuilt from source with the flag on; nothing
client-side can be. What it guarantees is that the client we
distribute cannot be switched into a bot by its user.

Transition machinery, deleted when the instrument is removed
(Phase 9): the `rust/cbot` crate's binder crossings
`idt3_rs_cbot_decide` and `idt3_rs_cbot_load_map` (AAS bytes on map
change; `binder/seams.toml`), one
`runtime::CbotHost` field in the binder console `Engine` (no Rust
global), the C shim `engine/code/client/cl_cbot.{c,h}`, and the
`CL_Frame` hook in `cl_rust.c` that queues intent through
`ClientCore::queue_injected_usercmd` (M7.3 interlace; the
`CL_CreateCmd` branch in `cl_input.c` is gone).
Cbot is removable by deleting the enumerated files and lines; the
dry-run after slice 1b and at campaign end proves it.

## Server host

Current crossing disposition is the landed M7.3 ledger in
`binder/seams.toml` (311 seams after the botlib/PC interlace:
300 at M7.3 plus 11 rust-pc feature seams from main, 106 retired),
recorded in
`docs/client-campaign-progress.md`. Where the M3-era `removed_by`
statements below say 7.2 for every server-host entry, service, or
observer, the landed disposition supersedes them: the four server
netchan services internalized into the binder over
`netcode::channel`, `game_command` retagged 8.1, bot goal-spoil
retagged 8.2, and twenty crossings retagged Phase 9 instead of
deleting (eight `idt3_rs_sv_host_*` entries because `Com_Frame`
frame order and packet routing stayed C composition, eleven server
services for platform DNS/send and `files.c` search-path semantics,
and the md5 GUID leg retagged 8.1). Deleting those twenty would
have been renaming, not an ownership move; they are the Phase 9
punch list, judged justified at the M7.3 audit.

The server host is the M3 cutover of `engine/code/server/sv_*.c` into
Rust, built in crate slices (M3.2–M3.9) behind one flip (M3.11–M3.13)
following the renderer precedent; M3.13 deleted the flag, the nine
C files from the build, and the decision-helper seams. This section
is the current shape those slices built; `docs/server-campaign-plan.md` §2 and §3 carry
the binding rules and per-slice acceptance. Where this section and the
plan disagree, the plan wins and the disagreement is an escalation.

### Ownership

- `rust/server::Server` is the domain state: seats (the `client_t`
  replacement), configstrings, the reliable-command outbox, the
  snapshot ring, entity sectors, per-entity server data indexed by
  entity number, and the `Lobby` from M2. The existing decision
  modules in `rust/server` (sectors, clip, link, sight, vantage,
  pacing, schedule, liveness, intake, moves, settings, purity,
  download, status, kicks, orders, bulletin, outbox, report) become
  pieces `Server` calls directly instead of C calling them through
  decision-helper seams. Those 56 seams (`removed_by = "7.1 Server
  host"`) died at M3.13 (count 56 -> 0, total 366 -> 310).
- `runtime::ServerHost` is the composition root: it owns `Server`, the
  game VM, frame order, trap routing, the spawn/packet state machine,
  and operator commands registered as `runtime` console commands. It
  holds the `Engine` trait object (below) for services that cannot
  raise.
- `binder/src/server_host.rs` is the C ABI and nothing else: pointer
  lifetimes, `repr(C)` layouts, and span/arena marshaling. No decisions live in the binder.
- `rust/server` stays `no_std` with `forbid(unsafe_code)` and only the
  deps `abi`, `collision`, `netcode`, `formats`. Settings are read
  through the `runtime` console API as plain values, never `cvar_t *`.
- The collision world stays owned where it is (`cm_rust.c` holds it).
  The host borrows it through a binder accessor; that is internal
  Rust, not a seam.

### Guest memory

Game entities and player states stay in guest memory, exactly where
`LocateGameData` puts them. Rust keeps offset, size, and stride for
the entity and player-state arrays and reads and writes through `abi`
views over `&mut [u8]`; it never copies entity or player state into
host structs and never mirrors `client_t`/`svs` field by field.
Per-entity server data that C kept outside the guest (link state,
sector filing, snapshot bookkeeping) lives in `Server`, indexed by
entity number. Guest-buffer quirks are behavior: zero fill exactly
where C zero-fills (`Q_strncpyz` fills, `*buf = 0` does not), and
printed text matches byte for byte because the corpus reads the
console and the ledger.

### Reentrancy

The QVM runtime suspends on every trap, so nested game calls are
plain Rust recursion: a trap that drops a client re-enters the game
with `GAME_CLIENT_DISCONNECT` through `ServerHost::call_game` before
the outer trap returns, as C did. Two rules make that borrow-safe:
the VM and the rest of the host state are separate fields so borrows
split across the call, and no reference into `Server` is held across
a VM call — seats and entities are named by index and re-borrowed
after the call returns. The `EA_*` botlib client-command traps are
answered by the host itself, so `BotClientCommand` never re-enters.

### Errors and requests

No longjmp crosses a Rust frame. Errors are values
(`Result<_, Fault>`); `G_ERROR` comes back from the game as a `Fault`
and becomes `RaiseDrop` only after Rust has unwound to the host
entry, where the C shim raises it. A C operation that may raise, or
that re-enters the server at the top level, is never called directly:
the state machine returns it as a request and no Rust frame is live
while C performs it.

```rust
enum Step { Done, Request(EngineRequest) }
enum EngineRequest {
    ClientMapLoading,        // CL_MapLoading: may drop to menu
    FsRestart,               // FS_Restart / FS_ConditionalRestart
    CmLoadMap,               // CM_LoadMap: raises on a bad map
    HunkClear,               // Hunk_Clear: frees under live pointers
    RunCommand { redirect, command }, // rcon / operator command execution
    RaiseDrop(msg),          // Com_Error(ERR_DROP) after unwind
    RaiseFatal(msg),         // Com_Error(ERR_FATAL) after unwind
}
```

The C shim performs the request, then calls the `resume` host entry
with the result; `resume` continues the state machine to the next
`Step`. Spawn, map change, restart, and shutdown (M3.10) are
sequences of these steps in C's order, and that order is behavior.

### Host entries (C to Rust)

Nine entries, all in `binder/src/server_host.rs`, all debt with
`removed_by = "7.2 Client host and network channel"`. Each replaced
the named C call sites at the M3.11 flip; since M3.13 they are the
only server.

| Entry | Replaces | Call sites |
|---|---|---|
| `idt3_rs_sv_host_init` | `SV_Init` | `common.c:2906` |
| `idt3_rs_sv_host_shutdown` | `SV_Shutdown` | `common.c:313,339,360,387,2449`, `cl_main.c:1745`, `sys_main.c:770` |
| `idt3_rs_sv_host_frame` | `SV_Frame` | `common.c:3417`, `cl_main.c:1750` |
| `idt3_rs_sv_host_frame_msec` | `SV_FrameMsec` | `common.c:3341` |
| `idt3_rs_sv_host_packet_event` | `SV_PacketEvent` | `common.c:2220` |
| `idt3_rs_sv_host_send_queued` | `SV_SendQueuedPackets` | `common.c:3371` |
| `idt3_rs_sv_host_game_command` | `SV_GameCommand` | `console_rust.c:377` (product), `cmd.c:803` (reference arm) |
| `idt3_rs_sv_host_shutdown_game_progs` | `SV_ShutdownGameProgs` | `common.c:1712` |
| `idt3_rs_sv_host_resume` | — (new) | the C shim, after performing an `EngineRequest` |

Every entry returns a `Step` (or a plain value for `frame_msec` and
`send_queued`); the shim loops on `Request` until `Done`. There is no
bot-frame entry: `SV_BotFrame` is called only inside the server
(`sv_init.c:622,679`, `sv_main.c:1448,1512`; `cl_main.c:163` declares
it and never calls it), so `host_frame` covers it (M3.1b).

### Engine services (Rust to C)

The `Engine` trait is the only way the host calls C directly, and
every method must be unable to raise under its stated precondition.
The precondition is part of the contract: the host establishes it in
Rust before the call, and the binder shim asserts it in debug builds.
Each service gets a `seams.toml` entry with this justification copied
into it at M3.11.

| Service | C backing | Cannot raise because |
|---|---|---|
| `idt3_c_sv_milliseconds` | `Sys_Milliseconds` (`sys_unix.c:571`) | reads the virtual clock or `gettimeofday` only; no error path |
| `idt3_c_sv_send_packet` | `NET_SendPacket` (`net_chan.c:422`) | `NA_BAD`/`NA_BOT` return early and loopback is handled in C, so `Sys_SendPacket`'s bad-address `Com_Error` (`net_ip.c:656`) is unreachable for the address kinds the host holds (IP, IP6, broadcast, multicast6, loopback, bot). Precondition: address kind is one of those. The `sv_packetdelay` queue allocates with `S_Malloc`; zone exhaustion there raises, as it does everywhere in C, and is accepted as the allocator class, not a service defect |
| `idt3_c_sv_netchan_transmit` | `Netchan_Transmit` (`net_chan.c:181`) | its only raise is `length > MAX_MSGLEN` (`net_chan.c:189`); precondition: the host checks the length in Rust first and turns an oversize message into `RaiseDrop` itself, preserving the `ERR_DROP` semantics without the longjmp |
| `idt3_c_sv_netchan_transmit_next_fragment` | `Netchan_TransmitNextFragment` (`net_chan.c:157`) | no raise in the body; sends through `NET_SendPacket` under the same address precondition |
| `idt3_c_sv_netchan_process` | `Netchan_Process` (`net_chan.c:212`) | verdicts are return values; the body only prints. Returns the assembled payload after the netchan header with the verdict (M3.4: a verdict alone loses the message intake reads) |
| `idt3_c_sv_fs_open_read` | `FS_FOpenFileRead` (`files_rust.c:222`) | raises only on a NULL filename, an uninitialized filesystem, or reopening a pak for `uniqueFILE` (`files_rust.c:151,172,228`). Preconditions: non-NULL name from Rust, host runs only after FS init, and `uniqueFILE` is always true in the shim (the host may hold several opens of one file; M3.11), so the reopen raise is the one precondition the shim owns |
| `idt3_c_sv_fs_read` | `FS_Read` | reads into a Rust-owned buffer through a handle from `fs_open_read`; a short read is a return value |
| `idt3_c_sv_fs_write` | `FS_Write` | writes from a Rust-owned buffer through a valid handle; needed by the game FS traps and the ban file |
| `idt3_c_sv_fs_open_write` | `FS_FOpenFileWrite_HomeData` / `FS_FOpenFileAppend_HomeData` (files.c:905, :926) | added M3.7 (closes the M3.1b opener finding): the game FS trap's write modes and the ban file need it and nothing else covers them. Failure is a zero handle. Precondition: the host refuses path names `FS_CreatePath` would raise on (files.c:594) in Rust first, as `Fault::Fatal` |
| `idt3_c_sv_fs_seek` | `FS_Seek` (files.c:1650) | added M3.7 for `G_FS_SEEK`. Precondition: origin validated in Rust; a bad origin is `Fault::Fatal` with C's text instead of the raise at files.c:1713 |
| `idt3_c_sv_fs_file_list` | `FS_GetFileList` (files.c:2413) | added M3.7 for `G_FS_GETFILELIST`; names copied out, guest buffer packing is dispatch's |
| `idt3_c_sv_fs_close` | `FS_FCloseFile` | closing a handle the host owns; no error path |
| `idt3_c_sv_fs_checksums` | `FS_LoadedPakChecksums`, `FS_ReferencedPakChecksums`, `FS_FileIsInPAK`, `FS_ComparePaks` (`files_rust.c:302,632,708`) | pure queries over the mounted search paths under the same non-NULL and initialized preconditions; results are copied out as spans before returning |

`removed_by` for these is `"7.2 Client host and network channel"`,
except `idt3_c_sv_milliseconds`, which is platform surface and takes
`"9 Emscripten removal"`.

Two planned services turned out to be able to raise and are designed
differently; neither is a plain `Engine` method.

- **Botlib can raise.** `BotImport_Print` raises `ERR_DROP` on
  `PRT_EXIT` (`sv_bot.c:163`) and `BotImport_HunkAlloc` raises when
  hunk marks are set (`sv_bot.c:309`). So the botlib adapter in
  `sv_bot_rust.c` captures `PRT_EXIT` as a value instead of raising:
  it records the message, returns to botlib, and the host checks the
  capture after every botlib call and turns it into `Fault` then
  `RaiseDrop` after unwinding, preserving the drop semantics without
  a longjmp over Rust. `HunkAlloc` keeps its raise unreachable by
  precondition: no hunk marks are set while botlib runs, which the
  spawn sequencing in M3.10 guarantees and the adapter asserts.
- **Harness observers can raise on open.** `Harness_MatchTick`'s lazy
  open raises `ERR_FATAL` if the ledger file cannot be written
  (`sv_harness.c:108`), and the net harness raises on a bad schedule
  config (`sv_net_harness.c:76`). So observer setup is not a service:
  it happens on the C side during the spawn request sequence, before
  the first frame, where a raise crosses no Rust frame. Once open,
  the per-tick, per-trap, and per-usercmd observer calls only format
  and `fprintf`, and those are services.

### Botlib

The engine/game boundary for bots — what is clean engine work, what
is game policy, and where game concepts cross into engine space — is
inventoried in [botlib-architecture.md](botlib-architecture.md).

Botlib stays C (`removed_by = "8.2 Bots"` for everything in this
subsection). The game trap range for bots goes through one adapter
seam, `idt3_c_bot_trap(n, args, guest_base, mask)`, implemented in
the new `engine/code/server/sv_bot_rust.c` (written in the M3.7
fill; design below), which also owns botlib setup, shutdown, and
map load behind three lifecycle services (`idt3_c_bot_setup`,
`idt3_c_bot_shutdown`, `idt3_c_bot_load_map`) under the capture
rule above. There is no start-frame lifecycle service:
`BOTLIB_START_FRAME` is a game trap and rides the adapter, and
`SV_BotFrame` is a game call (`BOTAI_START_FRAME`, sv_bot.c:434),
not a botlib call — the M3.6 frame body's `Engine::bot_frame`
step re-routes to `call_game` in the M3.7 fill and the service is
deleted (it was never in the crossing count). Three `BOTLIB_*`
traps never reach the adapter because the host answers them:
`GET_SNAPSHOT_ENTITY`, `GET_CONSOLE_MESSAGE`, and `USER_COMMAND`
(sv_bot.c:571, :629; sv_game.c:478). Botlib's
read-only world queries call back into Rust over a shared view the
host passes into the call; they mutate nothing:

`idt3_rs_sv_bot_trace`, `idt3_rs_sv_bot_entity_trace`,
`idt3_rs_sv_bot_point_contents`, `idt3_rs_sv_bot_in_pvs`,
`idt3_rs_sv_bot_bsp_entity_data`, `idt3_rs_sv_bot_model_bounds`
(replacing `BotImport_Trace` and its siblings, `sv_bot.c:175-258`).
`BotImport_Print`, `GetMemory`/`FreeMemory`, `HunkAlloc`, and the
debug-polygon imports stay in C inside the adapter file; they are not
seams.

`sv_bot_rust.c` as built (M3.7): the adapter
holds the `botlib_export` pointer and the import table
(`SV_BotInitBotLib`, sv_bot.c:525) with the read-only imports
replaced by the six callbacks above, each taking the shared-view
pointer the host passed into the current adapter call. The view is
an opaque host pointer valid only for that call; callbacks cast it
back in the binder and answer from the domain world and guest
layout. `BotImport_Print` captures `PRT_EXIT` (message recorded,
returned as a value; other types print as C does).
`BotClientCommand` captures `(client, command)` into a queue the
adapter returns with the call; the host runs each as a nested
`GAME_CLIENT_COMMAND` before answering the trap. That is
order-exact because every `EA_*` body ends with its
`BotClientCommand` call (be_ea.c:51-137): nothing in botlib runs
after it within the trap. `HunkAlloc` asserts no hunk marks are
set (the M3.10 spawn sequencing precondition) instead of raising.
Lifecycle services share the capture rule and return the same
answer shape as the trap adapter.

### Harness observers

The ledger writer `sv_harness.c`/`sv_net_harness.c` stays C, because
the corpus goldens depend on its bytes. Its reads of `svs`/`sv`/`gvm`
become arguments the Rust host passes through observer services
(`idt3_c_sv_harness_tick`, `idt3_c_sv_harness_game_trap`,
`idt3_c_sv_harness_usercmd`, plus `idt3_c_bot_spoil_goal` for the
goal fault, `removed_by = "7.2 Client host and network channel"`),
set up as described above. The game-trap observer fires after
dispatch with the trap words and return value, as
`Harness_MatchGameTrap` does (sv_harness.c:255); a faulting trap is
never observed. Hashes (players, entities, guest memory) are
computed host-side over the same bytes C hashes and passed as
values; snapshot rows arrive as plain structs. One correction to
the earlier text: observers do feed back, through the ledger's
fault injection — usercmd yaw, entity velocity, goal spoil, packet
loss (sv_harness.c:124). Those four are explicit return values the
host applies at the same points C mutates, never hidden state; with
faults off the observers only observe and the ledger stays
byte-identical across the flip. The packet and net observers
already live on the C side of `NET_SendPacket` and stay there.

### Crossing count

The flip adds 42 crossings: 9 host entries, 15 engine services,
4 botlib adapter/lifecycle services, 2 debug-polygon services,
6 botlib callbacks, 5 harness observers, and `atan2`. The M3.7
scaffold amended the earlier 33: FS gained open-write, seek, and
file-list for the game FS traps (+3), botlib start-frame turned
out to be a game trap on the adapter rather than a lifecycle
service (-1), and the goal-spoil fault needs its own observer
service (+1), for 36. The M3.11 scaffold audit amended 36 to 42,
each addition a linker symbol the earlier count had folded into
a neighbor: `netchan_setup` (no service carried
`Netchan_Setup`; peer/qport/challenge are host state at connect
settle), `classify` (address spelling plus LAN/local
classification for seats the shim cannot see), the two
debug-polygon services (own symbols in the adapter, so own
entries by binder rule 9), `harness_entity_fault` (inside
`Harness_MatchTick` in C, but the host must mutate guest memory
between the verdict and the tick hash, so it crosses separately),
and `atan2` (platform math, beside `sin`/`cos`). That is above
the plan's early 25-32 estimate because FS is eight services
rather than one and botlib lifecycle is counted separately from
the trap adapter; the count is exact and the M3.11 fill was
audited against it. Against that, M3.13 deletes the 56
decision-helper seams, so the server ledger falls by 14 net and
what remains is host entries, non-raising services, the botlib
contract, and observers — each with a later `removed_by`. The
full table with justifications is in the M3.11 scaffold progress
entry; the `seams.toml` entries landed with the symbols in the
M3.11 fill (binder rule 9), each with a cannot-raise note.

### Host dry run

M3.2–M3.9 do not change the product, so they are validated by crate
tests plus a native host dry run: a `runtime` integration test that
constructs a `ServerHost` over a fake `Engine` (recorded sends, a
scripted clock, in-memory FS) and a scripted fake game behind the
same `call_game` interface the real QVM uses from M3.7. The fake game
answers `GAME_INIT`, client connect/begin/disconnect, and
`GAME_RUN_FRAME` from a script and records every trap the host
dispatches, so trap order and arguments are assertable before the
real VM exists. When `dist/baseoa` QVMs are present the same test
also loads the real game module and skips that leg otherwise; assets
are never committed.

What the fake game covers: M3.2 seat lifecycle including the
`GAME_CLIENT_CONNECT` accept/refuse path and drop-inside-a-trap
reentrancy; M3.3 linking and sector filing over scripted entities,
with sector counts pinned against a recorded C expectation; M3.4
intake, moves, and gamestate against recorded byte streams; M3.6 the
frame body over hundreds of frames, snapshot entity-set selection,
rate, and timeouts. What it cannot cover: real trap semantics and
the exact trap transcript (M3.7/M3.8 fixtures), botlib behavior
(M3.7, real adapter), spawn ordering against real FS/CM/hunk
(M3.10), and anything the corpus observes, which only the M3.11 flip
and M3.12 corpus run can judge. An acceptance item the dry run
cannot reach yet is recorded as an ignored test naming the slice
that unblocks it, never silently dropped.

## Client host and transport

The client host is the 7.2 cutover of `cl_main.c`, `cl_parse.c`,
`cl_input.c`, `cl_net_chan.c`, `cl_cgame.c`, `cl_scrn.c`, and
`cl_keys.c`, plus the product paths in `net_chan.c`, `net_ip.c`, and
`msg_rust.c`, into Rust. Since the M7.3 deletion the Rust client is
the only product client: those ten C files are out of the build and
their source stays in the tree as reference, not built. There is no
flag and no C fallback. The frame-order and packet-routing paths in
`common.c` did not move; they are Phase 9 composition (see the
twenty-crossing disposition above), and `NET_Event`/`NET_SendPacket`
in `net_retained.c` remain the Phase 9 platform dispatch under them.
`docs/client-campaign-plan.md` carries the binding rules and slice
acceptance; `docs/client-campaign-progress.md` carries the landed
deletion set, retained-service owners, and crossing arithmetic
(328 seams before, 300 after, 106 retired; deletions and retags
reported separately; 311 after merging main's 11 rust-pc feature
seams at M8.3 hand-off).

### Ownership

- `rust/client` is the domain state: connection/session state,
  snapshot ring and parse state, configstrings, reliable commands
  both ways, downloads, demo state, server-browser state, key/button
  state, bindings needed by input, usercmd generation, and client
  timing state. It stays `no_std` with `forbid(unsafe_code)` and only
  the sanctioned deps `abi`, `netcode`, and `formats`. Prediction
  movement stays in the cgame guest; the host moves commands, snapshot
  state, and timing inputs, not physics.
- `runtime::ClientHost` is the composition root: cgame VM ownership,
  trap routing, frame order with `ServerHost`, transport intake, and
  renderer/audio/UI/console/cinematic retained-service calls. Settings
  arrive as plain values through the runtime console API, never as
  `cvar_t *`.
- The binder is the C ABI and nothing else: pointer lifetimes,
  `repr(C)` layouts, and span/arena marshaling. No decisions live in
  the binder.
- Guest memory stays guest memory. Snapshot entities and player state
  are read and written through `abi` views where the protocol or guest
  owns them; Rust does not mirror `clientActive_t`,
  `clientConnection_t`, or `clientStatic_t` field by field.

### Errors and requests

No longjmp crosses a Rust frame. Errors are values. A C operation that
may raise, or that re-enters the client at the top level, is returned
as a request and performed by the shim with no Rust frame live, then
resumed with the result. Direct Rust-to-C services must be unable to
raise under a stated precondition, with that justification copied into
`binder/seams.toml` when the symbol lands.

### Transport

Engine and game code see unreliable, unordered datagrams addressed to
an opaque endpoint. In-memory transport serves lockstep tests, native
UDP serves standalone use, and a browser datagram callback serves an
unordered/unreliable WebRTC DataChannel. Signaling and portal
integration are outside the engine contract.

The adapter supplies endpoint identity, display spelling, local/LAN
classification, optional IP facts for legacy ban/status behavior,
maximum datagram size, and explicit capabilities for broadcast,
multicast, discovery, master-server, and authorize-server
reachability. Engine code does not parse socket addresses. Qport,
challenge numbers, sequencing, fragments, reliable commands, rate
limiting, and snapshot delta state are engine protocol, not transport
behavior. Send outcomes are explicit, and an adapter must not silently
add ordering, retransmission, reliability, or truncation.

Loopback/listen-server traffic is an in-memory adapter endpoint, not a
special protocol mode. Demo playback is a client input source with
stock demo semantics, not a transport adapter.

### Retained services

The retained surface lives in two adapters extracted from the
reference files with provenance comments: `cl_retained.c` (8.1 key
bindings/chat/console fields, input command registration, screen
draw helpers, cgame trap service and VM lifecycle, retained command
handlers, `CL_InitRetained` registration; 8.3 VoIP/Mumble; 8.4 video
command handlers; Phase 9 mirror globals, renderer init/shutdown,
hunk/memory flush, harness ledger, and the `CL_FirstSnapshot`
first-snapshot mirror leg) and `net_retained.c` (Phase 9 platform
sockets/DNS, loopback buffers, packet queue, `NET_Event` dispatch,
`NET_SendPacket` routing, OOB print, address spelling/compare/LAN
classification, multicast, `Netchan_Init` cvars, plus `MSG_Init` and
the empty `MSG_ReportChangeVectors_f`). UI host, console, and
cinematics remain 8.1 (`cl_cin.c` and `cl_console.c` left the
build at E2 deletion, shim entry points over Rust state;
`cl_ui.c` stays until the UI guest lifecycle lands, its trap
handler renamed `*_C` where the shim owns the entry); botlib
remains 8.2; VoIP and Mumble remain 8.3; AVI remains 8.4 (`cl_avi.c`
stays in the build); platform, filesystem shim, collision shim,
sound glue, renderer shim, `sv_rust.c` request/observer shim, and
harness observers remain Phase 9. Nothing in either adapter parses
server messages, generates usercmds, owns connection state, or
sequences channels; those are Rust. Packet dispatch and routing of
already-composed datagrams do remain in `net_retained.c` as Phase 9
platform surface.
