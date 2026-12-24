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

**Amended 2026-12-23** (frontier, plan-only): M2.1 is split into
M2.1a/M2.1b with the escalation answers E1–E9 and the binding `Lobby`
interface. M2.3 keeps `challenge_answered`, so the 7.1 seam counts are
now 62 after M2.3 and 55 after M2.4 and through M3.12. §2.5 allows
`server → formats`.

**Amended 2026-12-23, scaffold** (frontier, scaffold-first session): M2.1b,
M2.2, M2.3 and M2.4 are stubbed with binding signatures (§2.6). Building
them forced six decisions (S1–S6, §2.6); S1 adds `lobby_new`, so the 7.1
count is **63** after M2.3 and **56** after M2.4 and through M3.12.

**Amended 2026-12-23, audit A1/P4** (frontier, after the M2.1a audit):
`Facts`, `CLobbyFacts` and the M2.2 `Setting` gain `protocol`
(`com_protocol`), because `browser.protocol` is `SVC_Info`'s value (the
legacy 68 in the product) and cannot carry it. The M2.3 text now follows
S1. The audit's test gaps P1–P3 are part of M2.1b's acceptance. One
scaffold test is added (14 for M2.1b, 22 ignored in total).

**Amended 2026-12-23, M2.2 D1** (frontier, deciding the M2.2 escalation on
`campaign-wip/M2.2` 8fa8662): the M2.2 scaffold's `facts(setting,
datagram)` cannot lend `&[Seat<'a>]` from an owned `Setting` (a seat
borrows its sitter's name). Decided: `seat_views(&Setting) -> Vec<Seat>`
is built per datagram by the caller and passed to `facts(setting, seats,
datagram)`, as C fills the seat list per call. The rest of the M2.2 check
design is in M2.2's **Decided (D1–D5)** below.

**Amended 2026-12-23, M2.4 D1–D3** (frontier, deciding the M2.4
escalation on `campaign-wip/M2.4` 4bcd168): a rehash line whose address
does not read leaves a slot of type `NA_BAD`, which C spells with whatever
`NET_AdrToString`'s static buffer last held. Decided: Rust spells such a
slot as the empty string, an accepted divergence (D1, recorded in
`docs/coverage.md`). `rehashbans` has no running check (D2). M2.4 is split
into **M2.4a** (the owned list, `Lobby::bans`/`read_bans`, the three
re-rooted checks; product unchanged, seams 63) and **M2.4b** (the product,
63 → 56) (D3). No public signature changes. See M2.4's **Decided** below.

**Amended 2026-12-23, M3.1a** (arbiter-approved; M3 plan approved the
same day): M3.1 is split into **M3.1a** (docs: architecture Server host
section, exact seam list, `docs/campaign-state.md`) and **M3.1b**
(scaffold code with fake-engine/fake-game dry-run harness). The stale
55 seam counts in the M3 slice texts are corrected to **56** (S1's
`lobby_new`); M3.13 deletes 56. M3.1's seam list is filled in with exact
names and a count of **34** new crossings at the flip. M3.12 records its
intersection with the pre-existing G4 same-seed determinism failure.
Direction recorded 2026-12-23: the Wasm size budget is not a concern
for this campaign, superseding the flag-and-keep-going treatment in
§2.4 and §7 D6 for M3 (the text stays; do not shrink code to fit).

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
  must give 56/56 (55/55 when written; bdeaf83 added health-bubbles and re-recorded goldens on main). If the stale-oracle sanity failure shows up,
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
  `no_std` with `forbid(unsafe_code)` and only the deps `abi`,
  `collision`, `netcode` and (since the M2.1 amendment, E8) `formats`.
  All four are sanctioned in `rust/guardrails.toml`. Composition goes in `rust/runtime`:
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

### 2.6 Scaffold and the defect-flag rule (amended 2026-12-23)

The frontier stubbed M2.1b, M2.2, M2.3 and M2.4 before execution: every
function the executor writes exists with its binding signature and a
`todo!()` (Python: `NotImplementedError`) body, and the acceptance tests
exist as `#[ignore]`d `todo!()` tests. `(cd rust && cargo test)` passes
(459 pass, 22 ignored since the A1 amendment), the binder checks for `wasm32-unknown-emscripten`,
and `./tools/sanity.py` is clean. No product wiring: nothing new is
exported, no C changed, no seam added.

| Slice | Where | What is stubbed |
|---|---|---|
| M2.1b | `rust/server/src/lobby.rs`, block "M2.1b scaffold" | `Lobby::challenge` (`SV_GetChallenge`), `Lobby::authorize_ip` (`SV_AuthorizeIpPacket`), `Lobby::connect` (`SV_DirectConnect` up to `newcl = &temp`), `ban_address` (`Peer` → `bans::Address`); 14 ignored tests (acceptance list, with the A1 protocol test). Not yet dispatched: `question()` still has the M2.1a stand-in arm and its pinned tests, which M2.1b replaces, threading `draw` from `packet`. |
| M2.2 | `docs/scaffold/connectionless/{drive.rs,check.py,README.md}` | The Rust arm over `server::Lobby` (`Datagram`, `Setting`, `Event`, `read_stream`, `seat_views` (D1), `facts`, `print_answer` (D3: with the host's lines and effects), `drive`), compiled once against `rust/server` with a throwaway package; the `check.py` steps. Moves to `harness/checks/connectionless/` in M2.2's `[gate]` commit (S5). |
| M2.3 | `binder/src/lobby.rs` (in `lib.rs` as `mod lobby`) | `idt3_rs_sv_lobby_new`, `idt3_rs_sv_lobby_packet`, `idt3_rs_sv_lobby_clear`, re-pointed `idt3_rs_sv_challenge_answered(lobby, entry, now)` and `idt3_rs_sv_challenge_forget(lobby, peer)`, `draw` (over the existing `idt3_c_ref_rand`), `seats`, `facts`, `deliver`; `repr(C)` `CSeat`, `CAuthorize`, `CLobbyFacts`, `CSpan`, `CText`, `CAnswer`, the `act::*` and `span::*` codes, `TOO_SMALL`. |
| M2.4 | `rust/server/src/lobby.rs`, block "M2.4 scaffold"; `binder/src/lobby.rs`, section "M2.4" | Server: `BAN_LIMIT`, `BanOrder`, `Spelled`, `BanSeat`, `BanFacts`, `BanFile`, `Bans`, `Lobby::bans`, `Lobby::read_bans`; 8 ignored tests. Binder: `idt3_rs_sv_lobby_bans`, `order::*`, `ban_file::*`, `CSpelled`, `CBanSeat`, `CBanFacts`, `CBans`, the `idt3_c_sv_spell` import (S3), `spell`, `ban_seats`, `deliver_bans`. |

**The defect-flag rule (binding for every executor):**

- Fill bodies. Public signatures, `repr(C)` types, field names, enum
  arms and the `act`/`span`/`order` codes in the scaffold are binding, as
  is the plan's interface block. Private helpers are free.
- If a scaffold signature cannot express what the C reference does (a
  missing fact, a wrong type, an ordering it cannot produce, a lifetime
  that does not hold), that is an **interface defect**. Stop and escalate
  under §2.4. Record what C does (file:line), which signature fails, and
  a proposed fix. Then hand back to the frontier.
- Never work around a defect. That means no extra parameters, no changed
  types, no adapter or shim layers, no state passed through statics,
  globals or side channels, no reuse of a field for another meaning, and
  no `#[allow]`/`unsafe` to make something fit. Contorted code that passes
  the checks still fails the audit.
- Expected edits that are not defects: removing a scaffold
  `#[allow(dead_code)]` once the item is used; adding
  `#[unsafe(no_mangle)] extern "C"`, the `seams.toml` entry and the stats
  guard to a binder entry (S6); and turning every scaffold `#[ignore]` test
  of your slice into a passing test (more tests are welcome; deleting one
  is a defect report).

**Decisions the scaffold forced (S1–S6):**

- **S1, C holds the lobby.** The plan said "the binder holds the `Lobby`
  in a static". `check-rust-guardrails.py source` forbids `static mut`
  and interior-mutable statics, so C holds the pointer
  (`idt3_rs_sv_lobby_new`, `Box::into_raw`), as with every other
  binder-owned state. `challenge_answered`/`challenge_forget` keep a
  pointer argument, which is now the lobby instead of the book. M2.3 adds
  **3** seams (`lobby_new`, `lobby_packet`, `lobby_clear`), so the count
  is 74 → **63**. M2.4 brings it to **56**.
- **S2, `authorize_unreached(entry, server_time)`.** The C fallback has
  only the entry, so the argument is `entry: usize`
  (`Pending::entry`), not `&Pending`. The change was made in the scaffold
  commit (signature only).
- **S3, addresses for the ban commands.** `banaddr`/`bandel` parse with
  `NET_StringToAdr` (it may resolve names, and it prints on failure),
  and every printed or saved address is `NET_AdrToString`. E7 extends
  here: Rust never parses or formats an address. `Lobby::bans` takes a
  resolver closure, the same pattern as E1. The binder builds it over a
  new rust-to-c seam, `idt3_c_sv_spell(text, out)` (defined in
  `sv_ccmds.c`'s product arm, `removed_by = "7.2 Client host and network
  channel"`, not counted in 7.1). It cannot raise: `Sys_StringToSockaddr`
  only prints. A print from the resolver comes before the command's own
  lines, which is where C prints it too. The clientnum form of `banaddr`
  is in `SV_AddBanToList`, so it stays in M2.4 through
  `BanFacts::seats`. The kick-based `ban`/`banClient` stay in M3.9b.
  Quirk: C's `serverBans` keeps stale slots past the count (a rehash line
  whose address does not read keeps the old slot's exception flag and
  subnet, and `NET_StringToAdr` sets its address to `NA_BAD`), so the owned
  list keeps slots plus a live count. How an `NA_BAD` slot is spelled:
  M2.4 D1.
- **S4, the answer crosses as spans.** C owns one arena and a span array
  (`CText`). Rust writes every text NUL-terminated and records
  `(kind, start, end)`: console lines first, in order, then the act's
  texts. If the answer does not fit, Rust returns `TOO_SMALL` and C
  performs nothing. M2.3 sizes the storage above the largest answer (a
  full `getstatus` plus one complaint per seat) and pins that with a
  binder unit test.
- **S5, the M2.2 scaffold is outside the gate.** `tools/sanity.py`
  requires a complete `check.json` in every `harness/checks/*`, and the
  loop would select a half-built check. M2.2 moves the files in.
- **S6, binder stubs keep the Rust ABI.** `tools/gen-rewrite-stats.py
  --check` (run by sanity) fails on any `extern "C" fn idt3_rs_*` without
  a `seams.toml` entry. So the scaffold entries are `pub unsafe fn`, and
  the slice that fills one adds the export, the entry and the guard in the
  same commit.

## 3. Slices

Legend: **[F]** frontier-only, **[E]** executor lane. Seam counts are the
`removed_by = "7.1 Server host"` count after the slice, with temporary
seams added during the campaign included (they also carry `7.1`).

### Sequence and dependencies

```
M2.1a[E] → M2.1b[E] → M2.2[F] → M2.3[E] → M2.4a[E] → M2.4b[E] → (M2 audit)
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
74 to **56** (55 before scaffold S1).

#### M2.1 split (amended 2026-12-23 after the M2.1 escalation, E1–E9)

The first M2.1 executor stopped before writing code: the single
`packet(now, from, datagram, facts)` signature could not make C's
`rand()` draw, and six more facts were missing (record:
`docs/server-campaign-progress.md`, "M2.1 escalated"). The decisions are
below in **Decided (E1–E9)** and are binding for both halves. M2.1 is
split because the challenge path (draw, authorize server, connect
judgment) is a session of its own. Neither half changes the product, so
both are B0 only, and the seam count stays at 74.

**Decided (E1–E9), the frontier's answers to the escalation:**

- **E1, the challenge draw.** `packet` takes the draw as a generic
  argument: `draw: &mut impl FnMut() -> i32` (generic, not `dyn`, no
  `Box`). `Lobby` calls it **exactly twice, and only** on the
  `getchallenge` path, after the single-player test, the address bucket,
  the outbound bucket and the game-name test have all passed, and before
  the authorize decision. The first result is shifted:
  `fresh = ((first as u32) << 16) ^ (second as u32)`, the product arm's
  sequenced order. `fresh as i32` goes to `Challenges::issue`, which
  already XORs in the server time. No other question draws. In M2.3 the
  binder's closure calls the **existing** seam `idt3_c_ref_rand`
  (`renderergl2/tr_rust.c`, `return rand();`, rust-to-c, cannot raise,
  `removed_by` 7.2). Only its `callers` list in `seams.toml` grows; no
  new symbol. The M3 host passes the same closure. Option (b), a
  `NeedsDraw` re-entry, is rejected because it would need suspended
  state inside `Lobby` for no gain.
- **E2, route complaints on a matched seat: not a divergence.** A
  complaint is printed only when the sender's kind has no network (bot,
  broadcast, bad). For such a sender `same` is never true, so no seat can
  match after a complaint. `Route::Seat` with complaints cannot happen,
  so `route.rs` and the wrapper are correct as they are. `Act::Game` has
  **no** `complaints` field. The complaint lines are `Line`s in
  `Answer::console` on the drop path (and in connect's quick-reject loop,
  where the same `NET_CompareBaseAdr` runs per in-use seat). The M2.1a
  tests include a bot-kind sender against bot seats: N lines, then
  `Drop`.
- **E3, reconnect quick reject.** `Seat` gets `last_connect_time: i32`
  (`cl->lastConnectTime`) and `Facts` gets `reconnect_limit: i32`
  (`sv_reconnectlimit->integer`). The test happens where C does it:
  after the ban test and the protocol test, and before the ip/userinfo
  length test and the challenge lookup. The first in-use seat that
  matches the base address and either the qport or the port decides
  (`break` on the first match). A match that is too soon adds the
  developer line `"<from_text>:reconnect rejected : too soon\n"`, then
  `Drop`.
- **E4, the outbound bucket.** `Lobby` owns `outbound: flood::Bucket`
  (C's global `outboundLeakyBucket`, burst 10, period 100). It is
  charged after the address bucket by `getinfo`, `getstatus` and
  `getchallenge`, and never by `rcon` or `connect`. The rcon bad-password
  bucket is the existing `RemoteConsole`. `Lobby::clear()` clears **only
  the challenge book**, because C's `SV_Shutdown` zeroes `svs` (the
  challenges) but not the flood buckets, the outbound bucket or the rcon
  bucket. A test pins that a clear keeps a flooded address flooded.
- **E5, `squeezed` past the datagram: not a divergence.** C's
  `Huff_Decompress(msg, 12)` does nothing when `cursize <= 12`
  (`size <= 0`, `huffman.c:352`). So the stale bytes the test may read
  past a datagram shorter than 11 bytes never change the outcome. Once
  decompression can act (`cursize >= 13`), bytes 4–10 are inside the
  datagram. `packet` takes **only the received bytes**. Add that
  argument to the doc comment of `server::squeezed` in `route.rs` (doc
  only). A test covers a 10-byte `\xff\xff\xff\xffconnec` packet.
- **E6a, names.** The type is `server::lobby::Facts`. The `lobby`
  module is `pub`, and `lib.rs` re-exports only `Lobby`, so the crate
  root has no second `Facts`. `listing::Facts` is nested inside it as
  `facts.browser`.
- **E6b, `Sys_IsLANAddress` is not ported.** It is **not** a pure
  function of the peer: past the RFC 1918 and link-local tests it
  compares against the host's own interfaces (`localIP[]`, `numIP`,
  `net_ip.c:740+`). C computes it and passes it in as
  `Facts::from_lan: bool`. In M3 it is an engine service that cannot
  raise (net_ip.c stays C until 7.2). `NET_IsLocalAddress`, which is only
  `kind == LOOPBACK`, is decided in Rust.
- **E7 (frontier-found), the address text.** C prints
  `NET_AdrToString(from)` in several lines and puts it into the connect
  userinfo (`ip`). The IPv6 form goes through `getnameinfo`, so it is
  not ported. C passes it as `Facts::from_text: &[u8]`, and Rust never
  formats addresses. The auth path formats only `%i.%i.%i.%i`, which is
  fine to do in Rust.
- **E8 (frontier-found), the tokenizer.** The question needs
  `Cmd_TokenizeString` (`argv(0..2)`, `Cmd_ArgsFrom(2)`, `Cmd_Cmd` for
  the rcon walk). That lives in `runtime::tokens`, and `server` cannot
  depend on `runtime`. **Move** `rust/runtime/src/tokens.rs` to
  `rust/formats/src/words.rs`. `formats::tokens` already exists and is
  `COM_Parse`, so do not merge the two. `runtime/src/tokens.rs` becomes
  `pub use formats::words::*;`, so binder paths stay the same. Add
  `formats` to `rust/server/Cargo.toml` and `rust/runtime/Cargo.toml`.
  Both edges are already sanctioned in `rust/guardrails.toml`
  (`crate.server.deps`, `crate.runtime.deps`), so this is **not** a new
  cross-system edge and not an escalation. It amends §2.5's "only the
  existing deps". Update `binder/Cargo.lock`. Huffman decoding is
  `netcode::packet::unpack`. If netcode has no `MSG_ReadStringLine`
  reader (stop at `\n`, `0` or the end; `%` and bytes > 127 become `.`;
  at most 1023 bytes), add it to `netcode` as message reading.
- **E9 (frontier-found), clocks.** C reads `Sys_Milliseconds()` up to
  three times per question: the flood lookup, the flood charge, and the
  outbound or rcon bucket. It reads `svs.time` for challenges. `packet`
  takes `clock: Clock { ms: i32, server_time: i32 }`, and `ms` is read
  **once** per packet by the caller. Collapsing those reads into one is
  an accepted divergence. It is visible only if the millisecond clock
  ticks inside one packet's handling, which C does not pin either and
  which the harness's frame-stepped clock does not produce. Record it in
  `docs/coverage.md` under the connectionless row when M2.3 lands.

**The interface (both halves; field names are binding, private helpers
are free):**

```rust
// rust/server/src/lobby.rs
pub struct Lobby {            // private fields:
    flood: FloodBook,         // SVC_RateLimitAddress buckets
    outbound: Bucket,         // E4
    challenges: Challenges,
    rcon: RemoteConsole,
}                             // the ban list joins in M2.4 (until then: Facts::bans)

pub struct Clock { pub ms: i32, pub server_time: i32 }           // E9

pub struct Seat<'a> {
    pub in_use: bool,                 // state != CS_FREE
    pub peer: Peer,
    pub qport: i32,
    pub last_connect_time: i32,       // E3
    pub sitter: listing::Sitter<'a>,  // what browsers see
}

pub struct Authorize<'a> {            // None in a STANDALONE build
    pub standalone: bool,             // com_standalone->integer != 0
    pub server: Option<Peer>,         // svs.authorizeAddress, None while NA_BAD
    pub game: &'a [u8],               // fs_game, or BASEGAME when empty
    pub strict: &'a [u8],             // sv_strictAuth->string
}

pub struct Facts<'a> {
    pub seats: &'a [Seat<'a>],        // sv_maxclients of them
    pub browser: listing::Facts<'a>,  // E6a; gamename comes from here. Its
                                      // protocol is SVC_Info's (legacy 68 in the
                                      // product), never the challenge/connect one
    pub serverinfo: &'a [u8],         // Cvar_InfoString(CVAR_SERVERINFO)
    pub single_player: bool,          // g_gametype == GT_SINGLE_PLAYER || ui_singlePlayerActive
    pub rcon_password: &'a [u8],
    pub min_ping: f32, pub max_ping: f32,   // sv_minPing/sv_maxPing ->value
    pub reconnect_limit: i32,         // E3
    pub protocol: i32,                // com_protocol->integer (71): challengeResponse,
                                      // the connect test and its reply (audit A1)
    pub legacy_protocol: i32,         // com_legacyprotocol, 0 without LEGACY_PROTOCOL
    pub from_text: &'a [u8],          // E7
    pub from_lan: bool,               // E6b
    pub authorize: Option<Authorize<'a>>,
    pub bans: &'a [Ban],              // until M2.4 moves the list into Lobby
}

pub struct Line { pub developer: bool, pub text: Vec<u8> }   // Com_DPrintf / Com_Printf

pub struct Answer { pub console: Vec<Line>, pub act: Act }  // C prints all lines in
                                                            // order, then performs act

pub enum Act {
    Drop,
    Game { seat: usize, new_port: Option<u16> },  // the fix-up line is in console (E2)
    Reply { to: Peer, oob: Vec<Vec<u8>> },        // NET_OutOfBandPrint payloads
    Connect(Connect),
    Rcon { command: Vec<u8> },                    // C: redirect to `from`, Cmd_ExecuteString, end
    Authorize(Pending),
}

pub struct Connect {                  // what SV_DirectConnect continues with ("newcl = &temp")
    pub userinfo: Vec<u8>,            // argv(1) cut like Q_strncpyz(MAX_INFO_STRING), "ip" set
    pub qport: i32,
    pub challenge: i32,
    pub compat: bool,                 // legacy protocol matched
}

pub struct Pending {                  // getchallenge wants the authorize server
    pub entry: usize,
    pub number: i32,
    pub theirs: i32,                  // clientChallenge
    pub timed_out: bool,              // server_time - waiting_since > AUTHORIZE_TIMEOUT (5000)
    pub ask: Vec<u8>,                 // "getIpAuthorize %i %i.%i.%i.%i %s 0 %s"
    pub response: Vec<u8>,            // "challengeResponse %d %d %d", for the fallback
}

impl Lobby {
    pub fn new() -> Self;
    pub fn packet(&mut self, clock: Clock, from: &Peer, received: &[u8],
                  facts: &Facts<'_>, draw: &mut impl FnMut() -> i32) -> Answer;
    pub fn authorize_unreached(&mut self, entry: usize, server_time: i32);
                                    // entry = pending.entry (scaffold S2); marks it
                                    // answered; the caller then sends
                                    // pending.response to the client
    pub fn forget(&mut self, peer: Peer);                   // SV_DropClient's challenge_forget
    pub fn clear(&mut self);                                // challenges only (E4)
}
```

`Act::Authorize` is the one case where the decision continues outside
`Lobby`. Resolving `AUTHORIZE_SERVER_NAME` is lazy, prints, and is retried
while it fails, so it stays with the caller. The caller does the
following: if `server` is `None`, it resolves and prints as C does. If
the name is still unresolved, it prints `Couldn't resolve auth server
address`, calls `authorize_unreached` and sends `response` to the
client. Else, if `timed_out`, it prints the developer line `authorize
server timed out` and does the same. Otherwise it prints the developer line `sending
getIpAuthorize for <from_text>` and sends `ask` to the authorize server.
In the OpenArena product this path is dead, because there is no
`pak0.pk3`, so `com_standalone` is 1. It must still be right, and the M2.2
check drives it with `standalone = false`.

#### M2.1a [E] `Lobby` I: routing, dispatch, flood gates, browsers, rcon

- **Base:** `9ba842e` plus this amendment.
- **Scope:** do the E8 tokenizer move first, as its own commit (`cargo
  test` green, product untouched). Then add `lobby.rs` with all the
  types above, and with `packet` answering: game traffic (route,
  complaints, port fix-up line), the `0xffffffff` marker, `squeezed`
  decode through `netcode`, the string line, the tokenized words, the
  developer line `"SV packet <from_text> : <argv0>\n"`, the question
  word, `getinfo`/`getstatus` (single player, address bucket, outbound
  bucket, then `listing`), `rcon` (address bucket, then
  `RemoteConsole::judge`; the line `Rcon from`/`Bad rcon from <from_text>:
  <ArgsFrom(2)>` is printed. `Unset`/`Refused` become `Act::Reply` with
  `print\nNo rconpassword set on the server.\n` or `print\nBad
  rconpassword.\n`, which is what C's redirect flush sends. `Obey`
  becomes `Act::Rcon`), `disconnect` (`Drop`, no line) and bad packets
  (the developer line `bad connectionless packet from <from_text>:\n<line>\n`).
  In this half, `getchallenge`, `connect` and `ipAuthorize` return `Drop`
  after the `SV packet` line, and a test marked `// M2.1b` pins that
  stand-in so M2.1b has to replace it.
- **Touches:** `rust/formats/src/{lib.rs,words.rs}`,
  `rust/runtime/src/tokens.rs`, `rust/{server,runtime}/Cargo.toml`,
  `binder/Cargo.lock`, `rust/server/src/{lobby.rs,lib.rs,route.rs (doc
  only)}`, `rust/netcode/src/message.rs` (only if the line reader is
  missing), unit tests.
- **Acceptance:** B0 green (including `cargo test -p idt3-runtime`
  unchanged after the move). Tests go through `Lobby::packet`: a flood
  refusal before rcon, rcon good/bad/unset/dropped, `getinfo`/`getstatus`
  reply bytes with a challenge echo, the outbound bucket refusing the 11th
  `getinfo` within 100 ms from 11 addresses, the single-player silence,
  an unknown word, a truncated datagram, a squeezed `connect` and the
  10-byte one (E5), a bot-kind sender (E2), a port fix-up, a `clear` that
  keeps the flood buckets (E4), and every quirk that the `route`,
  `flood`, `listing` and `rcon` module tests cover. The developer flag of
  every `Line` is asserted.
- **Seams:** 74 → 74.

#### M2.1b [E] `Lobby` II: challenges, authorize, connect judgment

- **Base:** the M2.1a tip, with its entry in the progress doc.
- **Scope:** `getchallenge`: single player, address bucket, outbound
  bucket, the game-name test (the legacy rule: an empty name passes when
  `legacy_protocol != 0`; a mismatch replies `print\nGame mismatch: This
  is a <gamename> server\n`), the E1 draw, `Challenges::issue`, then
  either `Act::Authorize` (when `authorize` is `Some`, `!standalone`, the
  peer is IP and not `from_lan`) or `answered` plus `Reply`
  `challengeResponse <number> <theirs> <protocol>`, where `<protocol>` is
  `facts.protocol` (`com_protocol`), not `facts.browser.protocol` (audit
  A1). `ipAuthorize`: the
  sender must match `server` by base address (else the line
  `SV_AuthorizeIpPacket: not from authorize server`), then
  `Challenges::authorized` and the demo/accept/unknown/failed replies
  **to the ticket's peer**, exactly as in the product arm (an absent
  `argv(3)` is the empty word, as with `Cmd_Argv`).
  `authorize_unreached`. `connect`: the developer line `SVC_DirectConnect
  ()`, the ban test against `facts.bans` (`server::is_banned`), the
  protocol test (`version` against `facts.protocol`, or
  `facts.legacy_protocol` for `compat`) with its reply and developer line,
  the E3 quick reject
  (complaint lines included), the `ip` value (`localhost` for loopback,
  else `from_text`), the userinfo length test and its reply,
  `Info_SetValueForKey` through `netcode::info::set` (any refusal printed
  as C prints it), and, unless the peer is loopback, `Challenges::admit`
  with its four replies or silences and `Client <entry> connecting with
  <ping> challenge ping`. The result is `Act::Connect`. `forget`.
- **Touches:** `rust/server/src/{lobby.rs (the M2.1b scaffold, §2.6),challenges.rs (only if a
  missing accessor is needed)}`, unit tests.
- **Acceptance:** B0 green. Tests go through `Lobby::packet` with a
  counting `draw`. A refusal at each gate before the draw makes **zero**
  draws. An issue makes exactly two, and the number equals
  `((a<<16)^b)^server_time`. Also covered: challenge issue → connect
  admit → ping refusal → silent repeat; bad challenge; a banned address
  (before the protocol test); a protocol mismatch; a quick reject too
  soon versus after the limit; a loopback connect skipping the challenge;
  a userinfo overflow; the authorize path (`Act::Authorize` with
  `timed_out` both ways, and `authorize_unreached` marking the entry
  answered so that a later connect is admitted with the right ping); and
  `ipAuthorize` accept/demo/unknown/failed and a wrong sender.
- **Acceptance, added by the A1 amendment and the M2.1a audit (P1–P3):**
  - A1: with `browser.protocol = legacy_protocol = 68` and `protocol =
    71`, `challengeResponse` carries 71, a connect with 68 is admitted with
    `compat`, and a connect with 70 gets the reply naming 71.
  - P1: a squeezed `connect` asserts the **decoded** userinfo in
    `Act::Connect` (a no-op decode must fail the test, not only the `SV
    packet` line).
  - P2: 10 `rcon` and 10 `connect` packets (from distinct addresses, so
    the address bucket does not interfere) and then a `getinfo` that is
    still answered. Neither word charges the outbound bucket (E4).
  - P3: 11 single-player asks from one address, then a non-single-player
    ask from the same address that is answered (single player is tested
    before the address bucket), and one test where the listing refuses a
    key, so its browser note is printed before the reply.
- **Seams:** 74 → 74.
- **Decided (both halves, unchanged from the original M2.1):** the name
  is `Lobby`. No `Box<dyn>`. OOB payloads are the text without the
  `0xffffffff` prefix. Time comes in as an argument and is never read.
  The order of decisions matches the `IDT3_C_*` reference arms
  (`IDT3_C_ROUTE`, `IDT3_C_FLOOD`, `IDT3_C_CHALLENGES`, `IDT3_C_BROWSER`,
  `IDT3_C_RCON`, `IDT3_C_BANS`). Seat assignment in connect is M3.2.
  Escalate if any further fact is needed that is not listed in `Facts`.

#### M2.2 [F] `connectionless` check: crates-native, closes the coverage gap

- **Why frontier:** it is new gate surface, and it becomes the exemplar
  for every re-root that follows.
- **Scope:** add `harness/checks/connectionless/`. It compiles the
  reference arms of `sv_main.c`/`sv_client.c` for the connectionless path
  natively with stubs (the existing `driver.c` pattern), plus a generated
  Rust package (`material-parse` pattern) that drives `server::Lobby`.
  Both get the same generated datagram streams, covering every question,
  every address kind, flood bursts, the challenge lifecycle, browser
  replies, rcon good/bad/flooded, and bans at connect, plus the authorize
  path with `com_standalone 0` and a stubbed resolver (resolved, failed,
  timed out). Compared: reply bytes, console text with the developer
  flag, the request taken, and seat/port fix-ups. Both arms draw from one
  scripted `rand()` sequence, and the number of draws per datagram is
  compared too (amended M2.1, E1). Add a fault that draws before the
  outbound bucket. Faults
  (≥8) include a wrong challenge entry, a wrong flood bucket, a dropped
  browser field, rcon run on a bad password, and an off-by-one in the
  route. The streams include a setting with `protocol` 71 and the browser
  protocol 68 (audit A1). Add `check.json` (`crates: ["idt3-server"]`,
  `expires: 2027-01-22`) and a README with **the re-rooting pattern
  written down** for M2.4/M3.5/M3.9.
- **Decided (D1–D5, frontier, 2026-12-23, after the WIP escalation on
  `campaign-wip/M2.2` 8fa8662):**
  - **D1, seat rows.** `seat_views(&Setting) -> Vec<Seat<'_>>`, then
    `facts(setting, &seats, datagram)`. `Setting` owns its rows (names as
    `Vec<u8>`). The scaffold signature was a real defect: no safe body
    could have satisfied it.
  - **D2, the Rust arm is the host.** `drive.rs` performs every `Act` as
    the M2.3 C will: it sends replies, applies `Act::Game`'s port to its
    own seat rows, runs `Act::Rcon` under a redirect (the flush is
    `print\n<output>`), and carries out `Act::Authorize` with the plan's
    recipe (resolve with the stubbed resolver, print, fall back through
    `authorize_unreached` and send `response`, or send `ask`). The
    scaffold's `Event::Unreached` is dropped: the fallback is the recipe's
    own branch, so the check proves the recipe against `SV_GetChallenge`
    itself. `svs.authorizeAddress` is host state that a `setting` resets
    and a successful resolve sets.
  - **D3, what is compared.** Observable effects only, per datagram:
    console lines (with the developer flag), then the other effects in
    order (`send`, `game`, `connect`, `exec`), then the draw count. Lines
    and network effects are separate channels (M2.1b audit), so C's
    send-before-`Com_DPrintf` order on the protocol and ping refusals is
    not a divergence. Seat ports after a fix-up are compared through the
    later packets that route by them.
  - **D4, connect datagrams are squeezed by C.** The stock server
    Huffman-decodes any datagram whose bytes 4–10 read `connect`. A stream
    marks such a packet `squeeze=HEX` (the text); `check.py` turns it into
    bytes once with `driver.c squeeze`, which is `NET_OutOfBandData`'s
    `Huff_Compress(msg, 12)`. Both arms then read the same bytes. Some raw
    `connect` datagrams stay raw on purpose (both decode them as garbage).
  - **D5, builds, faults, mutants.** A stream's first line is `build
    authorize` or `build standalone`; the C reference is built with and
    without `STANDALONE`, and the Rust arm sets `Facts::authorize` to
    `None` for `standalone`. Faults live in `drive.rs` (they spoil inputs
    or acts, never `rust/server`); the do-nothing stand-in is `driver.c`
    with `stub.c`. The Q1–Q6 mutants are source mutations of
    `rust/server/src/lobby.rs`, run by the frontier and recorded in the
    progress doc (not a gate step).
- **Out of scope:** product wiring and deleting the old checks.
- **Acceptance:** `--negative-test` passes, every fault is caught, and a
  do-nothing `Lobby` fails. Every surviving mutant of the M2.1b audit
  (Q1–Q6) fails the check, unless it is shown equivalent. It must agree with `packet-routing`,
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
  `SV_DropClient` until M3), and so does `challenge_answered`, the
  authorize fallback of `Act::Authorize` (see M2.1). Both are re-pointed
  at the `Lobby` (`Lobby::forget`, `Lobby::authorize_unreached`): their
  pointer argument becomes the lobby (`challenge_answered(lobby, entry,
  now)`, `challenge_forget(lobby, peer)`), and they die with the rest of
  7.1 at M3.13. C holds the `Lobby` pointer from `idt3_rs_sv_lobby_new`,
  as with every other binder-owned state (S1: the guardrails forbid
  mutable statics). `C` fills `Facts` as plain values
  (`protocol` = `com_protocol->integer`, separate from the browser's)
  (E6b `from_lan` = `Sys_IsLANAddress`, E7 `from_text` =
  `NET_AdrToString`, `bans` from `serverBans`), reads `Sys_Milliseconds()`
  once per packet (E9), and passes a draw closure that the binder builds
  over the **existing** `idt3_c_ref_rand` seam (E1: add
  `binder/src/lobby.rs` to its `callers`, no new symbol).
- **Gate:** delete `harness/checks/{packet-routing,flood-book,remote-console}`
  in the same commit series as their seams (`[gate]` commit). Point
  `docs/coverage.md` at `connectionless`.
- **Touches:** `engine/code/server/sv_main.c`, `sv_client.c`, `sv_init.c`
  (`SV_Shutdown`), `server.h` (the C mirror of the scaffold's `repr(C)`
  types) (product arms only, changes marked `idtech3-wasm:`), `binder/src/{route,flood,challenges,listing,rcon}.rs`
  → `binder/src/lobby.rs` (scaffold, §2.6), `binder/src/lib.rs`,
  `binder/src/stats.rs` and `engine/code/qcommon/rewrite_stats.h` (both
  generated), `binder/seams.toml`, `docs/coverage.md`.
- **Out of scope:** the ban list and ban commands (M2.4), and connect
  seat selection.
- **Acceptance:** B2 green, and `connectionless --negative-test` green.
  `grep -c 'idt3_rs_sv_\(route\|question\|flood\|challenge_\(issue\|admit\|authorized\)\|challenges_\|browser_\|rcon\)' engine/code/server/*.c`
  outside reference arms must be 0. The `challenge_answered` call is only
  on the authorize fallback.
- **Seams deleted (14):** `route`, `question`, `flood`, `flood_book_new`,
  `flood_address`, `challenges_new`, `challenges_clear`, `challenge_issue`,
  `challenge_admit`, `challenge_authorized`, `browser_info`,
  `browser_status`, `rcon_new`, `rcon`. **Added (3):** `lobby_new` (S1),
  `lobby_packet`, `lobby_clear`. **Kept and re-pointed (2):**
  `challenge_answered`, `challenge_forget` (the pointer argument becomes
  the lobby). **Count 74 → 63.** (The amended M2.1 keeps
  `challenge_answered`; S1 adds `lobby_new`.)
- **Decided:** rcon execution stays C in M2: `Cmd_ExecuteString` with a
  redirect, because it may raise. `SVC_RateLimit*` helpers that other C
  still calls (if any remain) go through the `Lobby` entry. They are not
  re-exported as new seams; if one is needed, escalate.

#### M2.4 [E] Ban list ownership (split into M2.4a and M2.4b, D3)

- **Scope (both halves):** the operator ban commands (`rehashbans`,
  `listbans`, `banaddr`, `exceptaddr`, `bandel`, `exceptdel`, `flushbans`)
  become one entry, `idt3_rs_sv_lobby_bans(order, argv…, facts, out)`. It
  returns the console text and a **file request**: the text to write to
  `sv_banFile` (C writes it), or "read file" (C reads it and calls again
  with the bytes). The connect ban test is already inside `Lobby` (M2.3),
  and it reads `Facts::bans`. At the end of M2.4b `Lobby` owns the list
  and the `Facts::bans` field is removed.
- **Interface:** the scaffold (§2.6, S3): `Lobby::bans(order, argv,
  &BanFacts, resolve) -> Bans` and `Lobby::read_bans(text, resolve)`; C
  entry `idt3_rs_sv_lobby_bans(lobby, order, argv, argc, facts, file,
  file_len, out)`, with `order::READ` as the "called again with the bytes"
  half; resolver import `idt3_c_sv_spell`.
- **Out of scope:** `bannum`/kick-based banning, which needs seats (M3.9b).

**Decided (D1–D3, frontier, escalation E-M2.4 on `campaign-wip/M2.4`
4bcd168):**

- **D1, an `NA_BAD` slot is spelled as the empty string (accepted
  divergence).** C: `SV_RehashBans_f` (`sv_ccmds.c` ~1054–1098) keeps a
  slot whose line's address does not read, and `NET_StringToAdr` sets that
  slot's address to `NA_BAD` (`net_chan.c:568–571`); the exception flag and
  subnet stay as the slot had them (zero if never written). This happens
  to **every** unreadable line, not only to never-written slots (the
  escalation's reach was too narrow). `NET_AdrToString` (`net_ip.c:463–481`)
  writes its `static char s` only for loopback, bot, IPv4 and IPv6, so an
  `NA_BAD` slot is listed (`SV_ListBans_f`), saved (`SV_WriteBans`) and
  printed by `bandel <num>` ("Deleting ban %s/%d") as the text of the last
  address formatted anywhere in the process. That value is process state,
  not a property of the ban list: no host fact can carry it without
  mirroring a process global across every `NET_AdrToString` caller, which
  §2.6 forbids and E7 rules out (Rust never formats an address).
  **Decided:** `Lobby` keeps the slot (`Family::Other`, so it never matches
  a connect, as in C) with its kept exception flag and subnet, and spells
  it as the **empty string** wherever C would spell it. The empty string is
  what C gives when nothing has been formatted since process start, and an
  empty address written to the file (`0  32`) reads back as an unreadable
  line again, so a save and rehash keeps the slot `NA_BAD`. The existing `ban-file`/`ban-list` driver stubs
  already give `""` for `NA_BAD`; the re-rooted checks keep that stub, and
  their READMEs name D1. Recorded in `docs/coverage.md`. No signature
  changes: the slot store is private, `Spelled` keeps meaning a read
  address. One scaffold test is added:
  `an_unreadable_rehash_line_keeps_the_slot_and_spells_it_empty`.
- **D2, `rehashbans` has no running check.** `SV_RehashBans_f` never reads
  `com_sv_running` (every other order does). C is the spec: the scaffold
  test is renamed `every_order_but_rehash_refuses_when_the_server_is_not_running`
  and must also show that `Rehash` with `running: false` still clears the
  count and asks for the file.
- **D3, split.** The slice is too large for one session, and the checks
  must stay green between commits. The three checks link the binder
  (`-Wl,--wrap=idt3_rs_sv_ban_*`), so deleting the seams without
  re-rooting them in the same slice breaks the gate. The split therefore
  follows M2.2 → M2.3: the checks move onto `Lobby` first, with the product
  unchanged, then the product moves.
- **Also from the escalation (executor rules, not defects):**
  `SV_ParseCIDRNotation` writes `'\0'` over the `/`, so `Error: Invalid
  address %s` prints the text before the `/` (a quirk to reproduce).
  `banaddr <clientnum>` reaches the seat through `BanFacts::seats`; the
  binder fills them with the existing `server::by_number` rules, no new
  seam.

#### M2.4a [E] Ban list in `Lobby` (crate and checks; product unchanged)

- **Scope:** `Lobby`'s private slot store (slots plus a live count, D1),
  `Lobby::bans` and `Lobby::read_bans`. `Facts::bans` **stays**, and the
  connect ban test keeps reading it (the product still owns the list in C
  until M2.4b).
- **Gate:** one `[gate]` commit re-roots `ban-list`, `ban-file` and
  `ban-listing` onto `Lobby::bans`/`read_bans`, crates-native, on the M2.2
  pattern (a Rust driver over `server::Lobby` against the `IDT3_C_*`
  reference arms of `sv_ccmds.c`, no binder link, `crates:
  ["idt3-server"]`, `expires` 2027-01-22). `listbans` gets checked now
  (coverage noted it was unchecked). The streams include unreadable rehash
  lines (D1, with the `""` stub), commands with `running` false (D2), and
  `banaddr <clientnum>` over seats.
- **Touches:** `rust/server/src/{lobby,bans,banfile,listing}.rs`, the three
  checks, `docs/coverage.md` (the row moves to the new roots).
- **Acceptance:** `cargo test` with the seven M2.4a scaffold tests and the
  D1 test passing (`connect_reads_the_owned_ban_list` stays ignored for
  M2.4b); the three re-rooted checks pass `--negative-test`, with a
  do-nothing `Lobby::bans` failing each. Corpus green. **Seams: 63 → 63.**

#### M2.4b [E] Ban list into the product

- **Scope:** `Facts::bans` is removed and the connect ban test reads the
  owned list. The binder section "M2.4" (`idt3_rs_sv_lobby_bans`,
  `spell`, `ban_seats`, `deliver_bans`, the `idt3_c_sv_spell` import), the
  C product arms in `sv_ccmds.c` (including `idt3_c_sv_spell`),
  `sv_main.c` (`facts->bans` goes), `sv_client.c` (`SV_IsBanned` goes),
  the seam edits.
- **Touches:** `engine/code/server/{sv_ccmds,sv_main,sv_client}.c`,
  `rust/server/src/lobby.rs`, `binder/src/lobby.rs` (`binder/src/bans.rs`
  folded in), the generated stats files, `seams.toml`, `coverage.md`.
- **Acceptance:** `connect_reads_the_owned_ban_list` passes; B2 green; the
  M2.4a checks still pass `--negative-test` (they are crates-native, so the
  seam deletion does not touch them).
- **Seams deleted (8):** `ban_is_banned`, `ban_judge`, `ban_lift`,
  `ban_nth`, `ban_file_read`, `ban_file_subnet`, `ban_file_line`,
  `ban_listing`. **Added (1):** `lobby_bans` (plus the rust-to-c
  `idt3_c_sv_spell`, tagged 7.2, not counted here). **Count 63 → 56.**

---

### M3: server flip and seam deletion

Goal: `runtime::ServerHost` owns the frame loop, seats (`client_t`),
`svs`/`sv` state, spawning and game trap dispatch. `sv_*.c` leave the
product, with a linker-map proof and `retired.toml`. **7.1 seams go to 0.**
The method follows the renderer precedent: **build in crate slices, one
cutover**. M3.2–M3.9 do not change the product, so their seam count stays
at 56. They are validated by crate tests plus a native **host dry run**:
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
    `send_queued`, `game_command`, `shutdown_game_progs`, `resume`).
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
- **Seams:** 56 (none added yet; declared in docs only).
- **New crossings at the flip (exact names, count 33; design and
  cannot-raise justifications in `docs/architecture.md`, Server host):**
  - Host entries, c-to-rust, `removed_by = "7.2 Client host and network
    channel"` (9): `idt3_rs_sv_host_init`, `idt3_rs_sv_host_shutdown`,
    `idt3_rs_sv_host_frame`, `idt3_rs_sv_host_frame_msec`,
    `idt3_rs_sv_host_packet_event`, `idt3_rs_sv_host_send_queued`,
    `idt3_rs_sv_host_game_command`,
    `idt3_rs_sv_host_shutdown_game_progs`, `idt3_rs_sv_host_resume`.
  - Engine services, rust-to-c (10): `idt3_c_sv_milliseconds`
    (`removed_by = "9 Emscripten removal"`); `idt3_c_sv_send_packet`,
    `idt3_c_sv_netchan_transmit`,
    `idt3_c_sv_netchan_transmit_next_fragment`,
    `idt3_c_sv_netchan_process`, `idt3_c_sv_fs_open_read`,
    `idt3_c_sv_fs_read`, `idt3_c_sv_fs_write`, `idt3_c_sv_fs_close`,
    `idt3_c_sv_fs_checksums` (all `removed_by = "7.2 Client host and
    network channel"`). Each carries a stated precondition under which
    it cannot raise (length pre-check for netchan transmit, address
    kinds for send, non-NULL/initialized/`uniqueFILE = false` for FS).
  - Botlib adapter and lifecycle, rust-to-c, `removed_by = "8.2 Bots"`
    (5): `idt3_c_bot_trap`, `idt3_c_bot_setup`, `idt3_c_bot_shutdown`,
    `idt3_c_bot_start_frame`, `idt3_c_bot_load_map`. Botlib can raise
    (`BotImport_Print` `PRT_EXIT`, `sv_bot.c:163`); the adapter captures
    the exit as a value and the host raises `RaiseDrop` after unwinding.
  - Botlib read-only callbacks, c-to-rust, `removed_by = "8.2 Bots"`
    (6): `idt3_rs_sv_bot_trace`, `idt3_rs_sv_bot_entity_trace`,
    `idt3_rs_sv_bot_point_contents`, `idt3_rs_sv_bot_in_pvs`,
    `idt3_rs_sv_bot_bsp_entity_data`, `idt3_rs_sv_bot_model_bounds`.
  - Harness observers, rust-to-c, `removed_by = "7.2 Client host and
    network channel"` (3): `idt3_c_sv_harness_tick`,
    `idt3_c_sv_harness_game_trap`, `idt3_c_sv_harness_usercmd`.
    Observer setup happens C-side during spawn (its open can raise,
    `sv_harness.c:108`); the per-tick calls only format and write.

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
- **Seams:** 56.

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
- **Seams:** 56.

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
- **Seams:** 56.

#### M3.5 [E] Client commands: downloads, purity, ucmds table

- **Scope:** the `ucmds` table (`userinfo`, `disconnect`, `cp`, `vdr`,
  `download`, `nextdl`, `stopdl`, `donedl`, `voip`),
  `SV_WriteDownloadToClient`, and `SV_VerifyPaks_f`, using the
  `purity`/`download` modules. (Amended at the M3.5 fill: the
  premise that `voip` stays reported-only was wrong for this
  build, where `USE_VOIP` defaults on (engine/CMakeLists.txt:32);
  the `voip` command is live, and the voice packet path
  (`SV_UserVoip`) lands in the `[M3.4][amend]` commit beside
  this slice.)
- **Gate:** re-root `pure-clients` and `download-requests` onto the Rust
  owner (M2.2 pattern).
- **Acceptance:** B0. Both checks pass `--negative-test`, with the
  do-nothing stand-in failing.
- **Seams:** 56 (the old ones die at M3.13).

#### M3.6 [E] Snapshots, rate, schedule, liveness, the frame body

- **Scope:** `SV_BuildClientSnapshot`, `SV_SendClientMessages`,
  `SV_RateMsec`, `SV_CalcPings`, `SV_CheckTimeouts`, and the `SV_Frame`
  tick loop and `SV_FrameMsec`, using the `vantage`, `pacing`, `report`,
  `schedule` and `liveness` modules and the `netcode` codec directly.
- **Acceptance:** B0. The host dry run runs 600 frames with one bot.
  Snapshot bytes for frame N decode to the same entity set as a C ledger
  sample of the same seed.
- **Seams:** 56.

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
- **Seams:** 56.

#### M3.8 [E] Remaining game traps

- **Scope:** every other `G_*`/`TRAP_*` in `sv_game.c` from the M3.7
  table, one by one, and the math/memory traps. Botlib numbers go to the
  adapter. The table is mechanical: each arm is written against its C
  case.
- **Acceptance:** B0. No `todo!()` left in trap dispatch
  (`grep -c todo! rust/runtime/src/server_host/traps*.rs` is 0). The host
  dry run with bots runs 1200 frames, and the full trap transcript
  matches the C fixture.
- **Seams:** 56.

#### M3.9a [E] Operator commands I: status, seat lookup, chat

- **Scope:** `status`, `serverinfo`, `systeminfo`, `dumpuser`, `say`,
  `tell`, `sayto`, `sectorlist`, `heartbeat`, `killserver`
  (request-based), registered as `runtime` console commands on
  `ServerHost`.
- **Gate:** re-root `status-table`, `seat-lookup`, `console-chat`.
- **Acceptance:** B0. The three checks pass `--negative-test`.
- **Seams:** 56.

#### M3.9b [E] Operator commands II: kicks, bans by number, map orders, restart

- **Scope:** `kick`, `kickall`, `kickbots`, `kicknum`/`clientkick`,
  `ban`/`banClient` (through `Lobby`), `map`/`devmap`/`spmap`/`spdevmap`
  (which become a spawn request), and `map_restart`.
- **Gate:** re-root `kicks`, `kicknum`, `bannum`, `map-orders`,
  `map-restart`.
- **Acceptance:** B0. The five checks pass `--negative-test`.
- **Seams:** 56.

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
- **Seams:** 56.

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
- **Seams:** 56 for 7.1, plus the 34 new host/service/botlib/observer
  crossings named in M3.1, each tagged 7.2, 8.2 or 9.

#### M3.12 [F] Flag on by default; corpus green

- **Scope:** flip the default. Debug divergences with
  `playback.py compare` and `compare-ledgers` against a pre-flip build
  kept at `harness/out/pre-flip-dist` (built from the M3.10 tip).
- **Acceptance:** **B2 green** (known failures only). Also
  `bot-match-maps`, `server-lifecycle`, `ctf-match` and
  `network-schedule` pass `--negative-test`, and
  `smoke.py --seeded-playback --seed 1337 --samples 20` passes.
- **G4 intersection (recorded M3.1a, resolved M3.12):** the
  `--negative-test` leg includes the same-seed determinism leg
  that G4 (M2 audit) showed failing pre-existing. G4 was
  root-caused and fixed (`e19ca74`, cherry-picked `7f6198c`:
  unpassed `VM_Call` varargs and a trailing `MSG_WriteBits`
  byte, both uninitialized-memory leaks); the carve-out Ryan
  approved Dec 24 retired on landing, determinism legs pass
  without it, and no golden was re-recorded.
- **Seams:** 56, now all unreferenced by the product.
- **Tooling direction (Ryan, 2026-12-24; progress entry same
  date) — TABLED (Ryan, Dec 24 08:02 CST: "Tbh let's table this
  whole idea and go back to the merge decision"):** parked, not
  active direction, does not gate M3.12. Recorded substance:
  snappiness instrumentation (per-session old/new
  assignment, never mid-match; harness seed-deterministic,
  deployed drawn at connect; synthetic/AI users first, same
  summary schema for future human sessions; client ring buffer
  to percentiles, one summary payload per match; server frame
  p50/p95/p99, input-to-snapshot latency, prediction correction
  distribution and above-tolerance rate at 1/8/32 units,
  prediction misses, time to first snapshot; interleaved
  flag-off/flag-on same seed, ratios with raw ms) and a replay
  input farming tool (extract input tapes to a DB, spawn N
  clients injecting tapes; goal is a realish human-shaped-input
  scenario for load/feel/snappiness, not 1:1 single-player
  matching; a demo carries only the recording client's
  usercmds/playerstate plus snapshot entity states, so other
  players are reconstructed approximately and labeled as such;
  spawner composes N tapes from different replays or
  time-shifted into one seeded match). Shaped as tooling slices
  T1 extractor, T2 tape DB schema, T3 N-client injector, T4
  snappiness instrumentation. All tabled; they start only if Ryan
  revives them. The live decision is only the M3.11 flip verdict
  plus G4; M3.12 does not start until Ryan approves.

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
- **Seams:** **→ 0** (deletes the 56).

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
- `renderer-scenes --negative-test` (56/56; 55/55 when written, bdeaf83).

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
| M2 | 6 | M2.2 (new gate surface; re-root exemplar) | M2.1a, M2.1b, M2.3, M2.4a, M2.4b |
| M3 | 14 | M3.1 (architecture), M3.7 (VM/trap reentrancy, exact trace), M3.10 (longjmp/spawn order), M3.11 (flip wiring), M3.12 (corpus divergence debugging) | M3.2, M3.3, M3.4, M3.5, M3.6, M3.8, M3.9a, M3.9b, M3.13 |
| M4 | 3 | M4.3 (judgment) | M4.1, M4.2 |
| **Total** | **23** | **7** | **16** |

**Seam trajectory (7.1 group):** 74 → 74 (M2.1a–2.2) → 63 (M2.3, M2.4a) → 56
(M2.4b) → 56 (M3.1–3.12, product unchanged until the flip) → **0** (M3.13).
(Scaffold S1 added `lobby_new`; the M3 slice texts were corrected to 56 in M3.1a.)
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
  - Does `Lobby` draw only on the `getchallenge` path, after every gate
    (E1)? Do E2/E5 still hold (no complaint before a seat match; no
    decompression under 13 bytes)? Is the E9 single clock read recorded
    in `docs/coverage.md`?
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
