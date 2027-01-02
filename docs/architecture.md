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

## Raw host

The product is `dist/host_web.wasm`: a raw `wasm32-unknown-unknown`
Rust module (`rust/host-web`) plus the hand-written JS shell in
`web/host.js`, assembled by `tools/build.sh` with `web/index.html`
as the entry and `web/raw.html` as the game page. No Emscripten,
SDL, binder, or retained C shim is in that artifact. The binder
and the Emscripten harness build are deleted; Emscripten remains
only for differential-check C arms and building the frozen all-C
reference from history.

The host contract (`rust/host-web/src/contract.rs`) is stepped:
the shell delivers one `FrameInput` per step (clock, input events,
received datagrams, completed fetches and storage operations) and
receives `HostRequest` values back. Nothing re-enters the engine
from an async callback; fetch, storage, and transport settle
through the shell and arrive as input on a later step. Host imports
are an explicit allowlist (`rust/host-imports-target.txt`), checked
by the guardrails product mode.

Storage is OPFS for both classes: fetched content packs and
writable game data (config, saves) live under one origin-private
directory, behind a clean contract seam so a native shell can
replace the backend. Writes are write-temp-rename atomic; a persist
denial is surfaced in the console, not a boot failure. Demos are
not retained in OPFS: a recording downloads to the user's machine
on completion instead of accumulating in the cache. Pack fetches
are issued by the composition on its first step and mount when
they land; the UI guest loads after them.

Packs rest whole in OPFS and are never held in memory, in the
shell or in the module. The engine worker streams a download into a
temp file, renames it over the target, and opens a sync access
handle (read-only where the browser has modes, so tabs share one
cache); the module reads ranges through `storage.read_range` and
keeps only each pack's central directory. There is no RAM-backed
fallback: when a pack cannot rest in storage the fetch fails with
the reason and its numbers in the console.

- OPFS unavailable: every pack fetch fails `Unavailable`, with an
  explicit console error.
- Quota exceeded: cached packs this session did not ask for are
  evicted (other versions of the same file first, then any other
  pack), the download restarts once per tier, and a pack that still
  does not fit fails `QuotaExceeded` with the needed and available
  bytes. Packs open here are never evicted.
- Locked by another tab: a bounded retry, then a failure that names
  the file and the wait.
- A short read, an I/O error or a bad range answers the module with a
  negative code that becomes a read error, never a crash.

Frame jank detection and rage-shake capture live only in the debug
build (`dist-debug/`, `web/engine-worker-debug.js`, `web/raw-debug.html`,
`web/jank.js`, `web/capture.js`); the product build (`dist/`) strips
them so release frames carry zero timing, ring-buffer, or screenshot
overhead, enforced by `tools/check-rust-guardrails.py product`. The
monitor times the drain, step and execute phases of each frame against
a rolling median baseline (300-frame / 5 s ring), classifies episodes
into `engine_work`, `storage_io`, or `scheduler_jitter`, and emits one
structured console line per hitch episode naming the dominant phase,
the input queue depth and the longest synchronous pack read
(`storage.read_range` is timed into the recorder, attributing by pack
path, offset and duration). Capture keeps bounded rings of console
lines (the logcat: every engine log line with frame and timestamp),
input events, frame times, jank events, and optional per-frame engine
telemetry (`engine.jsonl` under `?telemetry=1`), and freezes them into
a local zip bundle with a synchronous `gl.readPixels` screenshot taken
inside `Present` and browser/GPU facts. Triggers funnel into one entry
point: Enter five times on the debug page, `window.__rageShake` /
`window.__rawHost.rageShake` for automation, and auto-dump on jank
events when automation enables it (off by default, cooldown and
sliding `maxPerMinute` limited, streamed to the page via
`takeAutoBundles()` or local `--serve` upload instead of downloads).
The in-game `rageshake` console command has no shell path yet and a
replayable demo segment is not captured, both named in the bundle
manifest.

![Boot menu from the E2E run that first produced jank lines](images/jank-boot-menu.jpg)

![Aggressor smoke run whose step phase took 56 ms](images/jank-aggressor-smoke.jpg)

![Menu captured inside a rage-shake bundle](images/rage-shake-bundle-menu.jpg)

## Cbot instrument

Cbot is a client-side bot used as a test instrument, not a player
replacement and not botlib dragged client-side. It connects like a
player, decides from client-visible snapshot state only, and emits
usercmds through the Rust client host's injection point
(`ClientCore::queue_injected_usercmd`, M7.3 interlace), where
the engine stamps `serverTime`; packet encoding, server intake, and cgame prediction
all see the same intent a human would have produced. It never reads
cgame guest memory, server-only state, or out-of-PVS entity truth,
and the QVM trap contract does not change for it. This section is
the removability contract.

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
entirely: no cbot host in the composition, no `CBOT_CORRECTION`
print in any shipped guest. A shipped client therefore has no
`cl_cbot` to enable, by cvar, URL, or console; setting it creates an
inert user cvar that nothing reads. Even in a profiling build
`cl_cbot` defaults off and must be set explicitly
(`IDT3_CBOT=1 ./tools/build.sh`, then `+set cl_cbot 1`). Product
guardrails require cbot markers absent from the distribution
artifact, so the exclusion is checked, not just intended. The
correction leg's instrumented cgame is built check-locally by
`tools/build-instrumented-cgame.py` and never enters `dist/`. Trust model, stated plainly: the build flag
controls the shipped binary only. It is not anti-cheat against a
modified client rebuilt from source with the flag on; nothing
client-side can be. What it guarantees is that the client we
distribute cannot be switched into a bot by its user.

Cbot is removable by deleting the `rust/cbot` crate, its
host-web feature wiring, and the check.

## Server host

The server host is Rust: `rust/server` owns the domain state and
`engine::server::ServerHost` owns the spawn and shutdown sequences
and frame order, and drives the registered `ServerGame` only through
`contracts` (see Game contracts below). For QVM games that game is
the qagame adapter (`runtime::qagame`), which owns the VM and its
trap dispatch. The nine C server files are
out of the product build; their source stays as reference. The
binder that once crossed to them is deleted. This section is the
contract.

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
- `engine::server::ServerHost` is the server's composition root: it
  owns `Server`, the one `ServerGame` the `Composition` registers
  (built at each spawn), frame order, the spawn/packet state machine,
  and operator commands registered as console commands. It implements
  the server capability contexts (`ServerCtx`) over core state and
  holds the `Engine` trait object (below) for platform services that
  cannot raise. It never names the VM: the qagame adapter owns it and
  routes traps, reaching core mechanism the QVM needs at C's points
  (drops, bot seats, botlib, guest scope) through
  `ServerCtx::legacy`, which native games cannot name.
- `rust/server` stays `no_std` with `forbid(unsafe_code)` and only the
  deps `abi`, `collision`, `netcode`, `formats`. Settings are read
  through the `runtime` console API as plain values, never `cvar_t *`.
- The collision world is owned by the composition; subsystem
  access is internal Rust, not a seam.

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

Nine entries, formerly C-to-Rust crossings; since the binder
deletion they are internal runtime calls with the same shapes.
Each replaced the named C call sites at the M3.11 flip; since
M3.13 they are the only server.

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
Rust before the call, and debug builds assert it.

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

Botlib is Rust (`rust/bots`, with the shared script parser in
`rust/script`). The engine/game boundary for bots — what is clean
engine work, what is game policy, and where game concepts cross
into engine space — is inventoried in
[botlib-architecture.md](botlib-architecture.md).

The game trap range for bots is answered by the Rust host: three
`BOTLIB_*` traps never reach botlib because the host answers them
(`GET_SNAPSHOT_ENTITY`, `GET_CONSOLE_MESSAGE`, and `USER_COMMAND`),
and `BOTLIB_START_FRAME` is a game trap, not a botlib call. C
botlib is out of the product build; its source stays as reference,
and the harness/reference build can still link it
(`IDT3_RUST_BOTLIB=0` is refused there: the Rust botlib is the
default and the comparison machinery is harness-only). Named
divergences from C are recorded where they live, in
`rust/bots/src/instance.rs` (forced AAS reachability derivation is
not ported; precompiled `.aas` is trusted) and
`rust/bots/src/dispatch.rs`.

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

## Game contracts

`rust/contracts` is the surface a game is written against:
`ServerGame` and `ClientGame`, the contexts that lend capability
traits (world, net, cvars, commands, vfs, clock, log on the server;
snapshots, assets, scene, draw2d, sound, input, commands, cvars, vfs,
clock, log on the client), ids, and `GameFault`. An app registers one
constructor per side in an `engine::Composition` (with a short name
for host logs); both `None` is the no-game build. A QVM game and a
native game are the same thing to the hosts: the QVM adapters are
`ServerGame` / `ClientGame` implementations in the legacy tier.

Every capability method has a real caller, a legacy adapter's trap
decode or the native proof game (`tools/check-capability-callers.py`,
in sanity and CI). With `legacy-qvm` off, the legacy capability set
is not compiled: `tools/check-legacy-symbols.py` scans the linked
legacy-off modules for its symbols and strings
(`rust/README.md`, Deletability leg (b)).

The client game is application-lifetime: the host builds it once,
and a renderer reopen (late packs, a map load, `vid_restart`) reaches
it as `ClientGame::renderer_restarted`, after which it re-registers
what it holds. The QVM adapter maps that notice to `UI_SHUTDOWN` then
`UI_INIT` and keeps cgame; a native game keeps its shell and session
state. The host has no per-game behavior: the composition's name only
labels its log lines.

## Client host and transport

The client host is Rust: `rust/client` owns connection and session
state, snapshot parse, input and usercmd generation, downloads,
demo state, and the server browser; `engine::client::ClientHost`
owns the one application-lifetime `ClientGame`, its phases (shell,
loading, session, console fallback), screen orchestration and client
frame order, and drives the game only through `contracts`. For QVM
games that game is the cgame+ui adapter (`runtime::client_game`). It
is the only product client: the ten C client and transport files
are out of the build, their source retained as reference, with no
flag and no C fallback. Channel sequencing and message parsing are
Rust (`rust/netcode`), including the server seat channels. This
section is the contract.

### Ownership

- `rust/client` is the domain state: connection/session state,
  snapshot ring and parse state, configstrings, reliable commands
  both ways, downloads, demo state, server-browser state, key/button
  state, bindings needed by input, usercmd generation, and client
  timing state. It stays `no_std` with `forbid(unsafe_code)` and only
  the sanctioned deps `abi`, `netcode`, and `formats`. Prediction
  movement stays in the cgame guest; the host moves commands, snapshot
  state, and timing inputs, not physics.
- `engine::client::ClientHost` is the client's composition root: it
  builds the registered `ClientGame` once per application (a renderer
  restart is a `renderer_restarted` notice to the same instance, never
  a rebuild), sequences frames with `ServerHost`, takes transport
  intake, and implements the client capability contexts
  (`ClientCtx`, `ShellCtx`, `SessionCtx`) over `ClientState` and the
  platform services (`RetainedServices`, whose `native_*` methods are
  the one body of each renderer, sound, file and cvar capability).
  Settings arrive as plain values through the console API, never as
  `cvar_t *`.
- The cgame+ui adapter owns both VMs. It decodes every capability
  trap onto the same contexts a native game gets, so a QVM trap and a
  native call run one implementation. Only the legacy set stays
  trap-shaped on the services, behind the `legacy-qvm` feature: file
  handles, `CG_CM_*` collision, PC parser, cinematics, entity tokens,
  memory and math, clipboard, client state, LAN cache. The adapter
  also keeps the module plumbing (`EXEC_NOW`/`EXEC_INSERT`,
  `*_UPDATESCREEN`, the glconfig and gamestate images, the LAN
  browser) on `ClientState`, reached through `ClientCtx::legacy`.
- Guest memory stays guest memory. Snapshot entities and player state
  are read and written through `abi` views where the protocol or guest
  owns them; Rust does not mirror `clientActive_t`,
  `clientConnection_t`, or `clientStatic_t` field by field.

### Errors and requests

No longjmp crosses a Rust frame. Errors are values. A C operation that
may raise, or that re-enters the client at the top level, is returned
as a request and performed by the shim with no Rust frame live, then
resumed with the result. Direct Rust-to-C services must be unable to
raise under a stated precondition, with that justification
recorded beside the service.

### Transport

Engine and game code see unreliable, unordered datagrams addressed to
an opaque endpoint. In-memory transport serves lockstep tests, and a
browser datagram callback serves an unordered/unreliable WebRTC
DataChannel. Signaling and portal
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
handler renamed `*_C` where the shim owns the entry); VoIP and Mumble remain 8.3; AVI remains 8.4 (`cl_avi.c`
stays in the build); platform, filesystem shim, collision shim,
sound glue, renderer shim, `sv_rust.c` request/observer shim, and
harness observers remain Phase 9. Nothing in either adapter parses
server messages, generates usercmds, owns connection state, or
sequences channels; those are Rust. Packet dispatch and routing of
already-composed datagrams do remain in `net_retained.c` as Phase 9
platform surface.
