# Server Campaign Plan: M2–M4 (`server-cutover-campaign`)

Written 2026-12-23 by the frontier (Opus) in a plan-only session, from
HEAD 06b5f69 (M1 done, corpus green). Pipeline: **plan → execute → audit →
verify**. This file is how the work is steered: the decisions below are
already made, and executors **do not re-argue them**. If a decision does
not fit what the C code actually does, that is an escalation (§2.4), not
something the executor decides alone.

Binding context, read before every slice: `AGENTS.md`, `~/server-campaign-prompt.md`
(the mission rules), `docs/server-campaign-progress.md` (M1 record, binder
rules, the M3 spawn/packet state-machine design), then **only your slice's
section here plus §2**.

---

## 1. Where we are (rechecked 2026-12-23)

- `binder/seams.toml`: 340 crossings in total; **74 have `removed_by = "7.1 Server host"`**,
  and all 74 are c-to-rust decision helpers. The M1 console seams (33, all
  c-to-rust, `removed_by = "9 Emscripten removal"`) are not counted
  in the 74.
- The 74 by area (this split is what the slices below cut along):

| Area | # | Symbols (`idt3_rs_sv_` prefix dropped) |
|---|---|---|
| Routing | 2 | `route`, `question` |
| Flood | 3 | `flood`, `flood_book_new`, `flood_address` |
| Challenges | 7 | `challenges_new`, `challenges_clear`, `challenge_issue`, `challenge_answered`, `challenge_admit`, `challenge_authorized`, `challenge_forget` |
| Browser | 2 | `browser_info`, `browser_status` |
| Rcon | 2 | `rcon_new`, `rcon` |
| Bans + ban file | 8 | `ban_is_banned`, `ban_judge`, `ban_lift`, `ban_nth`, `ban_file_read`, `ban_file_subnet`, `ban_file_line`, `ban_listing` |
| Purity / downloads | 3 | `purity`, `download_judge`, `download_words` |
| Operator commands | 9 | `status_head`, `status_line`, `player_handle`, `player_number`, `console_line`, `sayto_seat`, `kick`, `map_order`, `map_restart` |
| Schedule / liveness / rate | 7 | `tick`, `spend`, `hold`, `tick_wait`, `wait`, `ping`, `silence` |
| Client intake | 6 | `packet`, `command`, `move_count`, `move_gate`, `move_due`, `userinfo` |
| Outbox | 4 | `outbox_new`, `outbox_clear`, `outbox_post`, `outbox_read` |
| Configstrings | 7 | `cs_new`, `cs_wipe`, `cs_seat`, `cs_post`, `cs_read`, `cs_settle`, `cs_notice` |
| Snapshots | 4 | `chooser_new`, `choose`, `turn`, `report` |
| World | 10 | `sectors_clear`, `sectors_file`, `sectors_unfile`, `sectors_count`, `sectors_find`, `trace`, `contact`, `contents`, `link`, `sees` |

- **Gate entanglement:** 16 provisional checks build the *product arm* of
  `sv_*.c` and link `libidt3_binder.a`, so they wrap server binder symbols
  directly: `packet-routing`, `flood-book`, `remote-console`, `ban-list`,
  `ban-file`, `ban-listing`, `pure-clients`, `download-requests`,
  `status-table`, `seat-lookup`, `console-chat`, `kicks`, `kicknum`,
  `bannum`, `map-orders`, `map-restart`. Each one breaks in the slice that
  deletes the seams it wraps, so that slice has to re-root it. Re-rooted
  means crates-native, following the `material-parse` pattern: a generated
  Cargo package with path dependencies on `rust/` crates, never the binder.
- **Coverage gap:** challenges and browser replies (`getinfo`/`getstatus`)
  have only `rust/server` unit tests (`docs/coverage.md` line 55, UNKNOWN).
  M2 moves exactly this code, so M2.2 closes the gap.
- Known failures, accepted as long as they do not grow (recheck at M4):
  **S7 `portal-far`** (the golden is the C double draw; the decision is
  Ryan's, see `~/render-decision-portal-far.md`) and **S8 virtual-clock
  wall-clock subcheck** (fails on every build on this host). S4/S5 "match
  did not finish" at load average >~15 is host contention: re-run at load
  < 8 before calling it a failure.

## 2. Rules for every slice

### 2.1 Executor protocol

1. Fresh session. Read the files in the header, then your slice. Check
   `git log -1` against the slice's *base*. That is the tip after the
   previous slice in §3, and its acceptance and audit must be recorded in
   the progress doc. If it is not, stop and escalate.
2. Work directly on `server-cutover-campaign`, one slice at a time, with
   linear commits prefixed `[M2.3]` etc. Never touch `main`, never merge,
   never resume the loop.
3. Use your own cargo target dir to avoid the shared-target race:
   `export CARGO_TARGET_DIR=$PWD/target-campaign` (gitignored or outside
   the tree).
4. Push only after the slice's acceptance checks pass. A failed attempt is
   reset locally to the slice base. Never force-push anything already
   pushed.
5. At the end, append a slice entry to `docs/server-campaign-progress.md`:
   what moved, each check that was **run** with its result, the seam delta
   with the running count, surprises, and the next slice. Only checks that
   were actually run count.
6. Don't touch files outside the slice's *Touches* list. The exception is
   docs that describe the code you moved (`docs/coverage.md`,
   `binder/seams.toml`, `binder/retired.toml`, crate READMEs).

### 2.2 Gate edits (decision; Ryan may revoke, see §7 D1)

`harness/` and `loop/` are the gate. In this campaign, a slice may edit
**only the checks named in its section** under `harness/checks/<name>/`,
and only to re-root or retire them. The following are not allowed:
changing a reference-arm extraction, deleting a fault from `faults.c`,
lowering case counts, or touching `harness/corpus/`, `loop/`,
`goldens.lock` or any golden. Every gate commit gets its own commit with
the prefix `[M?.?][gate]` so the audit can read it alone. A re-rooted
check keeps `crates` rooted at the owning crate and sets
`expires = "2027-01-22"` (about 30 days). It must pass `--negative-test`
with every fault caught, and it must show that a do-nothing Rust stand-in
fails.

### 2.3 Check bundles

- **B0 (every slice):** `(cd rust && cargo test)` · `cargo clippy` for
  touched crates · `python3 tools/check-rust-guardrails.py source` ·
  `python3 tools/check-review-triggers.py --range <slice-base> --c-ref <C files the slice reads>`
  (if it flags something, explain it in the progress entry or fix it) ·
  `./tools/sanity.py` (`--quick` while iterating, the full run before the
  last commit) · if binder deps changed, `binder/Cargo.lock` is updated
  (the build is `--locked`).
- **B1 (product touched):** B0 + `source ~/.emsdk/emsdk_env.sh && ./tools/build.sh` ·
  `python3 tools/check-rust-guardrails.py artifact` · `smoke.py` (menu) ·
  `smoke.py --map aggressor --wait-frames 1200` · `--negative-test` for
  every check named in the slice.
- **B2 (behavior path touched):** B1 + `python3 tools/corpus.py run --all`.
  Expected: S1–S6 pass, S7 fails only on `portal-far`, S8 fails only on the
  virtual-clock subcheck. Also `renderer-scenes/check.py --negative-test`
  must give 55/55. If the stale-oracle sanity failure shows up,
  `rm -rf harness/oracles` (see memory).

### 2.4 Escalation triggers: stop, commit WIP to a side branch `campaign-wip/<slice>`, record in progress doc, hand back to frontier

- Two failed attempts at the slice, where an attempt is one fresh session
  that ends without acceptance.
- A pre-made decision does not fit the C behavior: an enum shape, an
  ownership boundary, a quirk that needs state the slice is not given.
- The slice needs a seam that is not listed for it, or a Rust→C call into
  something that **can raise** (`Com_Error`/longjmp is reachable from it).
- A corpus scenario or named check diverges, and within ~1 h of diagnosis
  the cause is not found in the slice's own diff.
- A golden would have to move, a gate file outside §2.2 would have to
  change, or a new crate dependency is needed.
- A named check cannot observe the change: the code is deliberately
  broken and the check still passes.
- The slice is clearly more than one session's work. Propose a split point
  instead of pushing through.
- The Wasm size goes above 95% of `rust/guardrails.toml`. Flag it and keep
  going; do not shrink code to fit (AGENTS.md).

### 2.5 Design decisions already made (all slices)

- **Crates.** Domain logic and state go in `rust/server`, which stays
  `no_std` with `forbid(unsafe_code)` and only the existing deps
  (`abi`, `collision`, `netcode`). Composition goes in `rust/runtime`:
  game VM ownership, trap routing, frame order, the spawn/packet state
  machine, and operator commands as console commands. The C ABI goes in
  `binder/src/server_host.rs`, and it is thin glue only. No new
  cross-system edge.
- **Seam ≠ contract.** Decision-helper seams die. What crosses after M3 is
  limited to four kinds: host entries from `common.c` (debt, `removed_by`
  7.2), engine services that **cannot raise** (debt, 7.2/9), botlib
  callbacks and the botlib trap adapter (contract-shaped, `removed_by =
  "8.2 Bots"`, botlib stays C), and harness observers (debt, 7.2). Each one
  gets a `seams.toml` entry with pointer lifetimes.
- **No longjmp over Rust.** Errors are values (`Result<_, Fault>`). A C
  operation that may raise is returned as a request from the state
  machine, so no Rust frame is live while it runs. Engine services Rust
  calls directly need a written "cannot raise" note in their seams entry.
  `Netchan_Transmit` raises on oversize, so Rust checks the length before
  calling it, or it becomes a request.
- **Settings.** Rust systems read cvars through the `runtime` console API
  as plain values, never as `cvar_t *` (fix-plan 8.1).
- **Quirks are behavior.** Guest buffers get zero fill exactly as C does
  it: `Q_strncpyz` fills, `*buf = 0` does not (see memory
  `qvm-buffer-zero-fill`). Printed text must match byte for byte (the
  corpus reads console/ledger).
- **C sources stay as reference.** `sv_*.c` keep both arms through M3.
  Removing product arms or `IDT3_C_*` guards is out of scope (§7 D4),
  because re-rooted checks extract the reference arms by those markers.

## 3. Slices

Legend: **[F]** frontier-only, **[E]** executor lane. Seam counts are the
`removed_by = "7.1 Server host"` count after the slice, with temporary
seams added during the campaign included (they also carry `7.1`).

### Sequence and dependencies

```
M2.1[E] → M2.2[F] → M2.3[E] → M2.4[E] → (M2 audit)
  → M3.1[F] → M3.2[E] → M3.3[E] → M3.4[E] → M3.5[E] → M3.6[E]
  → M3.7[F] → M3.8[E] → M3.9a[E] → M3.9b[E] → M3.10[F]
  → M3.11[F] → M3.12[F] → M3.13[E] → (M3 audit)
  → M4.1[E] → M4.2[E] → M4.3[F]
```
Everything runs one slice at a time on one branch. The real dependencies
are wider than this chain and are listed per slice. Only those slices
could be reordered, and only by the frontier.

---

### M2: connectionless path ownership

Goal: one Rust owner, `server::Lobby`, holds the flood book, the challenge
book, the ban list and the rcon console, and answers a whole connectionless
datagram. C sends what it is told and performs only what needs `client_t`
or the game VM (the rest of connect), plus rcon execution. Seams go from
74 to **54**.

#### M2.1 [E] `server::Lobby` in the crate (no product change)

- **Why executor:** it composes modules that already exist behind a shape
  decided here.
- **Scope:** add `rust/server/src/lobby.rs`. `Lobby` owns `FloodBook`,
  the challenge book, the ban list (`Vec<Ban>` plus count), and the rcon
  console state. Its entry is
  `fn packet(&mut self, now: i32, from: &Peer, datagram: &[u8], facts: &Facts) -> Answer`.
  `Facts` holds the plain values C has on hand: the seat list (in use,
  qport, peer, name, score, ping), the serverinfo string, the cvars
  each question reads (`sv_privateClients`, rcon password, `sv_minPing`,
  `sv_maxPing`, protocol, `sv_strictAuth`, …) and `authorizing`
  (standalone or not). `Answer` is
  `Game { seat, new_port, complaints } | Drop | Reply { oob: Vec<Vec<u8>>, console: String } | Connect { ...the judged facts SV_DirectConnect continues with } | Rcon { command, redirect_to } | AuthorizeAsk { .. }`,
  plus a `console` text on every variant for `Com_DPrintf`/`Com_Printf`
  lines, in C's order. Huffman decode and the string-line read happen
  inside Rust, through `netcode`.
- **Order of decisions** must match `SV_PacketEvent` →
  `SV_ConnectionlessPacket` → handlers in the `IDT3_C_*` reference arms
  (`IDT3_C_ROUTE`, `IDT3_C_FLOOD`, `IDT3_C_CHALLENGES`, `IDT3_C_BROWSER`,
  rcon, `IDT3_C_BANS` for the ban test in connect).
- **Touches:** `rust/server/src/{lobby.rs,lib.rs}`, unit tests.
- **Out of scope:** binder, C, checks, seat assignment in connect (M3.2),
  and the ban operator commands' text (M2.4, but the ban *list* lives in
  `Lobby` now).
- **Acceptance:** B0 green. Every quirk the existing module tests cover is
  also exercised through `Lobby::packet`. Tests cover: a flood refusal
  before rcon, challenge issue → connect admit → ping refusal, bad
  challenge, banned address, `getinfo`/`getstatus` reply bytes with a
  challenge echo, squeezed (compressed) questions, an unknown word, and a
  truncated datagram.
- **Seams:** 74 → 74.
- **Decided:** the name is `Lobby`. No `Box<dyn>`. Outgoing OOB replies
  are full byte payloads (the `0xffffffff` prefix is added by C's
  `NET_OutOfBandPrint`, so the payload is the text). Time comes in as an
  argument, never read.

#### M2.2 [F] `connectionless` check: crates-native, closes the coverage gap

- **Why frontier:** it is new gate surface, and it becomes the exemplar
  for every re-root that follows.
- **Scope:** add `harness/checks/connectionless/`. It compiles the
  reference arms of `sv_main.c`/`sv_client.c` for the connectionless path
  natively with stubs (the existing `driver.c` pattern), plus a generated
  Rust package (`material-parse` pattern) that drives `server::Lobby`.
  Both get the same generated datagram streams, covering every question,
  every address kind, flood bursts, the challenge lifecycle, browser
  replies, rcon good/bad/flooded, and bans at connect. Compared: reply
  bytes, console text, the request taken, and seat/port fix-ups. Faults
  (≥8) include a wrong challenge entry, a wrong flood bucket, a dropped
  browser field, rcon run on a bad password, and an off-by-one in the
  route. Add `check.json` (`crates: ["idt3-server"]`,
  `expires: 2027-01-22`) and a README with **the re-rooting pattern
  written down** for M2.4/M3.5/M3.9.
- **Out of scope:** product wiring and deleting the old checks.
- **Acceptance:** `--negative-test` passes, every fault is caught, and a
  do-nothing `Lobby` fails. It must agree with `packet-routing`,
  `flood-book` and `remote-console` on the current product (all four
  green on the same build).
- **Seams:** 74.

#### M2.3 [E] Lobby into the product; retire the three subsumed checks

- **Scope:** `SV_PacketEvent` calls one new seam, `idt3_rs_sv_lobby_packet`,
  and acts on the `Answer`. It also routes game traffic, which keeps the
  netchan and `SV_ExecuteClientMessage` in C. `SV_ConnectionlessPacket`,
  `SVC_Info`, `SVC_Status`, `SVC_RemoteCommand` and the challenge parts of
  `SV_GetChallenge`/`SV_AuthorizeIpPacket`/`SV_DirectConnect` become C
  that **performs** the answer: send OOB, print, run rcon under redirect,
  continue connect. `idt3_rs_sv_lobby_clear` replaces `challenges_clear`
  at shutdown. `challenge_forget` stays (it is called from
  `SV_DropClient` until M3). The binder holds the `Lobby` in a static:
  one owner, no `_new` seam.
- **Gate:** delete `harness/checks/{packet-routing,flood-book,remote-console}`
  in the same commit series as their seams (`[gate]` commit). Point
  `docs/coverage.md` at `connectionless`.
- **Touches:** `engine/code/server/sv_main.c`, `sv_client.c` (product
  arms only, changes marked `idtech3-wasm:`), `binder/src/{route,flood,challenges,listing,rcon}.rs`
  → `binder/src/lobby.rs`, `binder/seams.toml`, `docs/coverage.md`.
- **Out of scope:** the ban list and ban commands (M2.4), and connect
  seat selection.
- **Acceptance:** B2 green, and `connectionless --negative-test` green.
  `grep -c 'idt3_rs_sv_\(route\|question\|flood\|challenge_\(issue\|answered\|admit\|authorized\)\|challenges_\|browser_\|rcon\)' engine/code/server/*.c`
  outside reference arms must be 0.
- **Seams deleted (15):** `route`, `question`, `flood`, `flood_book_new`,
  `flood_address`, `challenges_new`, `challenges_clear`, `challenge_issue`,
  `challenge_answered`, `challenge_admit`, `challenge_authorized`,
  `browser_info`, `browser_status`, `rcon_new`, `rcon`. **Added (2):**
  `lobby_packet`, `lobby_clear`. **Count 74 → 61.**
- **Decided:** rcon execution stays C in M2: `Cmd_ExecuteString` with a
  redirect, because it may raise. `SVC_RateLimit*` helpers that other C
  still calls (if any remain) go through the `Lobby` entry. They are not
  re-exported as new seams; if one is needed, escalate.

#### M2.4 [E] Ban list ownership

- **Scope:** the operator ban commands (`rehashbans`, `listbans`,
  `banaddr`, `exceptaddr`, `bandel`, `exceptdel`, `flushbans`) become one
  entry, `idt3_rs_sv_lobby_bans(order, argv…, facts, out)`. It returns the
  console text and a **file request**: the text to write to `sv_banFile`
  (C writes it), or "read file" (C reads it and calls again with the
  bytes). The connect ban test is already inside `Lobby` (M2.3).
- **Gate:** re-root `ban-list`, `ban-file`, `ban-listing` onto `Lobby`
  using the M2.2 pattern (`[gate]` commit). `listbans` gets checked now
  (coverage noted it was unchecked).
- **Touches:** `engine/code/server/sv_ccmds.c` (product arms),
  `rust/server/src/{lobby,bans,banfile}.rs`, `binder/src/bans.rs` →
  folded into `lobby.rs`, the three checks, `seams.toml`, `coverage.md`.
- **Out of scope:** `bannum`/kick-based banning, which needs seats (M3.9b).
- **Acceptance:** B2 green. The three re-rooted checks pass
  `--negative-test`, with a do-nothing stand-in failing.
- **Seams deleted (8):** `ban_is_banned`, `ban_judge`, `ban_lift`,
  `ban_nth`, `ban_file_read`, `ban_file_subnet`, `ban_file_line`,
  `ban_listing`. **Added (1):** `lobby_bans`. **Count 61 → 54.**

---

### M3: server flip and seam deletion

Goal: `runtime::ServerHost` owns the frame loop, seats (`client_t`),
`svs`/`sv` state, spawning and game trap dispatch. `sv_*.c` leave the
product, with a linker-map proof and `retired.toml`. **7.1 seams go to 0.**
The method follows the renderer precedent: **build in crate slices, one
cutover**. M3.2–M3.9 do not change the product, so their seam count stays
at 54. They are validated by crate tests plus a native **host dry run**:
a `runtime` integration test that loads `dist/baseoa` QVMs when they are
present and skips otherwise (assets are never committed), runs spawn and
N frames with a fake engine, and asserts on invariants.

#### M3.1 [F] Host architecture skeleton

- **Why frontier:** this is the architecture: ownership, reentrancy,
  errors, and the C boundary.
- **Scope:**
  - `rust/server::Server`, the domain state: seats, configstrings, outbox,
    snapshot ring, entity sectors and per-entity server data indexed by
    entity number, and the `Lobby`.
  - `runtime::ServerHost`, which owns `Server`, the game VM, and the
    `Engine` trait (services that cannot raise: clock, net send, netchan
    transmit/process, FS reads/checksums, botlib adapter, harness
    observers).
  - The state machine: `Step::{Done, Request(EngineRequest)}`, where
    `EngineRequest` is `ClientMapLoading`, `FsRestart`, `CmLoadMap`,
    `HunkClear`, `RunCommand{redirect}`, `RaiseDrop(msg)`, or
    `RaiseFatal(msg)`, plus `resume(result)`.
  - The final list of C→Rust host entries (expected:
    `init`, `shutdown`, `frame`, `frame_msec`, `packet_event`,
    `send_queued`, `game_command`, `bot_frame`, `shutdown_game_progs`, `resume`).
  - The list of rust→C services, each with a "cannot raise" justification.
  - The botlib callback set.
- **Pre-made inside M3.1, not to be revisited by later slices:**
  - Game entities and player states **stay in guest memory**
    (`LocateGameData`). Rust keeps offset, size and stride, and reads and
    writes through `abi` views over `&mut [u8]`, never copies. The server
    crate stays free of unsafe.
  - Nested game calls (trap → `SV_DropClient` → `GAME_CLIENT_DISCONNECT`)
    are plain recursion through `ServerHost::call_game`. The VM and the
    rest of the state are separate fields so borrows split, and no
    reference is held across a VM call (index-based).
  - `G_ERROR` comes back as `Fault`, then `RaiseDrop` after Rust unwinds.
  - The botlib trap range goes through **one** C adapter seam,
    `idt3_c_bot_trap(n, args, guest_base, mask)`, in a new
    `engine/code/server/sv_bot_rust.c`.
  - Botlib read-only callbacks (trace, entity trace, contents, inPVS, BSP
    entity data, model bounds) are c-to-rust over a shared view. The
    `EA_*` client-command traps are answered by the host, so
    `BotClientCommand` never re-enters.
  - The ledger writer `sv_harness.c`/`sv_net_harness.c` **stays C**. Its
    `svs`/`sv`/`gvm` reads become arguments passed by the Rust host
    through observer imports, and the ledger must stay byte-identical.
  - The collision world stays owned where it is (`cm_rust.c` holds it).
    The host borrows it through a binder accessor (internal Rust, not a
    seam).
- **Touches:** `rust/server/src/server.rs` (new), `rust/runtime/src/server_host/` (new),
  `docs/architecture.md` (Server host section), and this plan's M3 seam
  list, filled with exact names.
- **Acceptance:** B0. It compiles with `todo!()` bodies only where later
  slices are named. `docs/architecture.md` describes ownership, borrows,
  errors and requests. The new seam list is written down with a count.
- **Seams:** 54 (none added yet; declared in docs only).

#### M3.2 [E] Seats: connect, enter, drop

- **Scope:** the seat lifecycle in `Server`: free/zombie/connected/primed/active,
  the rest of `SV_DirectConnect` after `Lobby` (seat choice, private
  slots, reconnect from the same address, server full,
  `GAME_CLIENT_CONNECT` through `call_game`), `SV_DropClient` (including
  `Lobby` forget), `SV_FreeClient`, `SV_ClientEnterWorld`, and the
  userinfo through the existing `settings` module.
- **Touches:** `rust/server/src/seats*.rs`, `rust/runtime/src/server_host/`.
- **Out of scope:** the binder, C, and message parsing (M3.4).
- **Acceptance:** B0. Unit tests cover each lifecycle transition and
  reason string against `sv_client.c`, and the host dry run connects a bot
  seat.
- **Seams:** 54.

#### M3.3 [E] World: linking, sectors, traces, PVS

- **Scope:** `SV_LinkEntity`/`UnlinkEntity`, area queries, `SV_Trace`,
  `SV_ClipToEntity`, `SV_PointContents`, and `inPVS`/`inPVSIgnorePortals`
  over guest-memory entities, built on the existing `sectors`, `clip`,
  `link` and `sight` modules and the `collision` crate.
- **Touches:** `rust/server/src/{world*.rs,…}`, host glue.
- **Out of scope:** botlib callbacks (wired in M3.7), and the trap
  numbers themselves.
- **Acceptance:** B0. The host dry run links every spawned entity, and
  the sector counts match `sectorlist` from a C run of the same map
  (record that once from a smoke console log and commit the expectation
  into the test).
- **Seams:** 54.

#### M3.4 [E] Client intake: netchan wrapper, messages, moves, reliable commands, gamestate

- **Scope:** port the server netchan wrapper (`sv_net_chan.c`: XOR
  encode/decode and queued fragments) into Rust, calling the C
  `Netchan_*` as services (keep the length pre-check, §2.5). Also
  `SV_ExecuteClientMessage` (intake, moves, commands, userinfo),
  `SV_SendClientGameState`, and the outbox and configstrings at connect,
  using the existing modules.
- **Touches:** `rust/server`, `rust/runtime/src/server_host/`.
- **Out of scope:** the `ucmds` handlers' bodies beyond userinfo and
  disconnect (M3.5).
- **Acceptance:** B0. Round-trip tests encode in Rust, decode with the
  netcode codec, and compare to a golden byte stream recorded once from
  the C build (a test fixture, not a gate golden).
- **Seams:** 54.

#### M3.5 [E] Client commands: downloads, purity, ucmds table

- **Scope:** the `ucmds` table (`userinfo`, `disconnect`, `cp`, `vdr`,
  `download`, `nextdl`, `stopdl`, `donedl`, `voip` stays reported-only
  per `USE_VOIP` in the web build), `SV_WriteDownloadToClient`, and
  `SV_VerifyPaks_f`, using the `purity`/`download` modules.
- **Gate:** re-root `pure-clients` and `download-requests` onto the Rust
  owner (M2.2 pattern).
- **Acceptance:** B0. Both checks pass `--negative-test`, with the
  do-nothing stand-in failing.
- **Seams:** 54 (the old ones die at M3.13).

#### M3.6 [E] Snapshots, rate, schedule, liveness, the frame body

- **Scope:** `SV_BuildClientSnapshot`, `SV_SendClientMessages`,
  `SV_RateMsec`, `SV_CalcPings`, `SV_CheckTimeouts`, and the `SV_Frame`
  tick loop and `SV_FrameMsec`, using the `vantage`, `pacing`, `report`,
  `schedule` and `liveness` modules and the `netcode` codec directly.
- **Acceptance:** B0. The host dry run runs 600 frames with one bot.
  Snapshot bytes for frame N decode to the same entity set as a C ledger
  sample of the same seed.
- **Seams:** 54.

#### M3.7 [F] Game VM ownership and trap dispatch core

- **Why frontier:** reentrancy, the error path, the botlib adapter, and
  the trap observer are what the corpus S2 `game-trap-trace` golden
  depends on, and it is an exact match.
- **Scope:** the host loads and owns the game QVM through `qvm`, wires
  `LocateGameData`, implements `call_game`, and adds the observer import
  for `Harness_MatchGameTrap`. It writes `sv_bot_rust.c` (the trap
  adapter plus botlib setup/shutdown/frame/map load) and implements about
  25 core traps: print, error, milliseconds, cvars, argv, fs, locate,
  drop/send client, configstrings, userinfo, link/unlink, trace, contents,
  PVS, area entities, usercmd, entity token, real time, snapshot
  entities, bot allocate/free.
- **Acceptance:** B0. The host dry run spawns `oa_dm1`-class maps from
  `dist/` without `todo!()` traps hit. The trap transcript of the first
  1000 traps matches a C recording of the same seed (fixture).
- **Seams:** 54.

#### M3.8 [E] Remaining game traps

- **Scope:** every other `G_*`/`TRAP_*` in `sv_game.c` from the M3.7
  table, one by one, and the math/memory traps. Botlib numbers go to the
  adapter. The table is mechanical: each arm is written against its C
  case.
- **Acceptance:** B0. No `todo!()` left in trap dispatch
  (`grep -c todo! rust/runtime/src/server_host/traps*.rs` is 0). The host
  dry run with bots runs 1200 frames, and the full trap transcript
  matches the C fixture.
- **Seams:** 54.

#### M3.9a [E] Operator commands I: status, seat lookup, chat

- **Scope:** `status`, `serverinfo`, `systeminfo`, `dumpuser`, `say`,
  `tell`, `sayto`, `sectorlist`, `heartbeat`, `killserver`
  (request-based), registered as `runtime` console commands on
  `ServerHost`.
- **Gate:** re-root `status-table`, `seat-lookup`, `console-chat`.
- **Acceptance:** B0. The three checks pass `--negative-test`.
- **Seams:** 54.

#### M3.9b [E] Operator commands II: kicks, bans by number, map orders, restart

- **Scope:** `kick`, `kickall`, `kickbots`, `kicknum`/`clientkick`,
  `ban`/`banClient` (through `Lobby`), `map`/`devmap`/`spmap`/`spdevmap`
  (which become a spawn request), and `map_restart`.
- **Gate:** re-root `kicks`, `kicknum`, `bannum`, `map-orders`,
  `map-restart`.
- **Acceptance:** B0. The five checks pass `--negative-test`.
- **Seams:** 54.

#### M3.10 [F] Spawn and lifecycle state machine

- **Why frontier:** longjmp safety and the order of C requests during
  spawn are the riskiest coupling in the campaign.
- **Scope:** `SV_SpawnServer`, `SV_Init`/`SV_Shutdown`, map change,
  restart, intermission, `sv_killserver`, and `SV_ChangeMaxClients`, as
  `Step`/`EngineRequest` sequences in C's order. Done when the host dry
  run does spawn → match → `map_restart` → map change → shutdown.
- **Acceptance:** B0. Every `EngineRequest` kind is exercised by a test.
  The audit grep (no rust→C import reaches `Com_Error`) is written into
  the progress doc.
- **Seams:** 54.

#### M3.11 [F] The flip behind a build flag

- **Scope:** add `IDT3_RUST_SERVER` (CMake option, default **off**).
  When it is on, `common.c`/client call sites hit the host entries,
  `sv_bot_rust.c` and the harness observers are linked, and `sv_*.c`
  (except `sv_harness.c`, `sv_net_harness.c`, `sv_bot_rust.c`) are
  excluded. Add all new crossings to `seams.toml`, using the names from
  M3.1.
- **Acceptance:** B1 with the flag **off**: no behavior change, and the
  corpus is not needed. Smoke menu/map/timedemo pass with the flag **on**,
  and the seeded playback self-check passes with the flag on.
- **Seams:** 54 for 7.1, plus about 25–32 new host/service/botlib/observer
  crossings. The exact number comes from M3.1, each tagged 7.2, 8.2 or 9.

#### M3.12 [F] Flag on by default; corpus green

- **Scope:** flip the default. Debug divergences with
  `playback.py compare` and `compare-ledgers` against a pre-flip build
  kept at `harness/out/pre-flip-dist` (built from the M3.10 tip).
- **Acceptance:** **B2 green** (known failures only). Also
  `bot-match-maps`, `server-lifecycle`, `ctf-match` and
  `network-schedule` pass `--negative-test`, and
  `smoke.py --seeded-playback --seed 1337 --samples 20` passes.
- **Seams:** 54, now all unreferenced by the product.

#### M3.13 [E] Deletion and proof

- **Scope:** remove the flag (Rust only). Delete every `removed_by = "7.1"`
  entry, and delete the binder modules and C product-arm glue those
  entries served. That means binder files only: `binder/src/{snapshot,sectors,clip,link,vantage,bulletin,outbox,userinfo,seats,status,download,purity,lobby,…}.rs`
  as they apply. Add `sv_*.c` (except the kept three) to
  `binder/retired.toml`. Delete the M2-era temporary seams. Run
  `./tools/build-reference-map.sh` and the linker-map proof. Remove
  binder-only types (AGENTS.md "each cutover re-evaluates").
- **Docs:** `docs/coverage.md`, the fix-plan 7.1 checkboxes (only when
  they are actually met), and `binder/README.md`.
- **Gate:** delete each old check that was re-rooted and replaced but
  still exists. None should remain after M3.5/M3.9.
- **Acceptance:** B2 green. Guardrails `artifact` ok (retired C gone). The
  sum of `removed_by = "7.1 Server host"` in `seams.toml` is
  **0**. `nm`/link map shows no `SV_*` from `sv_main.o`,
  `sv_client.o`, etc.
- **Seams:** **→ 0** (deletes the 54).

---

### M4: full verification

#### M4.1 [E] Full check run

The whole set is run on one build, and the results go in a table in the
progress doc:
- `./tools/build.sh`, full `./tools/sanity.py`, `(cd rust && cargo test)`,
  and both guardrails (`source`, `artifact`).
- `python3 -m unittest discover tools/tests -v`.
- `check-review-triggers.py --range 06b5f69`.
- Smoke: menu, `--map aggressor --wait-frames 1200`,
  `--timedemo --wait-frames 600`, `--seeded-playback --seed 1337 --samples 20`,
  and `--full` if the full set is present.
- `python3 tools/corpus.py run --all`, plus `python3 -m loop corpus verify`.
- Every check whose `crates` touches `idt3-server`/`idt3-runtime`/`idt3-qvm`/`idt3-netcode`,
  run with `--negative-test`. This includes `connectionless`, the re-rooted
  ones, `bot-match`, `bot-match-maps`, `server-lifecycle`, `ctf-match`,
  `network-schedule`, `snapshot-codec`, `qvm-runtime` and `qvm-traps`.
- `renderer-scenes --negative-test` (55/55).

**Known failures carried forward** (recheck that they are still the only
ones): S7 `portal-far`, S8 virtual-clock wall-clock. Anything else
blocks M4.

#### M4.2 [E] Screenshots and status docs

Take smoke screenshots of a bot match on the Rust server and of the
`status` console output, and put them in `docs/images/` (≤256 KB each,
no game data). Update the README status, `docs/architecture.md` and the
AGENTS.md "Layout"/"Commands" rows for new checks and for removed ones.

#### M4.3 [F] Final audit and hand-off

This is the audit in §5 (M4 row), plus the summary for Ryan in the
progress doc: the seam ledger before and after, the size, the open
decisions, and the merge recommendation.

## 4. Split

| Milestone | Slices | Frontier | Executor |
|---|---|---|---|
| M2 | 4 | M2.2 (new gate surface; re-root exemplar) | M2.1, M2.3, M2.4 |
| M3 | 14 | M3.1 (architecture), M3.7 (VM/trap reentrancy, exact trace), M3.10 (longjmp/spawn order), M3.11 (flip wiring), M3.12 (corpus divergence debugging) | M3.2, M3.3, M3.4, M3.5, M3.6, M3.8, M3.9a, M3.9b, M3.13 |
| M4 | 3 | M4.3 (judgment) | M4.1, M4.2 |
| **Total** | **21** | **7** | **14** |

**Seam trajectory (7.1 group):** 74 → 74 (M2.1–2.2) → 61 (M2.3) → 54
(M2.4) → 54 (M3.1–3.12, product unchanged until the flip) → **0** (M3.13).
The new crossings at M3.11 (about 25–32, fixed exactly by M3.1) are all of
the kinds allowed by §2.5 (host entry, a service that cannot raise,
botlib contract, harness observer), each with a later `removed_by`. The
total ledger falls from 340 to about 300. What disappears is the 74
decision helpers and roughly 10k lines of C server code leaving the
product.

## 5. Audit plan (frontier, after each milestone, before the next starts)

Deterministic checks cannot see the following, so the audit reads for them:

- **M2:**
  - Is any decision still made in C that `Lobby` should own? Read every
    `sv_*.c` product arm that was touched.
  - Does `Answer` carry C's console line order exactly?
  - Are the `[gate]` commits limited to §2.2? Diff `faults.c`, the case
    counts and the reference extraction. Is the M2.2 check really
    independent of the code it judges (does the stand-in fail)?
  - Are the `seams.toml` entries correct (pointers, lifetimes,
    `removed_by`)?
  - Review triggers: no function-for-function port.
  - No `unsafe` in `rust/server`.
  - Is `Lobby` the design M3's `Server` actually embeds, with no
    binder-only types leaking in?
- **M3:**
  - The longjmp proof: for every rust→C import, can `Com_Error` be
    reached? Read the callee C transitively, with special attention to
    `Netchan_*`, FS and botlib.
  - Reentrancy: no borrow held across `call_game`, and nested
    drop-in-trap paths are tested.
  - `client_t`/`svs` are not mirrored field by field (the 1:1 trigger).
  - The harness observers only observe: the ledger stays byte-identical
    and the observers feed nothing back.
  - The botlib contract is documented as a contract.
  - `retired.toml` and the linker map are honest.
  - Each binder module deleted at M3.13 really had no other caller.
  - Size versus the budget.
  - `docs/architecture.md` matches the code.
- **M4:**
  - The verify table is complete and every row was executed. The known
    failures were rechecked, not assumed.
  - README, AGENTS and coverage are current.
  - The progress doc gives an honest seam and size delta.
  - The decision list for Ryan is up to date.

## 6. Metering

Every execute and audit run writes one row to `loop.db` `attempts`:
`harness` (claude), `provider`, `model`, `effort`, `agent_duration_s`,
tokens (input, output, cache read/write), `cost_usd` with
`cost_source = "estimated"` (subscription, so the cost is imputed, not
billed), `session_id`, `task_key = "server-campaign/<slice>"` (audits:
`server-campaign/audit-M2`), `branch = server-cutover-campaign`, and
`baseline_sha`/`head_sha`. The **runner** writes the row, not the
executor, because executors don't edit `loop/`. If no campaign entry
point exists in the runner, adding one is operator tooling, outside this
plan. The OpenRouter/Qwen lane stays **off** until a hard stall, which
means two different slices each escalated on the executor lane, or
subscription quota blocked for more than 24 h. Even then, Ryan turns it on.

## 7. Risks and decisions for Ryan (each has a reversible default)

| # | Decision / risk | Default (in effect now) | Reverse by |
|---|---|---|---|
| D1 | Campaign slices editing the gate to re-root or retire 16 binder-bound checks and add `connectionless` | Allowed, limited to §2.2; `[gate]` commits audited one by one | Revert the `[gate]` commits; the product commits stand alone |
| D2 | Botlib stays C | Contract-shaped crossings (one trap adapter plus about 6 read-only callbacks), `removed_by = "8.2 Bots"` | Port botlib later; the adapter seam is the only edge |
| D3 | Re-rooted checks vs. a new corpus scenario S9 ("operator/connectionless" over injected OOB packets) | Re-rooted checks with 30-day expiry; S9 proposed after M4, not built | Build S9 and retire the checks into it (needs a t0 record, which is operator work) |
| D4 | Keep `sv_*.c` with both arms after the flip | Keep (checks extract the reference arms by the `IDT3_C_*` markers) | A later cleanup restores upstream-shaped files and moves the check extraction |
| D5 | Harness ledger writer stays C, fed by the Rust host | Keep; corpus goldens depend on its bytes | Port it to `runtime` at 7.2 when the frame moves |
| D6 | Wasm size (2.63 of 2.75 MB at M1) | Don't shrink. M3.11 briefly links both servers behind the flag; that is transient and flagged if it goes over 95% | Raise the budget, or skip the flag and flip directly |
| D7 | S7 `portal-far` golden (C double draw) | Still a known failure | Ryan's portal-far decision moves the golden |

**Top risks:**
1. **The flip debugging is big-bang** (M3.12). S2 needs an exact match on
   the game-trap transcript. *Mitigation:* the host dry run plus trap
   transcript fixtures in M3.7/M3.8, a pre-flip baseline dist, and
   `compare-ledgers`.
2. **longjmp across Rust** via an engine service that turns out to raise.
   *Mitigation:* the §2.5 rule, the M3.10 proof, and the M3 audit.
3. **Reentrancy and borrow structure** in nested game calls. *Mitigation:*
   decided in M3.1 (split fields, index-based), with tests for drop
   inside a trap.
4. **Executors weakening re-rooted checks.** *Mitigation:* §2.2, the
   do-nothing stand-in must fail, and the per-commit gate audit.
5. **Host contention** gives false S4/S5 timeouts. *Mitigation:* re-run
   at load < 8, and keep the loop paused.
6. **Shared cargo target clobbering.** *Mitigation:* a per-session
   `CARGO_TARGET_DIR` (§2.1).
