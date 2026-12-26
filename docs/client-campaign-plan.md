# Client Campaign Plan: M5–M8 (`client-host-campaign`)

Written 2026-12-24 from main `f489923`. Ryan approved this plan as
written on 2026-12-24. Pipeline: **plan → scaffold → execute → audit →
verify**. The arbiter owns evaluation, scaffolds, executor briefs,
verdicts, and reporting. Check-ins run every 15–20 minutes for short
slices and at least hourly for long work while work is pending. Ryan approves the flip verdict after M7.1 and
the deletion verdict after M7.2. Routine slice verdicts do not idle for
Ryan. Escalate only plan changes, flip/default/deletion verdicts, and
scope-changing defects.

Binding context, read before every slice: `AGENTS.md`,
`docs/campaign-state.md`, `docs/architecture.md` (Client host and
transport), this plan §2, the slice section in §4, and the latest entry
in `docs/client-campaign-progress.md`. Do not read the whole server
campaign history unless the slice names it. Prefer `rg -n` with capped
output over broad file reads.

Cbot runs in parallel in its own worktree and chat. This campaign does
not touch that worktree. Interlace is decided by who finishes first:
if cbot lands first, M6.3 preserves its usercmd injection point as an
explicit client-host interface; if 7.2 lands first, cbot rebases onto
that interface instead of growing a second transport.

## 1. Where we are

- Base: main `f489923`, server campaign and M4 closeout merged.
- Corpus v3. S1–S7 pass. S8 fails only the known virtual-clock
  subcheck; its threshold stays untouched and it is tested against a
  real build later (Ryan, 2026-12-24).
- Cargo: 631 tests passing at M4 closeout. G4 determinism is fixed,
  with no carve-out.
- Crossings: 310 total, 97 retired. 179 are tagged
  `removed_by = "7.2 Client host and network channel"`: 85 contract
  C-to-Rust, 18 contract Rust-to-C, 55 seam C-to-Rust, and 21 seam
  Rust-to-C. §3 classifies all 179. The tag is not a promise that all
  179 disappear in 7.2.
- Wasm: about 2.85M against the 2.9M budget. Size discipline returns
  in Phase 9. Do not contort code to fit during 7.2; report size
  plainly and escalate a budget crossing as a budget decision.
- Dedicated-server behavior is broadly untested. §2.5 states exactly
  what 7.2 covers and what it defers.

## 2. Rules and decisions for every slice

### 2.1 Executor protocol

1. Fresh session. Read the binding context above and check `git log -1`
   against the slice base named in the brief. The previous slice's
   acceptance and audit must be recorded in the progress doc. If they
   are not, stop and escalate.
2. Work directly on `client-host-campaign`, one slice at a time, with
   linear commits prefixed `[M5.2]`, `[M6.1]`, and so on. Never touch
   `main`, never merge, never resume the loop or its systemd/watchdog
   machinery.
3. Use a slice-local cargo target directory when the brief names one.
   Do not share a target directory with another live executor.
4. Push only after the slice acceptance checks pass. A failed attempt
   is reset locally to the slice base. Never force-push anything
   already pushed.
5. Append a progress entry at the end of the slice: what moved, every
   check actually run with its result, crossing delta with running
   count, surprises, divergences, and the next slice. A check that was
   written but not run is recorded as not run, with the reason.
6. Do not touch files outside the slice's *Touches* list. The
   exception is docs that describe the code moved, `binder/seams.toml`,
   `binder/retired.toml`, and crate READMEs.
7. Public work carries only the handle `rfrazier716`. No personal name
   in public commits or files.
8. Say subsystem, never "organ".

### 2.2 Scaffold and defect-flag rule

The arbiter scaffolds compiling interfaces before executor fill:
signatures, structs, enum arms, request/service shapes, stub bodies,
and ignored acceptance tests. Compilation reviews the plan before
bodies are written.

- Public signatures, field names, enum arms, and codes in a scaffold
  are binding. Private helpers are free.
- If a scaffold cannot express what C does, that is an interface
  defect. Stop and escalate with C file/line evidence, the signature
  that fails, and a proposed fix. Flagging a defect is success.
- Never work around a defect with extra parameters, changed types,
  adapter layers, statics, globals, side channels, field reuse,
  `#[allow]`, or unsafe code.
- Expected non-defect edits: removing scaffold `#[allow(dead_code)]`
  once used, adding binder exports and seam entries where the slice
  names them, and turning the slice's ignored tests into passing
  tests. Deleting an acceptance test is a defect report.

### 2.3 Gate edits

`harness/` and `loop/` are the gate. A slice may edit only checks named
in its section, and only to re-root, extend observation, or retire them
as that section states.

Ryan's rule, 2026-12-24: be incredibly critical of harness/check
fixes. Every harness or check change must prove it tightens the check
or faithfully restores C behavior. The progress entry records four
things: the C behavior with file/line, the old harness shape, the new
shape, and negative plus positive evidence. If that bar cannot be met,
escalate.

Never allowed without Ryan: changing a golden, corpus session, corpus
threshold, reference-arm extraction, or `goldens.lock`; deleting a
fault; lowering case volume; loosening a comparison. Gate commits are
separate and prefixed `[M?.?][gate]`. A new or re-rooted check is
crates-native where possible, declares its root crates, carries an
expiry, passes `--negative-test` with every fault caught, and fails
against a do-nothing stand-in.

### 2.4 Check bundles

- **B0, every slice:** `(cd rust && cargo test)`; clippy for touched
  crates; `python3 tools/check-rust-guardrails.py source`; review
  triggers against the C files the slice reads; `./tools/sanity.py`
  (`--quick` while iterating, full before the last commit). If binder
  dependencies changed, update `binder/Cargo.lock`.
- **B1, product touched:** B0 plus `source ~/.emsdk/emsdk_env.sh &&
  ./tools/build.sh`; artifact guardrails; menu smoke; map smoke;
  `--negative-test` for every check named in the slice.
- **B2, behavior path touched:** B1 plus corpus run. Expected: S1–S7
  pass and S8 fails only the known virtual-clock subcheck. Anything
  else is a defect or an escalation, never a reason to edit a golden.
- **B3, transport/client behavior touched:** B2 plus the M5.3
  remote/N-client check once it exists, `network-schedule
  --negative-test`, and the named connectionless, pure-client,
  download, snapshot-codec, qvm-trap, or collision checks for the
  behavior moved.

A docs-only slice with no code, build, harness, or seam change runs
the docs B0 exception instead: `git diff --check`, guardrails source,
full sanity, and the exact seam/count script its docs claim. The
progress entry records those commands and results before commit. Any
code or gate touch returns the slice to full B0.

Gate cost stays fixed. The N-client check is scoped to transport and
client slices, not added to every slice. Negative tests run when a
check is added or changed and in the M8 full sweep.

### 2.5 Scope disposition

- **Client host cutover:** in scope. Rust client host beside the
  product, flag flip, Ryan flip verdict, default-on, Ryan deletion
  verdict, then deletion of the replaced C from the product build.
  Behavior is the contract, not a function-by-function port.
- **Transport contract:** in scope in M5.2, before client bodies.
  §2.7 is binding.
- **Client-redirect output:** M6.1. First prove where
  `Redirect::Client` is produced and what C did there. If reachable,
  captured output goes to that seat in C order with C flush and
  overflow behavior, proven from a remote client. If it is dead
  scaffolding, delete it with evidence instead of inventing a
  producer.
- **Packet-external pak counts:** M6.1. The shim supplies
  `game_paks = 0`, `mission_dir = NULL`, `mission_paks = 0`, and the
  current game directory where C download judgment used base-game
  identity. Carry the correct base/mission identities and counts, or
  derive them in Rust from build identity. Acceptance is a pure
  server, a remote client missing a referenced pak, and base/mission
  id-pak download requests compared with C wording and pak list.
- **Unlinked seams:** decided in §3.2, retire by default. A seam is
  relinked only if the client-host or transport scaffold names a real
  product caller.
- **N-client and lockstep:** M5.3, before the flip. At least four
  remote scripted clients against a dedicated-mode server, plus
  listen-server/local-client coverage, under a virtual clock.
- **Dedicated server:** 7.2 covers dedicated-mode behavior through
  native UDP and remote clients with no local client: startup,
  connect, heartbeat packet shape, rcon, pure/download, timeout,
  reconnect, map change, and shutdown. A polished native dedicated
  executable, system console, and master-server operations are
  deferred to Phase 9 unless M5.1 evidence shows the existing native
  target only needs the Rust library linked. That finding is a scope
  escalation, not quiet absorption. M5.1 found no such evidence: the
  Emscripten platform disables `BUILD_SERVER`, and the native server
  target does not link the binder library.
- **Not pulled into 7.2:** botlib stays 8.2; cvars, commands, console,
  UI host, and cinematics stay 8.1; VoIP and Mumble stay 8.3; AVI
  stays 8.4; binder deletion and Emscripten removal stay Phase 9.
  Interleaved behavior is preserved behind retained services. Nothing
  is silently dropped because it was inconvenient to separate.
- **Tabled work stays tabled:** snappiness instrumentation and replay
  input farming do not return merely because N-client traffic
  generation is in scope.

### 2.6 Ownership and deletion boundary

`rust/client` owns client domain state: connection/session state,
snapshot ring and parse state, configstrings, reliable commands both
ways, downloads, demo state, server-browser state, key/button state,
bindings needed by input, usercmd generation, and client timing state.
It stays `no_std` with `forbid(unsafe_code)`. Sanctioned dependencies
are `abi`, `netcode`, and `formats`; `client -> collision` is not
sanctioned by the current dependency rules and needs an architecture
decision if a scaffold proves the need. Prediction movement stays in
the cgame guest.

`runtime::ClientHost` is the composition root: cgame VM ownership and
trap routing, frame order with `ServerHost`, transport intake,
renderer/audio/UI/console/cinematic service calls, and requests for C
operations that may raise. No longjmp crosses Rust. Raising operations
return as requests and resume after the shim performs them, following
the server-host pattern.

The binder remains thin C ABI glue: pointer lifetimes, `repr(C)`
layouts, and span/arena marshaling. No decisions live in the binder.

Product C deleted at M7.3, source retained as reference:

- `engine/code/client/cl_main.c`
- `engine/code/client/cl_parse.c`
- `engine/code/client/cl_input.c`
- `engine/code/client/cl_net_chan.c`
- `engine/code/client/cl_cgame.c`
- `engine/code/client/cl_scrn.c`
- `engine/code/client/cl_keys.c`
- the product paths in `engine/code/qcommon/net_chan.c` and
  `engine/code/qcommon/net_ip.c`
- the `msg_t` product path in `engine/code/qcommon/msg_rust.c` once
  client and server both call `rust/netcode` internally
- the frame-order and packet-routing paths in
  `engine/code/qcommon/common.c` that M6.5 moves to `runtime`

Retained C and its owner:

- `cl_ui.c`, `cl_console.c`, `cl_cin.c`, `console_rust.c`: 8.1.
- Botlib and `sv_bot_rust.c`: 8.2.
- VoIP code, `libmumblelink.c`, and `snd_codec_opus.c` voice glue:
  8.3. `snd_codec_ogg.c` music/codec glue stays with `snd_rust.c`
  until Phase 9; the two codec files do not share one owner merely
  because both decode audio.
- `cl_avi.c`: 8.4.
- `sv_rust.c` shrinks as server host entries and services
  internalize, but remains the retained request/observer shim until
  Phase 9. It is not deleted at M7.3. `sv_bot_rust.c` remains 8.2;
  `sv_harness.c` and `sv_net_harness.c` remain Phase 9 harness
  observers.
- The UI server-browser/address surface is an explicit retained
  service: `rust/client` owns local/global/favorite server state after
  M6.1, and retained `cl_ui.c` (8.1) reads it through `ClientHost`.
  Address parse, compare, and spelling come from transport endpoint
  facts, not `net_ip.c`. M5.4 names the exact service shape before
  executor fill.
- `common.c` init/event/error remainder, `files.c`, `cm_rust.c`,
  `q_math.c`, `q_shared.c`, `vm.c`, architecture VM files,
  `vm_rust.c` for the UI guest, `vm_transcript.c`, `snd_rust.c`,
  `snd_codec_ogg.c`, SDL input/sound, HTTP platform files,
  `sys_main.c`, `sys_autoupdater.c`, `con_log.c`, dedicated
  `null_client.c`/`null_input.c`/`null_snddma.c`, renderer shim and
  JPEG writer, and harness observers: Phase 9, except where §3 names
  an earlier owner.
- `cl_harness.c` stays a harness check file, not product behavior.

Where VoIP, Mumble, AVI, UI, console, or cinematic code is interleaved
in a deleted file, M6 moves the call behind an explicit retained
service or adapter file before M7.3. The flip evidence lists every
such service and its later owner.

### 2.7 Transport contract

Engine and game code see unreliable, unordered datagrams addressed to
an opaque endpoint. The same engine/game code runs over:

- deterministic in-memory transport for lockstep tests;
- native UDP for standalone use;
- a browser datagram callback suitable for an unordered/unreliable
  WebRTC DataChannel.

WebRTC signaling and portal integration are out of 7.2. A WebSocket
relay, if ever used, is another adapter under the same contract, not
an engine mode.

Binding rules:

- The adapter supplies endpoint identity, display spelling,
  local/LAN classification, and optional IP facts for legacy ban and
  status behavior. Engine code does not parse socket addresses.
- Challenge identity is endpoint identity. IP ban matching applies
  only when the adapter supplies IP facts. A WebRTC endpoint without
  IP facts is not silently treated as loopback, LAN, or a bad address.
- Qport, challenge numbers, sequencing, fragments, reliable commands,
  rate limiting, and snapshot delta state are engine protocol, not
  transport behavior.
- Connectionless and sequenced traffic use the same datagram path.
  The transport does not know which is which.
- Send outcomes are explicit: sent, would-block/backpressure, too
  large, unknown endpoint, or adapter error. The transport must not
  silently add ordering, retransmission, or reliability.
- Maximum datagram size is an adapter fact. Engine fragmentation
  stays at the stock protocol layer; an adapter that cannot carry a
  stock datagram reports too-large instead of truncating.
- Broadcast, multicast, discovery, master-server, and authorize-server
  reachability are explicit adapter capabilities. Absence is a stated
  capability result, not a fake successful send.
- Loopback/listen-server traffic is an in-memory adapter endpoint,
  not a special engine address kind with different protocol behavior.
- Demo playback is a client input source with stock demo semantics. It
  is not a transport adapter and must not change packet timing rules.

### 2.8 Escalation triggers

Stop, preserve WIP, record the finding in the progress doc, and hand
back to the arbiter when:

- two attempts at a slice end without acceptance;
- a scaffold or pre-made decision does not fit C behavior;
- the slice needs a crossing not listed for it, a new crate dependency,
  or a Rust-to-C call into code that can raise;
- a corpus scenario or named check diverges and the cause is not found
  in the slice diff after focused diagnosis;
- a golden, corpus threshold, or gate file outside §2.3 would change;
- a named check cannot observe the change under deliberate breakage;
- the slice is clearly more than one session of work;
- wasm crosses the 2.9M budget, or a retained-service boundary would
  pull 8.1, 8.3, 8.4, botlib, binder deletion, or Emscripten removal
  into 7.2.

## 3. Crossing ledger

### 3.1 The 179 crossings tagged 7.2

Classification terms: **delete/internalize** means the binder symbol
leaves the product in 7.2 because both sides become Rust or the caller
is deleted; **retire** means an unlinked symbol is removed and its
check is re-rooted; **retag** means the crossing remains after 7.2 and
its `removed_by` changes to the phase that owns the remaining C caller
when that retag lands. Retagging is bookkeeping, not progress, and the
flip evidence must show it separately from deletions.

| Group | Count | Disposition |
|---|---:|---|
| Message codec and packet recode (`idt3_rs_msg_*`, `idt3_rs_packet_recode`) | 15 | 13 delete/internalize and 2 retire in M6.2/M7.3. Client, server, and demo call `rust/netcode` internally; `msg_rust.c` leaves the product. The two retirements are the unlinked crossings in §3.2. |
| Channel (`idt3_rs_chan_*`) | 3 | Delete/internalize in M5.2/M7.3. `rust/netcode` channel state is owned by client/server hosts over the transport contract. |
| Client GUID hash (`idt3_rs_md5_hex`) | 1 | Delete/internalize in M6.1 with `cl_main.c`. |
| Server host entries (`idt3_rs_sv_host_*`) except `game_command` | 8 | Delete/internalize in M6.5/M7.3 when `runtime` owns frame order and packet routing. |
| Server services: spell, send packet, netchan setup/transmit/next-fragment/process, FS open/read/write/open-write/seek/file-list/close/checksums, classify | 15 | Delete/internalize in M5.2/M6.1/M6.5. Transport replaces send/netchan/classify/spell; runtime VFS services replace C FS calls. |
| Collision unlinked crossings in §3.2 | 7 | Retire in M7.3, with collision coverage re-rooted crates-native or against the domain API in a `[gate]` commit. |
| VM (`idt3_rs_vm_*`) | 4 | Retag 8.1. Game and cgame move to runtime ownership; the UI guest still crosses through `vm_rust.c` until the UI host moves. |
| Server `game_command` entry | 1 | Retag 8.1. The console still owns the command entry until cvars/commands/console move. |
| Renderer cinematic services (`idt3_c_ref_cin_play`, `idt3_c_ref_cin_run`, `idt3_c_ref_cin_upload`) | 3 | Retag 8.1 with cinematics. |
| Sound raw-sample services (`idt3_rs_snd_push_raw`, `idt3_rs_snd_reset_raw`, `idt3_rs_snd_raw_end`) | 3 | Retag 8.3 with VoIP. |
| Renderer video-frame services (`idt3_rs_ref_take_video_frame`, `idt3_c_ref_write_avi`) | 2 | Retag 8.4 with AVI capture. |
| Bot goal-spoil observer (`idt3_c_bot_spoil_goal`) | 1 | Retag 8.2 with botlib. |
| Filesystem (`idt3_rs_fs_*`, `idt3_rs_pack_*`, `idt3_rs_file_*`, `idt3_rs_list_*`) | 30 | Retag Phase 9. `files.c` remains the C caller until platform/Emscripten removal. |
| Remaining collision (`idt3_rs_cm_*` not in §3.2, `idt3_rs_block_checksum`) | 14 | Retag Phase 9. `cm_rust.c` remains for common/renderer/platform callers after client/server internalize their calls. |
| Remaining sound (`idt3_rs_snd_*` not raw-sample) | 21 | Retag Phase 9. `snd_rust.c`, SDL, and codec glue remain after the client host calls the retained sound service. |
| Token parser (`idt3_rs_parse_token`) | 1 | Retag Phase 9. `q_shared.c` callers remain across retained C. |
| Remaining renderer (`idt3_rs_ref_*`, `idt3_c_ref_*` not cinematic/video) | 45 | Retag Phase 9. The `refexport_t` C shim remains until the platform layer moves. |
| Harness observers (`idt3_c_sv_harness_tick`, `idt3_c_sv_harness_game_trap`, `idt3_c_sv_harness_usercmd`, `idt3_c_sv_harness_entity_fault`, `idt3_c_sv_transcript`) | 5 | Retag Phase 9. Corpus observer bytes stay C-owned until the platform/harness shape changes. |

Total: 40 delete/internalize, 9 retire, 8 retag 8.1, 1 retag 8.2,
3 retag 8.3, 2 retag 8.4, and 116 retag Phase 9. That is 179.

New crossings created by the flip are not in this count. M5.4 names
the expected client-host entries and retained services; M7.1 audits
the exact linker symbols against that list. Every new crossing gets a
`seams.toml` entry in the same commit, a cannot-raise justification if
Rust calls C directly, pointer lifetimes, and a later owner. A new
crossing with no later owner is a scope defect.

### 3.2 Unlinked seams

All ten are decided now: retire by default in M7.3. None is relinked
unless the M5.4 scaffold names a real product caller and the arbiter
records the amendment before the flip.

| Symbol | Expiry | Decision |
|---|---|---|
| `idt3_rs_cm_write_area_bits` | 2027-03-01 | Retire. Its product caller left with the C server snapshot path. Collision check coverage moves crates-native/domain API. |
| `idt3_rs_msg_read_command` | 2027-06-30 | Retire. Server usercmd intake calls `rust/netcode` internally. Snapshot-codec coverage stays against the domain codec. |
| `idt3_rs_msg_write_player` | 2027-06-30 | Retire. Server snapshot writing calls `rust/netcode` internally. Snapshot-codec coverage stays against the domain codec. |
| `idt3_rs_cm_model_bounds` | 2027-06-30 | Retire. Remaining callers are reference C and checks, not the product. |
| `idt3_rs_cm_leaf_info` | 2027-06-30 | Retire. Remaining callers are reference C and checks, not the product. |
| `idt3_rs_cm_point_leaf` | 2027-06-30 | Retire. Remaining callers are reference C and checks, not the product. |
| `idt3_rs_cm_box_leafnums` | 2027-06-30 | Retire. Remaining callers are reference C and checks, not the product. |
| `idt3_rs_cm_adjust_area_portal` | 2027-06-30 | Retire. Remaining callers are reference C and checks, not the product. |
| `idt3_rs_cm_areas_connected` | 2027-06-30 | Retire. Remaining callers are reference C and checks, not the product. |
| `idt3_rs_cmd_sanitize` | 2027-06-30 | Retire. Runtime token sanitization is already internal Rust behavior; no client-host caller is named. Tagged Phase 9 today, decided here so it does not drift. |

Deleting a binder symbol must not delete the behavior coverage. The
`[gate]` commit that re-roots collision or snapshot-codec coverage
keeps case volume and fault count, passes `--negative-test`, and fails
against a do-nothing stand-in.

## 4. Milestones and slices

### M5: boundary, transport, and proof harness

#### M5.1 Boundary and seam ledger

*Touches:* `docs/client-campaign-plan.md`,
`docs/client-campaign-progress.md`, `docs/campaign-state.md`,
`docs/architecture.md`.

Acceptance: every named scope item has an owning slice or explicit
deferral; the C deletion set and retained-service owners are exact;
all 179 crossings tagged 7.2 are classified; all ten unlinked seams
are decided; dedicated-server coverage and deferral are stated; no
executor has to guess the boundary. Docs B0 exception from §2.4:
`git diff --check`, guardrails source, full sanity, and the seam/count
script recorded in progress before commit. No product code changes.

#### M5.2 Transport contract and adapters

*Touches:* transport contract types in `rust/netcode`, runtime
re-export/composition surface, in-memory adapter in `rust/netcode`,
native UDP adapter in `rust/host-native`, browser datagram callback
adapter in `rust/host-web` plus `web/` embedding glue, guardrails and
workspace entries for the host crates when they are created, binder
glue only where the scaffold names it, docs describing the contract.

The arbiter scaffolds the contract first: endpoint identity and facts,
datagram send/receive shapes, send outcomes, capability facts, maximum
datagram fact, and adapter lifecycle. The scaffold records how
`host-native` and `host-web` reach the contract through `runtime`
without a new unsanctioned dependency edge. Executors fill adapters
behind that scaffold.

Acceptance: identical scripted datagram scenarios pass over in-memory,
native UDP loopback, and browser-callback adapters; loss, reorder, and
duplicates are visible to the engine rather than hidden by an adapter;
endpoint identity and optional IP facts survive exactly as specified;
too-large, unknown-endpoint, would-block, and missing-capability
outcomes are explicit; negative tests catch adapters that order,
retransmit, truncate, or invent IP/LAN facts. B0 plus named transport
tests. Product behavior does not flip in this slice.

#### M5.3 Remote and N-client harness

*Touches:* one new scoped check under `harness/checks/` named by the
arbiter scaffold, plus docs. Gate commits are separate `[gate]`
commits under §2.3.

Build the proof harness against the current product before client code
moves: dedicated-mode server, at least four remote scripted clients,
listen-server/local-client coverage, virtual-clock lockstep, scripted
usercmd tapes, and seeded impairment.

Acceptance: connect, gamestate, snapshots, usercmds, rates, packet
duplication, fragments during impairment, reliable-command overflow,
timeout, reconnect, pure refusal, download refusal, rcon, and
client-redirect observation are exercised. Expectations encode
C-correct behavior from the start. The client-redirect and
packet-external pak/download legs are named known failures until M6.1
if the current product cannot pass them; M6.1 turns those legs green
without changing the expectation. Encoding current wrong behavior and
flipping the expectation later is a gate defect. Deliberate breakage of
sequencing, fragment handling, reliable commands, rate handling,
timeout, and reconnect is caught. The check declares root crates,
carries an expiry, preserves case volume under faults, passes
`--negative-test`, and fails against a do-nothing stand-in. It is not
a new corpus session and does not run on every slice.

#### M5.4 Client-host scaffold

*Touches:* `rust/client`, `runtime::ClientHost`, guardrails entries
for the new crate and sanctioned dependencies, fake transport, fake
cgame, fake renderer/audio/input services, ignored acceptance tests,
docs.

Acceptance: scaffold compiles; binder checks; sanity is clean;
acceptance tests name the M6 slice that unblocks each one; expected
flip crossings and retained services are listed with later owners;
interface defects are named before bodies are filled. No product
wiring and no C changes.

**M5 audit:** fresh auditor checks the boundary against the tree, the
179-crossing arithmetic against `binder/seams.toml`, transport
contract against §2.7, N-client check faults against §2.3, and scaffold
signatures against the M6 acceptance tests.

### M6: Rust client beside the product

#### M6.1 Connection and session

*Touches:* `rust/client`, `runtime::ClientHost`, transport intake,
binder glue named by the scaffold, docs/coverage.

Fill challenge/connect/disconnect/reconnect, resend, timeout,
connectionless packets, server browser, ping/status, MOTD,
authorization, rcon, pure/download facts, client-redirect disposition,
and packet-external pak facts.

Acceptance: remote-client scenarios over UDP and in-memory transport
match C console lines, packets, state transitions, and refusal
wording. The pure-server missing-pak scenario and base/mission id-pak
download requests match C. Client-redirect output either reaches the
seat from a remote client or the dead path is deleted with producer
evidence. B3 with connectionless, pure-client, and download checks.

#### M6.2 Snapshots, gamestate, downloads, and demo

*Touches:* `rust/client`, `runtime::ClientHost`, `rust/netcode` call
sites, binder glue named by the scaffold, docs/coverage.

Fill snapshot delta parse, areamask, configstrings, server commands,
gamestate, pure checks, download state, demo record/playback, and
timedemo state.

Acceptance: recorded usercmd/snapshot streams produce matching client
state; demo playback matches the existing ledger; malformed snapshot
and download cases match C errors and recovery; reliable server
commands are neither lost nor duplicated under impairment. B3 with
snapshot-codec and network-schedule checks.

#### M6.3 Input and usercmd path

*Touches:* `rust/client`, `runtime::ClientHost`, input service shapes,
binder glue named by the scaffold, docs/coverage.

Fill key/button state, bindings needed by input, mouse/joystick event
intake, view angles, command creation, packet writing, `cl_maxpackets`,
`cl_packetdup`, rate behavior, reliable-command piggybacking, and
prediction timing inputs. Preserve the cbot injection interface from
§2.5.

Acceptance: scripted input produces byte-identical usercmd packets
where C is deterministic; predicted-state samples match under loss and
latency; rate, packet duplication, and reliable-command overflow match
C. B3 with network-schedule and the N-client check.

#### M6.4 Cgame host and screen orchestration

*Touches:* `rust/client`, `runtime::ClientHost`, cgame trap dispatch,
renderer/audio/UI/console/cinematic retained-service calls, binder glue
named by the scaffold, docs/coverage.

Fill cgame VM lifecycle, trap dispatch, snapshot/usercmd access for
prediction, server-command delivery, configstring modification,
first-snapshot behavior, cgame time adjustment, rendering calls, and
screen-field orchestration.

Acceptance: qvm-traps cgame transcript, bot-match prediction
observations, demo HUD, menu/map screenshots, and trap-order tests
match. Retained UI/console/cinematic calls keep C order. B3 with
qvm-traps and renderer scenes.

#### M6.5 Frame and lifecycle

*Touches:* `runtime` frame coordinator, `rust/client`,
`runtime::ClientHost`, retained-service calls, binder glue named by
the scaffold, docs/coverage.

Fill init/shutdown, map loading, disconnect/drop-to-menu paths,
renderer/sound restart requests, UI/console/cinematic/AVI/VoIP
retained-service calls, local server start/stop interaction, and frame
ordering with the Rust server.

Acceptance: listen server, remote client, demo, menu, map change,
restart, disconnect, and error-drop scenarios run through the dry-run
host with C ordering and console output. No longjmp crosses Rust;
raising C operations ride requests. B3.

#### M6.6 Assembled dry run

*Touches:* runtime integration tests, fake services, docs/coverage.

Acceptance: one local client, four remote clients, bots, impairment,
reconnect, pure refusal, and demo playback run in one deterministic
scenario family over in-memory and UDP transports, with real QVMs
where assets are present. Faults prove the assembled check can fail.
Ignored tests remaining after M6.6 name the flip evidence that
unblocks them. B3.

**M6 audit:** fresh auditor spot-checks ownership against §2.6,
retained-service list against interleaved C, punch-item evidence,
cbot interface, divergence ledger, and ignored-test reasons.

### M7: flip and deletion

#### M7.1 Flip behind a build flag

*Touches:* build flag, binder client-host entries, retained-service
shims, CMake source selection, docs/coverage, PR screenshots.

C client and Rust client are selectable in otherwise identical builds.
No runtime switch in the product; compare by building twice.

Acceptance: corpus S1–S7 pass; S8 fails only virtual-clock;
network-schedule and N-client checks pass; left/right screenshots for
menu, map, bot match, status/console, and demo are attached to the PR;
linker map and seam ledger agree; every new crossing has a later
owner; wasm size is reported. B3.

**Flip verdict:** stop for Ryan before making Rust the default.

#### M7.2 Rust client by default

*Touches:* build flag default, docs/coverage, PR screenshots.

Acceptance: full B3 on the default build, including remote/N-client,
dedicated-mode UDP, browser transport callback, pure/download/rcon/
reconnect, and renderer scenes. No corpus golden moves, no fault count
drops, no check volume drops. Wasm size is reported plainly; crossing
2.9M is a budget decision for Ryan, not a code-contortion trigger.

**Deletion verdict:** stop for Ryan before deleting the C product
path.

#### M7.3 Deletion and proof

*Touches:* CMake source lists, binder modules, `binder/seams.toml`,
`binder/retired.toml`, retained-service adapters, docs/coverage,
check re-roots named in §3.2.

Remove the §2.6 C files and product paths from the build, delete dead
binder crossings, retire the unlinked seams, retag remaining crossings
to their §3 owners, and update `retired.toml`.

Acceptance: linker map proves deleted objects and symbols are absent
from the product and present in the all-C reference; guardrails source
and artifact pass; sanity is clean; corpus and named checks pass;
remaining crossings each have a later owner or permanent-contract
justification; retags are reported separately from deletions. B3.

**M7 audit:** fresh auditor checks tree, linker map, seam ledger,
retained services, screenshots, and divergence ledger against this
plan.

### M8: closeout

#### M8.1 Full verification

Run cargo tests, clippy, fmt, guardrails source and artifact, sanity,
tools tests, smoke menu/map/timedemo/seeded playback, corpus, renderer
scenes, network schedule, connectionless, pure/download, qvm
traps/runtime, collision, snapshot codec, N-client/dedicated-mode, and
negative tests for every check whose root crates changed.

Acceptance: every result is recorded with the exact command and
outcome. Known failures are only the ones Ryan has already accepted,
named as such. A new failure is a defect, not closeout prose.

#### M8.2 Screenshots and status docs

Update README, architecture, coverage, campaign state, divergence
ledger, and left/right images to current truth. Coverage rows that
move from `UNKNOWN` or `PARTIAL` name the exact check that now
observes them.

#### M8.3 Final audit and hand-off

Fresh auditor spot-checks tree, linker map, seam ledger, corpus
provenance, harness changes, punch list, and docs against the product.
Merge remains Ryan's.

## 5. Risks and unknowns

- **Timing and feel.** Client host plus net channel is the
  highest-risk substitution because errors are timing- and
  feel-visible. Clean loopback is not evidence; M5.3 impairment,
  M6.3 prediction samples, and M7 screenshots are the evidence.
- **Interleaved later phases.** UI, console, cinematics, VoIP, Mumble,
  and AVI live inside otherwise in-scope files. The retained-service
  list is therefore part of flip evidence, not cleanup after deletion.
- **Address identity.** Legacy ban, status, challenge, and flood
  behavior assumes IP-shaped peers in places. The transport contract
  makes IP facts optional and explicit; any place that still requires
  them must be named in M5.2/M6.1 evidence.
- **Dedicated executable.** 7.2 proves dedicated-mode behavior, not a
  polished native dedicated product. Calling that full dedicated
  coverage would overclaim.
- **Wasm size.** The client host may cross 2.9M before deletion
  recovers dead-stripped C. Size is reported at M7.1 and M7.2; Ryan
  decides budget questions.
- **Cbot interlace.** Parallel work can change the usercmd injection
  surface. M6.3 owns the interface either way; duplicate transport or
  duplicate injection paths are defects.
