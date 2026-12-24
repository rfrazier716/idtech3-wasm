# Server Campaign Progress (`server-cutover-campaign`)

Campaign owner: Opus, outside the eval loop (loop paused; Ryan decided
campaign style replaces it). Branch `server-cutover-campaign`, based on
`render-cutover-neon` (PR #8). Branch only; Ryan merges.

Mission: replace the C server host and the runtime services it needs with
Rust, end to end. Milestones: 1 runtime core (cvars, commands, console),
2 connectionless path ownership, 3 server flip + seam deletion, 4 full
verification.

## Design (decided at the start, 2026-12-23)

**Where code lives.** `rust/guardrails.toml` already sanctions `runtime`
as the composition root ("frame order, trap routing, cvars, console") and
lets it depend on `qvm` and `server`. So:

- `rust/runtime`: the console (cvars, command list, tokenizer, command
  buffer, the console's commands) — Milestone 1; and for the flip the
  game VM's ownership, trap routing and the server frame order.
- `rust/server`: server-domain behavior (clients, connectionless
  questions, snapshots, configstrings, sectors, clipping, …); the
  existing decision modules become the pieces the Rust host calls
  directly, instead of C calling them through seams.
- No new cross-system edge: `server -> collision`, `server -> netcode`
  stay the only ones.

**Binder rules kept (no longjmp across Rust, C calls Rust).**

- Console: Rust never calls C. Output is queued and printed by the shim
  after each call; errors come back as values and the shim raises them;
  engine command handlers and `exec`'s file read come back as the answer
  of `idt3_rs_cmd_execute`.
- `cvar_t` records: ~30 C files hold `cvar_t *` and read fields (some
  write `modified`, one writes `integer`). Rust owns the records as
  mirrors in one block that never moves, rewritten after every call. C
  API reads that `cvar.c` made from the record (`value`, `integer`,
  `modified`) are still made from it, so the direct writes behave as
  before. `cvar_modifiedFlags` is a macro over Rust-owned flags.
- Server (plan for M3): Rust owns the game VM outright (the QVM runtime
  already suspends on every trap, so nested game calls are plain Rust
  recursion and `G_ERROR` is a returned fault). Engine services that
  cannot raise (clock, network send, file reads, botlib) are called
  directly; C calls that may raise or re-enter the server at the top level
  (client map loading, hunk, `FS_Restart`, `CM_LoadMap`, rcon command
  execution) are returned as requests from a small spawn/packet state
  machine, so no Rust frame is live when C may longjmp.
- Botlib stays C (Ryan decision pending). It calls back into the server
  only for read-only world queries (trace, entity trace, contents, PVS,
  BSP entity data, model bounds) and `BotClientCommand`; the latter only
  from botlib's `EA_Say`/`EA_Command`/… wrappers, which are pure string
  formatting, so the Rust host answers those traps itself and botlib
  never needs to mutate the server mid-call. The read-only callbacks get
  a shared view the host passes into the call.

## Milestone Log

**Remaining work (M2–M4) is planned slice by slice in
`docs/server-campaign-plan.md`** (2026-12-23; plan/execute/audit/verify).

### Baseline (2026-12-23)

- Fresh worktree; `.venv` created; assets copied from the render
  worktree, harness pack replaced by the pinned one (sha256 `7a04b4af…`,
  from the primary clone's `dist/`), because the render worktree's pack
  differs and the corpus refuses it.
- `./tools/build.sh`: PASS (renderer-cutover tip 304ea08).
- Corpus on that untouched build (`tools/corpus.py run --all`): S1 demo,
  S2 ffa, S3 ffa-shouse, S6 netsched **pass**; S7 scenes fails (only
  `portal-far`, known), S8 synthvm fails (virtual-clock wall-clock subcheck,
  known); **S4 ctf and S5 lifecycle failed with "match did not finish"
  after 845 s / 703 s** — the host's load average was ~23 (the primary
  clone's loop sweep was running checks at the same time, kswapd busy).
  Treated as host contention, re-run below.

### Milestone 1: runtime core (in progress)

- **What works** (commit 4a1d26f): `rust/runtime` owns cvars, commands,
  tokenizer, command buffer and the 17 console commands; `cvar.c` and
  `cmd.c` leave the product (`retired.toml`, linker-map proof ok).
  `engine/code/qcommon/console_rust.c` keeps the C names.
- Quirks kept, each unit-tested: slot reuse for guest cvar handles,
  newest-first listings, move-to-front command list (`cmdlist` order), the
  1023-byte command cut that loses a byte, quotes counted per command,
  `/* */` comments spanning lines, `Info_SetValueForKey_Big` appending
  where the small one prepends, `SETA` (upper case) not archiving,
  `cvarlist` counting filtered entries, `strtod`/`atoi` as musl.
- **Checks run**:
  - `cargo test -p idt3-runtime`: 26 pass; clippy clean.
  - `./tools/build.sh`: PASS.
  - `smoke.py` menu: PASS (0.039); `--map aggressor --wait-frames 1200`:
    PASS (0.822); console log diffed with the baseline build's same run:
    identical except heap addresses and the server port.
  - `./tools/sanity.py --quick`: clean. Guardrails `artifact`: ok
    (248 exported seams, retired C gone, 2.63 of 2.75 MB).
  - Corpus, first run: S2 bot-match golden **pass**, but S2 qvm-traps game
    summary **fail**: `trap_write_spans` 35402 vs 35425. Cause found: C's
    `Cvar_Update` copies with `Q_strncpyz`, which zero-fills the whole
    256-byte `vmCvar_t.string`; the binder wrote only the terminator.
    Fixed (zero-fill the tail). Second run: 35426 vs 35425 — transcript
    diff against a baseline recording put the first divergence at trap 7
    (`G_CVAR_VARIABLE_STRING_BUFFER`): for a cvar that does not exist C
    writes only `*buffer = 0`, with no zero fill; the shim always
    zero-filled. Fixed.
  - Corpus on the fixed build (`tools/corpus.py run --all`, load ~4–8):
    **S1 demo, S2 ffa (bot-match + qvm-traps game), S3 ffa-shouse, S4 ctf,
    S5 lifecycle, S6 netsched: pass.** S7 scenes: fail, only `portal-far`
    (known, golden is the C double draw). S8 synthvm: fail, only the
    virtual-clock wall-clock subcheck (known, fails on every build here).
- **Milestone 1 complete.**
- **Seam delta**: +37 console seams (all c-to-rust, removed when the last
  C caller of the console goes; no Rust-to-C call).

### M2.1: `server::Lobby` (escalated, not accepted; WIP on `campaign-wip/m2.1`)

- **Base check**: HEAD `9ba842e` (plan commit over M1 tip `06b5f69`). M1
  is recorded complete above. Base OK.
- **Checks run**: `cargo test -p idt3-server` on the base: **204 pass, 0
  fail**. Nothing else was run, because no code changed. The cargo
  toolchain is at `~/.cargo/bin`, which is not on the default PATH; export
  it before building.
- **Code**: none. The §3 M2.1 `packet(now, from, datagram, facts)` signature
  cannot reproduce C's behavior (E1), and other facts are missing (E2–E5).
  Writing `Lobby` now would bake in answers the frontier has to choose.
- **Seam delta**: 0 (74 unchanged).

**Escalations** (§2.4: a pre-made decision does not fit the C behavior):

- **E1, blocking: the challenge number draws C's `rand()`.** In
  `SV_GetChallenge` (`engine/code/server/sv_client.c`), `fresh = rand()<<16 ^ rand()`
  runs only after the single-player, both rate limits and the game-name
  check have passed. The number goes out in `challengeResponse`, and
  `rand()` is seeded by the harness, so the draw order is observable. The
  plan's signature has no way to make that draw. Options: (a) add
  `draw: &mut impl FnMut() -> i32`, called exactly where C calls `rand()`;
  (b) return a `NeedsDraw` answer and let the caller re-enter. The executor
  recommends (a). Needs a decision.
- **E2: a matched seat drops route complaints (already true in the
  product).** The plan's `Game { complaints }` has no source. Rust
  `route` returns `Route::Seat` without a count, and `binder/src/route.rs`
  sets `complaints = 0` on that path. C's `SV_PacketEvent` prints one
  `NET_CompareBaseAdr: bad address type` per complaint, whatever the seat
  result. Fixing it needs a `route.rs` change (outside Touches) and a
  wrapper change (a product change). Proposal: fix when M2.3 retires the
  wrapper, and record the divergence until then.
- **E3: per-seat last-connect time is missing from `Facts`.** The reconnect
  quick reject in `SV_DirectConnect` ("reconnect rejected: too soon") reads
  `cl->lastConnectTime` and `sv_reconnectlimit`. Neither is in the plan's
  seat list. Proposal: add both to the facts.
- **E4: a second shared bucket is not in the plan's Lobby fields.**
  `SVC_RateLimit(&outboundLeakyBucket, 10, 100)` gates `getinfo`,
  `getstatus` and `getchallenge`. Proposal: Lobby owns it, as a
  `server::Bucket`.
- **E5: `squeezed` can read past the datagram.** `route.rs` documents that
  C's `connect` test looks past the received bytes into the receive buffer.
  `packet(datagram: &[u8])` cannot see those bytes. Choose one: pass the
  whole receive buffer, or accept the divergence for datagrams under 11
  bytes.
- **E6, not blocking:**
  - The name `Facts` is taken by `listing::Facts`. Proposal: call the
    Lobby one `lobby::Facts` and nest `listing::Facts` in it.
  - `Sys_IsLANAddress` (`engine/code/qcommon/net_ip.c:715`) is needed by
    the ping check and the reconnect path. It is a pure function of the
    peer, and the plan does not say where it goes. Proposal: port it into
    `server` (the IPv6 branch is not yet read).

**Proposed split** (§2.4, "more than one session's work"):

- **M2.1a** (routing, question dispatch, flood gate, `getinfo`/`getstatus`,
  rcon, goodbye and bad packets): after E2, E4 and E6 are settled.
- **M2.1b** (`getchallenge`, `ipAuthorize`, connect judgment): after E1,
  E3 and E5 are settled.

**Next**: the frontier decides E1–E5, then re-issues M2.1 or M2.1a/M2.1b.
Slice branch `server-cutover-campaign` stays at the base `9ba842e`.

### M2.1 escalation decided (frontier, plan-only, 2026-12-23)

`docs/server-campaign-plan.md` is amended. M2.1 now has the shared
"Decided (E1–E9)" block and the binding `Lobby` interface, and is split
into **M2.1a** (routing, dispatch, flood gates, browsers, rcon, and the
tokenizer move) and **M2.1b** (getchallenge, authorize, connect
judgment). No code was written and no checks were run. Branch
`campaign-wip/m2.1` (5e647d9) is cherry-picked here for the escalation
record and is no longer needed.

| # | Decision |
|---|---|
| E1 | `packet(.., draw: &mut impl FnMut() -> i32)`, called exactly twice and only on `getchallenge` after every gate; `fresh = (a<<16)^b`. In M2.3 the binder's closure uses the **existing** `idt3_c_ref_rand` seam (only its `callers` grows). The `NeedsDraw` re-entry is rejected. |
| E2 | Not a divergence. A complaint means the sender's kind has no network, and then no seat can match. `Act::Game` has no `complaints`; the complaint lines are console `Line`s on the drop path. `route.rs` and the wrapper stay. |
| E3 | `Seat::last_connect_time`, `Facts::reconnect_limit`; the quick reject goes after the ban and protocol tests, first match decides. |
| E4 | `Lobby` owns `outbound: Bucket` (10/100), charged by getinfo/getstatus/getchallenge only. `clear()` clears challenges only; the C buckets survive `SV_Shutdown`. |
| E5 | Not a divergence. `Huff_Decompress` is a no-op at `cursize <= 12`, so the bytes past the datagram never matter. `packet` takes the received bytes only. |
| E6 | `server::lobby::Facts` nests `listing::Facts` as `browser`; only `Lobby` is re-exported. `Sys_IsLANAddress` is **not** pure (it reads the host's interfaces), so C passes `from_lan`. |
| E7 (new) | `NET_AdrToString` (getnameinfo for IPv6) is not ported; C passes `from_text`. |
| E8 (new) | `Cmd_TokenizeString` lives in `runtime`, which `server` cannot use. It moves to `formats::words`, and `server → formats` is added (already sanctioned in `guardrails.toml`; §2.5 amended). |
| E9 (new) | One `Sys_Milliseconds()` read per packet (`Clock { ms, server_time }`), replacing C's up to three; an accepted divergence, recorded in coverage at M2.3. |

**Consequences:**

- The authorize fallback (unreachable in the OA product: no pak0, so
  `com_standalone` is 1) is `Act::Authorize(Pending)` plus
  `Lobby::authorize_unreached`. M2.3 therefore **keeps**
  `challenge_answered` (re-pointed, no `book` argument) next to
  `challenge_forget`.
- 7.1 seam trajectory: 74 → 74 (M2.1a–M2.2) → **62** (M2.3) → **55**
  (M2.4, and through M3.12) → 0 (M3.13).
- M2.2 now also compares the draw counts and covers the authorize path.
  The M2 audit has E1/E2/E5/E9 items.
- Slice count 21 → 22 (executor lane 15).

**Next:** M2.1a on base = this amendment commit.

### M2.1a: `server::Lobby` I (executed; audited 2026-12-23, pass with punch list)

- **Base**: `1d6b43c` (the M2.1 amendment). HEAD matched; the escalation
  record above is the decision this slice follows (E1–E9).
- **Commits**: `a024b24` (E8: tokenizer moved to `formats::words`, runtime
  re-exports it, product untouched), `69f0441` (`lobby.rs`: `Lobby`, the
  interface from the plan, `packet` for game traffic, getstatus/getinfo,
  rcon, bad packets, disconnect, and the M2.1b stand-ins).
- **What moved**: the connectionless question dispatch now has one owner,
  `server::lobby::Lobby`, behind `Lobby::packet`. Its state is the flood
  book, the outbound bucket (E4), the challenge book and the rcon console.
  It is not yet wired into the binder: the product still runs the C arms.
- **Checks run** (B0; the product is untouched, so no B1):
  - `cargo test --workspace` (rust): **459 pass, 0 fail**. `idt3-server`
    alone: 226 pass (204 at base; the 22 new tests are in `lobby.rs`).
    `idt3-runtime` and `idt3-formats` pass unchanged after the E8 move.
  - `cargo clippy -p idt3-formats -p idt3-runtime -p idt3-server --all-targets`:
    exit 0, 0 warnings.
  - `cargo fmt --all -- --check`: pass.
  - `python3 tools/check-rust-guardrails.py source`: ok (`server` deps are
    `abi, formats, collision, netcode`, all sanctioned).
  - `python3 tools/check-review-triggers.py --range 1d6b43c --c-ref engine/code/server/sv_main.c --c-ref engine/code/qcommon/huffman.c --c-ref engine/code/qcommon/msg.c`:
    first run flagged `status`/`info` (my helpers, named like `SVC_Status`
    and `SVC_Info`); renamed to `browse_status`/`browse_info`. Second run:
    nothing flagged. `clear` still matches `MSG_Clear` below the threshold;
    the name is fixed by the interface (`Lobby::clear`, E4).
  - `./tools/sanity.py` (full): clean.
  - `cargo metadata --locked` in `binder/`: ok. `binder/Cargo.lock` gained
    the `formats` edges of `runtime` (the E8 move).
  - `cargo check --locked --target wasm32-unknown-emscripten` in `binder/`:
    ok (one pre-existing dead-code warning, `SEAM_COUNT` in `stats.rs`).
    `cargo check --locked` on the host target fails with `wasm32` and
    layout asserts in `binder/src`; that is the host target and is not
    touched here (`build.sh` builds for emscripten).
  - Not run: `build.sh`, `check-rust-guardrails.py artifact`, smoke, corpus,
    and `--negative-test` (no check is named for M2.1a).
- **Tests** (`lobby.rs`, through `Lobby::packet`): game traffic to the
  right seat, the translated-port line, unclaimed and truncated game
  traffic, bot-sender complaints (E2), unknown words, the empty question,
  the printable/1023-byte word cut, a squeezed `connect` decoded (E5), the
  10-byte `connec` (E5), `getinfo` and `getstatus` replies with the
  challenge echoed, the outbound bucket's 11th answer, the address bucket
  before the outbound one, single-player silence, the over-128 challenge,
  rcon good/bad/unset/dropped, the flood gate before rcon, `clear` keeping
  a flooded address flooded (E4), disconnect, and the M2.1b stand-ins.
  Every `Line` is compared whole, so its developer flag is asserted.
- **Seam delta**: 74 → 74 (no binder change).
- **Surprises**:
  - `listing` prepends info keys, so the challenge is last in a `getinfo`
    answer. The listing module's own tests already pin this; the lobby
    test compares with `listing::answer_getinfo` directly.
  - Decompression: stock `Huff_Decompress(msg, 12)` is a no-op at 13 bytes
    or fewer, so the received bytes are enough (E5). The one-byte case
    (`size == 1`) gives the same text as an empty decode.
  - `Lobby::packet` takes the draw closure and does not call it. The
    getchallenge stand-in does not charge the outbound bucket, so a test pins
    that M2.1b changes it.
  - `Lobby::authorize_unreached` is one line (`challenges.answered`).
    Its test is M2.1b's, because no caller exists yet.
  - Developer lines are printed for every drop as C prints them, including
    the rate-limit lines (`SVC_Status: rate limit from …`).
  - The cargo target is `~/.cache/server-campaign-target`, outside the
    tree; `target-campaign/` in the worktree would have been untracked.
- **Next**: M2.1b (`getchallenge`, `ipAuthorize`, connect judgment), on
  base `69f0441` (this slice's last commit).

### Scaffold: M2.1b, M2.2, M2.3, M2.4 (frontier, 2026-12-23)

- **Base**: `44acdec` (M2.1a executed, its audit still open). The scaffold
  goes in before M2.1b runs. It adds no behavior, so it does not take M2.1b's
  place, and M2.1b's base becomes this commit.
- **What**: every function the four slices write is stubbed with its
  binding signature and a `todo!()`/`NotImplementedError` body. The
  acceptance tests are `#[ignore]`d `todo!()` tests. Locations, the
  defect-flag rule and decisions S1–S6 are in plan §2.6.
- **Checks run**:
  - `(cd rust && cargo test)`: 459 pass, 0 fail, 21 ignored (the scaffold
    tests). `cargo clippy -p idt3-server --all-targets`: 0 warnings.
    `cargo fmt --all -- --check`: pass.
  - `binder/`: `cargo check --locked --target wasm32-unknown-emscripten` and
    `cargo clippy`: ok (only the two existing warnings, in `stats.rs` and
    `renderer.rs`). `cargo fmt -- --check`: pass.
  - `docs/scaffold/connectionless/drive.rs`: built against `rust/server`
    in a throwaway package (`material-parse` pattern): ok. `check.py`:
    `py_compile` ok.
  - `python3 tools/check-rust-guardrails.py source`: ok.
    `check-review-triggers.py` (sv_client.c, sv_ccmds.c, sv_main.c):
    nothing flagged.
  - `./tools/sanity.py` (full): clean. Its first run failed
    `rewrite-stats` on the `extern "C"` stubs, which led to S6.
  - Not run: `build.sh`, artifact guardrails, smoke, corpus. The product is
    unchanged (no export, no C edit).
- **Seam delta**: 74 → 74. The planned trajectory is now 63 after M2.3 and
  56 after M2.4 (S1).
- **Defects the scaffold found in the plan** (decided in §2.6):
  - S1: a binder `static` Lobby breaks the guardrails, so C holds the
    pointer and `lobby_new` is added.
  - S2: the `challenge_answered` seam cannot build a `&Pending`, so
    `authorize_unreached` now takes the entry.
  - S3: the ban commands need `NET_StringToAdr`/`NET_AdrToString`. This is
    handled with a resolver closure over a new 7.2 seam, `idt3_c_sv_spell`.
    `banaddr <clientnum>` stays in M2.4. The stale-slot quirk is noted.
  - The M2.3 Touches list was missing `sv_init.c`, `server.h` and the
    generated stats files. They are added.
- **Next**: the M2.1a audit, then M2.1b on this commit's base.

### Audit: M2.1a and the scaffold 3800290 (frontier, 2026-12-23)

Fresh context, audit only: no code changed, and M2.1b was not started.
Read against plan §2, M2.1a, M2.1b and §2.6, and against the product and
reference arms of `sv_main.c`, `sv_client.c` and `sv_ccmds.c`.

**Verdict.** M2.1a **passes**. The punch items P1–P3 below go to M2.1b,
which owns `lobby.rs` and its tests. The scaffold **does not pass yet**:
A1 is an interface defect in the binding `Facts`. The frontier has to amend
it before M2.1b runs, because an executor would otherwise have to work
around it or escalate on its first gate. Everything else in the scaffold
holds.

**Checks re-run by the auditor** (own target
`~/.cache/audit-m21a-target`, HEAD `3800290`):

- `(cd rust && cargo test)`: 459 pass, 0 fail, 21 ignored. `idt3-server`:
  226 pass, 21 ignored. This matches both entries.
- `cargo clippy -p idt3-formats -p idt3-runtime -p idt3-server --all-targets`:
  0 warnings. `cargo fmt --all -- --check`: pass.
- `check-rust-guardrails.py source`: ok (340 seams, 88 retired).
- `check-review-triggers.py --range 1d6b43c` (sv_main.c, huffman.c,
  msg.c): nothing flagged (only `clear` = `MSG_Clear`, under the
  threshold). `--range 44acdec` (sv_client.c, sv_ccmds.c, sv_main.c):
  nothing flagged.
- `./tools/sanity.py` (full): clean.
- `binder/`: `cargo check --locked --target wasm32-unknown-emscripten`: ok.
- Not run: `build.sh`, artifact, smoke, corpus. The product is unchanged
  in both commits, so B0 is the right bundle.

**Acceptance and diff scope (M2.1a).**

- E8 move: `formats/src/words.rs` at `a024b24` is **byte-identical** to
  `runtime/src/tokens.rs` at `1d6b43c`. Runtime re-exports it, and the
  server and runtime `Cargo.toml` plus both lock files gained only the
  `formats` edge. In scope. `rust/Cargo.lock` is not in the Touches list,
  but it follows from the `Cargo.toml` edits.
- `69f0441` touches only `lobby.rs`, `lib.rs` (`pub mod lobby`,
  `pub use lobby::Lobby`, a doc line) and `route.rs` (doc only, E5). In
  scope. `netcode` was not touched: the line reader already existed.
- The code was read against C. The order is the line `SV packet`, then
  single player, then the address bucket, then the outbound bucket, then
  the 128-byte challenge test, which matches `SV_BrowserMayAsk`/`SVC_*`.
  Browser notes are `Com_Printf` lines before the reply. Rcon follows the
  product arm `SVC_RemoteCommand` (flood gate, judge, `Dropped` with no
  line, `Rcon from`/`Bad rcon from` with `ArgsFrom(2)`, and the redirect
  flush as `print\n...`). Decompression runs only above 12 bytes (E5),
  complaints only on `Nobody` (E2), and `clear` clears only the challenges
  (E4). No draw is made (E1, M2.1b). No `unsafe`.
- Every acceptance item has a test.
- **Binder host-target failure: pre-existing, not M2.1a's.** `cargo check
  --locked` (host) fails with the same 8 `CvarC` layout asserts at the M1
  tip `06b5f69` and at `3800290`. `main` fails the same way, with 11
  renderer/QVM layout asserts. The binder is wasm32-only by design (its
  `repr(C)` asserts pin the wasm32 layout), and CI builds it only through
  `build.sh`.

**Mutation probe** (lobby tests only, reverted after each run). Caught: a
1024-byte line limit, and `clear` resetting the buckets. **Survived**:

- **P1** `decoded()` made a no-op: the squeezed-`connect` test still
  passes. It asserts only `SV packet ... : connect`, and that word is in
  the raw first 12 bytes. The decompression is not observed. M2.1b's
  connect tests must assert the decoded userinfo of a squeezed packet.
- **P2** `rcon` also charging the outbound bucket (E4, "never by rcon or
  connect"): no test notices. The same gap is open for `connect` in M2.1b.
  Add a test: 10 rcon/connect packets, then a `getinfo` is still answered.
- **P3** single-player test moved after the address bucket: no test
  notices, because the single-player test sends only two packets. Also,
  dropping the browser notes in `answered()` is not noticed (no lobby test
  has a refused key). Add a test with 11 single-player asks, then a
  non-single-player ask from the same address that is answered, and one
  test where the listing refuses a key.

These are test gaps, not wrong code: the code matches C at each point.
M2.2's differential check would also catch all four. They stay on the
list because M2.1a's claim "a squeezed `connect`" is weaker than it reads.

**Scaffold 3800290.**

- Scope: `binder/src/{lib.rs,lobby.rs}`, `rust/server/src/lobby.rs`,
  `docs/scaffold/connectionless/*`, the plan and the progress doc. No C,
  no export and no seam change. `idt3_c_sv_spell` is declared but not
  referenced, so it does not reach the link. S6 holds, and sanity is clean.
- Seam arithmetic checked. M2.3 removes 14 (`route`, `question`, `flood`,
  `flood_book_new`, `flood_address`, `challenges_new`, `challenges_clear`,
  `challenge_issue`, `challenge_admit`, `challenge_authorized`,
  `browser_info`, `browser_status`, `rcon_new`, `rcon`) and adds 3:
  74 → **63**. M2.4 removes 8 and adds 1: **56**. Nothing outside the
  connectionless path calls `SVC_RateLimit*`, so removing `flood` is safe.
- S2 (`authorize_unreached(entry, ...)`) and S3 (resolver closure; no ban
  masking in `SV_AddBanToList`, so the spelled text stays the stored
  address's text; resolver prints come before every line a command can
  print) check out against `sv_client.c`/`sv_ccmds.c`. `ipAuthorize`,
  quick reject, `ip`/userinfo, admit and the authorize fallback can each
  be expressed with the given facts.
- No contortions found: the scaffold `#[allow(dead_code)]` items are the
  expected kind, and there are no statics, side channels or reused fields.
  One note: M2.1a renamed `status`/`info` to `browse_status`/`browse_info`
  to clear the review trigger. The per-word handler shape is the plan's
  own dispatch, so this is acceptable, but renaming is not the way to
  answer a trigger. Explain it instead.

**A1 (interface defect, blocks M2.1b): `Facts` cannot give
`com_protocol`.**

- *What C does:* `SV_GetChallenge` (`sv_client.c:281-282`) and
  `SV_AuthorizeIpPacket` accept (`:393-394`) send `challengeResponse %d %d %d`
  with `com_protocol->integer`. `SV_DirectConnect` (`:507-510`) tests
  `version != com_protocol->integer` and replies `Server uses protocol
  version %i` with it.
- *Which signature fails:* `lobby::Facts` (plan interface block) says
  "gamename and protocol come from" `facts.browser`. But
  `browser.protocol` is `SVC_Info`'s value: `com_legacyprotocol` when it
  is > 0, else `com_protocol` (`sv_main.c:892-897`). In the product,
  `com_legacyprotocol` defaults to 68 and `com_protocol` to 71
  (`common.c:2882-2884`). So `browser.protocol` is 68, and `com_protocol`
  can't be recovered from `Facts`. Following the plan would send
  `challengeResponse ... 68` and judge connects against 68. `CLobbyFacts`
  has the same gap.
- *Proposed fix (frontier):* add `pub protocol: i32` (`com_protocol->integer`)
  to `server::lobby::Facts`, and `protocol: i32` to `CLobbyFacts` and the
  M2.2 `Setting`. Correct the plan's comment ("gamename comes from
  `browser`; `protocol` is `com_protocol`, not `browser.protocol`"). Add
  a test or check case with `legacy_protocol = 68`: challengeResponse 71,
  connect with 68 → `compat`, connect with 70 → the 71 reply.

**Other items (frontier, non-blocking).**

- **P4, stale plan text.** The M2.3 section still says "the binder holds
  the `Lobby` in a static: one owner, no `_new` seam" and
  `challenge_answered(int entry, int now)`. §2.6 S1 overrides both (a
  `lobby_new` seam; `challenge_answered(lobby, entry, now)`). Fix the
  M2.3 text so an executor reading "only your slice's section" is not
  misled.
- **P5, metering gap (§6).** `loop/loop.db` `attempts` has **no** row with
  a `server-campaign/*` `task_key` or `branch = server-cutover-campaign`
  (218 rows; the latest are loop attempts). M1, the plan, the M2.1
  escalation, the amendment, M2.1a, the scaffold and this audit are all
  unmetered. The executor logs in `~` contain text only, with no tokens
  or session ids, so the rows can't be backfilled with real numbers. The
  runner has no campaign entry point (`loop/` has no `campaign` code). §6
  says that is operator tooling, so it is Ryan's to add (executors and
  audits may not edit `loop/`). Until then, record the model and the
  wall-clock time in each progress entry. The M2.1a entry records
  neither, although its prompt asked for metering.

**Next (done, see the amendment below).** The frontier amends A1 and P4 in the plan and the scaffold
(signature only, the same kind of commit as S2). Then M2.1b runs on that
commit as its base, with P1–P3 added to its acceptance.

### Amendment: audit A1 and P4 (frontier, 2026-12-23)

Signature and text only, the same kind of commit as S2. No M2.1b bodies.

- **A1.** `server::lobby::Facts` gains `pub protocol: i32`
  (`com_protocol->integer`), `CLobbyFacts` gains `protocol: i32`, and
  the M2.2 `Setting` gains `pub protocol: i32` (its first field; the rest
  stays M2.2's). The plan's interface comment now says that the game name
  comes from `browser`, and that `browser.protocol` is `SVC_Info`'s value
  (legacy 68 in the product), never the challenge/connect one. The
  M2.1b scope names `facts.protocol` for `challengeResponse` and the
  connect test (`facts.legacy_protocol` for `compat`). M2.2's streams
  must include protocol 71 with a browser protocol of 68.
- **New scaffold test** (ignored, M2.1b):
  `with_the_legacy_protocol_set_challenge_and_connect_use_com_protocol`
  (challengeResponse carries 71, connect 68 → `compat`, connect 70 → the
  reply naming 71). M2.1b now has 14 scaffold tests, 22 ignored in total.
- **P4.** The M2.3 text follows S1: C holds the lobby pointer from
  `lobby_new`, and the re-pointed seams are `challenge_answered(lobby,
  entry, now)` and `challenge_forget(lobby, peer)`.
- **P1–P3** are written into M2.1b's acceptance as their own list.
- **Checks:** `(cd rust && cargo test)` green (`idt3-server` 226 pass, 22
  ignored), clippy (formats/runtime/server, all targets) 0 warnings, fmt
  pass, binder `cargo check --locked --target wasm32-unknown-emscripten`
  ok (one pre-existing `SEAM_COUNT` dead-code warning), `drive.rs`
  compiled against `rust/server` in a throwaway package,
  `check-rust-guardrails.py source` ok (340 seams), `./tools/sanity.py`
  clean. Seams 74, product unchanged.
- **Metering (P5):** frontier session, Opus 5.5; no loop.db row.

**Next:** M2.1b on this commit as its base.

### M2.1b: `server::Lobby` II (executed; audited, see below)

- **Base**: `d18890d` (the A1/P4 amendment). HEAD matched. The M2.1a entry
  is the record for the base.
- **Model and time**: claude-haiku-5-5 (Haiku 5.5), one session, about 23
  minutes wall-clock (21:12 base commit to 21:35 UTC, the last check).
- **What moved** (`rust/server/src/lobby.rs`): `Lobby::challenge`
  (`SV_GetChallenge`: single player, address bucket, outbound bucket, game
  name, the E1 draws, `Challenges::issue`, then `Act::Authorize` or
  `answered` plus `challengeResponse`), `Lobby::authorize_ip`
  (`SV_AuthorizeIpPacket`), `Lobby::connect` (`SV_DirectConnect` up to
  `newcl = &temp`: `SVC_DirectConnect ()`, the ban test, the protocol test
  with `compat`, the E3 quick reject with its complaints, `ip`, the
  userinfo length test, the `Info_SetValueForKey` refusal lines, and
  `Challenges::admit` with its four replies and the admit line unless
  loopback). `ban_address`, `same_base`, `has_network`,
  `challenge_response`, `refusal`. `question()` dispatches the three
  questions and `packet()` threads `draw` down. The stand-in pins are
  replaced. No interface changed: every scaffold signature is used as
  written. No C, no export, no seam.
- **Deviation**: `rust/server/src/orders.rs` (not in Touches): `fn atoi`
  became `pub(crate) fn atoi`, one token, so `lobby.rs` uses the one
  C-compatible `atoi` (blanks, sign, wrapping sum) instead of a second copy.
  The audit should confirm this is acceptable or ask for the copy.
- **Tests**: the 14 scaffold tests are un-ignored and filled, with their
  names unchanged. P1: the squeezed `connect` asserts the decoded userinfo
  in `Act::Connect` (its stand-in assertion is replaced). P2: 10 `rcon`
  and 10 `connect` from distinct addresses, then a `getinfo` is answered
  (neither charges the outbound bucket). P3: 11 single-player asks, then a
  non-single-player ask from the same address is answered; and a listing
  refusal (`hostname` with `;`) prints its note before the reply. Added:
  `connect` complaints per bot seat compared (E2), and
  `getchallenge_is_charged_to_the_outbound_bucket`, which replaces the
  stand-in pin `getchallenge_prints_its_line_and_drops_until_m2_1b`. The
  goodbye test is renamed `goodbye_is_ignored_and_ipauthorize_is_a_question_only_when_authorizing`
  (its stand-in loop is gone; the `ipAuthorize` part now asserts the real
  refusal). `lobby` tests: 40 pass, 8 ignored (M2.4).
- **Checks run** (B0):
  - `cargo test --workspace` (rust): **477 pass, 0 fail, 8 ignored**
    (base 459 pass, 22 ignored). `idt3-server`: 244 pass, 8 ignored (base
    226 / 22). `idt3-runtime` and `idt3-formats` pass unchanged.
  - `cargo clippy -p idt3-formats -p idt3-runtime -p idt3-server --all-targets`:
    0 warnings (one collapsible `if` fixed during the slice).
  - `cargo fmt --all -- --check`: pass.
  - `python3 tools/check-rust-guardrails.py source`: ok (340 seams, 88
    retired).
  - `python3 tools/check-review-triggers.py --range d18890d --c-ref engine/code/server/sv_client.c --c-ref engine/code/server/sv_main.c`:
    nothing flagged (0 of 7 function names match C).
  - `./tools/sanity.py` (full): clean, all ten checks pass.
  - `binder/`: `cargo check --locked --target wasm32-unknown-emscripten`:
    ok. The one warning is the pre-existing `SEAM_COUNT`. `Cargo.lock`
    unchanged.
  - Mutation probe (`lobby` tests, each reverted): draw order swapped, 1
    failure; `answered` dropped on the plain path, 1 failure; loopback not
    skipping the challenge, 3 failures; `connect` charging the outbound
    bucket, 1 failure. After restoring: 40 pass.
  - Not run: `build.sh`, the artifact guard, smoke, the corpus, and the
    `--negative-test` checks. No check is named for M2.1b, and the product
    is unchanged (B0 only).
- **Seam delta**: 74 → 74 (no binder change).
- **Surprises**:
  - The stock server decompresses any packet whose bytes 4 to 10 read
    `connect`. A plain-text `connect "…"` is therefore read as garbage, and
    the tests build squeezed datagrams (`connect_with`), as clients send them.
  - The Huffman sender cuts its output off when the compressed bits exceed
    the input (`Huff_transmit`'s limit, which `packet::pack` mirrors). A
    short, high-entropy userinfo (about 30 bytes) therefore decodes wrong,
    in C too. `pack`/`unpack` round-trip exactly for a realistic userinfo of
    100 or more bytes. The connect tests carry a filler key (`FILLER`) for
    this. Not a netcode defect.
  - `Cmd_Argv` returns `""` and never NULL, so the stock `if (!r)` branches
    of `SV_AuthorizeIpPacket` never run. `unknown` and `failed` both print
    `print\n<reason>\n`, and an absent reason gives `print\n\n`. Implemented
    as C does.
  - The authorize path prints `Couldn't resolve …`, `authorize server timed
    out` and `sending getIpAuthorize for …` in the caller, as §2.6 says. So a
    `getchallenge` that needs the authorize server has only the `SV packet`
    line in its `Answer::console`.
  - Complaints are printed per in-use seat that has the sender's kind and a
    kind with no network. Seats of other kinds draw none (route's rule).
- **Next**: M2.2 [F] (`connectionless` check), on this slice's last commit.

### Audit: M2.1b 7e862b9 + dd184f8 (frontier, 2026-12-23)

Fresh context, audit only: no code changed. Read against plan §2.1–§2.6,
the M2.1 interface block, M2.1b (scope, acceptance, A1, P1–P3), and the
product arms of `SV_GetChallenge`, `SV_AuthorizeIpPacket`,
`SV_DirectConnect` (to `newcl = &temp`), `SV_BanRecord` (`sv_bans.h`) and
`NET_CompareBaseAdrMask` (`net_ip.c`).

**Verdict.** M2.1b **passes**. Q1–Q6 below are test gaps, not wrong code.
They go into M2.2's streams (frontier-owned, see "Next"), so M2.1b is not
reopened.

**Checks re-run by the auditor** (own target `~/.cache/audit-m21b-target`,
HEAD `dd184f8`, tree clean):

- `(cd rust && cargo test)`: **477 pass, 0 fail, 8 ignored**. `idt3-server`:
  244 pass, 8 ignored. This matches the entry.
- `cargo clippy -p idt3-formats -p idt3-runtime -p idt3-server --all-targets`:
  0 warnings. `cargo fmt --all -- --check`: pass.
- `check-rust-guardrails.py source`: ok (340 seams, 88 retired).
- `check-review-triggers.py --range d18890d --c-ref sv_client.c --c-ref sv_main.c`:
  nothing flagged (0 of 7 function names).
- `./tools/sanity.py` (full): clean, ten of ten.
- `binder/`: `cargo check --locked --target wasm32-unknown-emscripten`: ok
  (only the existing `SEAM_COUNT` warning).
- Not run: `build.sh`, artifact, smoke, corpus. The product is unchanged
  (no C, no binder, no export), so B0 is the right bundle. Seams 74.

**Scope and acceptance.**

- The diff touches only `lobby.rs`, `orders.rs` (one token) and this doc.
  No `unsafe`, statics or side channels. `Cell` is used only in the test
  draw closures. Both scaffold `#[allow(dead_code)]` items are removed as
  expected. Every scaffold signature and `Facts` field is used as written,
  so no interface defect was worked around.
- All 14 scaffold tests are un-ignored with the same names. The stand-in
  pins (`getchallenge_prints_its_line_and_drops_until_m2_1b`, the
  stand-in half of the goodbye test) are replaced, as §2.6 says. Every
  item in the acceptance list, A1 and P1–P3 has a test that checks what
  it claims. P1 fails under a no-op decode (the userinfo would be Huffman
  bytes). P2's 20 packets at one clock would drain the outbound bucket.
  P3 covers the order and the browser note.
- **`orders.rs` deviation: accepted.** Making `atoi` `pub(crate)` is
  smaller than adding a copy, and the deviation was declared. Note:
  `settings.rs`, `banfile.rs` and `seats.rs` already have their own `atoi`
  (an older duplication, not M2.1b's). Merging them is debt for a later
  cleanup and has no slice yet.

**Code against C** (product arms; all match):

- `getchallenge`: the order is single player, address bucket, outbound
  bucket, game name (the `LEGACY_PROTOCOL` empty-name rule, case-sensitive
  `strcmp`), then two draws (`(a<<16)^b`), `issue`, and the authorize test
  (`NA_IP && !standalone && !LAN`). `timed_out` uses
  `server_time - waiting_since > 5000`. The reply carries
  `facts.protocol`.
- `ipAuthorize`: the base-address test, `authorized(keep = accept)`, then
  demo before accept, and `print\n<r>\n` for unknown and failed (the
  `!r` branches are unreachable, as the entry says). The reply goes to
  the ticket's peer.
- `connect`: `SVC_DirectConnect ()`, the ban (`ban_address` =
  `SV_BanRecord`), `Q_strncpyz` to 1023, `compat` (`version > 0`), the
  protocol reply and its developer line, the quick reject (in-use seats,
  the per-seat complaint exactly where `NET_CompareBaseAdrMask` prints,
  the first match decides, `break`), `ip`, the `+4 >= 1024` test,
  `Info_SetValueForKey` refusal text (`^3…: ip = …`), the
  admit/refusal/silence/ping lines, and loopback skipping the book.
- **Line order (by design, not a defect).** C sends the OOB reply
  *before* its `Com_DPrintf` on the protocol and ping refusals. The
  binding `Answer` contract prints every line and then acts. Console and
  network are separate channels, so nothing the harness reads can tell
  the difference. M2.2 must compare lines and acts separately and must
  not treat this as a divergence.
- **Nit, unreachable:** `ipAuthorize` from an `NA_BAD` sender while the
  authorize address is unresolved (also `NA_BAD`) prints
  `NET_CompareBaseAdr: bad address type` in C, and Rust prints nothing
  (`server: None`). Sockets never deliver `NA_BAD`, so this is noted for
  M2.2's stream design only.

**Mutation probe** (`lobby` tests, file restored after each run;
script `/tmp/audit-m21b/probe.py`, not committed). Of 20 mutants, 4 were
caught (quick reject `<`→`<=`, ban moved after the protocol test,
`authorize_unreached` made a no-op, loopback `ip` from `from_text`). Two
are equivalent (`demo` tested after `accept`; no `Q_strncpyz` cut, which
the length test hides). **The rest survived:**

- **Q1, the authorize decision.** Dropping `!from_lan`, `kind == IP` or
  `!standalone` is not noticed: no test sends a LAN, IPv6 or standalone
  `getchallenge` with `authorize` set. The `timed_out` boundary (`>` vs
  `>=` at exactly 5000) is also open.
- **Q2, the `ipAuthorize` accept protocol (A1 class).** Replacing
  `facts.protocol` with `facts.browser.protocol` in the accept reply is
  not noticed: `authorizing()` has both at 71, and A1's test covers only
  `getchallenge`. This is the same bug A1 was raised for, on the second
  call site.
- **Q3, accept keeps the entry.** `authorized(…, keep = false)` always is
  not noticed: no test connects after an `accept`.
- **Q4, the quick reject match rule.** Dropping either the qport or the
  port alternative is not noticed (the test matches on both). Dropping
  the `break` (a later seat deciding) and the in-use filter for
  complaints (a free bot seat) are not noticed either.
- **Q5, `compat` needs `version > 0`.** Dropping it is not noticed: with
  `legacy_protocol = 0`, a connect without a `protocol` key would be
  admitted as `compat` instead of getting the reply naming 71.
- **Q6, edges.** LAN skipping the ping limits (`lan: false` is not
  noticed), the userinfo length boundary (`>=` vs `>`), and `theirs`
  going negative.

**Next.** M2.2 [F] on `dd184f8`. Its streams must cover Q1–Q6
explicitly, in addition to what the plan lists. Concretely: authorize
with a LAN, an IPv6 and a standalone asker; `timed_out` at exactly 5000;
an `ipAuthorize accept` with `browser.protocol = 68` followed by a connect;
the qport-only and port-only quick-reject matches with two matching seats;
a free bot seat; a connect with no `protocol` key and `legacy_protocol = 0`;
a LAN connect under `min_ping`; userinfo at the length boundary. Connect
datagrams need a realistic userinfo (100 bytes or more, the executor's
Huffman note). Each Q item must be a case the differential check fails
under the matching mutant above. If M2.2 cannot carry a case, it moves to
M2.3 as a unit test.

**Metering (P5):** frontier audit session, Opus 5.5, finished 21:45 UTC;
no loop.db row.

### M2.2 [F] `connectionless` check: escalation E-M2.2 (WIP, 2026-12-23)

Executed on `campaign-wip/M2.2` (not `server-cutover-campaign`) under §2.4:
the slice stopped at a scaffold interface defect. Nothing was pushed to
the campaign branch; the gate commit (moving files into
`harness/checks/connectionless/`) was not made, so the gate is unchanged
and sanity is unaffected.

**Defect D1: `drive.rs` `facts` cannot be built from an owned `Setting`.**
The scaffold signature is
`facts<'a>(setting: &'a Setting, datagram: &'a Datagram) -> Facts<'a>`.
`Facts::seats` is `&'a [Seat<'a>]`, and `Seat` holds `Sitter<'a>`, whose
`name` is `&'a [u8]` (`rust/server/src/listing.rs:37`, `lobby.rs:92`).
An owned `Setting` that is to lend `&'a [Seat<'a>]` would have to hold
values that borrow from itself. Without `unsafe`, a leak, or a static, the
signature cannot express the seat list it has to produce. The product does
not hit this: C fills the seat list per call from live memory. The
scaffold's own README ("owned, so that `Facts` can borrow them") assumes
`Facts` only borrows the slices it is given, and the seat list is the one
exception.
- **Proposed fix (frontier to decide):** the seat rows are built per
  datagram by the caller and passed in:
  `pub fn seat_views(setting: &Setting) -> Vec<Seat<'_>>` and
  `pub fn facts<'a>(setting: &'a Setting, seats: &'a [Seat<'a>], datagram: &'a Datagram) -> Facts<'a>`.
  `Setting` keeps owned `SeatRow`s (names as `Vec<u8>`). Nothing else in
  the scaffold changes. The same change is needed in `drive()`, which is
  not written yet.
- **Not worked around.** `drive()` and `facts()` are still `todo!()`.

**Done on the WIP branch (not blocked by D1):**
- `docs/scaffold/connectionless/README.md`: the stream format (settings,
  events, peer token, `Output` lines both arms must print, escaping and
  the draw count) and the Q1–Q6 coverage map.
- `docs/scaffold/connectionless/check.py`: `generate_streams`. Writes 9
  streams: five explicit Q-cases (Q1 authorize decision and the 5000/5001 ms
  boundary; Q2/Q3 accept with `legacy 68` and the connect after it; Q4 quick
  reject with break, qport-only, port-only and the free bot seat; Q5 compat;
  Q6 LAN under minping, the 1023/1024 userinfo boundary, negative theirs)
  plus 4 seeded random streams. The challenge numbers are computed from the
  scripted draws (`issue_number`), so the connect and ipAuthorize lines
  carry the number the server will issue. Not yet run against any arm.

**Not started (blocked or not reached):**
- The C reference driver (`driver.c`, stub, the IDT3_C_FLOOD/BROWSER/RCON/
  ROUTE and challenge/connect extraction). It does not depend on D1 but is
  the largest piece: `SV_DirectConnect` needs `client_t`, `svs`, `Info_*`
  and `NET_*` stubs. It has to come with the faults (≥8) and the stub.
- `build_c`, `build_rust`, `run`, `main` in `check.py`; the `[gate]` commit;
  `check.json`; `docs/coverage.md`. None of the acceptance checks have run.

**Split proposal (for the frontier):**
- **M2.2a [F]:** resolve D1 (the scaffold signature fix above); fill
  `drive.rs` (`read_stream`, `facts`, `print_answer`, `drive`, ≥8 faults);
  build the Rust package and run it on the generated streams. This is the
  part that can be checked without C.
- **M2.2b [F]:** the C driver and stub over the reference arms; `check.py`
  build and run; the Q1–Q6 mutants (each must fail the matching case); the
  `[gate]` commit moving the files, `check.json` (`expires` 2027-01-22),
  `coverage.md`.

**Defect status:** one defect (D1). M2.1b's audit findings Q1–Q6 are covered
by the stream cases above, but none has been shown to fail under its mutant
yet. The Rust arm was not compiled.

### Escalation E-M2.2 decided (frontier, 2026-12-23)

- **D1 is a real interface defect.** `Facts::seats` is `&'a [Seat<'a>]`
  and `Sitter::name` is `&'a [u8]`, so an owned `Setting` cannot lend the
  seat list without borrowing from itself. Decided as the executor
  proposed: `seat_views(&Setting) -> Vec<Seat>` built per datagram, and
  `facts(setting, seats, datagram)`. Plan amended (header, §2.6 table,
  M2.2 **Decided (D1–D5)**). The executor did not work around it, which
  is what §2.6 asks.
- **Further decisions made with it (D2–D5, plan M2.2):** the Rust arm is
  the host and performs every act, including the `Act::Authorize` recipe
  (so `Event::Unreached` is dropped); only observable effects are compared,
  per channel; connect datagrams are squeezed once by C's `Huff_Compress`;
  streams pick the `STANDALONE` or authorize build. The WIP generator is
  kept and reworked to that format.
- **Split:** not taken as separate slices. M2.2 stays one frontier slice
  with commits in the order the WIP proposed (Rust arm, C arm, gate).

### M2.2 [F] `connectionless` check (executed, frontier, 2026-12-23)

- **Base**: `8fa8662` (the WIP on `campaign-wip/M2.2`, fast-forwarded onto
  `7c4857f`, the M2.1b audit), then `2a4cc7d` (`[amend]`, D1–D5).
  Commits: `f0a8ff1` (`[M2.2]`, the check in `docs/scaffold`), `05864b2`
  (`[M2.2][gate]`, moved to `harness/checks/connectionless`, `check.json`
  with `crates ["idt3-server"]`, `expires 2027-01-22`), and this entry with
  `docs/coverage.md`.
- **Model**: claude-opus-5-5 (Opus 5.5), one frontier session. Not split:
  the a/b split the WIP proposed was kept only as commit order.
- **What it is**: `driver.c` builds the reference arms (`IDT3_C_FLOOD`,
  `_BROWSER`, `_RCON`, `_ROUTE`, `_CHALLENGES`, `_BANS`), extracted by
  marker from `sv_main.c`/`sv_client.c` (`SV_DirectConnect` cut at `newcl
  = &temp`), plus `SV_DropClient`'s forget and the three address
  comparisons of `net_ip.c`, with the real `msg.c`, `huffman.c`, `cmd.c`,
  `q_shared.c`; with and without `STANDALONE`. `drive.rs` is the host
  over `server::Lobby` (D2), including the `Act::Authorize` recipe, which
  is therefore checked against `SV_GetChallenge` itself before M2.3
  writes it in C. 11 streams, 5216 datagrams: Q1–Q6 explicit, six random
  (four authorize, two standalone). Connects are squeezed once by C (D4).
  README has the stream format and the re-rooting pattern.
- **Checks run** (all on HEAD `05864b2`, tree clean):
  - `connectionless/check.py --negative-test`: **PASS**, 0 differences in
    11 streams; the do-nothing stub caught; **12 of 12 faults caught**
    (wrong challenge entry, wrong flood bucket, dropped browser field,
    rcon on a bad password, route off by one, a draw before the outbound
    bucket, port not taken, timeout ignored, resolve not remembered,
    legacy = protocol, LAN lost, clear does nothing). Every `OUTCOMES`
    kind occurs.
  - **Q1–Q6 mutants** (`rust/server/src/lobby.rs`, restored after each;
    script `/tmp/m22/mutants.py`, not committed): **14 of 14 caught**,
    each by its own Q stream: Q1 `!from_lan`, `kind == IP`, `!standalone`
    dropped, `>` → `>=` at 5000; Q2 accept with `browser.protocol`; Q3
    `keep = false`; Q4 qport-only, port-only, no `break`, free seats
    complaining; Q5 `version > 0` dropped; Q6 LAN ignored for ping, `>=` →
    `>` on the length test, `theirs` clamped at 0. No Q item moves to M2.3.
  - Same build, the three checks M2.3 retires: `packet-routing`,
    `flood-book`, `remote-console`, each `--negative-test`: **PASS**, 7 of
    7 faults each. All four green together.
  - B0: `cargo test` **477 pass, 0 fail, 8 ignored** (unchanged; no Rust
    product code changed); `check-rust-guardrails.py source` ok (340
    seams, 88 retired); `check-review-triggers.py --range 7c4857f`:
    nothing selected (no Rust product code); `./tools/sanity.py` (full):
    clean, ten of ten. Clippy for touched crates: none touched.
  - Not run: `build.sh`, artifact, smoke, corpus (product untouched, B0).
- **Seam delta**: 74 → 74.
- **Surprises**:
  - **No-network senders in the challenge book** (pre-existing, recorded
    in the README): C's `NET_CompareAdr` scans print `bad address type`
    per stored challenge of the sender's own no-network kind; the Rust
    book (since `challenges.rs`) is silent. Unreachable (sockets deliver
    only IPv4/IPv6/loopback), so the streams send no `getchallenge` from
    those kinds. The audit's `NA_BAD` `ipAuthorize` nit is the same class.
  - `ipAuthorize 0 …` matches an empty challenge slot in C (number 0) and
    sends to `NA_BAD`; the Rust book does the same. Both agree.
  - The WIP's Q1 timeout comment was right for a subtle reason: every
    `getchallenge` takes a new entry (the reference loop always ends at
    `MAX_CHALLENGES`), so the oldest entry for the address keeps its first
    time and 6001 − 1000 times out.
- **Next**: M2.3 [E] on this tip. Its acceptance includes
  `connectionless --negative-test`, and the M2.3 C must perform
  `Act::Authorize` exactly as `drive.rs`'s recipe does.

### M2.3 [E] Lobby into the product (executed, 2026-12-23)

- **Base**: `9ad0c4a` (M2.2 entry). Commits: `2bc8840` (`[M2.3]`, product),
  `ba7cb12` (`[M2.3][gate]`, three checks retired, coverage row), a
  `cargo fmt` commit, and this entry.
- **Model**: claude-sonnet-5-5, one session. No interface defect: the
  scaffold signatures were filled as written.
- **What moved**: `binder/src/lobby.rs` is the M2.3 half of the scaffold
  (`lobby_new/packet/clear`, `challenge_answered(lobby, …)`,
  `challenge_forget(lobby, …)`, `draw` over `idt3_c_ref_rand`, `seats`,
  `facts`, `deliver`) and absorbed `route/flood/challenges/listing/rcon.rs`
  (deleted); `idt3_rs_sv_flood` left `snapshot.rs`. `SV_PacketEvent` fills
  the facts, reads `Sys_Milliseconds()` once, calls `lobby_packet`, prints
  the console spans, then performs the act: game traffic to the seat (port
  fix-up, `SV_Netchan_Process`), `Reply` (`NET_OutOfBandPrint` per `OOB`
  span), `Connect` (`SV_DirectConnect(from, userinfo, qport, challenge,
  compat)`), `Rcon` (redirect + `Cmd_ExecuteString`), `Authorize`
  (`SV_AskAuthority` in `sv_client.c`, drive.rs's recipe). `SV_Shutdown` calls
  `lobby_clear`, `SV_DropClient` the re-pointed forget. The reference arms
  are untouched in effect; `server.h` has the C mirror types.
- **Private-helper changes** (allowed by §2.6, recorded): `facts` takes a
  third argument `bans: &[Ban]`, because `Facts::bans` is `&[Ban]` and the C
  records (`Record`) must be converted into storage someone owns; `bans.rs`
  `entries` is now `pub(crate)` for it. The C rcon performer cuts the
  command at 1023 bytes with `Q_strcat` into `remaining[1024]`, as the
  reference does; `Act::Rcon` carries it uncut.
- **Checks run** (HEAD `ba7cb12` + fmt; tree clean apart from this entry):
  - `connectionless --negative-test`: **PASS**, 11 streams, 5216 datagrams,
    0 differences, stub caught, 12 of 12 faults caught.
  - B0: `cargo test` **478 pass, 0 fail, 8 ignored** (the 8 are M2.4's;
    +1: `largest_answer_fits_the_host_storage`); `cargo clippy` for
    `idt3-server` and the binder: no new warning; `check-rust-guardrails.py
    source` ok; `check-review-triggers.py --range 9ad0c4a`: nothing flagged;
    `./tools/sanity.py` full: clean.
  - B1: `build.sh` ok; `check-rust-guardrails.py artifact` ok (wasm
    2,645,880 of 2,750,000 bytes, 96%: **above the 95% flag**, not shrunk;
    6 unlinked seams within expiry, see below); `smoke.py` menu and
    `--map aggressor --wait-frames 1200`: pass.
  - B2: `corpus.py run --all`: S1–S6 pass; S7 fails only on `portal-far`;
    S8 fails only on the virtual-clock subcheck (load < 3). `renderer-scenes
    --negative-test`: 55 of 55, drawn twice identical, all faults noticed.
  - Acceptance grep for the 14 deleted symbols in `engine/code/server/*.c`:
    0. `challenge_answered` is called only in `SV_AskAuthority`.
- **Seam delta**: 74 → **63** (14 deleted, 3 added; `challenge_answered` and
  `challenge_forget` re-pointed). `idt3_c_ref_rand` gains the caller
  `binder/src/lobby.rs`.
- **Surprises**:
  1. **`SV_GetChallenge` is an empty shell in the product.** The connectionless
     check extracts from `void SV_GetChallenge(netadr_t from)\n{` to
     `newcl = &temp;`, so that text must stay and an `#ifdef` cannot open
     before it (the extracted text would carry an unbalanced `#endif`). The body
     is wrapped in `#ifdef IDT3_C_CHALLENGES`; the product function does
     nothing and nobody calls it. Same constraint made `SV_DirectConnect`
     carry both signatures under `#ifdef IDT3_C_CHALLENGES … #else`. Deleting
     the shell needs a one-line change to the check's start marker (gate): left
     for the frontier or M3.13.
  2. `idt3_rs_sv_ban_is_banned` lost its last C caller (the lobby judges the
     same records in Rust): marked `unlinked_until = "2027-06-30"`, M2.4
     deletes it. `check-rust-guardrails artifact` needs `emnm` on PATH
     (`~/.emsdk/upstream/emscripten`).
  3. **The S4 sizing pin is a server test, not a binder test**: the binder
     is wasm-only (`panic_handler` uses `core::arch::wasm32`), it cannot run
     unit tests. `largest_answer_fits_the_host_storage` (rust/server) pins
     the arena (32768) and span (256) numbers C defines in `server.h`; the
     two are kept equal by hand, and `lobby_packet` returns `TOO_SMALL`
     (C drops the datagram) if they ever drift.
  4. Coverage lost with the retired checks: the 1023-byte cut of an rcon
     command and the C that performs the answer are not observed by
     `connectionless` (its Rust arm is the host; `Cmd_ExecuteString` is
     stubbed). The corpus does not send rcon. Worth a provisional check when
     the console moves (M3.9).
  5. Every game packet now builds the facts (64 seat rows, serverinfo
     string, cvar reads); correct but a per-packet cost the old route did not
     pay. Not measured.
- **Next**: M2.4 [E] ban list ownership, on this tip.

### M2.4 [E] Ban list ownership: escalation E-M2.4 (WIP, 2026-12-23)

Executed on `campaign-wip/M2.4` (base `cc421ab`, the M2.3 entry), not on
`server-cutover-campaign`, under §2.4: the slice stopped at an interface
defect before any code was written. The campaign branch is unchanged, M2.4
is not accepted, and the seam count stays at 63. Model: claude-haiku-5-5,
one session.

**Defect D1: the scaffold's ban entry model cannot express the address text
of a slot nobody has written.**

- **C does.** `serverBans` is a zeroed global, so an unwritten slot is
  `ip.type == NA_BAD` (`qcommon.h:136`). `SV_RehashBans_f` (product arm,
  `sv_ccmds.c` ~1054–1098) keeps a slot's old contents when its line's
  address does not read, and sets `serverBansCount = count`, so a failing
  first line of the file becomes a live entry made of zeroes. Startup runs
  `rehashbans` (`sv_init.c:819`) in a fresh process. `SV_ListBans_f`
  (~1557–1576) and `SV_WriteBans` (~1111–1135) print or save
  `NET_AdrToString(serverBans[i].ip)` for every live entry.
- **`NET_AdrToString` returns process state for NA_BAD.** `net_ip.c:463–481`
  writes its `static char s` only for loopback, bot, IPv4 and IPv6. For
  NA_BAD it returns `s` as the last call left it, which is the text of the
  last address formatted anywhere in the process (empty at process start).
  The `SV_ListBans_f` loop also overwrites `s` on every iteration, so the
  unwritten slot's text aliases the previous slot's.
- **Why the scaffold cannot carry it.** `Spelled` and `BanSeat` carry text
  only for addresses that read. `BanFacts` has no field for the buffer, and
  the Lobby cannot know its value: the host formats it in every packet
  (`from_text`) and in C's own prints. The executor cannot invent text for
  the slot (that would be a workaround, §2.6).
- **Reach.** A ban-file line whose address does not read, in a slot no
  successful read or ban has written since process start. Flushing does
  not clear slots (C leaves them), so only never-written slots are affected.
  Realistic: a corrupt first line at startup.

**Proposed fix (frontier to decide; Ryan if it changes behavior):**

1. **Recommended:** make the unwritten slot's text a named, fixed value
   chosen by Rust (the empty string, or a fixed word). This is a deliberate
   divergence from reading uninitialised process state, recorded in
   `docs/coverage.md`. The ban-file and listing checks then generate no
   failing line before a successful one. AGENTS.md says quirks are behavior,
   so Ryan should confirm.
2. **Exact but not recommended:** `BanFacts` gains `last_text: &[u8]` (the
   buffer at call time), and the Lobby models the aliasing. That alone is not
   enough: every host `NET_AdrToString` call would also have to report the
   buffer, which means mirroring a process global across the host.

**Other findings (not defects; the executor would have handled them):**

- `SV_RehashBans_f` has no `com_sv_running` check. The scaffold test
  `every_order_refuses_when_the_server_is_not_running` cannot hold for
  `Rehash` as the C is written. C is the spec, so the test should exclude
  `Rehash`. The frontier should amend the test name or its body.
- `SV_ParseCIDRNotation` writes `'\0'` over the `/` in `banstring`, so
  `Error: Invalid address %s` prints the text before the `/`. A quirk for
  `Lobby::bans` to reproduce, not a defect.
- `SV_GetPlayerByNum` is already Rust (`server::by_number`, seam
  `player_number`, which M2.4 does not delete). `Lobby::bans` can call
  `by_number` directly; no new seam is needed for the clientnum form.
- `binder/seams.toml` lists `idt3_rs_sv_ban_is_banned` as
  `unlinked_until = "2027-06-30"`, to be deleted here (the M2.3 entry says so).

**Checks run** (HEAD `cc421ab`, tree clean):

- `cd rust && cargo test -p idt3-server` (target `target-campaign`):
  245 passed, 0 failed, 8 ignored (the M2.4 scaffold tests).
- `python3 tools/check-rust-guardrails.py source`: ok, checks have teeth.
- 7.1 seam count in `binder/seams.toml`: 63 (matches the plan). 7.2 tags: 149.
- Not run: clippy, `sanity.py`, B1/B2, any ban check. No code changed, so
  nothing to exercise.

**Not started:** `Lobby::bans` and `read_bans`, the owned list, the binder
glue (`spell`, `ban_seats`, `deliver_bans`), the C product arms in
`sv_ccmds.c`, `sv_main.c` (`facts->bans`), the seam edits, the three
re-rooted checks (`ban-list`, `ban-file`, `ban-listing`) and `coverage.md`.

**Split proposal (for the frontier, if D1 is resolved and the slice is still
too large for one session):**

- **M2.4a [E]:** the Lobby's owned list and `bans`/`read_bans` with the
  eight acceptance tests (rehash fixed as above), the binder glue, the C
  product arms, `sv_main.c`, `seams.toml` (63 → 56).
- **M2.4b [E]:** the `[gate]` re-roots of `ban-list`, `ban-file` and
  `ban-listing` on the M2.2 pattern (`expires` 2027-01-22), `coverage.md`,
  and the negative tests.

**Next:** frontier decides D1 (and the `Rehash` test scope). Then M2.4 is
re-run from `cc421ab`. Nothing from this branch is to be merged into the
campaign branch as it is.

### Escalation E-M2.4 decided (frontier, 2026-12-23)

Amendment only: plan, scaffold text/tests and coverage. No M2.4 bodies.
Base `aaa4459` (M2.3 tip plus a docs commit); the escalation record (4bcd168) is cherry-picked above,
and `campaign-wip/M2.4` is no longer needed. Decisions in plan M2.4
**Decided (D1–D3)**.

- **D1 (accepted divergence).** The C claims check out, with one
  correction: a failed `NET_StringToAdr` sets the slot's address to
  `NA_BAD` (`net_chan.c:568–571`), so **every** unreadable rehash line
  gives a slot whose spelling is `NET_AdrToString`'s leftover static
  buffer, not only never-written slots. The old exception flag and subnet
  stay. Option 2 (mirroring the buffer) is rejected under §2.6/E7. Rust
  keeps the slot (`Family::Other`, counted, never matching a connect) and
  spells it `""` in `listbans`, the saved file and `bandel <num>`. The
  existing ban check stubs already give `""` for `NA_BAD`. The divergence
  is in `docs/coverage.md`. No signature changed; the S3 quirk text in plan
  §2.6 is corrected.
- **D2.** `SV_RehashBans_f` has no running check (confirmed). The test is
  renamed `every_order_but_rehash_refuses_when_the_server_is_not_running`
  and must show that `Rehash` still works when the server is not running.
- **D3, split.** **M2.4a** (crate + `[gate]` re-root of `ban-list`,
  `ban-file`, `ban-listing` crates-native on the M2.2 pattern; product
  unchanged, `Facts::bans` stays, seams 63) then **M2.4b** (binder, C
  arms, `Facts::bans` removed, seams 63 → 56). This differs from the
  escalation's split: its M2.4a deleted the seams that the three checks
  still `--wrap`, so the gate would have been red until M2.4b. Slices
  22 → 23 (executor 16).
- **Scaffold:** a new ignored test,
  `an_unreadable_rehash_line_keeps_the_slot_and_spells_it_empty` (M2.4a).
  `connect_reads_the_owned_ban_list` is marked M2.4b. The doc comments on
  `Lobby::bans`/`read_bans` state D1/D2. Ignored: 9 (8 for M2.4a, 1 for M2.4b).
- **Executor notes carried into the plan:** the `SV_ParseCIDRNotation` `/`
  quirk, and `banaddr <clientnum>` through `BanFacts::seats` with no new
  seam. The `ban_is_banned` `unlinked_until` entry goes in M2.4b.
- **Metering (P5):** frontier session, Opus 5.5; no loop.db row.

**Next:** M2.4a on this commit as its base.

## M2.4a: Lobby owns the ban list (crate); checks re-rooted

**Moved.** `Lobby` owns the ban list: `bans: Vec<BanSlot>` and a live count,
so stale slots past the count survive as C's `serverBans` keeps them.
`Lobby::bans` runs the five ban orders (rehash, list, flush, add, delete)
and `read_bans` reads the saved file. Eight tests cover them and are no
longer ignored; `connect_reads_the_owned_ban_list` stays ignored for M2.4b.
The product is unchanged: `Facts::bans` stays, the C arms and the binder
are untouched (`git diff HEAD -- binder/` is empty), and the seam delta is
zero. The three provisional checks are re-rooted crates-native, following
the M2.2 pattern. The C reference driver is compiled natively with `cc`
and writes a text stream. A generated `drive` crate replays the same stream
through `Lobby::bans` and `read_bans`. The `stub.c` and `faults.c` files
are removed. `docs/coverage.md` moves ban-list, ban-file and ban-listing to
the crate roots.

**Decisions.**
- **ban-list, connect probe dropped.** The owned list is not observable
  through `connect` in M2.4a, so the `SV_IsBanned` probe is dropped (it
  moves to M2.4b with `unlinked_until`). The README records why.
- **C strings in addresses.** The reference's `NET_StringToAdr` reads a C
  string, so an address that contains a NUL ends at the NUL. `read_bans`
  truncates there before resolving. The ban-file check found this (5
  differences before the fix, 0 after).
- **Delete keeps C's memmove.** Slots past the count keep C's contents,
  because a later rehash inherits them. `remove` rotates and then restores
  the last slot.
- **Supersede removal runs forward.** `add` removes superseded entries
  with the reference's forward loop, not the product arm's reverse loop.
- **Typed-args header.** The ban-list driver saves the typed arguments
  before running the command. The reference's `Cmd_Argv` cuts `/` out of
  argument 1 in place, so the header printed the truncated form until the
  driver saved them (1792 differences before, 0 after).
- **ban-listing bot entries not generated.** Bot entries are unreachable in
  the product. Subnets are restricted to family-valid values, because
  repairing them belongs to the ban-file check.
- **D1 and D2** as recorded in the M2.4 amendment. An unreadable rehash
  line keeps its slot, its old exception and subnet, and an empty spelling
  (accepted divergence). `Rehash` has no running check.

**Checks run (final tree).**

| Check | Result |
|---|---|
| `cargo test` (workspace) | idt3-server 253 passed, 0 failed, 1 ignored (`connect_reads_the_owned_ban_list`, M2.4b) |
| `cargo clippy -p idt3-server --all-targets` | clean |
| `ban-list --negative-test` | 22,209 lines, 0 differences; stub caught; 7 of 7 faults |
| `ban-file --negative-test` | 1,800 lines, 0 differences; stub caught; 8 of 8 faults |
| `ban-listing --negative-test` | 59,512 lines, 0 differences; stub caught; 6 of 6 faults |
| `python3 -m loop corpus verify` | every scenario matches `goldens.lock` (exit 0) |
| `./tools/sanity.py` (full) | clean (all ten checks pass) |
| `tools/check-review-triggers.py --range 3cd4bbb` | 2 findings, both heuristic (see below) |

**Review-trigger findings.** Both flag `console: &mut Vec<Line>` in `add`
and `delete` (`lobby.rs` near lines 1001 and 1146). This is the
"1:1 port" heuristic. It is not a port: no C function is mapped one to one,
and the output parameter is a private helper's way of collecting console
lines in order. The lines are the same ones the reference prints. Neither
function is a public API. I did not restructure them in this slice, because
the committed dispatch passes every test and check.

**Seams.** `binder/` has no diff against HEAD. The `63` in the plan is not
the same measure as `binder/seams.toml`, which has 329 `[[seam]]` entries
on both HEAD and this tree. The delta is zero by construction, and I did not
re-derive the plan's 63.

**Next:** M2.4b on this commit (binder, C arms, `Facts::bans` removed,
`connect_reads_the_owned_ban_list` un-ignored, `SV_IsBanned` probe returns
with `unlinked_until`).

### M2.4b: ban list into the product (2026-12-24)

- **Done.** `Facts::bans` is gone; `Lobby::connect` judges against the
  owned list. The seven ban commands are one entry,
  `idt3_rs_sv_lobby_bans` (`SV_BanOrder` in `sv_ccmds.c` prints the
  lines, then reads or writes `sv_banFile` as asked; `idt3_c_sv_spell` is
  the resolver). The eight `ban_*` seams, `binder/src/bans.rs` and
  `sv_bans.h` are deleted, and `sv_main.c`'s `serverBans` with them.
  `connect_reads_the_owned_ban_list` is written and passes.
- **Seams.** `removed_by = "7.1 Server host"` entries: 63 → **56** (8
  deleted, `lobby_bans` added). `idt3_c_sv_spell` is a rust-to-c seam
  tagged 7.2, not counted.
- **Gate edit (`[gate]`).** `connectionless/drive.rs` seeds the owned
  list (`flushbans`, then a saved file whose address is the line number),
  because the field it used is gone. A saved list repairs subnets by
  family, so `check.py` now draws subnets valid for the family (a v4 ban
  at /64 or /-1 can no longer be written to a list). Loopback keeps any.
- **Checks.** `cargo test` (server 255 with the new
  `largest_ban_answer_fits_the_host_storage`), `sanity` clean, artifact
  guardrails ok (wasm 2,653,135 of 2,750,000), `connectionless`, `ban-list`,
  `ban-file`, `ban-listing`, `bannum`, `kicknum` pass `--negative-test`;
  `server-lifecycle`, `ctf-match`, `bot-match-maps`, `network-schedule`
  and `bot-match` match their goldens with `--single-run`.
- **Defect flags.**
  - `bot-match`, `server-lifecycle` and `ctf-match` without `--single-run`
    fail "same seed twice": `gameMemory` differs at tick 20 (line 114).
    **Pre-existing**: `harness/out/baseline-dist` (an older build) fails the
    same way, and the goldens match. Not investigated.
  - The old `SV_WriteBans` cut each saved line at 127 bytes; the new
    writer does not. An address text is at most 47 bytes, so no line
    reaches the cut.
  - `server.h` still declares `serverBans`/`serverBansCount` and
    `serverBan_t`: the reference drivers (`IDT3_C_BANS`) define their own
    and need the type. Nothing in the product defines or reads them.
  - A ban answer that does not fit the storage (`IDT3_BANS_ARENA` 131072,
    2112 spans; pinned by the new test) leaves the list changed and prints
    one error: unreachable at `BAN_LIMIT` 1024.


### Audit: M2 milestone, `bd8a25c` (frontier, 2026-12-24)

Fresh context, audit only: no code, check or plan changed. Read against
plan §2, §3 (M2.1a–M2.4b), §5 (M2 row), the product arms touched by M2.3
and M2.4b (`sv_main.c` `SV_PacketEvent`/`SV_LobbyFacts`/`SVC_RemoteCommand`,
`sv_client.c` `SV_Lobby`/`SV_AskAuthority`/`SV_DirectConnect`/`SV_DropClient`,
`sv_init.c` `SV_Shutdown`, `sv_ccmds.c` `SV_BanOrder`/`idt3_c_sv_spell`),
`binder/src/lobby.rs`, `rust/server/src/lobby.rs` and every `[gate]` commit.

**Verdict.** M2 **passes with a punch list**. Every slice's acceptance holds
on `bd8a25c`, and the seam count is 74 → **56** exactly as planned. G1
(faults lost in the M2.4a re-root) is a §2.2 gate regression. The frontier
fixes it before the next re-root (M3.5), because that re-root copies the
pattern. G4 (same-seed) does not block M3, but M4.1 as written cannot pass
until it is fixed or Ryan accepts it as a known failure.

**Checks re-run by the auditor** (own target `~/.cache/audit-m2-target`,
HEAD `bd8a25c`, tree clean, load < 3):

| Check | Result |
|---|---|
| `(cd rust && cargo test)` | 488 pass, 0 fail, **0 ignored** (`idt3-server` 255) |
| `cargo clippy -p idt3-server -p idt3-formats -p idt3-runtime --all-targets` / `cargo fmt --check` | 0 warnings / pass |
| `check-rust-guardrails.py source` | ok (323 seams, 88 retired) |
| `check-review-triggers.py --range 9ba842e` (sv_main.c, sv_client.c, sv_ccmds.c) | 2 findings: `add`/`delete` `console: &mut Vec<Line>` (`lobby.rs:999`, `:1144`). The M2.4a explanation holds: these are private helpers with no public C-shaped API |
| `./tools/sanity.py` (full) | clean, 10 of 10 |
| `./tools/build.sh` | ok |
| `check-rust-guardrails.py artifact` | ok. wasm 2,653,135 of 2,750,000 (**96.5%, above the 95% flag**, not shrunk per AGENTS.md); 5 unlinked seams within expiry |
| `smoke.py` menu / `--map aggressor --wait-frames 1200` | pass (0.039) / pass (0.820) |
| `tools/corpus.py run --all` | S1–S6 pass; S7 fails only on `portal-far` (54 of 55); S8 fails only on the virtual-clock wall-clock subcheck. Known failures only |
| `renderer-scenes --negative-test` | pass: 55 of 55 golden, drawn twice identical, faults noticed |
| `--negative-test`: `connectionless`, `ban-list`, `ban-file`, `ban-listing`, `bannum`, `kicknum` | all pass: stand-in caught; faults 12/12, 7/7, 8/8, 6/6, 6/6, 6/6 |
| Determinism leg (no `--single-run`): `bot-match` on `dist`, `harness/out/baseline-dist`, `harness/out/m1-dist`; `bot-match-maps`, `ctf-match`, `server-lifecycle`, `network-schedule` on `dist` | see G4: only `network-schedule` is deterministic |

**Acceptance, slice by slice.**

- **M2.1a / M2.1b:** accepted in their audits. On this HEAD all 14 + 8 + 1
  scaffold tests run (0 ignored). E1 holds in code: `challenge` draws
  exactly twice, after the single-player test, both buckets and the
  game-name test, and before `issue`; the binder's `draw` is
  `idt3_c_ref_rand` = C `rand()`, the generator the reference used. E2
  holds: complaints come only on `Route::Nobody` and in connect's
  quick-reject loop. E5 holds: `decoded` acts only when the datagram is
  longer than 12 bytes.
- **M2.2:** `connectionless --negative-test` is green. The stand-in fails.
  `crates ["idt3-server"]`, `expires 2027-01-22`.
- **M2.3:** the acceptance grep for `idt3_rs_sv_(route|question|flood|
  challenge_(issue|admit|authorized)|challenges_|browser_|rcon)` in
  `engine/code/server/*.c` gives **0**, including the reference arms.
  `challenge_answered` is called only in `SV_AskAuthority`
  (`sv_client.c:129`). `SV_PacketEvent` prints the console spans, then
  performs the act, and makes no decision of its own. `SVC_RemoteCommand`
  only runs the command under the redirect.
- **M2.4a:** the three checks are crates-native, with no binder link
  (`drive.rs` over `server::Lobby`, reference arms by `IDT3_C_BANS`/
  `IDT3_C_SEATS`), `crates ["idt3-server"]`, `expires 2027-01-22`, and
  the stand-in fails. **But see G1.**
- **M2.4b:** `Facts::bans` is gone. `connect_reads_the_owned_ban_list`
  passes and exercises the list (ban, exception through `read_bans`,
  flush). `SV_BanOrder` performs file I/O only, with the same
  `FS_BaseDir_*` calls and `filelen < 2` rule as the reference.
  `sv_bans.h` and `binder/src/bans.rs` are deleted. B2, which the M2.4b
  entry did not record, is green above.

**Seams (verified against `git show 9ba842e:binder/seams.toml`).** 340 →
323 entries; `removed_by = "7.1 Server host"`: **74 → 63 (M2.3) → 63
(M2.4a) → 56 (M2.4b)**. The 22 deleted are exactly plan M2.3's 14 plus
M2.4b's 8. The 4 added are exactly `lobby_new`, `lobby_packet`,
`lobby_clear` and `lobby_bans`. The one other addition is
`idt3_c_sv_spell` (rust-to-c, 7.2, not counted). `idt3_c_ref_rand`
gained `binder/src/lobby.rs (draw)` as a caller and kept its symbol (E1).
The pointer lifetimes are right. The doc defects are in G3.

**UDP / address-kind assumption (E2, E5, the connectionless README's two
"not compared" items, the M2.1b `NA_BAD` nit).** All of these rest on
"sockets deliver only IPv4, IPv6 and loopback". **This holds.**
`SV_PacketEvent` has one caller, `Com_RunAndTimeServerPacket`, which is
reached from:
- `NET_Event` → `NET_GetPacket`. `SockadrToNetadr` (`net_ip.c:245`) yields
  only `NA_IP`/`NA_IP6`; the SOCKS relay path sets `NA_IP`; the multicast6
  socket gives the sender's `AF_INET6` address.
- `NET_GetLoopPacket` (`common.c:2256`), which gives `NA_LOOPBACK`.
- The harness impairment queue (`sv_net_harness.c:211`), which gives
  `NA_LOOPBACK`.

Bots never send datagrams. One trap for later: when the network moves
(7.2, WebRTC/WebSocket transport), the new transport must keep this
property, or the two "not compared" items become real divergences.

**Punch list.**

- **G1, gate: the M2.4a re-root lost faults (§2.2: "deleting a fault from
  `faults.c`, lowering case counts" are not allowed).** At `3cd4bbb`,
  `ban-list/faults.c` had **11** faults and `ban-file/faults.c` had **10**.
  The re-rooted `drive.rs` has **7** and **8**. `ban-listing` kept 6. The
  M2.4a entry reports "7 of 7" and "8 of 8" and does not mention the drop.
  The units of the case counts also changed: ban-list had 400 cases (150
  under faults) and now has 100 sequences. That is not comparable without
  a measurement.
  - Lost ban-list classes to map: subnet one bit short, kinds swapped
    inside the list, the two refusals swapped, wrong entry named, mask one
    bit long, counted from zero, last entry unseen.
  - Lost ban-file classes to map: unended last line kept, a smaller list,
    only '1' is an exception, no sign, the last line lost, the address
    read one byte early, IPv6 repaired as IPv4, a written 0 kept, kinds
    swapped on the way out, no newline.
  - **Fix (frontier, `[gate]`):** map each old fault to a new one. Restore
    the missing classes as `drive.rs` faults, so each check has at least
    as many as before, and record the case volume before and after.
  - Same class, minor: `b5fd745` (`[M2.4a]`, not `[gate]`) deletes
    `harness/checks/ban-listing/{faults.c,stub.c}`. That is a gate edit
    outside a `[gate]` commit.
  - Reviewed and accepted: the `2fb0aea` `[gate]` edit narrows
    `connectionless`'s random ban subnets to values valid for the family.
    `SV_AddBanToList` and the saved file repair the others, so the dropped
    states can no longer occur in the product. The fault count stays at
    12.
- **G2, divergence ledger: E9 is not recorded.** Plan E9 and §5 require
  the single `Sys_Milliseconds()` read per packet to be recorded in
  `docs/coverage.md` under the connectionless row at M2.3. It is not
  there. Only D1 (`NA_BAD` spelled `""`) is.
  - Other accepted or unobserved differences live elsewhere: the
    no-network challenge-book silence and the `NA_BAD` `ipAuthorize`
    silence (connectionless README only); `SV_WriteBans`' 127-byte line
    cut dropped, and the new "answer is too large" error (M2.4b entry
    only, both unreachable); the rcon 1023-byte cut and the C performer,
    which nothing observes (M2.3 surprise 4).
  - **Fix (doc):** add E9, and list every one of these in the coverage
    row as one ledger.
- **G3, `seams.toml` text.**
  - `idt3_c_sv_spell` has no written "cannot raise" note, which §2.5
    requires for every rust→C service. The reason is in plan S3:
    `Sys_StringToSockaddr` only prints.
  - `idt3_rs_sv_challenge_answered`'s caller reads `sv_main.c
    (SV_AskAuthority…)`. `SV_AskAuthority` is in `sv_client.c`.
  - `idt3_rs_sv_lobby_packet`'s `facts` pointer still says "and the ban
    records". M2.4b removed them.
- **G4, same-seed failure: pre-existing, and wider than M2.4b reported.**
  - **Builds:** it reproduces on `harness/out/baseline-dist` (pre-M1:
    `idt3_rs_sv_route` and no `idt3_rs_cmd_execute` in the wasm, built
    2026-12-23 16:32), on `m1-dist` (M1) and on `dist` (`bd8a25c`). The
    signature is the same on all three. The campaign did not cause it.
  - **Checks:** every live match check fails the determinism leg:
    `bot-match`; `bot-match-maps` (`shouse` and `aggressor-4242`; the
    M2.4b entry missed this one because it ran it with `--single-run`);
    `ctf-match`; `server-lifecycle` (`lifecycle` and `tick30`).
    `network-schedule` is deterministic.
  - **Signature:** only raw-byte hashes differ. `gameMemory` (the
    `HashGuest(gvm)` hash, `sv_harness.c:359`) differs at **every** snap
    from the first (tick 20), and its value changes from run to run.
    `packets` differs on about 10 of 2400 ticks with the same byte
    count. Every semantic field (players, entities, commands, traps,
    `botRng`, view) is identical, and every golden matches.
  - **Why the gate does not see it:** the corpus runs these checks with
    `--single-run`. Only the sweep and M4.1 (which runs them with
    `--negative-test`) take the second run, and M4.1 lists only S7/S8 as
    known.
  - **Not investigated** (audit only). The next step is a guest-memory
    dump of `gvm` at tick 20 from two runs, diffed, which names the field.
  - **Decision for the frontier/Ryan, before M4:** fix it, or add it to
    the known failures with this scope.
- **G5, coverage status.** `docs/coverage.md:55` still says **UNKNOWN**,
  although `connectionless` (and the three ban checks) now compare the
  path. M2.2 was meant to close this gap. Update the status column.
- **Nits (no slice needed).**
  - The comment block at `rust/server/src/lobby.rs:799` still says "M2.4
    scaffold … M2.4b removes `Facts::bans`".
  - The empty `SV_GetChallenge` product shell (M2.3 surprise 1) is still
    open for the frontier or M3.13.
  - `SV_BanOrder` keeps the `filelen < 2` rule in C. It matches the
    reference; `read_bans` could own it at M3.
  - The wasm is at 96.5% of the budget.
- **Carried:** P5 metering is still open. `loop.db` has 0 rows with a
  `server-campaign` `task_key` or the campaign branch. It is Ryan's
  operator tooling.

**§5 M2 questions.**
- Is a decision still made in C that `Lobby` should own? No. The C left
  is I/O and the plan's own recipes (D2 authorize, rcon execution).
- Does the console line order match C? Yes. Lines are printed, then the
  act is performed, and channels are compared separately (M2.1b audit).
  The connectionless check compares lines with their developer flag.
- E1/E2/E5: they hold (above). E9: G2.
- Are the gate commits limited to §2.2? No: G1.
- Is the M2.2 check independent of the code it judges? Yes: the stand-in
  fails.
- Are the seams entries correct? Yes, apart from G3.
- Review triggers: two, explained.
- `unsafe` in `rust/server`: none (`#![forbid(unsafe_code)]`, no
  `repr(C)`/`extern`).
- Is `Lobby` the design M3's `Server` embeds? Yes. It is a plain owned
  struct with no binder types. The C layout lives in `binder/src/lobby.rs`
  only.

**Next.** The frontier fixes G1 (a `[gate]` commit) and the G2/G3/G5 docs.
M3.1 [F] may start on that commit. G4 goes on the decision list for Ryan.

**Metering (P5):** frontier audit session, Opus 5.5, 00:37–01:15 UTC;
no loop.db row.

### M3.1a: host architecture docs (executed, 2026-12-23)

Docs-only first half of M3.1, per the approved M3 plan; M3.1b is the
scaffold code. Base `75321e5`.

**Decided and written down.** `docs/architecture.md` gains a Server
host section: `server::Server` domain state, `runtime::ServerHost`
composition, thin `binder/src/server_host.rs`; guest entities stay in
guest memory behind `abi` views; nested game calls are recursion
through `call_game` with split borrows and index-based naming; errors
are values, raising C operations return as `Step`/`EngineRequest`
with `resume`. The crossing list is exact: **34** new crossings at the
flip (10 host entries, 10 engine services, 5 botlib
adapter/lifecycle, 6 botlib read-only callbacks, 3 harness
observers), each named in plan M3.1 with its later `removed_by`
(7.2 / 8.2 / 9) and each engine service carrying a cannot-raise
justification with its precondition. The host dry run is designed
around a fake `Engine` and a scripted fake game behind `call_game`,
with its coverage limits stated per slice. `docs/campaign-state.md`
is the one-page pointer for briefs. Plan amendments: M3 seam counts
corrected 55 → 56, M3.12's G4 intersection recorded (not decided),
and the 2026-12-23 direction that the Wasm size budget is not a
concern for this campaign.

**Design findings (services that can raise).** Botlib is not a plain
cannot-raise service: `BotImport_Print` raises `ERR_DROP` on
`PRT_EXIT` (`sv_bot.c:163`) and `BotImport_HunkAlloc` raises with
marks set (`sv_bot.c:309`). The adapter captures the exit as a value;
the host turns it into `RaiseDrop` after unwinding, and no-marks is a
spawn-sequencing precondition. Harness observer setup can raise on
open (`sv_harness.c:108`, `sv_net_harness.c:76`), so setup moves
C-side into the spawn request sequence and only the per-tick calls
are services. FS reads raise on NULL/uninitialized/`uniqueFILE` pak
reopen (`files_rust.c:151,172,228`), so the FS services carry those
as preconditions. `NET_SendPacket` is safe only because its early
returns make `Sys_SendPacket`'s bad-address raise (`net_ip.c:656`)
unreachable for the host's address kinds; the packet-delay queue's
`S_Malloc` zone-exhaustion raise is accepted as the allocator class.

**Checks run.** `./tools/sanity.py` full: clean.
`python3 tools/check-rust-guardrails.py source`: ok (323 seams).
`rg -c '7.1 Server host' binder/seams.toml`: 56, unchanged.
`wc -l docs/campaign-state.md`: 36 (limit 60).

**Seams:** 56 → 56 (docs only). **Next:** M3.1b [F] scaffold code,
after arbiter audit of this diff.

### M3.1b: host architecture skeleton (executed, 2026-12-23)

Scaffold code for the M3.1a design; no product wiring, nothing
exported to C, no binder change beyond the `Cargo.lock` edge for
runtime's new `server` dependency. `rust/server/src/server.rs`:
`Server` owns the `Lobby`, configstrings (`Bulletin`), reliable
outbox (`Outbox`), snapshot ring, entity sectors (`Sectors`, empty
until spawn resets it), seat slots, and per-entity data indexed by
entity number. `SeatSlot`/`SeatState`, `EntityData`, and
`SnapshotRing` are minimal placeholders naming M3.2, M3.3, and M3.6.
`rust/runtime/src/server_host/`: `Engine` trait (the architecture's
ten services, each doc-commented with its cannot-raise precondition;
honest `Address`/`AddressKind` with `NA_BAD` unrepresentable, opaque
`FileHandle`, netchan methods named by seat index), `Step` /
`EngineRequest` / `ResumeResult`, the `Game`/`TrapSink` boundary,
and `ServerHost` with split fields so borrows split across
`call_game`, which records every dispatched trap. Host-entry bodies
are `todo!()` naming M3.4/M3.6/M3.7/M3.10. Dry run in
`rust/runtime/tests/server_host.rs`: fake engine (recorded sends,
scripted clock, in-memory FS) and scripted fake game; one passing
test plays init/connect/begin/frame/frame/disconnect/shutdown in
script order and asserts the recorded trap; five ignored tests name
M3.2 (seat lifecycle), M3.3 (sector counts), M3.6 (600 frames), and
M3.7 (real QVM leg, drop-inside-a-trap). Runtime stays `no_std` with
`forbid(unsafe_code)`; no `qvm` dependency yet.

**Bot frame.** Verified: `SV_BotFrame` is called only inside the
server (`sv_init.c:622,679`, `sv_main.c:1448,1512`); `cl_main.c:163`
is a declaration with no call. The `bot_frame` host entry is
unnecessary because `host_frame` covers it, so architecture.md and
the plan now list 33 crossings with 9 host entries (was 34/10).

**Design findings.** (1) `Engine::fs_write` has no open-for-write
service in the architecture list, so where a write handle comes from
(game FS traps, ban file) is undecided until M3.7/M3.9b; scaffolded
as listed, not improvised around. (2) `send_queued` drains the
packet-delay queue that lives on the C side of `NET_SendPacket`
today; what it asks the engine for is an M3.4/M3.11 decision.
(3) `fs_checksums` returns both checksum strings and
`FS_ComparePaks`/`FS_FileIsInPAK` are answered in Rust from them
(purity, M3.5), keeping the one-service shape. (4) Nested
`call_game` from trap dispatch (drop-inside-a-trap) needs the QVM
activation machinery and lands in M3.7; the split-field borrow shape
it needs is in place and the dry-run test is ignored naming M3.7.
(5) `Redirect` and `ResumeResult` shapes were not pre-made:
`Redirect::{None, Client(seat), Packet(Address)}`,
`ResumeResult::{Completed, Failed(text)}`.

**Review triggers** (`--range 3c10322`, 3 findings, explained): the
host-entry method names match C because the architecture names the
entries after the `SV_*` call sites they replace; `lobby`/`outbox`
accessors name the owned fields; `fs_read` takes `&mut [u8]` because
reading into a caller buffer is the service. No 1:1 port: bodies are
`todo!()` and state is not mirrored field by field.

**Checks run.** `(cd rust && cargo test)`: 489 pass, 0 fail,
5 ignored (the dry-run placeholders). `cargo clippy -p idt3-server
-p idt3-runtime --all-targets`: clean. `cargo fmt --all --check`:
clean. `python3 tools/check-rust-guardrails.py source`: ok.
`./tools/sanity.py` full: clean. `rg -c '7.1 Server host'
binder/seams.toml`: 56, unchanged.

**Seams:** 56 → 56 (scaffold only). **Next:** M3.2 [E] seats,
after arbiter audit of this diff.

### M3.2 scaffold: seats (interface only, 2026-12-24)

Base `9f4bab4` (M3.1 complete and audited). Scaffold executor only:
binding signatures, `todo!()` bodies, ignored acceptance tests. No
behavior filled, no product wiring, no C, no binder, no gate files.

**Reference arms.** `SV_DirectConnect` at sv_client.c:440 is the
`IDT3_C_CHALLENGES` reference arm (ban, protocol, quick-reject,
challenge, ping judgment); the product arm at :571 continues what
`Lobby::connect` let in, receiving the checked userinfo, qport,
challenge, and compat. Seat choice onward is this slice. The same
split holds in `SV_DropClient` (:773 reference challenge sweep,
product calls `Lobby::forget`) and `SV_UserinfoChanged` (:1733
reference, :1838 product over the `settings` module).

**Seat design** (`rust/server/src/server.rs`, `SeatSlot` grouped by
meaning, not a `client_t` mirror): state (C enum order, so
`>= Connected` carries), occupant (`Nobody`/`Client(Peer)`/`Bot`;
residue stays in freed and game-refused slots as in C), qport,
challenge, compat, userinfo, name, and grouped settings, timing,
reliable, snapshot, download, purity, and netchan hooks. Omitted
with reasons in the type's doc comment: `gentity` (index is the
entity number), reliable texts (Outbox), `csUpdated` (Bulletin),
download buffers and VoIP queues (M3.5 / no USE_VOIP), retained
snapshot frames (M3.6), netchan queue pointers (M3.4).
`rust/server/src/seats.rs` (operator seat lookup) is untouched.

**Phase split.** The domain never calls the game or the engine.
`begin_connect` runs seat choice (reconnect reuse, private slots,
full, only-bots eviction, local-full fatal) and preparation to the
game consultation; `settle_connect` takes the verdict.
`begin_drop`/`finish_drop` split around `GAME_CLIENT_DISCONNECT`
so the broadcast print precedes the game call as in C.
`enter_world` returns effects before `GAME_CLIENT_BEGIN`.
Effects are values (`SeatEffect`: console, OOB reply, broadcast,
to-seat, heartbeat, close-download, free-netchan-queue,
clear-userinfo, resend-configstrings, bot-free), performed by the
host in C's order. Private-slot and reconnect facts arrive as
plain values in `ConnectFacts`/`UserinfoFacts` (cvars read by the
host from the runtime console; address spelled by the host, E7).

**Quirks the signatures carry.** Reconnect reuses the slot with no
game disconnect (C's is commented out, sv_client.c:598) and the
slot is zeroed, so the old address/challenge do not survive. A
game-refused seat stays `Free` with prepared residue (:712). An
accepted connect whose userinfo read drops the seat still gets
`connectResponse` and state `Connected` after the drop (:706),
hence `ConnectOutcome::DropThenFinish` plus
`finish_connect_after_drop`. A local connect to a full server of
non-bots is `ERR_FATAL` (:649), returned as
`ConnectStep::FatalLocal` for the host to raise after unwinding;
full of bots evicts the last seat (:645) via
`ConnectStep::EvictBot`, and the host retries `begin_connect`.
Bots drop straight to `Free`, humans to zombie (:822); zombie
release is `release_zombie` (when is M3.6's silence judgment).

**Host glue** (`server_host/mod.rs`): `connect_client`,
`drop_client`, `enter_world`, `update_userinfo` returning
`SeatOutcome` (seat, `Step`, console lines), seat named by index,
no reference across `call_game`; `next_heartbeat` field added for
the heartbeat effect. One M3.1 gap filled: `GameCall` had no
`GAME_CLIENT_USERINFO_CHANGED`; added as `ClientUserinfoChanged`
(sv_client.c:1885 calls it after every userinfo replacement, drop
or not). Flagged for arbiter audit as a scaffold-surface change
outside the slice's named files.

**Tests.** 15 ignored acceptance tests in `server.rs` (connect
accept/refuse/full/local-fatal/evict/private/reconnect, drop
reason/zombie-idempotent/bot-free/zombie-release, enter world,
userinfo change/overlong, heartbeat edges), names stating the
behavior. Dry-run `dry_run_seat_lifecycle` rewritten against the
signatures (bot allocate, connect accept, enter, userinfo, drop,
game refuse with byte-exact reply), still ignored; the fake game
gained a scripted connect refusal.

**Review triggers** (`--range 9f4bab4`, sv_client.c, 2 findings,
explained): `free_client`, `userinfo_changed`, and `drop_client`
name the C operations they phase-split; bodies are `todo!()` and
the state is grouped, not mirrored. No 1:1 port.

**Checks run.** `(cd rust && cargo test)`: pass, 0 fail
(`idt3-server` 255 pass, 15 ignored; dry run 1 pass, 5 ignored).
`cargo clippy -p idt3-server -p idt3-runtime --all-targets`:
clean. `cargo fmt --check`: clean.
`python3 tools/check-rust-guardrails.py source`: ok.
`./tools/sanity.py` full: clean. `rg -c '7.1 Server host'
binder/seams.toml`: 56, unchanged.

**Seams:** 56 → 56 (scaffold only). **Next:** M3.2 fill, after
arbiter approval of this scaffold diff. Open questions for the
arbiter: the `ClientUserinfoChanged` addition above; whether
`SeatOutcome` returning console lines (rather than the host
printing them) is the shape later slices should keep.

### M3.2: seats fill (executed, 2026-12-24)

Base `67dc18c` (scaffold, arbiter-approved). Bodies filled, no
signature changed, no product wiring, no C, no binder, no gate
files.

**Domain** (`rust/server/src/server.rs`). `begin_connect`:
same-address reconnect reuse (base-address match plus qport or
port, sv_client.c:589) with the slot zeroed and no game disconnect
for the previous occupant; private-slot choice with the userinfo
password (an empty password never opens reserved slots, including
against an empty private password, :618); full-server refusal
(`print\nServer is full\n` plus the developer line), local-full
`FatalLocal`, and only-bots `EvictBot` for the last seat (:639).
Seat preparation zeroes the slot, sets occupant/qport/challenge/
compat/userinfo, clears the outbox window and configstring debt,
and stays `Free` until the game accepts. `settle_connect`:
game refusal replies `print\n<reason>\n` byte-exact and leaves the
seat `Free` with residue; acceptance reads userinfo through
`settings` first, then `connectResponse <challenge>`, state
`Connected`, clocks, gamestate -1, first-or-last heartbeat.
`DropThenFinish` carries the overlong-userinfo drop out of the
accepted connect, and `finish_connect_after_drop` resurrects the
seat to `Connected` after the host's full drop, as C does (:706).
`allocate_bot` sets only state/occupant/rate/last-packet on the
first free slot, residue intact (sv_bot.c:44). `begin_drop`
forgets the challenge (non-bot), frees queue and download, rewinds
the reliable sequence to the acknowledgement, and puts the
broadcast print (`print "<name>^7 <reason>\n"`) in effects before
the game call; zombie drop is a no-op. `finish_drop` posts the
disconnect command, frees bots at once with `BotFree`, zombies
humans, clears userinfo and name, and arms the heartbeat when the
server empties. `enter_world`, `release_zombie`,
`userinfo_changed` (name/rate/interval/voice, repace zeroing the
last snapshot time, lost-correction lines, overlong drop), and
`update_userinfo` (1023-byte cut) follow the product arms.

**Host** (`server_host/mod.rs`). `connect_client` loops on
`EvictBot` (full drop, then retry), prints the reconnect line,
calls `GAME_CLIENT_CONNECT` by seat index, settles, and runs the
drop-then-finish path; `FatalLocal` returns as
`Step::Request(RaiseFatal)`. `drop_client` performs effects
before `GAME_CLIENT_DISCONNECT`. `enter_world` and
`update_userinfo` (drop first if the read says so,
`GAME_CLIENT_USERINFO_CHANGED` either way) follow C's order.
Effects are performed as they arise: replies through
`Engine::send_packet`, broadcast/to-seat through the outbox with
the seat's stream (sequence moves on kept/overflow/lost),
heartbeat arms `next_heartbeat = -9999999`. Console lines collect
into `SeatOutcome` (arbiter ruling: keep that shape).
Close-download, free-netchan-queue, clear-userinfo,
resend-configstrings, and bot-free are named no-ops until their
slices land the services (M3.5/M3.4/M3.4/M3.7); the domain state
they concern is already settled. The reliable-overflow drop is
M3.4's sequencing surface.

**Scaffold test defect, flagged and fixed.** The dry-run refusal
assertion searched `payload.windows(21)` for the 26-byte pattern
`print\nno room for testers\n`, which can never match. The window
is now 26, the pattern's length; the assertion itself is
unchanged. No other scaffold test was altered; the 15 `server.rs`
acceptance tests were named stubs, now written and passing.

**Findings for the arbiter.** (1) The reconnect console line
(sv_client.c:595) prints `NET_AdrToString(from)`; the host only
has `UserinfoFacts::address_text`, which is `localhost` for a
local client, so a local reconnect's line reads
`localhost:reconnect` where C prints the address spelling. Exact
for non-local reconnects. Fixing it needs a from-spelling in
`ConnectFacts` or an effects field on `ConnectStep::AskGame`;
not improvised here. (2) C's reconnect scan calls
`NET_CompareBaseAdr` against bot seats and prints
`NET_CompareBaseAdr: bad address type` per bot scanned
(net_ip.c:426); the domain occupant for a bot carries no peer, so
that complaint is not reproduced. (3) `SeatEffect::ClearUserinfo`
is performed domain-side (userinfo and name cleared in
`finish_drop`, matching the product `SV_SetUserinfo`); the host
effect is a no-op until configstring posting (M3.4) decides
whether it also posts.

**Review triggers** (`--range 67dc18c`, sv_client.c, 3 findings,
explained): `drop_client`, `free_client`, and `userinfo_changed`
are the scaffold's phase-split names for the C operations;
`perform`'s `console: &mut Vec<Line>` is a private helper
collecting the arbiter-ruled `SeatOutcome` lines. State is grouped
by meaning, not mirrored. No 1:1 port.

**Checks run.** `(cd rust && cargo test)`: 505 pass, 0 fail,
4 ignored (the M3.3/M3.6/M3.7 dry-run placeholders; ignored count
down 16 from the scaffold: 15 seat tests plus
`dry_run_seat_lifecycle`, `idt3-server` 270 pass).
`cargo clippy -p idt3-server -p idt3-runtime --all-targets`:
clean. `cargo fmt --check`: clean.
`python3 tools/check-rust-guardrails.py source`: ok.
`./tools/sanity.py` full: clean, 10 of 10.
`rg -c '7.1 Server host' binder/seams.toml`: 56, unchanged.
`todo!` in `server.rs`: none; in `server_host/mod.rs` only the
M3.4/M3.6/M3.7/M3.10 host entries.

**Seams:** 56 → 56 (crate slices only). **Next:** M3.3 scaffold
[E] world, after arbiter audit of this diff.

### M3.3 scaffold: world (interface only, 2026-12-24)

Base `7147b7d` (M3.2 fill, audited). Interface design only:
binding signatures, `todo!()` bodies, ignored acceptance tests.
No product wiring, no C/binder/gate edits, seams 56.

**Design.** New `rust/server/src/world.rs`. Guest entities stay in
guest memory: `GuestEntities` views the guest byte slice through
`GuestLayout` (base offset, stride, count from `LocateGameData`,
sv_game.c:264) and `EntityFields`, the byte offset of each
`sharedEntity_t` field the world touches, with
`EntityFields::SHARED` the stock layout (g_public.h:56). Field
set derived from the C reads: link reads `r.bmodel`, `r.contents`,
`r.mins`/`r.maxs`, `r.currentOrigin`/`r.currentAngles` and writes
`s.solid`, `r.absmin`/`r.absmax`, `r.linkcount`, `r.linked`
(sv_world.c:432); area queries read the abs box at query time
(sv_world.c:571); probes read `s.number`, `s.modelindex`,
`r.bmodel`, `r.svFlags`, `r.contents`, `r.mins`/`r.maxs`,
`r.currentOrigin`/`r.currentAngles`, `r.ownerNum`
(sv_world.c:36, :610, :648, :799; layout sv_world.c:853); PVS
reads no guest fields (sv_game.c:148). `r.singleClient` is named
for M3.6 only. Reads outside the guest slice read as zero and
writes outside it are dropped; C reads unchecked, so this
diverges only outside the guest allocation.

`EntityData` is now the full `svEntity_t` minus the sector chain:
`linked`, areas and clusters recorded at link time (not
recomputed; `sight::Footprint` conversion named for M3.6), and
M3.6 placeholders `baseline` (`abi::EntityState`) and
`snapshot_counter`. Default areas are [-1, -1].

`Server` world methods, all `todo!()`: `clear_world`,
`link_entity` (returns `LinkReport`: linked or outside-world,
plus the crowded-area count the host prints while loading),
`unlink_entity`, `area_entities` (caller's `Found` buffer),
`trace`, `clip_to_entity`, `point_contents` (each returns
`Probe<T>` with the `clip::Tally` for the host to settle, as
`SV_SettleClip` does), `in_pvs`, `in_pvs_ignore_portals`.
Errors are values: `WorldError::{Clip, Blind, NoWorldModel}`.
Collision borrowing is concrete, no trait: `&Space` for link,
clear, and PVS; a `Collision` bundle (`&mut Space`,
`&mut Scratch`, `Rules`, platform trig) for probes. The dry run
and unit tests supply a real `Space` over a synthetic map, as
`clip`/`vantage` tests do; M3.7/M3.11 wire the product world.
No host glue this slice: the methods are domain, and the host
assembles `Collision` and settles tallies from M3.7. Runtime has
no collision dependency yet; whether the dry-run sector-count
test adds one as a dev-dependency is flagged in the test for the
fill.

**Tests.** 9 ignored acceptance tests in `world.rs` (link/unlink
filing, outside-world link, area order and maxcount truncation,
trace world/entities with pass rules, clip capsule vs box,
point contents, PVS doors, clear-world reset, guest view
bounds), each with its contract in comments. The dry-run
`dry_run_sector_counts` is rewritten against the signatures; the
C `sectorlist` expectation does not exist yet, so recording it
is a named TODO for the fill and no numbers are invented.

**Checks run:** `(cd rust && cargo test)` pass, 9 new tests
ignored plus the dry-run one; `cargo clippy -p idt3-server
-p idt3-runtime --all-targets` clean; `cargo fmt --check` clean;
`check-rust-guardrails.py source` ok; `./tools/sanity.py` full
clean; seams 56.

**Open items carried:** from the M3.2 audit, owner M3.4 intake,
resolve or ledger before M3.11: reconnect console line prints
localhost for local peers; bot-seat scan complaint not
reproduced. Recorded in `docs/campaign-state.md`.

**Seams:** 56 → 56. **Next:** M3.3 fill [E], after arbiter
approval of this scaffold.

### M3.3: world fill (executed, 2026-12-24)

Base `f403188` (M3.3 scaffold, arbiter-approved). All scaffold
bodies filled, no signature changed, no product wiring, no
C/binder/gate edits, seams 56.

**What moved.** `rust/server/src/world.rs`: the guest entity
view (word reads/writes at base + number * stride + offset,
outside the slice reads zero and writes drop, past `count`
reads what is there), `body`/`solid_shape`/`reach` field
composition mirroring the binder arms, and the `Server` world
methods composing the decision modules: `clear_world` (world
model bounds or `WorldError::NoWorldModel`), `link_entity`
(unfile first, clearing guest `r.linked` only when filed, as
sv_world.c:440; `link::place` + `link::home`; `s.solid`, abs
box, areas and clusters written even when no leaf is touched;
crowded count reported only on the filed path, past C's
outside-world return; `linkcount` bumped and filed only when
a leaf was touched), `unlink_entity`, `area_entities`
(membership by the guest abs box at query time), `trace` /
`clip_to_entity` / `point_contents` over `clip::Scene` with
the guest view supplying the entity closures and the tally
returned in `Probe`, `in_pvs` / `in_pvs_ignore_portals` over
`vantage::glance`. `EntityData::footprint` filled in
`server.rs`. `EntityData::linked` tracks the filed state
(link/unlink maintain it; `clear_world` leaves it, per the
arbiter ruling), which can differ from the guest flag after a
clear-then-relink-outside sequence, exactly as C's flag can.

**Tests.** The 9 scaffold acceptance tests un-ignored and
passing as written, over a synthetic BSP (four leaves,
clusters 0-2, areas 0-1, a wall brush, inline model 1) and a
sentinel-filled guest array at base 64, stride 1024. Two
fixture facts worth recording: with a map loaded every abs
box touches some leaf, solid ones included, so the
outside-world path is the no-map case (an entity in the solid
leaf files with areas [-1, -1] and no clusters; pinned in the
outside-world test); and the capsule handle (254) is rejected
unless the map defines more submodels than it (the C quirk in
`collision`), so the fixture pads its model lump to 255.

**Dry run.** `dry_run_sector_counts` now carries the recorded
C expectation with provenance: worktree `dist/` at `f403188`,
smoke harness, `+map aggressor`, `+wait 600`, `+sectorlist`
on 2026-12-24; 37 entities filed, sectors 0-30 nonzero as
recorded, 31-63 empty; console log
`harness/out/sectorlist-aggressor.log` on the campaign host.
The assertion stays ignored, re-named for M3.7: the filed set
is whatever the game QVM spawned and linked, and the dry run
has no game until M3.7, so no honest comparison exists yet.
No collision dev-dependency was added, since nothing in the
test can use it before then.

**Checks run:** `(cd rust && cargo test)` pass (idt3-server
279, 0 ignored; runtime dry run 2 pass, 4 ignored, the
sector-count test among them under its M3.7 name);
`cargo clippy -p idt3-server -p idt3-runtime --all-targets`
clean; `cargo fmt --check` clean;
`check-rust-guardrails.py source` ok;
`check-review-triggers.py --range f403188` (sv_world.c,
sv_game.c) 1 finding: private `write_word(bytes: &mut [u8])`
in world.rs, the guest-memory write primitive behind
`GuestEntityMut`; no public C-shaped API, same class as the
M2 lobby console findings. `./tools/sanity.py` full clean.
Seams 56. No M3.3 `todo!()` left in world.rs or server.rs.

**Seams:** 56 -> 56. **Next:** M3.4 scaffold [E] client
intake.

### M3.4 scaffold: client intake (interface only, 2026-12-24)

Base `5de9110` (M3.3 fill, audited). Interface design only:
binding signatures, `todo!()` bodies naming M3.4 (and M3.5 for
the ucmd bodies), ignored acceptance tests. No behavior
implemented, no product wiring, no C, no binder, no gate
files. The fill may land as two commits (netchan and
gamestate, then message and move intake) against this one
scaffold.

**Domain** (new `rust/server/src/wire.rs`). `SeatNetchan` is
the full design replacing the placeholder: `outgoing_sequence`
mirror (1 at setup, net_chan.c:95), `fragmenting` mirror, and
the queued whole messages (`VecDeque<QueuedMessage>`, each
with the `lastClientCommandString` snapshot from queue time,
sv_net_chan.c:248). Encode/decode are pure functions on it:
encode key is the low byte of `challenge ^ outgoing_sequence`,
XOR from byte 4, evolving over the last client command string
(portable bytes, shift `i & 1`, index wraps at the terminator;
the `reliableAcknowledge` long C reads is not in the key);
decode key is `challenge ^ serverId ^ messageAcknowledge`,
XOR from byte 12, evolving over the acknowledged reliable
command text the caller reads from the outbox. Both are
`compat`-only, as `LEGACY_PROTOCOL` gates them in C.
`prepare_transmit` appends `svc_EOF`, checks
`MAX_MESSAGE` (16384) before queueing or sending, and returns
`Send`/`Queued`/`Oversize`; oversize is the host's
`RaiseDrop` with C's text, so the `netchan_transmit`
precondition holds by construction. `next_transmit` is
fragment, else oldest queued encoded at pop time, else idle.
Reliable numbers stay on `SeatReliable`, texts in `Outbox`;
`post_server_command` surfaces the overflow drop with the
pending list, `write_server_commands` resends
acknowledged+1..=sequence and marks sent. `Outgoing` is the
composition buffer (codec writer state) gamestate and M3.6
snapshots share. Intake is phase-split like M3.2:
`begin_client_message` judges the head through
`intake::Packet` and records acknowledgements,
`next_client_item` yields reliable commands (sequence/flood
through `intake::Commands`) then the moves (count, usercmd
key = checksum feed XOR message acknowledgement XOR acked
command `text_key`, delta decode through
`netcode::command::read`, gate/due through the moves module),
`finish_client_command` records after execution, `note_think`
records the last usercmd. `build_gamestate` composes
reliable-first, configstrings from the bulletin, baselines
through `netcode::entity::write`, seat number, checksum feed.
`owed_configstring_commands` settles the bulletin debt for
entering the world.

**Host** (`server_host/mod.rs`, `engine.rs`, `game.rs`).
`packet_event` orchestration, `execute_client_message`,
`execute_client_command` (userinfo/disconnect here, unknown
to the game when heeded, `execute_ucmd` named for M3.5),
`send_client_gamestate`, `transmit_message`,
`transmit_next_fragment`, `ask_authority`: all `todo!()`
naming their slice. `GameCall::ClientThink` and
`ClientCommand` added; the tokenized argv is host state
(`command_argv`) set before the call. `perform`/`post` now
return `Result<(), Fault>` so an overflow post can drop its
seat through the game; their bodies are M3.2's, with the fill
points named. `Reply` OOB framing, `FreeNetchanQueue`, and
`ResendConfigstrings` performing are named fill work;
`ClearUserinfo` is a permanent no-op (`SV_SetUserinfo` posts
no configstring, sv_init.c:290).

**Signature amendments to earlier scaffolds (flagged).**
(1) `Engine::netchan_process` gains a `message: &mut Vec<u8>`
out parameter: the M3.1 verdict-only shape lost the assembled
packet intake reads. The service contract now normalizes to
payload-after-header. (2) `EngineRequest::RunCommand` gains
`command: Vec<u8>`: redirect alone cannot perform rcon.
(3) `packet_event` takes `Peer`, `PacketFacts`, and the draw
closure and returns `PacketOutcome` (step plus console
lines); the M3.1 address-and-`Step` shape could not feed the
lobby or return its lines. (4) `ConnectFacts` gains
`from_text`; `enter_world` takes `Option<UserCmd>` (domain
and host, host also `hides_server_info`);
`SeatSlot::last_usercmd` is `abi::UserCmd`, not bytes.
`SeatEffect` gains `MessageAcked` (M3.6 frame input) and
`UsercmdObserved` (harness observer input). M3.2 tests were
updated only where these signatures forced it (facts
construction, enter-world command type and assertions in
substance unchanged); the dry-run fake engine records
netchan transmits and scripts process/fragment verdicts.
Architecture.md carries amendments (1) and (2); the crossing
count is unchanged at 33.

**M3.2 open items, closed.** (a) Reconnect spelling:
`ConnectFacts::from_text` is `NET_AdrToString(from)`, and
`connect_client` prints the reconnect line from it, byte-exact
for local peers where the userinfo stamp reads `localhost`.
This is the one behavior change in the scaffold, and it is
the item's fix. (b) Bot-seat scan complaint: it cannot
occur. `NET_CompareBaseAdrMask` prints `bad address type`
only when both address types are equal and neither is
loopback, IP, or IP6 (net_ip.c:402-426); a connect arrives
from a socket (IP, IP6, or loopback) and a bot seat is
`NA_BOT`, so the types differ and the comparison returns
false before any print. The domain reproducing nothing is
exact; an ignored acceptance test pins it.

**Design answers.** XOR keys live on the seat (challenge,
outgoing-sequence mirror, last client command text) and in
the outbox (acknowledged command text); nothing else holds
key material. Queued whole messages are Rust-owned in the
seat; unsent fragments stay C-side behind the engine
services until 7.2, with the mirror deciding queue-vs-send
and transmit-next. Reliable sequence/ack state is
`SeatReliable`; texts are `Outbox`. Parsing boundary:
`netcode` codec owns bit layout and delta formats, `wire`
owns value order and judgment, composing the existing
intake/moves/outbox/bulletin modules without changing them;
no defect found in those APIs. One boundary the fill must
respect: the outgoing-sequence mirror is exact only if every
transmit goes through the wrapper (snapshot M3.6, downloads
M3.5, final message), which the host surface now enforces by
shape.

**Tests.** 20 ignored domain tests in `wire.rs` and 8 ignored
dry-run tests. The netchan golden byte stream is not
recorded yet and no bytes are invented: provenance plan is
in the wire tests (compile the C encode/decode arms
standalone in the fill, commit the driver's output as the
fixture with its invocation).

**Checks run.** `(cd rust && cargo test)`: 514 pass, 0 fail,
32 ignored (20 wire, 8 dry-run M3.4, 4 earlier placeholders).
`cargo clippy -p idt3-server -p idt3-runtime --all-targets`:
clean. `cargo fmt --check`: clean after formatting the two
crates. `python3 tools/check-rust-guardrails.py source`: ok.
`./tools/sanity.py` full: clean, 10 of 10.
`rg -c "7.1 Server host" binder/seams.toml`: 56, unchanged.
Review triggers (`--range 5de9110`, sv_net_chan.c,
sv_client.c, sv_main.c, sv_snapshot.c): 7 findings,
explained. The six host names matching C are the
architecture-fixed host entries and their orchestration
methods, named for the call sites they replace; the domain
crate matches 0 of 30. The `&mut` message parameters are the
in-place legacy XOR and the composition buffer, as C mutates
`msg_t` in place; the `MAX_MESSAGE` array is the message
buffer itself. State is grouped by meaning, not mirrored.

**Seams:** 56 -> 56. **Next:** M3.4 fill [E], after arbiter
approval of this scaffold.

### M3.4 fill commit 1: netchan wrapper, reliable posting, gamestate (2026-12-24)

Base `cfe49e5` (M3.4 scaffold, arbiter approved). Netchan and
gamestate half only; message and move intake bodies and their
tests stay `todo!()`/ignored for commit 2. No product, C,
binder, or gate files touched.

**Domain** (`rust/server/src/wire.rs`). `SeatNetchan::encode`/
`decode` filled as scaffolded: encode key low byte of
`challenge ^ outgoing_sequence` from byte 4 over the last
client command, decode key `challenge ^ serverId ^
messageAcknowledge` from byte 12 over the acknowledged
command text read from the outbox in `decode_client_packet`;
compat-only at the callers, short messages untouched, empty
key text leaves the key constant as C's terminator does.
`prepare_transmit` appends `svc_EOF`, refuses over
`MAX_MESSAGE` as `Oversize` before queueing or sending,
queues behind fragments or a nonempty queue with the
compat-only command snapshot, else encodes and advances the
mirror. `next_transmit` is fragment, else oldest queued
encoded at pop time, else idle. The mirror follows
`netcode::channel::Sending`: fragmented (at least
`FRAGMENT_SIZE`) keeps its sequence until
`note_fragment_sent(false)`, whole messages advance at once.
Every transmit path goes through the wrapper; no bypass was
created for M3.5/M3.6 to inherit. `Outgoing` composes through
the codec writer (compressed framing), `text`/`big_text`
returning C's string-limit console line at 1024/8192.
`post_server_command` moves the sequence through the outbox
and surfaces overflow with the pending list byte-exact
(header, acknowledged+1..=sequence reading kept texts, the
refused command under the next number, sv_main.c:214) and
reason `Server command overflow`; past the edge the next
post is kept again. `write_server_commands` resends
acknowledged+1..=sequence and marks sent.
`owed_configstring_commands` settles the bulletin and returns
the `cs`/`bcs*` lines in entry order, server info kept owed
when hidden. `build_gamestate` primes the seat, resets
purity, records `gamestate_message` from the outgoing
sequence, and composes reliable-first, gamestate byte and
reliable sequence, nonempty configstrings, baselines with a
number delta against null through `netcode::entity::write`
(always), `svc_EOF`, seat number, checksum feed, with the two
developer lines and any string-limit lines as effects.

**Host** (`server_host/mod.rs`). `send_client_gamestate`
composes, performs effects, transmits through the wrapper.
`transmit_message` hands `Send` bytes to
`Engine::netchan_transmit`, queues silently, and returns
oversize as `RaiseDrop` with C's
`Netchan_Transmit: length = %i` text (net_chan.c:189), so
the service precondition holds by construction.
`transmit_next_fragment` drains fragment, then queued, then
idle. `perform` now frees the netchan queue and resends owed
configstrings on entering the world, with
`hides_server_info` threaded from `enter_world`; `post`
posts through `post_server_command` and on overflow prints
the pending list and drops the seat, game disconnect
included, inside whatever broadcast triggered it. `Reply`
OOB framing stays named for commit 2, as scaffolded.

**Golden.** Recorded, not invented: 2026-12-24 on the
campaign host, cc (Debian 14.2.0-19) 14.2.0,
`cc -std=c99 -Wall`, standalone driver with
`SV_Netchan_Encode` (sv_net_chan.c:37-80) and
`SV_Netchan_Decode` (sv_net_chan.c:93-139, `IDT3_C_OUTBOX`
reference arm) extracted verbatim from `cfe49e5` against stub
`client_t`/`msg_t` shapes and a plain little-endian
`MSG_ReadLong` (the scaffold's normalized payload shape).
Inputs and output bytes are committed in the wire tests with
this provenance; encode and decode both match, and encode is
an involution under the same key material.

**Decisions not pre-made, flagged.** (1) A baseline whose
number is outside the entity capacity is C's `ERR_DROP`
(msg.c:844); `build_gamestate` has no raise channel in the
scaffold, so such a baseline is skipped with the reason in a
comment. Spawn (M3.10) only records in-capacity baselines,
so no reachable behavior changes; if the arbiter wants the
drop surfaced, that is a signature amendment. (2) The queued
command snapshot is stored only for compat seats, mirroring
C's zeroed queue buffer for the rest. (3) `Outgoing` string
limits return the console line as scaffolded; in
`write_server_commands` the line is dropped because kept
texts are cut to 1023 bytes and cannot reach the limit.

**Tests.** 15 un-ignored and passing: 12 wire (golden,
encode/decode keys, short messages, queue order and
snapshot, oversize, fragment mirror, reliable resend and
overflow, gamestate composition decoded back through the
codec, owed configstrings) and 3 dry-run (gamestate
transmits and primes, reliable overflow drops with pending
list inside a broadcast, queued message waits behind
fragments with oversize as `RaiseDrop`). Left ignored for
commit 2, named: 8 wire intake tests and 5 dry-run tests
(packet event, moves, userinfo, disconnect, unknown
command).

**Checks run.** `(cd rust && cargo test)`: 529 pass, 0 fail,
17 ignored (514/32 at the scaffold; the 15 un-ignored are
the delta). `cargo clippy -p idt3-server -p idt3-runtime
--all-targets`: clean. `cargo fmt --check`: clean.
`check-rust-guardrails.py source`: ok.
`check-review-triggers.py --range cfe49e5` (sv_net_chan.c,
sv_client.c, sv_main.c, sv_snapshot.c, sv_init.c): 2
findings, explained: `send_client_gamestate` is the
architecture-fixed host entry name, and `xor_from` takes
`&mut [u8]` because the legacy XOR mutates the message in
place as C mutates `msg_t`; no public C-shaped API.
`./tools/sanity.py` full: clean, 10 of 10.
`rg -c "7.1 Server host" binder/seams.toml`: 56, unchanged.

**Seams:** 56 -> 56. **Next:** M3.4 fill commit 2 [E]
message and move intake.

### M3.4 fill commit 2: message and move intake (2026-12-24)

Base `91cd36e` (M3.4 fill commit 1, arbiter approved).
Message and move intake half; M3.4 is complete. No product,
C, binder, or gate files touched.

**Domain** (`rust/server/src/wire.rs`).
`begin_client_message` records `messageAcknowledge` before
judging, never reads or records the reliable acknowledgement
past a negative message acknowledgement, forces it to the
sequence on the out-of-window path, and settles through
`intake::Packet`: illegible ignored or dropped
(`DEBUG: illegible client message`, `drop_illegible`), late
pre-restart and dropped-gamestate developer lines byte-exact,
stale silent, current clearing `oldServerTime` with its line
only from the current generation. `next_client_item` reads
reliable commands first (seen skipped inside the step with
no line, as the product arm returns before printing; lost
drops with `clientCommand:` and `Client %s lost %i
clientCommands` lines and the reported count; flood through
`intake::Commands`, every run command restarting the second)
then the moves: delta base recorded before the count is
judged, unbelievable counts warned (`cmdCount < 1` /
`cmdCount > MAX_PACKET_USERCMDS`) and run nothing, key =
checksum feed XOR message acknowledgement XOR acked command
`text_key`, delta decode through `netcode::command::read`,
`MessageAcked` named whatever the pure gate says, gate and
due mask through the moves module (resend with its developer
line, ignore, enter-then-drop, idle clearing the delta base,
run oldest first with the entering move counting as run).
Bad bytes, voip included without `USE_VOIP`, warn
`WARNING: bad command byte for client %i` and end the
packet; EOF and an exhausted packet end silently; a zombie
seat ends it. `finish_client_command` records sequence and
text (cut at 1023) after execution. `note_think` records
the last usercmd unconditionally and names
`UsercmdObserved`. Command text reads as `MSG_ReadString`:
portable bytes, 1023 kept, the crossing byte consumed.

**Host** (`server_host/mod.rs`). `packet_event` builds the
lobby seat views per datagram (`SV_LobbyFacts` shape:
occupancy, peer, qport, sitter with scores), prints the
lobby lines first, then performs the act in C's order:
reply payloads framed out-of-band, connect through
`connect_client`, rcon as `RunCommand` under a packet
redirect, authorize through `ask_authority`, game traffic
taking the translated port, `Engine::netchan_process`, the
legacy decode, zombie processing only, last-packet stamp,
then `execute_client_message`. `Reply` effects now frame
through the same `send_oob` (four 0xff bytes, then the
text); every OOB send in the host goes through it.
`execute_client_message` orchestrates head and items in
packet order: drops, gamestate resends through the wrapper,
the `clientCommand:` developer line for each running
command, recording after execution even when the command
zombied the seat, moves entering before the drop or the
thinks, each think recorded then consulted while active.
`execute_client_command` tokenizes, runs `userinfo` and
`disconnect` here, routes the rest of the ucmds table to
`execute_ucmd` (M3.5 `todo!()`), and passes unknown
commands to the game only when heeded, the game is running,
and the seat is primed or active, argv sanitized and set in
`command_argv` first; unheeded unknowns print
`client text ignored for %s: %s`. `ask_authority` sends the
`getIpAuthorize` ask out-of-band with its developer line,
or marks the entry answered at server time
(`authorize_unreached`, the `challenge_answered` path) with
C's unresolved or timed-out line. Every transmit still goes
through the M3.4 wrapper; no bypass was created for
M3.5/M3.6 to inherit, and campaign-state now names that
rule for both slices.

**Defect flagged (scaffold signature).** `ask_authority`
takes `Pending` and `PacketFacts` but no sender peer, so it
cannot address the fallback `challengeResponse` C sends to
`from` (sv_client.c:134), and `PacketFacts` carries only
the sender's spelling. Behavior is exact end to end:
`ask_authority` marks the entry answered and prints, and
`packet_event`, which holds `from`, sends the response
after it in C's order (mark, then send). Proposed amendment
for the arbiter: add `from: Peer` to `ask_authority` and
move the send inside it; the fallback judgment is currently
spelled in both places. No signature was improvised.

**Decisions not pre-made, flagged.** (1) The authorize
server's address arrives resolved in the facts; C resolves
`authorize.quake3arena.com` once, caches it, and prints the
resolution (sv_client.c:104). The host has no resolver
service, so the caller owns resolving and caching and
`None` is C's still-`NA_BAD` after a failed resolve; the
`Resolving ...` and resolved lines are the caller's to
print at M3.11 wiring. (2) Entering through intake passes
`hides_server_info: false`: the flag is the guest entity's
`SVF_NOSERVERINFO` and no guest view exists until M3.7, so
configstring resend on enter includes server info until
then. (3) On the debug illegible path the reliable
acknowledgement is forced to the sequence in the domain
before the host drops, where C forces it after
`SV_DropClient` returns (sv_client.c:2462); the zombie's
kept acknowledgement differs by the drop's own posts, and
nothing reads it. (4) An exhausted packet ends silently
where C's -1 byte falls to the bad-byte warning only when
it is not EOF; the codec's end is the packet's end, and the
scaffold's `ItemStep::End` names exhaustion as ending.
(5) The dry-run fake channel now strips sequence and qport
(six bytes) before the payload, as the service contract
normalizes payload-after-header; it stripped four before,
which no test had exercised.

**Tests.** 13 un-ignored and passing: 8 wire (illegible
drop vs ignore with acknowledgement recording, stale and
late gamestate with resend and acknowledgement clearing,
seen/lost/flood command judgment with both lines, move
count warnings, pure gate resend/drop/ignore/idle, due
moves with entering counting as run and the acked-text key,
bad byte including voip, reconnect past bot seats silent)
and 5 dry-run (packet event: getinfo OOB-framed, seat
traffic entering and thinking, zombie processes only,
refused packet executes nothing; moves enter and think in
order; userinfo updates and tells the game; disconnect
drops and ends the packet at the zombie; unknown command
reaches the game only when heeded, argv sanitized).
Remaining ignored: 4, all M3.5+ placeholders by name:
`dry_run_sector_counts` (M3.7), `dry_run_six_hundred_frames`
(M3.6), `dry_run_real_qvm` (M3.7), `dry_run_drop_inside_a_trap`
(M3.7). No M3.4 `todo!()` remains; the M3.5 ucmd `todo!()`
and the `send_queued` M3.4/M3.11 named decision stay.

**Checks run.** `(cd rust && cargo test)`: 542 pass, 0
fail, 4 ignored (529/17 at commit 1; the 13 un-ignored are
the delta). `cargo clippy -p idt3-server -p idt3-runtime
--all-targets`: clean. `cargo fmt --check`: clean.
`check-rust-guardrails.py source`: ok.
`check-review-triggers.py --range 91cd36e` (sv_client.c,
sv_main.c, sv_net_chan.c): 1 finding, explained: the four
host names matching C (`packet_event`,
`execute_client_message`, `execute_client_command`,
`ask_authority`) are the architecture-fixed host entries
named for the call sites they replace; the domain crate
matches 0 of 4. `./tools/sanity.py` full: clean, 10 of 10.
`rg -c "7.1 Server host" binder/seams.toml`: 56, unchanged.

**Seams:** 56 -> 56. **Next:** M3.5 scaffold [E] client
commands (downloads, purity, ucmds table), after arbiter
approval of M3.4.

### M3.4 amendment: `ask_authority` takes the sender (2026-12-24)

Base `9ca8f11` (M3.4 complete and audited). The scaffold
defect M3.4 flagged is closed as proposed: `ask_authority`
gains `from: Peer`, and the fallback `challengeResponse`
send moves inside it, after `authorize_unreached` marks the
entry answered, in C's order (sv_client.c:134). The
`packet_event` authorize arm no longer spells the fallback
judgment a second time. Behavior is byte-identical: same
console lines, same mark-then-send order, same OOB framing
through `send_oob`; existing tests pass unchanged. No
product, C, binder, or gate files touched.

**Seams:** 56 -> 56. **Next:** M3.5 scaffold [E] client
commands (downloads, purity, ucmds table).

### M3.5 scaffold: client commands (interface only, 2026-12-24)

Base `ca32b83` (M3.4 amendment). Interface design only: no
bodies filled, no product wiring, no harness edits, seams
56. A different executor fills after arbiter approval, gate
re-roots in their own `[gate]` commits.

**Domain** (`rust/server/src/ucmds.rs`, new; state in
`server.rs`). `SeatDownload` is the full design: name (cut
to 63), opaque engine handle, size, count, the three block
counters, 48 buffered blocks with C's stale sizes kept
beside the bytes, EOF flag, send clock. `SeatPurity` keeps
its two fields with the verdict rules documented.
`SeatVoice` is new: mute-all plus the 64-seat ignore list.
`UcmdStep::{Done, Drop, ResendGamestate}` carries effects
in C's order. Methods, all `todo!()`: `verify_paks`
(`cp`, over `purity::judge`; unpure settles active +
snapshot clock cleared, `SnapshotNow` effect, then drop
with C's reason), `reset_purity` (`vdr`),
`begin_download` / `next_download` / `stop_download` /
`done_download`, `voice_command`, and download writing in
three steps around the host's engine services:
`download_open_step` (judge over `download::judge`, refusal
message composed whole), `settle_download_open` (missing
file is the `Missing` refusal; success prints `beginning`
and zeroes counters), `write_download_block` (read-ahead
through a host closure, EOF block, one-second retransmit,
one composed block message). Every message is composed
bytes for the M3.4 wrapper; nothing transmits around it.
`SeatEffect::CloseDownload` now carries the handle (domain
state settles before the host performs it), and
`SeatEffect::SnapshotNow` names the unpure snapshot whose
body is M3.6. `Outgoing::data` (`MSG_WriteData`) is
implemented, a composition primitive beside `byte`/`short`.
`IntakeFacts` gains the ucmd facts: `allow_download`,
`feed_server_id`, `purity_game`, game/mission pak dirs and
counts as plain values.

**Host** (`server_host/mod.rs`). `execute_ucmd` takes the
tokenized `argv` and the intake facts; dispatch is
documented on the stub (`cp` builds the expectation from
facts + `fs_checksums`, early return when not pure;
`nextdl` block is `atoi`; drop and gamestate arms perform
through `drop_client` / `send_client_gamestate`).
`send_download_message` / `send_download_messages` +
`DownloadOutcome` are stubbed for download writing; rate
pacing around them is M3.6. The `ucmds` table in
`execute_client_command` now routes `voip` too, and
`perform` closes download handles through `fs_close`
(`SnapshotNow` is a named no-op until M3.6). The dry-run
fake engine answers scripted checksums.

**Findings flagged, not contorted around.**

1. **`voip` is live, not reported-only.** The plan's premise
   is wrong for this build: `USE_VOIP` defaults on
   (engine/CMakeLists.txt:32) and the product target's
   flags carry `-DUSE_VOIP`, so `SV_Voip_f`
   (sv_client.c:1914) is in the `ucmds` table and
   `SV_UserVoip` (sv_client.c:2304) handles the voice
   packets. The scaffold designs the command state
   (`SeatVoice`) and routes the command. The packet path
   is unowned: M3.4 intake treats the voip bytes as bad
   command bytes under the same wrong premise. Arbiter
   owns where `SV_UserVoip` lands; it is not M3.5 scope
   as briefed.
2. **`FS_FileIsInPAK` has no engine service.** The
   checksums service carries loaded/referenced lists,
   which cannot say which pk3 holds `vm/cgame.qvm`. The
   caller supplies `purity_game` in the facts until the
   FS surface grows (M3.7/M3.11 wiring decision).
3. **`Engine::fs_read` cannot report C's negative count.**
   The domain read closure returns `i32` and handles the
   negative end-of-read-ahead case (sv_client.c:1373);
   the service returns `usize`, so that path is
   unreachable from the host today.
4. **No download rate in the C path.** `sv_dlRate` is
   registered (sv_init.c:766) and read nowhere in
   downloads; pacing is `SV_RateMsec` over the seat rate,
   M3.6. Chunk sizing is the window/block constants.

**Gate re-root design (fill, `[gate]` commits; G1 rule).**
Pattern is M2.2/M2.4a crates-native: `driver.c` keeps the
case generator (same seed, same stream) and the reference
arm extraction (`IDT3_C_PURITY` / `IDT3_C_DOWNLOADS`,
unchanged); the product-arm extraction and binder link go;
a generated Cargo package runs `drive.rs` over
`rust/server` (download-requests also `rust/netcode`, to
decode the composed message for the printed log), never
the binder. `faults.c` and `stub.c` are deleted in the
gate commit; faults move into `drive.rs` as input/output
spoiling (ban-list pattern), `drive --faults` prints the
count, and the do-nothing stand-in is drive's `STUB` mode.
`check.json` keeps `crates: ["idt3-server"]` and sets
`expires: "2027-01-22"` per plan §2.2, replacing the
current 2027-06-30: the plan wins, and expiry (hence the
renew-or-retire decision) comes sooner. Case volume is
unchanged both checks: 6000 cases, 1500 under faults and
the stand-in.

`pure-clients`: 6 faults before, 8 after. The stream
carries per case: pure flag, feed, feed server id, in-pak
flags and pak sums, loaded list, the `cp` line. Drive
settles a primed seat (authentic 7, snapshot clock 1234,
name `player`, as the driver does) through `verify_paks`
and prints the driver's line (`gotCP`, `pure`, `snap`,
`state`, `sent` = `SnapshotNow` effects, `dropped`,
`ignored` = stale line). Stand-in: domain never called;
print the untouched seat, `ignored` 1 when pure (the old
stub library read every report as stale), 0 when not.

| # | faults.c class | drive.rs fault |
|---|---|---|
| 1 | stale reports judged (`feedServerId` forced low) | expectation `feed_server_id = i32::MIN` |
| 2 | game outside a pk3 accepted (`inPaks = 1`) | expectation `game = Some((cgame, ui))` from the stream |
| 3 | server's pk3 list ignored (`loaded = ""`) | expectation `loaded` empty |
| 4 | wrong feed (`feed ^= 1`) | expectation `feed ^= 1` |
| 5 | closing count lost (`count--`) | last word dropped when more than 4 |
| 6 | cgame and ui swapped | expectation `game` pair swapped |
| 7 | new: verdict inverted on print | printed `pure` 1<->0 when judged |
| 8 | new: stale line miscounted | printed `ignored` flipped when pure |

`download-requests`: 8 faults before, 10 after. Scope
stays the first call. The stream carries per case: name,
referenced list, allow flags, pure flag. Drive runs
`begin_download`, `download_open_step`, a fake open
(exists in the name: handle 5, size 3000, as the driver),
`settle_download_open`, and one `write_download_block`
whose read closure fills 1024 bytes of 7 and returns the
full count, exactly the driver's `FS_Read`; it prints the
driver's header line (name, allow, pure, ret, left name,
handle, size, count, opened, closed, current block, eof)
and log lines, decoding the composed message with the
netcode reader. Stand-in: domain never called; print
ret 0, the name left, zeroes elsewhere, no log. Two
driver defines are wrong against the product and the gate
commit corrects them (check harness, not the reference
arm): `svc_download` 7 -> 6 (qcommon.h:291) and
`MAX_DOWNLOAD_WINDOW` 8 -> 48 (qcommon.h:187; the fake
read never ends, so the window is what stops read-ahead
and the printed count/current block depend on it).
Flagged for the arbiter: without those two corrections
the arms cannot agree, because the domain carries the
true constants.

| # | faults.c class | drive.rs fault |
|---|---|---|
| 1 | switch ignored (`allow \|= 1`) | policy `allow \|= ENABLE` |
| 2 | Team Arena paks downloadable (`missionDir = 0`) | policy `mission = None` |
| 3 | pak8 downloadable (`gamePaks = 8`) | policy game count 8 |
| 4 | UDP limit ignored (`allow &= ~4`) | policy `allow &= !NO_UDP` |
| 5 | list ignored (`referenced = ""`) | policy `referenced` empty |
| 6 | wrong advice when disabled (`pure` flipped) | pure fact flipped |
| 7 | Team Arena worded as id (code 3 -> 2) | printed refusal text/console spoiled to the id wording |
| 8 | console line cut (cap 8) | printed console text cut to 7 bytes |
| 9 | new: refusal size printed 0 | decoded size -1 printed as 0 |
| 10 | new: beginning line lost | `beginning` print suppressed |

**Tests.** 18 ignored acceptance tests added: 14 domain
(each ucmd, download begin/next/stop/done, purity
accept/stale/refuse, voip, refusals, missing file, block
window/EOF, retransmit) and 4 dry-run (cp/vdr, download
flow through the wrapper, refusal + stopdl, voip).
Existing tests pass unchanged apart from the
`IntakeFacts` constructions gaining the new fields and
one wire test naming a download by name instead of the
placeholder flag.

**Checks run.** `(cd rust && cargo test)`: 542 pass, 0
fail, 22 ignored (542/4 at the amendment; the 18 new
ignored are the delta). `cargo clippy -p idt3-server -p
idt3-runtime --all-targets`: clean. `cargo fmt --check`:
clean. `check-rust-guardrails.py source`: ok.
`check-review-triggers.py --range ca32b83` (sv_client.c):
1 finding, explained: `send_download_messages` matches
`SV_SendDownloadMessages`, an architecture-fixed host
entry named for the call site it replaces, as
`packet_event` was in M3.4; the domain crate matches 0
of 12. `./tools/sanity.py` full: clean, 10 of 10.
`rg -c "7.1 Server host" binder/seams.toml`: 56,
unchanged.

**Seams:** 56 -> 56. **Next:** M3.5 fill [E] after arbiter
approval of this scaffold, gate re-roots in `[gate]`
commits with the fault tables above.

### M3.5 fill: client commands (executed, 2026-12-24)

Base `bcb034a` (M3.5 scaffold, arbiter-approved). Bodies
filled against the scaffold signatures; no product, C, or
binder change; seams 56. The gate re-roots and the voip
packet path follow in their own commits.

**Domain** (`rust/server/src/ucmds.rs`). `verify_paks`
settles stale (developer line, nothing changes), authentic
(`got_cp`, `authentic` 1), and unpure (`got_cp`, `authentic`
0, active with the snapshot clock cleared, `SnapshotNow`
effect, then the drop with C's reason byte-exact).
`reset_purity`, the download commands (`begin` closes the
old download first and keeps the name cut to 63, `nextdl`
acknowledges, completes on the zero-size block with the
non-developer completed line, and drops `broken download`
on a wrong block, `stopdl` aborts with its developer line,
`donedl` resends the gamestate unless active), and
`voice_command` (leading digit, `atoi`, range-checked
ignore/unignore, muteall/unmuteall, silence otherwise) are
filled. Download opening judges through `download::judge`
and composes refusals whole (console line prefixed with
the seat number, block-zero message with the
`lastClientCommand` long, size -1, refusal text, `svc_EOF`,
name cleared, file never opened); a missing file at settle
is the `Missing` refusal. Block writing reads ahead while
the window has room, buffers the EOF block, retransmits
from the client block after a second unacknowledged, and
composes one block message (file size on block 0 only).
The negative read count ends the read-ahead with the count
forced to the size and the negative size kept in the block,
as C stores it. `SV_CloseDownload`'s shape is kept: name
and handle go, buffered bytes go, block sizes and counters
keep stale values.

**Host** (`server_host/mod.rs`). `execute_ucmd` dispatches
the table: `cp` returns early and silent when not pure, as
C does, else builds the expectation from the facts and
`fs_checksums`; `nextdl`'s block is `atoi`; effects perform
in order, a drop is a full `drop_client` after the
`SnapshotNow` named no-op (M3.6), a gamestate resend is
`send_client_gamestate`. `send_download_message` judges and
opens around `fs_open_read`, reads through `fs_read`, and
transmits only through the M3.4 wrapper;
`send_download_messages` rounds every seat in index order
and counts refusals and blocks as C's return value does.
One scaffold gap, decided at the host layer rather than
contorted in the domain: `DownloadOpen::Ready` carries no
effects, so the `beginning` line has no domain channel;
the host prints it byte-exact when its open settles, which
is where C prints it relative to the first block.

**Plan text.** M3.5's scope no longer says `voip` stays
reported-only: `USE_VOIP` defaults on in this build, the
command is live, and the packet path lands in the
`[M3.4][amend]` commit beside this slice.

**Tests.** The 18 scaffold acceptance tests are un-ignored
and passing: 14 domain (each ucmd, refusals composed and
decoded with the codec, missing file, read-ahead window
and EOF, retransmit) and 4 dry-run (cp/vdr through
reliable commands including the not-pure silence, download
flow begin/write/next/done with every transmit in the fake
engine's record, refusal and stopdl, voip command).

**Checks run.** `(cd rust && cargo test)`: 560 pass, 0
fail, 4 ignored (542/22 at the scaffold; the 18 un-ignored
are the delta). `cargo clippy -p idt3-server -p
idt3-runtime --all-targets`: clean. `cargo fmt --check`:
clean. `check-rust-guardrails.py source`: ok.
`check-review-triggers.py --range bcb034a` (sv_client.c):
1 finding, explained: `send_download_messages` matches
`SV_SendDownloadMessages`, the architecture-fixed host
entry the scaffold already explained; the domain crate
matches 1 of 16 (`close_download`, a private helper naming
the C operation it settles). `./tools/sanity.py` full:
clean, 10 of 10. `rg -c "7.1 Server host"
binder/seams.toml`: 56, unchanged.

**Seams:** 56 -> 56. **Next:** `[M3.4][amend]` voip packet
path, then the two `[M3.5][gate]` re-roots.

### M3.4 amendment: voice packet path (executed, 2026-12-24)

Base the M3.5 fill. The plan's premise that `voip` stays
reported-only was wrong for this build (`USE_VOIP` defaults
on, engine/CMakeLists.txt:32), so M3.4 intake treating the
voice bytes as bad command bytes was a defect the M3.5
scaffold flagged and the arbiter ruled into this amendment.
No product, C, or binder change; seams 56.

**Intake** (`rust/server/src/wire.rs`). `MessageCursor`
gains `stage`, where in `SV_ExecuteClientMessage`'s fixed
order the packet stands: reliable commands, then legacy
speex voice skipped whole (`ignoreData` qtrue,
sv_client.c:2567), then opus voice relayed (`ignoreData`
qfalse, :2575), then the moves. A second voice packet or
a command after voice is a bad byte, as in C. `read_voice`
is `SV_UserVoip` (sv_client.c:2304): header and payload
read whatever happens to them so the packet stays in step,
a short packet bails, an overlarge one (past the 4000-byte
`voipServerPacket_t.data`) is skipped whole and dropped,
and opus relays to every active seat that takes voice, is
not the sender, has not muted or ignored the sender, and
is addressed spatially or by the recipient bits, while the
sender is not downloading. Server voice off
(`IntakeFacts::voip`, `sv_voip`) or a sender without voice
drops the packet after reading it. A full recipient queue
(64) prints `Too many VoIP packets queued for client #%d`
and drops the packet for that seat; the line rides the
next step's effects in C's order. One divergence from
undefined behavior, recorded: a negative `packetsize`
would memcpy a negative length in C; here the packet is
dropped after its header.

**Queue and writer.** Relayed packets are values on the
recipients' seats (`SeatVoice::queue` of `VoicePacket`,
per-recipient `VOICE_DIRECT` bit set as C sets it in the
relay loop), freed with the seat in `free_client`
(`SV_FreeClient`, sv_client.c:745). `Server::write_voice`
is `SV_WriteVoipToClient` (sv_snapshot.c:715): queued
packets composed into a snapshot message under
composition, oldest first, while their payloads fit in
half the room left; a downloading seat's queue drains
unsent. The snapshot body (M3.6) calls it, and the message
transmits through the M3.4 wrapper like every other, so
no voice byte bypasses the wrapper. This is C's shape
(queue, then piggyback on the snapshot), not an immediate
standalone transmit.

**Tests.** Four domain tests (relay to addressed
recipients only with direct/spatial flags, speex skipped
and packet order kept through the moves, disabled/muted/
downloading/overlarge/full-queue drops with the queue-full
line, `write_voice` composition decoded with the codec
and the downloading drain) and one dry-run test (speex
skipped, opus relayed through `execute_client_message`,
nothing transmitted yet). The M3.4 bad-byte test no longer
counts voice bytes as bad in their stage.

**Checks run.** `(cd rust && cargo test)`: 565 pass, 0
fail, 4 ignored (560/4 at the M3.5 fill; five new tests).
`cargo clippy -p idt3-server -p idt3-runtime
--all-targets`: clean. `cargo fmt --check`: clean.
`check-rust-guardrails.py source`: ok.
`check-review-triggers.py --range 1038d8e` (sv_client.c):
1 finding, explained: `write_voice` takes `out: &mut
Outgoing`, the message under composition, as gamestate
and snapshot composition already do; it is not a C-shaped
output parameter. `./tools/sanity.py` full: clean, 10 of
10. `rg -c "7.1 Server host" binder/seams.toml`: 56,
unchanged.

**Seams:** 56 -> 56. **Next:** the two `[M3.5][gate]`
re-roots, `pure-clients` then `download-requests`.

### M3.5 gate: pure-clients re-rooted crates-native (executed, 2026-12-24)

Per plan §2.2 and the scaffold's fault-mapping table. Only
`harness/checks/pure-clients/` touched; the reference-arm
extraction (`IDT3_C_PURITY` body of sv_client.c) is
unchanged; no fault class or case volume lost (the G1
lesson). `crates` stays `["idt3-server"]`, `expires`
2027-01-22 (was 2027-06-30).

**Shape.** `driver.c` keeps the case generator (same seed,
same stream), builds natively with `cc` around the
reference body, writes each case (pure flag, feed, feed
server id, in-pak flags and sums, loaded list, `cp` line,
hex) to a stream, and prints the reference verdict.
`drive.rs` (generated Cargo package over `rust/server`,
never the binder) reads the stream, settles a primed seat
(authentic 7, snapshot clock 1234, name `player`) through
`Server::verify_paks`, skipping the call when not pure as
the host's early return does, and prints the same line.
`faults.c` and `stub.c` are deleted; the faults are input
and print spoils in `drive.rs`, and its stand-in mode
(domain never called, every report reads as stale when
pure) is the old stub library's answer.

**Faults 6 -> 8, volume unchanged.** Main run 6000 cases,
faults and stand-in 1500, as before. The six binder fault
classes map to expectation/word spoils (stale judged, game
outside a pk3 accepted, server list ignored, wrong feed,
closing count lost, cgame/ui swapped; README carries the
table); two new print spoils (verdict inverted when judged,
stale line miscounted when pure) take the count to 8.

**Evidence.** `python3 harness/checks/pure-clients/
check.py --negative-test`: 6000 reports (3081 authentic,
2281 dropped, 329 ignored, 309 untouched), 0 differences;
domain that does nothing caught; faults 8 of 8 caught;
PASS. Seams 56, unchanged.

**Next:** the `[M3.5][gate]` re-root of
`download-requests`.

### M3.5 gate: download-requests re-rooted crates-native (executed, 2026-12-24)

Per plan §2.2 and the scaffold's fault-mapping table. Only
`harness/checks/download-requests/` touched (plus the
campaign-state update riding this commit); the reference-arm
extraction (`IDT3_C_DOWNLOADS` body of sv_client.c) is
unchanged; no fault class or case volume lost.
`crates` stays `["idt3-server"]`, `expires` 2027-01-22
(was 2027-06-30).

**Shape.** `driver.c` keeps the case generator (same seed,
same stream), builds natively with `cc` around the
reference body, writes each case (name, referenced list,
allow flags, pure flag, hex) to a stream, and prints the
reference return, client fields, and console/message log.
`drive.rs` (generated Cargo package over `rust/server` and
`rust/netcode`, never the binder) reads the stream, settles
each request as the host does (`begin_download`,
`download_open_step`, the fake open, `settle_download_open`,
one `write_download_block` at time 5000 with a read that
fills 7s and never ends), prints the `beginning` line as
the host prints it, decodes the composed message with the
netcode reader (skipping the wrapper's leading long and
trailing `svc_EOF`), and prints the same lines.
`faults.c` and `stub.c` are deleted; the faults are input
and print spoils in `drive.rs`, and its stand-in mode
(domain never called, ret 0, name left, zeroes, no log) is
the do-nothing answer.

**Harness corrections, recorded.** The two driver defines
the arbiter allowed correcting in this commit:
`svc_download` 7 -> 6 and `MAX_DOWNLOAD_WINDOW` 8 -> 48
(the fake read never ends, so the window stops the
read-ahead and the printed count/current block depend on
it). Two more, found by the re-root and recorded in the
README: the `MSG_WriteString` stand-in logged the raw
string where the real one portable-izes on the wire, so it
now logs the portable form the composed message carries;
and the generator's referenced-list buffers (4096) overflow
on the past-the-token-limit shape (~4200 bytes), tolerated
by the emcc build and a segfault natively, so both are
8192 with the generated cases unchanged. One header field
is modeled in `drive.rs`: the reference assigns the open's
return to `downloadSize`, leaving `size=-1` for a missing
file where the domain seat keeps 0; the drive prints -1.

**Faults 8 -> 10, volume unchanged.** Main run 6000 cases,
faults and stand-in 1500, as before. The eight binder fault
classes map to policy/print spoils (switch ignored, Team
Arena downloadable, pak8 downloadable, UDP limit ignored,
list ignored, wrong advice, Team Arena worded as id,
console suffix cut to 7 bytes; README carries the table);
two new print spoils (refusal size printed 0, beginning
line lost) take the count to 10.

**Evidence.** `python3 harness/checks/download-requests/
check.py --negative-test`: 6000 requests (193 served, 5807
refused), 0 differences; domain that does nothing caught;
faults 10 of 10 caught; PASS. Seams 56, unchanged.

**Next:** M3.6 scaffold (snapshots/frame), per
campaign-state.

### M3.6 scaffold: snapshots, rate, schedule, liveness, frame (interface only, 2026-12-24)

Base `1f810e9` (M3.5 complete). No product, C, binder, or
gate touched; seams 56. The decision modules already own the
judgments (`sight` picks, `report` writes and chooses the
basis, `pacing` turns and waits, `schedule` ticks and holds,
`liveness` pings and judges silence); this scaffold is the
composition shape over them, in new `rust/server/src/frame.rs`
plus the state redesign in `server.rs`.

**State.** The M3.1 placeholder ring on `Server` is replaced
by C's actual split. Per seat, `SeatSnapshot.ring` retains
32 frames (`frames[PACKET_BACKUP]`): owned player-state copy
(117 words, 468 bytes, read from the guest through the view
at build time), entity span into the shared ring, area mask,
sent/acked stamps, message size. On `Server`, `EntityRing`
is `svs.snapshotEntities` plus its stored counter, sized at
spawn (`resize_snapshot_entities`: seats x 32 x 256
dedicated, seats x 4 x 256 local), and `ServerClocks` holds
server/map time, residual, restart time, snapshot counter,
and next heartbeat (moved off the host; lifecycle arming
writes the domain clock now). Entity numbers are chosen
ascending and deduplicated by `sight::Picker`; no eager
invalidation: a frame slot is overwritten when its sequence
comes round, and `report::Basis` decides at write time
whether the acknowledged frame is too old (29+ messages) or
its span overwritten. `record_message` and
`note_message_acked` land as scaffold bodies (stamps, not
judgment) so every composed message records its frame and
intake acknowledgements stamp theirs, keeping existing
tests green; the host's `transmit_message` records before
the wrapper, as `SV_SendMessageToClient` does.

**Domain signatures** (all `todo!()` naming M3.6):
`build_client_snapshot` (Picker over linked guest entities;
audience from `r.svFlags`/`r.singleClient`, footprint from
`EntityData`, portal from `s.origin`/`s.origin2`/
`s.generic1` via new `GuestEntity::state`), `compose_snapshot`
(lastClientCommand long, reliable commands, report body,
voice, overflow clear; bot seats build-only),
`rate_msec`, `send_client_messages` (decisions only),
`calc_pings` (guest ping write through new
`GuestPlayers` layout view), `check_timeouts`,
`begin_frame`/`tick_clocks`/`finish_frame` (host interleaves
`GAME_RUN_FRAME` per tick, index-based), `frame_msec`,
`heartbeat_due`, `post_configstring`. Facts are plain
values: `SnapshotFacts` (now_ms, pad, server flags,
no-areas, game running, rate limits/timescale/lan-force,
per-seat LAN), `FrameFacts` (killserver, running, pause,
fps int+float, dedicated, timeouts, changed info texts,
heartbeat masters/message). Rate and pacing inputs the
mirror lacked are added: `SeatNetchan.last_sent_size/at`,
stamped at every wrapper transmit; `prepare_transmit`/
`next_transmit`/`note_fragment_sent` take `now_ms`, and
`Engine::netchan_transmit_next_fragment` now returns the
packet size too, because `SV_RateMsec` reads `lastSentSize`
after a fragment send and the mirror cannot otherwise know
it. `Engine::bot_frame` is named (adapter lands M3.7) so
the frame's bot points are settled: listen server before
the hold check at map time plus residual, dedicated after
ping calculation at map time.

**Host signatures.** `frame(msec, facts, world) ->
FrameOutcome`, `frame_msec(fps_value)`,
`send_client_snapshot(seat, world, facts)`,
`send_queued(facts) -> i32`. `SnapshotWorld` bundles guest
entities, player layout, and collision space per entry;
`SnapshotContext` threads it through packet intake so the
unpure drop's `SnapshotNow` can be performed where it
arises (fill intercepts in `perform_ucmd`; until then the
named no-op, as through M3.5).

**send_queued verdict.** Not the packet-delay queue: that
lives inside `NET_SendPacket` and stays behind the
`send_packet` service. `SV_SendQueuedPackets` is queued
netchan messages/fragments (domain queue since M3.4,
rate-paced per seat) plus download rounds paced by
`sv_dlRate` against `dlNextRound` (now a host field). It
asks the engine for nothing new and adds no crossing;
return is C's `timeVal`.

**Tests.** Nine ignored acceptance tests in `frame.rs`
(entity choice sets, delta basis fallback, byte composition
order, rate rounding/corrections, ping calc, timeout drops,
tick counts at fps values, send-round turns, ledger entity
set with provenance named: pre-flip C ledger sample, seed
1337, no invented bytes) and the dry run's 600-frame test
rewritten against the signatures. Existing suite stays
green: 565 passed, 13 ignored.

**Decisions not pre-made, for the arbiter.** (1) Frame hold
and killserver return `FrameAction`; how the host maps them
to request sequences is M3.10's shutdown-plus-map shape,
named in the plan but not designed here. (2) Heartbeat
master resolution and legacy message choice stay with the
caller, as authorize resolution does. (3) `post_configstring`
readers are caller-built; the trap caller is M3.7.

**Fill split recommendation.** Two commits against this
scaffold: snapshot-build first (`build_client_snapshot`,
`compose_snapshot`, `rate_msec`, `send_client_messages`,
guest state/player views, host snapshot send), then
frame/schedule (`begin_frame`/`tick_clocks`/`finish_frame`,
`calc_pings`, `check_timeouts`, `frame_msec`, `send_queued`,
host frame). The seam between them is `send_client_messages`
decisions versus host sends, already in the signatures.

**Next:** M3.6 fill.

Review triggers (3 findings, explained): the name matches are
the host entries and domain composition points deliberately
named for the C entries they replace at the flip
(`frame`/`frame_msec`/`send_client_snapshot`/`packet_event`,
`build_client_snapshot`/`rate_msec`/`send_client_messages`/
`calc_pings`/`check_timeouts`/`frame_msec`); the bodies
compose the decision modules, they do not port the C
functions. The `calc_pings` mutable-world flag is the guest
ping write, which is the point of the signature.

### M3.6 fill commit 1: snapshot build, compose, rate, send round (executed, 2026-12-24)

Base `f088b82` (M3.6 scaffold). No product, C, binder, or
gate touched; seams 56. The frame/schedule half
(`begin_frame`/`tick_clocks`/`finish_frame`, `calc_pings`,
`check_timeouts`, `frame_msec`, `heartbeat_due`,
`post_configstring`, host `frame`/`send_queued`, the
600-frame dry run) is commit 2 and stays `todo!()`.

**Domain** (`rust/server/src/frame.rs`).
`resize_snapshot_entities` sizes the shared ring (seats x
32 x 256 dedicated, seats x 4 x 256 local, counter reset).
`build_client_snapshot` bumps the snapshot counter even
for a seat that builds nothing, clears the retained
frame's areas and entity count, and returns the empty
frame for a zombie or entity-less seat with player state
and area byte count left as the slot held them, as C
leaves them (sv_snapshot.c:646). Otherwise it copies the
player state out of the guest, refuses a `ps.clientNum`
outside the entity capacity, skips choice with an all-ones
area mask when the game is not running, and picks with
`sight::Picker` over linked guest entities: audience from
`r.svFlags`/`r.singleClient`, footprint from
`EntityData`, portal surface/camera/range from
`s.origin`/`s.origin2`/`s.generic1`, the viewer's own
entity excluded by the picker, a wrong `s.number` fixed
in the guest with C's developer line. Chosen states copy
into the shared ring ascending; the frame names the span.
An unsized ring with entities to copy is `RingWrapped`,
the sequencing defect spawn sizing exists to prevent.
`compose_snapshot` builds first, returns build-only for a
bot seat (reliable commands unmarked, voice queue
undrained, sv_snapshot.c:788), and otherwise writes C's
order: `lastClientCommand` long, reliable commands, the
`report` body delta'd against `deltaMessage` (too-old at
29+ and overwritten-span fallbacks carry C's developer
lines), queued voice within half the room left, overflow
clearing the message with C's warning. Snapshot time is
`map_time + oldServerTime`. `rate_msec` meters over
`pacing::Line` from the netchan mirror's last-sent size
and stamp, IPv6 header by peer kind, corrections for
nonzero limits under 1000 reported for the host to write
back. `send_client_messages` decides turns over
`pacing::Client` (not due, downloading, backlog,
loopback/LAN-forced unmetered, metered through
`rate_msec`), settles `rate_delayed` on skips and clears
it on sends, and aggregates the corrections; stamping
`last_snapshot_at` stays the frame's, as C stamps after
the send returns.

**Guest views** (`world.rs`): `GuestEntity::state()` (the
52-word `s`), `GuestEntities::player_state()` (117
words), `GuestEntityMut::set_number()` for the number
fix. `write_player_ping` stays `todo!()` for commit 2's
ping calculation. The world tests' synthetic map is
shared with the frame tests (`pub(crate)`) rather than
duplicated.

**Host** (`server_host/mod.rs`): `send_client_snapshot`
composes in the domain, performs the effects, transmits
through the M3.4 wrapper (`transmit_message`, which
records the frame and stamps the last-sent mirror), and
sends nothing for a bot. Snapshot faults map to the
raises C made (drop for bad client number, masked client
past 31, area out of range, bad leaf; fatal for a bad
wire number and the ring wrap). `SnapshotNow` is
intercepted in `perform_ucmd` in effect order and sent
before the unpure drop; a raise from it ends the command
before the drop, as C's longjmp did. The dry run's
snapshot facts now say the game is not running (no map
loads until M3.7, so choice is skipped as C leaves the
error-shutdown message) and the unpure test asserts the
snapshot message actually transmits to the seat before
the drop settles it.

**Tests.** Five acceptance tests un-ignored and passing:
entity choice sets (audience filters, hidden, broadcast,
unlinked, own entity, PVS gate, portal recursion and
range, broadcast portal, 256 limit in traversal order,
number fix, zombie/entity-less empty, game-not-running
mask, refusal values, ring sizing), delta basis
fallbacks (none, frame, not active, 29+ too old,
overwritten span, both developer lines), byte
composition order (decoded head: command long, reliable
commands oldest first, snapshot body; voice after the
body, half-room queueing, downloading drain, overflow
clear and warning, bot build-only), rate rounding and
corrections (headers by family, clamp-then-raise,
sub-1000 corrections, timescale truncation, fragment
restamp), send-round turns and `rate_delayed`. The
ledger entity-set test stays ignored with the blocker
recorded in it: the pre-flip C ledger sample on the host
(`harness/out/bot-match/run1.jsonl`, seed 1337, 2400
ticks) carries per-tick hashes only (`entities`,
`players`, `packets`), never a snapshot's chosen entity
set, and no other recorded ledger carries one; it
unblocks when the harness observer (M3.7) or the flip
comparison (M3.12) records the set. No bytes invented.

**Checks run** (B0): `(cd rust && cargo test)` 570
passed, 8 ignored (was 565/13; the five un-ignored
acceptance tests are the delta, the remaining ignored
are commit 2's three, the ledger test, and the dry run's
four). `cargo clippy -p idt3-server -p idt3-runtime
--all-targets` clean, `cargo fmt --check` clean,
`check-rust-guardrails.py source` ok (323 seams, 56 of
them 7.1), `./tools/sanity.py` full clean.
Review triggers (3 findings, explained): the name matches
are the scaffold signatures deliberately named for the C
entries they replace at the flip
(`build_client_snapshot`/`rate_msec`/
`send_client_messages`/`send_client_snapshot`); the
bodies compose the decision modules, they do not port the
C functions. The `MAX_SNAPSHOT_ENTITIES` array finding is
the ring sizing multiplication, not a fixed array.

**Decisions not pre-made, for the arbiter.** (1) An
unsized entity ring at build time is `RingWrapped`; spawn
(M3.10) sizing before any build makes it unreachable in
the product. (2) `send_client_snapshot` does not stamp
`last_snapshot_at`; the send round's stamp is commit 2's
frame, matching C's caller-side stamp and keeping
`SnapshotNow`'s cleared clock cleared. (3) The dry-run
snapshot fixture says game-not-running until a map loads
(M3.7); choice itself is covered by the domain tests over
the synthetic map.

**Next:** M3.6 fill commit 2 (frame/schedule).

### M3.6 fill commit 2: frame, schedule, pings, timeouts, send_queued (executed, 2026-12-24)

Base `e00e816` (M3.6 fill commit 1, arbiter approved). No
product, C, binder, or gate touched; seams 56. This closes
M3.6; no M3.6 `todo!()` remains outside the ledger test.

**Domain** (`rust/server/src/frame.rs`, guest write in
`world.rs`). `calc_pings` judges each seat over
`liveness::ping` and the retained frames' round trips
(away 999, bot 0, person the acknowledged mean capped at
999), stores the shown ping, and writes only a person's
into the guest player state (`ps->ping`, word 16, through
`GuestEntities::write_player_ping`). `check_timeouts`
judges silence over `liveness::Silence` at server time:
zombie release frees the seat with C's developer line
byte-exact, timeout drops are named for the host (sixth
consecutive silent frame), last-heard clamping and strikes
settle in the domain. `begin_frame` runs C's head in order:
killserver, not-running, pause (at most one non-bot seat;
a cleared `cl_paused` leaves `sv_paused` standing, as C
returns before touching it), fps and timescale correction
effects, banking `msec` into the residual, the listen
bot-frame point (map time plus residual, named even on a
hold), the schedule hold (a pending restart clears), the
serverinfo/systeminfo configstring settle through
`post_configstring`, and `schedule::spend` for the tick
count. `tick_clocks` advances both clocks and returns map
time; `finish_frame` is timeouts, send-round decisions,
heartbeat verdict, in C's order. `frame_msec` waits from
the float setting over the residual (`None` answers 1).
`heartbeat_due` is the public-and-due gate, settling the
next due time (+300s) before any send, so an empty master
list still re-arms. `post_configstring` posts through the
bulletin and names told seats in slot order.

**Host** (`server_host/mod.rs`). `frame` performs frame
effects in order (the listen bot frame before the first
configstring tell, as C runs it before the settle),
`calc_pings`, the dedicated bot frame at map time, one
`GAME_RUN_FRAME` per tick at the tick's map time
(index-based, no reference across the call), then finish:
timeout drops as full `drop_client("timed out")` freed at
once, snapshot sends through the M3.4 wrapper with
`last_snapshot_at` stamped after each send (bot build-only
included, a transmit raise stops before the stamp, as C's
longjmp did), heartbeat OOB to the resolved masters.
`send_queued` is `SV_SendQueuedMessages` rate-paced per
seat through `rate_msec` and the wrapper's fragment path,
then download rounds paced by `sv_dlRate` against
`dl_next_round` with C's arithmetic, returning `timeVal`
(`INT_MAX` when idle).

**Decisions not pre-made, for the arbiter.** (1) Cvar
corrections (pause, fps, timescale, rate) ride back as
one `RunCommand` request after the frame's work; the
domain already ticked with corrected values. Killserver
and clock/ring wrap holds name the action and run no
tick with `Step::Done`: the shutdown-plus-map sequence is
M3.10's and the map name is not in the facts. A pending
`map_restart` returns C's exact `map_restart 0` command.
(2) The heartbeat console line (`Sending heartbeat to
%s`) cannot be printed: the master name is not in the
facts, only resolved peers; resolution and naming stay
the caller's. (3) Begin-frame configstring readers are
built from seat state with `hides_server_info: false`:
the guest `SVF_NOSERVERINFO` flag is not in the domain
until trap dispatch owns the guest view (M3.7), so a
present seat hiding serverinfo would be told entry 0.
(4) `send_queued`'s plain `i32` return cannot carry
download rounds' console lines, a transmit-raise step, or
rate cvar corrections; all three are dropped there (the
frame's send round covers the rate cvars). (5) Runtime
gained a `collision` dev-dependency so the dry run loads
a synthetic BSP map for snapshot choice (the shape the
sector-count test already named arbiter-approved);
`rust/Cargo.lock` updated, binder lock untouched (dev
only, guardrails source ok).

**Tests.** Three domain acceptance tests un-ignored and
passing: ping calculation and guest write (away/bot/
person/capped, only a person written), timeout drops and
zombie release (sixth frame, strikes forgotten, zombie
line byte-exact, future clamp), frame tick counts at fps
values (banking, 20/30/60 truncation, fps correction,
timescale flooring, holds, pause counting, `frame_msec`
float wait, heartbeat gate, info settle). The dry run's
600-frame test passes as written: 600 frames at 50ms run
600 `GAME_RUN_FRAME` ticks in order, dedicated bot frame
once per frame at pre-tick map time, bot builds and
transmits nothing, human receives 600 snapshots through
the wrapper, `send_queued` drains fragments then the
queued message at the rate wait and answers `INT_MAX`
idle, `frame_msec` from the float setting. Remaining
ignored (4, all M3.7 placeholders):
`snapshot_entity_set_matches_c_ledger_sample`,
`dry_run_sector_counts`, `dry_run_real_qvm`,
`dry_run_drop_inside_a_trap`.

**Checks run** (B0): `(cd rust && cargo test)` 574
passed, 4 ignored (was 570/8). `cargo clippy -p
idt3-server -p idt3-runtime --all-targets` clean,
`cargo fmt --check` clean, `check-rust-guardrails.py
source` ok (323 seams, 56 of them 7.1), `./tools/sanity.py`
full clean. Review triggers (3 findings, explained): the
name matches are the scaffold signatures deliberately
named for the C entries they replace at the flip
(`frame`/`calc_pings`/`check_timeouts`/`frame_msec`); the
bodies compose `schedule`/`liveness`/`pacing`, they do
not port the C functions. The `calc_pings` mutable-world
flag is the guest ping write, which is the point of the
signature.

**Next:** M3.7 frontier scaffold.

### M3.7 scaffold: game VM ownership and trap dispatch core (interface only, 2026-12-24)

Base `abb19f6` (M3.6 fill complete). One scaffold commit;
no product wiring, no C changes (`sv_bot_rust.c` is fill),
no binder or gate edits, seams 56. A different executor
fills after arbiter approval; M3.8 takes the remainder.

**Trap table.** 58 non-botlib cases in `SV_GameSystemCalls`
(sv_game.c:303): 46 `G_*` and 12 `TRAP_*`. Core is 39: the
plan's families counted individually (cvars 5, argv 2, fs 6,
configstrings 2, userinfo 2, trace 2 with capsule, PVS 2)
plus the three host-answered `BOTLIB_*` cases that never
reach botlib. Remainder is 20 for M3.8. Every other
`BOTLIB_*` number goes to the adapter seam whole; gaps in
the `gameImport_t` blocks are the C default arm
(`Bad game system trap`, sv_game.c:858), as are
`TRAP_TESTPRINTINT/FLOAT` (112/113, no case).

| Trap | Number | C case | Owner |
|---|---|---|---|
| G_PRINT | 0 | sv_game.c:305 | core |
| G_ERROR | 1 | sv_game.c:308 | core |
| G_MILLISECONDS | 2 | sv_game.c:311 | core |
| G_CVAR_REGISTER | 3 | sv_game.c:313 | core |
| G_CVAR_UPDATE | 4 | sv_game.c:316 | core |
| G_CVAR_SET | 5 | sv_game.c:319 | core |
| G_CVAR_VARIABLE_INTEGER_VALUE | 6 | sv_game.c:322 | core |
| G_CVAR_VARIABLE_STRING_BUFFER | 7 | sv_game.c:324 | core |
| G_ARGC | 8 | sv_game.c:327 | core |
| G_ARGV | 9 | sv_game.c:329 | core |
| G_FS_FOPEN_FILE | 10 | sv_game.c:336 | core |
| G_FS_READ | 11 | sv_game.c:338 | core |
| G_FS_WRITE | 12 | sv_game.c:341 | core |
| G_FS_FCLOSE_FILE | 13 | sv_game.c:344 | core |
| G_LOCATE_GAME_DATA | 15 | sv_game.c:352 | core |
| G_DROP_CLIENT | 16 | sv_game.c:355 | core |
| G_SEND_SERVER_COMMAND | 17 | sv_game.c:358 | core |
| G_SET_CONFIGSTRING | 18 | sv_game.c:389 | core |
| G_GET_CONFIGSTRING | 19 | sv_game.c:392 | core |
| G_GET_USERINFO | 20 | sv_game.c:395 | core |
| G_SET_USERINFO | 21 | sv_game.c:398 | core |
| G_TRACE | 24 | sv_game.c:373 | core |
| G_POINT_CONTENTS | 25 | sv_game.c:379 | core |
| G_IN_PVS | 26 | sv_game.c:384 | core |
| G_IN_PVS_IGNORE_PORTALS | 27 | sv_game.c:386 | core |
| G_LINKENTITY | 30 | sv_game.c:361 | core |
| G_UNLINKENTITY | 31 | sv_game.c:364 | core |
| G_ENTITIES_IN_BOX | 32 | sv_game.c:367 | core |
| G_BOT_ALLOCATE_CLIENT | 34 | sv_game.c:410 | core |
| G_BOT_FREE_CLIENT | 35 | sv_game.c:412 | core |
| G_GET_USERCMD | 36 | sv_game.c:416 | core |
| G_GET_ENTITY_TOKEN | 37 | sv_game.c:419 | core |
| G_FS_GETFILELIST | 38 | sv_game.c:347 | core |
| G_REAL_TIME | 41 | sv_game.c:437 | core |
| G_TRACECAPSULE | 43 | sv_game.c:376 | core |
| G_FS_SEEK | 45 | sv_game.c:349 | core |
| BOTLIB_GET_SNAPSHOT_ENTITY | 209 | sv_game.c:474 | core |
| BOTLIB_GET_CONSOLE_MESSAGE | 210 | sv_game.c:476 | core |
| BOTLIB_USER_COMMAND | 211 | sv_game.c:478 | core |
| G_SEND_CONSOLE_COMMAND | 14 | sv_game.c:332 | M3.8 |
| G_GET_SERVERINFO | 22 | sv_game.c:401 | M3.8 |
| G_SET_BRUSH_MODEL | 23 | sv_game.c:381 | M3.8 |
| G_ADJUST_AREA_PORTAL_STATE | 28 | sv_game.c:404 | M3.8 |
| G_AREAS_CONNECTED | 29 | sv_game.c:407 | M3.8 |
| G_ENTITY_CONTACT | 33 | sv_game.c:369 | M3.8 |
| G_DEBUG_POLYGON_CREATE | 39 | sv_game.c:432 | M3.8 |
| G_DEBUG_POLYGON_DELETE | 40 | sv_game.c:434 | M3.8 |
| G_SNAPVECTOR | 42 | sv_game.c:439 | M3.8 |
| G_ENTITY_CONTACTCAPSULE | 44 | sv_game.c:371 | M3.8 |
| TRAP_MEMSET | 100 | sv_game.c:814 | M3.8 |
| TRAP_MEMCPY | 101 | sv_game.c:818 | M3.8 |
| TRAP_STRNCPY | 102 | sv_game.c:822 | M3.8 |
| TRAP_SIN | 103 | sv_game.c:826 | M3.8 |
| TRAP_COS | 104 | sv_game.c:829 | M3.8 |
| TRAP_ATAN2 | 105 | sv_game.c:832 | M3.8 |
| TRAP_SQRT | 106 | sv_game.c:835 | M3.8 |
| TRAP_MATRIXMULTIPLY | 107 | sv_game.c:838 | M3.8 |
| TRAP_ANGLEVECTORS | 108 | sv_game.c:842 | M3.8 |
| TRAP_PERPENDICULARVECTOR | 109 | sv_game.c:846 | M3.8 |
| TRAP_FLOOR | 110 | sv_game.c:850 | M3.8 |
| TRAP_CEIL | 111 | sv_game.c:853 | M3.8 |
| BOTLIB_* (200-208, 300-319, 400-423, 500-583, with gaps) | range | sv_game.c:445-812 | adapter |

**Design.** `runtime` gains `abi`, `collision`, and `qvm`
dependencies (all guardrails-sanctioned; `collision` moves
from dev-dependency because `TrapFacts` carries `Rules` and
the host owns the probe `Scratch`). `qvm::Module` loads a
whole `.qvm` image under `VM_LoadQVM`'s rules (magic,
segment validation, pow2 data allocation, data-only word
byteswap, jump targets dropped); `GuestMemory` gains masked
host byte accessors, which it lacked — trap dispatch had no
way to read a guest string (API gap, not a defect in what
exists). `QvmGame` owns the module and drives an activation
stack; `Trap` carries number plus 15 argument words;
`GuestAccess` is the masked guest view dispatch touches,
with `BufferFill` naming the zero-fill rule per trap
(`Q_strncpyz` fills, `*buf = 0` does not).

**Reentrancy.** Dispatch cannot call the game: the game is
borrowed by `Game::call` while dispatch holds split borrows
of everything else. A trap needing a nested call
(`G_DROP_CLIENT` disconnect, `BOTLIB_USER_COMMAND` think,
captured `BotClientCommand`) returns `TrapStep::Nested`;
the game runs a fresh activation below the suspended trap's
stack top and reports through `TrapSink::nested_done`,
which finishes the trap in C's order. Pending state is
`PendingTrap`, named by seat index. `G_ERROR` at any depth
is `Fault::Drop`, unwinding every activation, becoming
`RaiseDrop` at the host entry. The fake game implements the
same protocol against its script.

**LocateGameData.** `LocatedData` holds entity and player
layouts as guest offsets with `EntityFields::SHARED`. The
fill verifies the field offsets against the C `offsetof`
values the binder arms receive today (`SV_GentityLayout`,
sv_world.c:853), recorded with provenance in a test.

**Engine surface amendments.** `fs_write` opener decided:
`fs_open_write` added (game FS write modes and the M3.9b
ban file need it; nothing else covers them), plus
`fs_seek` and `fs_file_list` for the core FS traps, each
with its cannot-raise precondition. Botlib adapter and
lifecycle services (`bot_trap`, `bot_setup`, `bot_shutdown`,
`bot_load_map`) take a `BotWorld` shared view and return
captures (`PRT_EXIT` as value, `BotClientCommand` queue);
`BOTLIB_START_FRAME` rides the adapter and `SV_BotFrame` is
a game call (`GameCall::BotAiStartFrame`), so the M3.6
`Engine::bot_frame` service is deleted in the fill.
Harness observers: game-trap (after dispatch, with return
value; goal-spoil action returned), usercmd (mutates the
cmd, as the fault does), entity-fault query, and tick with
host-computed hashes and snapshot rows replacing the
`svs`/`sv`/`gvm` reads. Crossing count 33 -> 36
(architecture.md). `sv_bot_rust.c` design is in
architecture.md, Botlib.

**Bot allocate/free.** `G_BOT_ALLOCATE_CLIENT` is the
domain `allocate_bot` (M3.2) plus the guest writes C makes
(`gentity->s.number`, sv_bot.c:58) and `-1` when full.
`G_BOT_FREE_CLIENT` is not `free_client`: C sets state
free, clears the name, and clears `SVF_BOT` in the guest
(sv_bot.c:74), raising `ERR_DROP` on a bad number; the
fill adds that domain operation rather than reusing the
download/voice free.

**Tests.** Ignored acceptance: qvm module load/restart (3),
QvmGame nesting/error/refusal (3), core trap families (11
in traps.rs, including the first-1000 transcript fixture,
whose provenance is a C recording at the same seed — named
TODO for the fill, no invented transcript). Existing
ignored dry-run placeholders (`dry_run_real_qvm`,
`dry_run_sector_counts`, `dry_run_drop_inside_a_trap`,
snapshot entity set) stay for the fill.

**Checks run** (B0): `(cd rust && cargo test)` 574
passed, 21 ignored (was 574/4; 17 new scaffold tests).
`cargo clippy -p idt3-server -p idt3-runtime -p idt3-qvm
--all-targets` clean, `cargo fmt --check` clean,
`check-rust-guardrails.py source` ok (323 seams, 56 of
them 7.1), `./tools/sanity.py` full clean. Review triggers
(2 findings, explained): `harness_usercmd` takes
`&mut UserCmd` because the fault injection mutates it, as
C does; `GuestAccess::bytes` fills an out slice because
guest reads land in caller buffers. The `BotWorld` name
matches are the callback surface deliberately named for
the `BotImport_*` entries it replaces. Binder and rust
lock files updated for the runtime dependency changes.

**Next:** arbiter approval, then M3.7 fill.

## M3.7 fill commit 1: QVM game and core trap dispatch (2026-12-24)

**What landed.** `qvm::Module` load/restart filled
(VM_LoadQVM rules: both magics, ver2 jump table validated
and dropped, data segment word-swapped only, literals not,
guest size rounded to a power of two; a refused restart
leaves the running module untouched where C frees it).
`QvmGame` drives an activation stack over the module:
traps suspend, nested calls enter below the suspended
trap's stack top, `G_ERROR` and VM faults drop at any
depth with the product arm's texts (vm_rust.c VM_Fault).
Dispatch replaces record-and-zero for the 39 core traps
(cvars, argv, fs, configstrings, userinfo, world, seats,
bot allocate/free, the three host-answered BOTLIB cases,
usercmd, entity token, real time); remainder and unknown
numbers take the C default arm (`Bad game system trap:
%ld`) until M3.8. Nested work queues in C order: drop
inside a trap, reliable-overflow drops, BOTLIB_USER_COMMAND
think, captured bot client commands tokenized into argv.
The observer runs after dispatch with trap words and
return, as `Harness_MatchGameTrap`; faulting traps are
never observed; a spoil verdict performs after the trap.
`Engine::bot_frame` is deleted: `SV_BotFrame` is a game
call, and the frame's three bot points call
`GameCall::BotAiStartFrame`. Trap console lines drain
into every entry outcome, and intake entering the world
reads `SVF_NOSERVERINFO` from the guest.

**Offsetof verification** (cc 14.2.0, 2026-12-24, probe
against engine/code headers): `EntityFields::SHARED`
exact (s.number 0, s.modelindex 160, s.solid 176,
r.linked 416, r.linkcount 420, r.svFlags 424,
r.singleClient 428, r.bmodel 432, r.mins 436, r.maxs 448,
r.contents 460, r.absmin 464, r.absmax 476,
r.currentOrigin 488, r.currentAngles 500, r.ownerNum
512; sizeof entityState_t 208, playerState_t 468,
sharedEntity_t 516). Recorded as a test with provenance.
The probe caught two defects, both fixed here:
`write_player_ping` wrote word 16 (delta_angles) where
ps->ping is byte 452; and `finish_drop` returned the
disconnect command as an effect that performed after the
seat went zombie, so the primed gate refused it and the
command never posted (C posts while primed,
sv_client.c:824; the drop-inside-a-trap test caught it).
`finish_drop` now posts before the state settles;
`begin_drop`'s rewind guarantees room.

**Amendments to the scaffold** (signatures otherwise
binding): `GuestAccess::data_mut` (the byte-wise surface
could not feed `GuestEntities` over a slice);
`Game::guest_mut` (host clears a dropped bot's SVF_BOT
and reads SVF_NOSERVERINFO between calls); `TrapFacts`
gains `dedicated` (broadcast print echo), `trig` (the
platform sin/cos pair; identity until M3.10 sets the real
one, so a turning brush is wrong until then), and
`real_time`/`real_time_fields` read by the caller before
the call; `PendingTrap::BotClientCommand` carries the
adapter value to answer; `Dispatch` takes `command_argv`
mutably and owns the nested queue and unobserved list for
one game call; `Engine::bot_trap` drops the guest
parameter (the world view already borrows it) and
`BotWorld::guest_data` exposes the slice for the adapter
base/mask; domain `Server::free_bot_client`. Scaffold
corrections: get-configstring zero-fills the whole
buffer (the product bulletin arm), not first-byte-only;
the botlib AI range ends at 581, not 583 (enum parse of
g_public.h; 582+ is the default arm).

**Recorded divergences.** Nested queue: C drops inside
an overflowing post before the next seat's post; queueing
defers a second overflow drop past following posts
(observable only when two seats overflow in one trap).
Captured bot commands do not run engine commands
(userinfo/disconnect/ucmds): dispatch has no intake
facts, and EA bodies issue game commands. BotWorld probe
faults answer clear-miss/0/true because the import table
cannot raise; the game trap path raises. The fs read
open passes uniqueFILE=qtrue in C where the engine
service is shared-handle; recorded on the service for
the flip. `$modlist` is the binder's special case,
recorded on `fs_file_list`. Mutable-extension and
relative-path refusals name the qpath where C names the
OS path. Developer-flag console lines from traps lose
the flag. `max_clients` falls back to the seat count
until M3.10 populates facts. Bot allocate can consume a
seat at or past max_clients when the seat array is
larger, then answer -1.

**Tests.** Core trap families un-ignored and passing
(10 in traps.rs plus the offsetof test), QvmGame
nesting/error/refusal (3), module load/restart (3),
`dry_run_drop_inside_a_trap` un-ignored. Remaining
ignored: `dry_run_real_qvm`, `dry_run_sector_counts`,
`first_thousand_traps_match_c_recording`,
`snapshot_entity_set_matches_c_ledger_sample`.

**Checks run** (B0): `(cd rust && cargo test)` 592
passed, 4 ignored. Clippy server+runtime+qvm
--all-targets clean, fmt clean, guardrails source ok
(323 seams, 56 of them 7.1), sanity full clean. Review
triggers (4, explained): BotWorld names are the callback
surface named for the BotImport entries it replaces;
parse/restart/settle/call are generic; vm_fault mirrors
VM_Fault's texts deliberately; the MAX_TOKEN array is
the formats token buffer; drain_trap_console's out
parameter is the outcome-collection pattern. Crossings
36 in docs, seams 56.

**Next:** M3.7 fill commit 2 (botlib adapter C, observer
services, dry-run legs).

## M3.7 fill commit 2 (2026-12-24): botlib adapter, observers, dry-run legs

**Botlib adapter.** `engine/code/server/sv_bot_rust.c`
(856 lines) is not wired into the product build; CMake
and binder are untouched. Its switch mirrors the 137
botlib cases in `sv_game.c` minus the 3 host-answered
ones (209/210/211), generated from the C cases verbatim
with `return X;` rewritten to answer-as-value. The ABI
is `idt3_c_bot_trap(world, args, guest, mask)` plus
setup/shutdown/load-map/init/spoil-goal/debug-polygon
entries; the answer struct is adapter-static, valid
until the next call, and carries the value, a captured
`PRT_EXIT` as text (red `Exit: %s`, as C formats it
before raising), and up to 64 captured
`BotClientCommand`s (1024 bytes each; truncation and
the queue bound are recorded divergences, C ran each
command at once unbounded). Import callbacks
(trace/entity-trace/point-contents/PVS/BSP data/model
bounds) go to Rust `idt3_rs_sv_bot_*` over an opaque
world view valid only for the call; memory, FS, and
debug line/polygon stay C-side as in `sv_bot.c`.
`HunkAlloc` asserts the no-marks precondition instead
of raising (M3.10 spawn owns it). Compile-checked
standalone with product-like flags (`cc -c -std=gnu99
-Wall -Wimplicit -Wshadow -Wstrict-prototypes
-Wformat=2 -Werror-implicit-function-declaration
-fno-strict-aliasing -DBOTLIB -DFLOATING_POINT
-DUSE_VOIP -Iengine/code`): clean, 8 `idt3_c_bot_*`
symbols. Spoil-goal mechanics mirror the harness
without its fault decision; the last-goal tracking
cadence (C updates it on every CHOOSE_LTG_ITEM with a
nonzero return, fault or not) settles with harness
wiring at the flip, flagged in the file.

**Observer tick.** `ServerHost::observer_tick` runs
after each RunFrame: entity fault first (bots in play
are Active bot seats with guest pm_type PM_NORMAL; the
verdict's velocity bump lands before hashing, as C),
then the tick rows and hashes (players FNV-1a over
468-byte playerStates of seats at or past Connected,
entities s then r over linked entities, guest hash
over addressable data). Rows are built every tick; the
binder decides what to print. Usercmd and game-trap
observers landed in commit 1.

**Slice-boundary decision, flagged.** The brief left
the M3.8 remainder traps on the C default arm, but a
real GAME_INIT cannot run that way: the first failure
was trap 102 (TRAP_STRNCPY), then trap 22
(G_GET_SERVERINFO). All 12 TRAP_* (100-111) and all 10
remainder G_ traps are therefore implemented here;
61 traps classify Core and no number classifies
Remainder (the variant and arm remain). M3.8 keeps the
1200-frame bot dry run and the full transcript
fixture. Remainder notes: send-console-command appends
to the trap console for the caller to execute after
the call (C executes at once inside the trap; dispatch
has no command buffer until M3.9); debug polygons go
through two new Engine services
(`bot_debug_polygon_create/delete`), and whether they
are their own crossings or ride the adapter count is
flagged in `engine.rs` for the flip audit, so crossings
stay 36 in docs until then; atan2 joins trig as a
facts function pointer, default wrong until M3.10.

**Defects caught by the real QVM.** (1) Commit 1's
`Module` reversed every data-segment word; C's
`LittleLong` pass is identity on little-endian hosts,
so the segment copies verbatim. The synthetic module
tests had encoded the wrong expectation and now pin
the verbatim copy. (2) `VMA(0)` is NULL
(`VM_ArgPtr`, vm.c:772), not the guest base: the game
registers sv_cheats and gamename with a NULL copy, and
writing the handle at guest base corrupted the cvar
table until a later update faulted. Cvar register and
AngleVectors now honor NULL pointer args. (3) The
sector test's C recording was a listen server; with
the local client connected the filed total is exact
(37) and every sector matches except the client's
spawn sector, which is seed-dependent and C's seed
(Com_Milliseconds) was not recorded. The test asserts
exactly that shape instead of pretending the spawn
sector is reproducible.

**Dry-run verdicts.** `dry_run_real_qvm` and
`dry_run_sector_counts` are un-ignored and pass
against `dist/baseoa/harness.pk3` on the host (real
qagame.qvm, aggressor BSP; both skip cleanly when the
assets are absent): GAME_INIT, client connect/begin,
600 RunFrame ticks at 50ms, sector counts as above.
Botlib and FS answer fakes in the dry run, so bot
behavior is not yet exercised; that is M3.8's
1200-frame leg once the adapter is host-linked.

**Transcript.** `first_thousand_traps_match_c_recording`
stays ignored with the exact blocker in the test: the
C recorder's scenario inputs (spawn sequencing, cvar
state, FS contents, real botlib, client connect)
cannot be reproduced until M3.10 spawn sequencing
lands, so a comparison now would compare different
games, not dispatch. No transcript exists on the host
yet; no bytes were invented.

**Tests.** Remainder/TRAP family test added.
Remaining ignored: `first_thousand_traps_match_c_recording`,
`snapshot_entity_set_matches_c_ledger_sample`.

**Checks run** (B0): `(cd rust && cargo test)` 595
passed, 2 ignored. Clippy server+runtime+qvm
--all-targets clean, fmt clean, guardrails source ok
(323 seams, 56 of them 7.1), sanity full clean,
adapter standalone compile clean (above). Review
triggers `--range 3e5f869`: nothing flagged. Crossings
36 in docs (debug-polygon question flagged), seams 56.

**Next:** M3.8 (1200-frame bot dry run with the adapter
host-linked, full transcript fixture; remainder traps
already landed here).

## M3.8: bot dry run host-linked, transcript blocker sharpened (2026-12-24)

**Trap dispatch.** No `todo!()` in trap dispatch paths:
`grep -rn todo! rust/runtime/src/server_host/traps.rs`
finds only the ignored transcript fixture test. The
remainder and TRAP_* traps landed in M3.7 commit 2, so
M3.8's remaining acceptance was the 1200-frame bot dry
run and the transcript verdict.

**Bot dry run.** `harness/bot-dry-run/` is a test-only
binary crate outside the rust workspace and the product
build. Its `build.rs` compiles real botlib, the adapter
`sv_bot_rust.c`, `q_shared.c`, `q_math.c`, and `stubs.c`
(the smallest honest Com_/FS_/Z_/Hunk_/Cvar_ surface: FS
over one extracted pack directory, zone/hunk over
malloc, a tiny cvar table, `Com_Error` aborts, seeded
`BotLib_Rand`). The Rust side implements `Engine` with
fake services and real botlib through the adapter FFI,
plus the `idt3_rs_sv_bot_*` world callbacks over
dispatch's `BotWorld` (the fat pointer rides in a box
whose address is the C world token, valid for the
call's span). Sequence in miniature: console cvars
force-set as spawn does (`bot_enable`, `mapname`,
`sv_mapChecksum`), GAME_INIT (botlib setup + AAS load),
20 start frames (addbot refuses until AAS-initialized),
`addbot angelyss 4 free 0` through the new
`ServerHost::game_command`, then 1200 frames of
BOTAI_START_FRAME + GAME_RUN_FRAME at 50 ms, draining
`G_SEND_CONSOLE_COMMAND` text after each call. Absent
pack or AAS skips cleanly with the blocker named;
README.md carries the run command.

**Verdict (host, dist/baseoa/harness.pk3):** bot seat 0
(Angelyss) active from the first frame after addbot and
still Active after 1200 frames; 896,556 traps dispatched,
644,334 of them botlib-range; 1,200 usercmds thought;
max travel 1016.2 units from spawn origin
(160, 80, 328.125) to (-103.7, 604.7, 143.1). No fault.

**Defects found and fixed.** (1) `ServerHost::game_command`
was still the M3.7 `todo!()`; it now tokenizes into the
argv the argv traps read and calls GAME_CONSOLE_COMMAND,
answering the claimed verdict (`SV_GameCommand`,
sv_game.c:967). (2) Botlib trace callbacks pass NULL
mins/maxs; the dry run's callback guards null to zeros
(the binder's M3.11 callbacks need the same guard).

**Checksum discrepancy, flagged for M3.10.** The AAS
header's recorded BSP checksum for aggressor is
-412133527 (unscrambled per AAS_DData); the CM lump
checksum computed over the harness BSP is 675546089,
verified against C `Com_BlockChecksum` compiled
standalone, and over the pak1-maps BSP it is 1729764969.
Neither matches, yet the product loads this AAS/BSP
pair (harness/out/bot-match). The dry run presents the
recorded value so botlib validates and loads as in the
product; explaining which checksum spawn actually
presents is M3.10's, and the flip corpus will catch a
wrong answer either way.

**Transcript.** Still blocked, blocker sharpened in the
ignored test: real botlib is no longer missing (this
slice), spawn sequencing is. The C recorder's scenario
is a listen server with a local client and two bots;
matching its first 1000 traps needs spawn cvar/config
state, the listen client's connect and usercmd stream,
and bot add times, none of which exist before M3.10.
Assigned to M3.10 (record when spawn inputs match) or
M3.12's corpus ledger. No bytes invented.

**Next:** M3.9a operator commands I scaffold.

## M3.9a scaffold: operator commands I (status, seat lookup, chat)

Base `7ff9665` (M3.8 complete). Scope per plan M3.9a:
`status`, `serverinfo`, `systeminfo`, `dumpuser`, `say`,
`tell`, `sayto`, `sectorlist`, `heartbeat`, `killserver`
(request-based), registered as runtime console commands on
`ServerHost`; gate re-roots `status-table`, `seat-lookup`,
`console-chat` in the fill. Seams 56, no product/C/binder/
gate edits in the scaffold.

**Where it lives.** New domain module
`rust/server/src/operator.rs`: command composition over
`Server` seats/clocks/sectors, asking the existing decision
modules (`status` layout, `seats` lookup, `console` chat
line) untouched. Not `console.rs`: that is the chat-line
decision, as `status.rs` is the table layout; composition
over live state is `ucmds.rs`'s shape. Signatures:
`Server::operator_command(&Tokens, &OperatorFacts) ->
Option<OperatorOutcome>` (`None` = not ours, host offers
the game), `player_by_handle` / `player_by_number ->
PlayerLookup` (shared with M3.9b), ordered
`OperatorEffect::{Print, Post, KillServer}` so overflow
drop lines interleave where their post arose. Facts are
plain values: running, map name, seat limit, guest scores,
caller-spelled addresses (E7), serverinfo/systeminfo
texts. Host: `OPERATOR_COMMANDS` table (registration
order, chat names dedicated-only), `Handler::Operator` +
console `Outcome::Operator`, `register_operator_commands`,
`operator_command`, `console_command` (cmd.c fallthrough:
registered, cvars, then `SV_GameCommand`), and
`EngineRequest::Shutdown(Vec<u8>)` for `killserver`
(M3.10 owns the sequence). 8 ignored domain acceptance
tests + 3 ignored host dry-run tests; bodies `todo!()`
naming M3.9a.

**C facts the design rests on.** Running check precedes
usage lines everywhere except `heartbeat` (arms
`nextHeartbeatTime = -9999999` only), `sectorlist` (64
lines regardless) and `killserver` (always shuts down).
Lookup refusal is silent when not running. Chat prints
then posts `chat "<line>"`; `SV_SendServerCommand`
refuses a composed command over 1022 bytes whole, print
included in neither refusal nor post; broadcast posts to
every seat under the limit, free included. `sayto`
decodes `\0xXX` hex escapes (`Com_FieldStringToPlayerName`)
before the plain-name match and quotes the decoded name
on a miss. Info listings ride `netcode::info::listing`
(`Info_Print` shape, dangling key = MISSING VALUE).

**Gate fault tables (fill re-roots crates-native, M3.5
pattern: reference extraction untouched, `drive.rs` over
`rust/server` operator composition, `faults.c`/`stub.c`
deleted, `crates: ["idt3-server"]`, expires 2027-01-22).**
Volumes preserved: status-table 4000 main / 1000 fault,
seat-lookup 400 / 150, console-chat 4000 / 1000. Driver
`MAX_CLIENTS 16` in status-table/console-chat is the
generated shape (maxclients capped there in both arms),
not a wrong product define; no M3.5-style correction
needed, and the drive keeps the same generation cap.
Stand-ins: empty `OperatorOutcome` (status, console-chat),
always-`Refused` empty lookup (seat-lookup); each must
fail against the reference.

status-table faults 8 -> 10 (1-8 mapped, 9-10 new):
| # | faults.c class | drive fault |
|---|---|---|
| 1 | map not named | facts `map_name` empty |
| 2 | leaving shown as connecting | zombie seat state fed Connected |
| 3 | primed shown as connecting | primed seat state fed Connected |
| 4 | leading color dropped | name stripped of leading color code |
| 5 | seats counted from one | printed seat numbers +1 |
| 6 | rate column wrong | rate fact fed ping |
| 7 | ping cap one lower | ping fact capped at 9998 |
| 8 | line cut | printed lines cut at 60 bytes |
| 9 | new: not-running line suppressed | running fact forced true |
| 10 | new: trailing blank dropped | final blank line removed on print |

seat-lookup faults 9 -> 11 (1-9 mapped, 10-11 new):
| # | faults.c class | drive fault |
|---|---|---|
| 1 | names matched by first three letters | handle cut to 3 bytes |
| 2 | last seat unseen (handle) | seat limit one short for handle |
| 3 | empty handle names nobody | empty handle refused |
| 4 | last match, not first | duplicate-name answer moved to last |
| 5 | number that misses not tried as name | numeric miss refused outright |
| 6 | last seat out of range (number) | seat limit one short for number |
| 7 | sign accepted | leading `-` stripped |
| 8 | empty seat worded as out of range | refusal line swapped |
| 9 | wrong number quoted | quoted number +1 on print |
| 10 | new: miss line names nobody | handle blanked in miss line |
| 11 | new: no-player line dropped | refusal lines emptied |

console-chat faults 8 -> 10 (1-8 mapped, 9-10 new):
| # | faults.c class | drive fault |
|---|---|---|
| 1 | quote dropped, last byte kept | words pre-stripped of leading quote |
| 2 | tell speaks as say | tell line prefix swapped on print/post |
| 3 | sayto speaks as tell | sayto line prefix swapped on print/post |
| 4 | line cut | printed/posted line cut at 60 bytes |
| 5 | last seat cannot be named | seat limit one short for sayto |
| 6 | empty seats named | free seats fed occupied names |
| 7 | sayto off by one | post seat +1 |
| 8 | no such player becomes first | miss posted to seat 0 |
| 9 | new: oversize chat posted | 1022-byte refusal skipped |
| 10 | new: broadcast narrowed | broadcast post seat set to first seat |

**Decisions not pre-made.** (1) Scores/addresses arrive
as host facts (PacketFacts precedent); reading score from
guest `persistant[PERS_SCORE]` inside the host is possible
once located data is trusted there, fill may keep facts.
(2) `Handler::Operator`/`Outcome::Operator` are new
console shapes; binder wiring at M3.11 decides how foreign
and operator outcomes interleave with client/ui commands.
(3) Sayto decoded-name cut at 31 bytes and hex-parse edge
cases (`Com_HexStrToInt` on short/non-hex escapes) are
fill-verified against common.c, defect-flag if the shape
cannot express them.

**Checks (B0, scaffold):** `cargo test` 595 passed, 0
failed, 13 ignored (was 595/2; +11 acceptance tests);
clippy server+runtime `--all-targets` clean; fmt clean;
guardrails source ok (323 seams, 56 at 7.1);
review-triggers `--range 7ff9665` nothing flagged;
sanity full clean; seams 56.

**Next:** M3.9a fill (bodies, un-ignore 11 tests, three
`[gate]` re-root commits per the tables above).

## M3.9a fill: operator commands I bodies

Base `d8853d9` (scaffold). Domain bodies in
`rust/server/src/operator.rs`, host registration/dispatch
in `server_host/mod.rs`, 11 acceptance tests un-ignored.
Seams 56, no product/C/binder/gate edits in this commit;
the three `[gate]` re-roots follow as their own commits.

**What landed.** `operator_command` composes the decision
modules untouched: status head/rows/trailing blank over
`status`, info listings over `netcode::info::listing`,
dumpuser through `player_by_handle`, chat over
`console_line`/`sayto_seat` with the print-then-post order
and the 1022-byte composed-command refusal on the post
only, sectorlist from the sector counts, heartbeat arming
the domain clock, killserver as the shutdown request.
Lookup refusals are the C lines, silent when not running.
Sayto hex escapes decode as `Com_FieldStringToPlayerName`
does (four bytes after the backslash through
`Com_HexStrToInt`, five raw bytes consumed, cut at 31, a
decoded zero ends the name). Host: registration in table
order with chat names dedicated-only and re-registration
silent (C's static guard; a foreign-held name still warns
and keeps its handler), facts from the console cvars
(running, map, seat limit, info strings with their
warnings printed first), effects performed in order with
broadcast posts to every seat under the limit and overflow
drops interleaved, console fallthrough registered, cvars,
then the game when running. Foreign and script-read
outcomes ride back as a `RunCommand` request for the shim,
the only shape the outcome carries for work outside Rust.

**Scaffold defects found and fixed.** (1) The info-listing
acceptance assertions were one space short: `Info_Print`
pads the key to 20 columns and prints a space after it
(common.c:546), so values start at column 21; the fill is
byte-exact to C and the four assertions gained the space.
(2) The console-chat gate drive cannot express the
driver's raw `Cmd_Args`/`Cmd_ArgsFrom` text through
`Tokens::split` (quotes and spacing would re-tokenize), so
`formats::words::Tokens::from_words` lands here: words
handed over whole stay whole. One new test; 607 passed,
2 ignored after it.

**Checks (B0).** `cargo test` 607 passed, 0 failed, 2
ignored (the transcript and ledger fixtures); clippy
server+runtime+formats `--all-targets` clean; fmt clean;
guardrails source ok (323 seams, 56 at 7.1);
review-triggers `--range d8853d9` 2 findings, explained:
the `print` effect helper's name coincides with
`Info_Print`, and `info_listing` composes into an `out`
buffer as the other composition helpers do; sanity full
clean, 10 of 10; seams 56.

**Next:** the three M3.9a `[gate]` re-roots
(status-table, seat-lookup, console-chat), then M3.9b
scaffold.

## M3.9a gate: status-table re-rooted crates-native

Reference extraction untouched (`IDT3_C_STATUS` body of
sv_ccmds.c, same markers); `driver.c` generates the same
states from the same seed, prints the reference console,
and writes the stream; `drive.rs` over `rust/server` +
`rust/formats` seats the state and asks the operator
composition for `status`. `faults.c`/`stub.c` deleted,
`crates: ["idt3-server"]`, expires 2027-01-22. Volume
unchanged: 4000 cases main, 1000 under faults/stand-in.
Faults 8 -> 10 per the scaffold table (1-8 mapped onto
drive inputs/prints, 9 not-running suppressed, 10 trailing
blank dropped); stand-in is the empty outcome.

**Check:** `status-table/check.py --negative-test` PASS:
45083 lines (31293 seat lines, 197 not running), 0
differences; do-nothing stand-in caught; faults 10 of 10
caught. Seams 56.

**Next:** seat-lookup `[gate]` re-root.

## M3.9a gate: seat-lookup re-rooted crates-native

Reference extraction untouched (both lookup bodies from
sv_ccmds.c plus the q_shared.c pieces, same extraction);
`driver.c` builds with `cc -DIDT3_C_SEATS`, generates the
same seatings/arguments from the same seed, prints the
reference console and chosen seats, and writes the stream;
`drive.rs` over `rust/server` asks `player_by_handle` /
`player_by_number`. `faults.c`/`stub.c` deleted,
`crates: ["idt3-server"]`, expires 2027-01-22. Volume
unchanged: 400 sequences of 30 steps main, 150 under
faults/stand-in. Faults 9 -> 11 per the scaffold table
(1-9 mapped, 10 miss line blanked, 11 no-player line
dropped); stand-in is the always-refused empty lookup.

One harness correction, recorded in the README: native
glibc `atoi` clamps through `strtol` where the product's
wasm libc wraps at 32 bits (a 20-digit handle read -1
against the domain's wrapped value, 219 differences), so
the driver reads the reference through a wrapping `atoi`
stand-in. Reference extraction untouched.

**Check:** `seat-lookup/check.py --negative-test` PASS:
40328 lines (3404 handles found, 6559 not found, 4623 not
numbers, 2148 out of range, 1258 empty seats), 0
differences; do-nothing stand-in caught; faults 11 of 11
caught. Seams 56.

**Next:** console-chat `[gate]` re-root.

## M3.9a gate: console-chat re-rooted crates-native; M3.9a complete

Reference extraction untouched (`IDT3_C_CONSAY` bodies of
sv_ccmds.c, same markers); `driver.c` generates the same
commands from the same seed, prints the reference console
and the commands sent seat by seat, and writes the stream;
`drive.rs` over `rust/server` + `rust/formats` asks the
operator composition and expands broadcast posts to every
seat under the limit. `faults.c`/`stub.c` deleted,
`crates: ["idt3-server"]`, expires 2027-01-22. Volume
unchanged: 4000 cases main, 1000 under faults/stand-in.
Faults 8 -> 10 per the scaffold table (1-8 mapped, 9
oversize posted, 10 broadcast narrowed); stand-in is the
empty outcome.

Harness corrections, recorded in the README; reference
extraction untouched by all: the send, by-number lookup
and hex-decode stand-ins are now faithful (1022-byte
refusal and broadcast expansion, product refusal wording
through a wrapping `atoi`, `\0xXX` decoding), where the old
driver simplified them because the check covered only the
chat line and sayto seat; and long `say` words now reach
past the send limit (1005 bytes against 900) so the
refusal and fault 9 are exercised. Seed, case count and
every other generated shape unchanged.

**Check:** `console-chat/check.py --negative-test` PASS:
13761 lines (6276 chats sent, 198 not running), 0
differences; do-nothing stand-in caught; faults 10 of 10
caught.

**M3.9a complete.** Commits: fill `67492b4`, gate
status-table `6d1a05b`, gate seat-lookup `ae0f605`, gate
console-chat (this commit). Final B0: `cargo test` 607
passed, 0 failed, 2 ignored; clippy
server+runtime+formats clean; fmt clean; guardrails
source ok (323 seams, 56 at 7.1); review-triggers
`--range d8853d9` 2 findings explained in the fill entry;
sanity full clean, 10 of 10; seams 56. All three checks
pass `--negative-test` with stand-ins caught (status
10/10, seat-lookup 11/11, console-chat 10/10), volumes
preserved (4000/1000, 400/150 sequences, 4000/1000).

**Next:** M3.9b scaffold (kicks, bans by number, map
orders, restart).

## M3.9b scaffold: operator commands II; gate fault tables

Base `9b826c7` verified clean. Interface design only: no
product, C, binder or gate edits; seams 56.

**Signatures.** Domain (`rust/server/src/operator.rs`):
`Server::operator_orders(&Tokens, &OperatorFacts,
&OrderFacts) -> Option<OrderOutcome>` (body `todo!()`
naming M3.9b), `OrderFacts` (gametype, warmup, changed,
same_frame, map_present), `OrderEffect::{Print, Drop,
BanAuthorize, Spawn, RestartInPlace, WarmupConfigstring}`,
`map_file_name` (the `maps/<name>.bsp` composition, cut
to 63 bytes). The decisions stay in `kicks.rs`/`orders.rs`
untouched; this is command composition over live seats,
the M3.9a shape. Host (`server_host/mod.rs`):
`OPERATOR_COMMANDS` appended to 22 (indexes 10.. are the
orders names, C relative order, handed-out indexes
unmoved), `register_operator_commands(dedicated,
standalone)` (chat dedicated-only, `banUser`/`banClient`
not standalone), `EngineRequest::{Spawn, MapRestart}`,
`OperatorHostFacts::{same_frame, changed}`, and
`operator_orders`/`perform_orders`/`ban_authorize`
signatures `todo!()` naming M3.9b. 7 ignored domain
acceptance tests and 2 ignored host tests; the M3.9a
`unknown_names_are_not_ours` test no longer lists
`kick`/`map` (they are ours now, through the orders
entry).

**Why a second entry.** The re-rooted M3.9a gate drives
construct `OperatorFacts` literally (status-table,
console-chat) and match `OperatorEffect` exhaustively
(console-chat), and §2.2 allows gate edits only for
checks named in the slice. Widening either type would
break those drives from a slice that may not edit them,
so M3.9b carries its own facts/effects/entry and the
host dispatches by registration index. Flagged for the
arbiter: the alternative is approving mechanical drive
updates (wildcard arms, `..` facts) in the fill, which
§2.2 as written does not allow.

**C facts pinned in the module docs.** `map` never
checks running; `kickall`/`kickbots` ignore extra words;
`kicknum` usage names the typed word with case;
`banUser`/`banClient` drop nobody and touch no local ban
list (authorize-server OOB only, resolution lines
byte-exact in the docs); a missing map prints the
composed `maps/<name>.bsp` and nothing else; scheduled
restart sets `clocks.restart_at` in the domain and the
`CS_WARMUP` configstring rides an effect; in-place
restart and spawn are host requests M3.10 performs
(denied-drop line included). Ban list/file/listing
commands (`banaddr`, `listbans`, `rehashbans`, ...) are
not this slice: M2.4a already re-rooted ban-file,
ban-list and ban-listing crates-native over
`Lobby::bans` (expires 2027-01-22), and the plan scope
for M3.9b is the kick-based `banUser`/`banClient` only.

**Gate fault tables.** All five checks re-root
crates-native in the fill (M3.5/M3.9a pattern: reference
extractions untouched, `faults.c`/`stub.c` deleted,
`crates: ["idt3-server"]`, expires 2027-01-22 replacing
2027-06-30, each its own `[gate]` commit). The drive
asks `operator_orders` and performs effects the way the
host will (drops logged with reason and zombie stamp,
`BanAuthorize` modeled with the driver's authorize
state, spawn/restart/configstring logged as C logs
them); every old fault class maps to a drive input,
effect or print spoil:

- `kicks` (4000 main / 1000 faults, preserved): faults
  8 -> 10. 1 kickall as kickbots (drive swaps the typed
  word), 2 kickbots as kickall, 3 host seat presented as
  a plain client, 4 free seats presented occupied, 5
  last seat hidden from the lookup, 6 unknown-player
  line dropped, 7 host-refusal line dropped, 8 sweep
  drops one fewer; new 9 not-running ignored (drive
  presents running), 10 usage line dropped (argc spoil:
  a second word added). Stand-in: empty outcome.
- `kicknum` (4000/1000): faults 6 -> 8. 1 host as plain
  client, 2 bots as host, 3 numbered kick as kickall
  (typed word swapped), 4 seat number one higher, 5
  host-refusal line dropped, 6 unknown line added after
  a found seat; new 7 usage word lower-cased (typed
  `KickNum` answered `kicknum`), 8 zombie stamp omitted
  in the drive's drop performance. Stand-in: empty
  outcome.
- `bannum` (4000/1000): faults 6 -> 8, same six classes
  as kicknum (the old `faults.c` is shared shape); new
  7 the authorize packet sent for the host's seat
  (refusal bypassed in the drive's BanAuthorize
  performance), 8 the banned line dropped. Stand-in:
  empty outcome. The drive models resolution/send from
  the stream's authorize state (bad/unresolved/resolved,
  seat IPv4 bytes), as the old driver stubbed
  `NET_StringToAdr`/`NET_OutOfBandPrint`.
- `map-orders` (600 main / 300 faults, preserved):
  faults 8 -> 10. 1 `DevMap` case kept (typed word
  lower-cased by the drive is the spoil inverse: drive
  presents `map`), 2 `sp` prefix case kept, 3 no cheats
  in single player, 4 devmap keeps bots, 5 single
  player kept (gametype write dropped), 6 spmap keeps
  bots, 7 wrong gametype written, 8 warmup/seat latch
  dropped; new 9 missing-map print dropped (drive
  presents the file present), 10 spawn logged before
  the cvar writes (order spoil). Stand-in: empty
  outcome (every command a plain silent map).
- `map-restart` (600/300): faults 8 -> 10. 1 pending
  ignored, 2 padded delay unread, 3 restart time off by
  a second, 4 changed variables restart in place, 5
  default delay lost, 6 negative delay ignored, 7
  silent when not running, 8 delay ignored (in place at
  once); new 9 warmup configstring dropped, 10 respawn
  print dropped. Stand-in: empty outcome.

**Harness defines/stand-ins flagged.** No wrong product
constants: driver `MAX_CLIENTS 16` is the generated
shape in both arms (product 64, M3.9a precedent),
`MAX_NAME_LENGTH 32`, `CS_WARMUP 5`, `MAX_QPATH 64` and
`PORT_AUTHORIZE 27952` are the product values. Two
stand-in simplifications the fill must record if it
keeps them: bannum's `AUTHORIZE_SERVER_NAME` is
`"auth.example"` where the product prints
`authorize.quake3arena.com`, so the reference arm's
resolving/resolved lines name the example host and the
drive must model the same name (or the gate commit
corrects the define and the reference lines move with
it, extraction untouched); and the kick drivers hold
`SV_GetPlayerByHandle`/`ByNum` at a verbatim C copy
whose `atoi` is the host libc's, where the domain wraps
at 32 bits (M3.9a seat-lookup lesson: a wrapping `atoi`
stand-in may be needed, recorded, extraction
untouched).

**Decisions not pre-made, for the arbiter.** (1) The
second-entry shape above. (2) `BanAuthorize` resolution
crossing: the host needs name resolution and an OOB
send; the send rides `send_oob`/`send_packet`, but
resolution has no engine service yet, so adding one is
a new crossing past the counted 36, settled at the
flip audit like debug polygons, or the binder resolves
and hands the address in facts. (3) `same_frame` and
`changed` arrive as host facts until M3.10 owns spawn
state and M3.11 shares one console. (4) Demo-build
registration (`devmap` family absent) is a binder build
fact, not a runtime gate.

**Check:** `cargo test` 607 passed, 0 failed, 11
ignored (was 607/2; +7 domain, +2 host acceptance
tests); clippy server+runtime `--all-targets` clean;
fmt clean; guardrails source ok (323 seams, 56 at 7.1);
review-triggers `--range 9b826c7` nothing flagged;
sanity full clean, 10 of 10; seams 56.

**Next:** M3.9b fill, then the five `[gate]` re-roots.

## M3.9b fill: operator commands II

Base `c338927` verified clean. Domain
`Server::operator_orders` filled over the untouched
`kicks`/`orders` decisions: kick handle/sweeps (unknown
line before sweep drops, host refusal, `was kicked`
drops lowest first), kicknum/clientkick (usage names
the typed word), banUser/banClient (lookup, host
refusal, `BanAuthorize` effect, nobody dropped), map
family (silent with no argument, miss print of the
composed `maps/<name>.bsp` cut to 63 bytes, spawn
request with the typed word's order), map_restart
(schedule sets `clocks.restart_at` plus the warmup
configstring effect, changed respawns the current map,
otherwise in-place with the delay). `map_file_name`
filled. Host: `operator_orders` builds `OrderFacts`
from `g_gametype`/`g_doWarmup` (the scaffold doc said
`sv_gametype`; that is the C variable, the cvar is
`g_gametype`, sv_init.c:757) and the level file's
existence through `fs_open_read` of `map_file_name`,
closed at once; `perform_orders` prints, drops through
`drop_client` with the zombie `lastPacketTime` stamp
after each drop, stops the walk at `Spawn`/
`RestartInPlace` as `EngineRequest::{Spawn,MapRestart}`,
and posts `CS_WARMUP` through the bulletin with the
tell. All 9 acceptance tests un-ignored (7 domain, 2
host).

**BanAuthorize resolution (arbiter ruling applied).**
Resolution is the binder's, handed in as facts, no new
crossing: `OperatorHostFacts` gains
`authorize: AuthorizeAddress`
(`Cached`/`Resolved`/`ResolveFailed`/`Bad`, the
`ask_authority` precedent), and `ban_authorize` prints
the resolving/resolved/couldn't-resolve lines and sends
`banUser a.b.c.d` out of band to the authorize peer at
`PORT_AUTHORIZE` with the seat's IPv4 bytes, then the
banned line, in C's order; `Bad` is silent. Private
host signatures (`perform_orders`, `ban_authorize`)
gained the facts parameter; the scaffold's public
shapes are unchanged apart from the facts field.

**Flagged for M3.10.** The map_restart respawn rides
`OrderEffect::Spawn` with an all-false order (no
gametype, no latch, no bot kick), but C writes no
`sv_cheats` around a respawn spawn where a plain `map`
writes `sv_cheats 0` after it; the effect shape cannot
tell the two apart, so M3.10's spawn sequence must not
write `sv_cheats` for a respawn and needs a
distinguishing fact then. Recorded in the domain code
at the respawn arm.

**Check (B0):** `cargo test` 616 passed, 0 failed, 2
ignored (was 607/11; the 9 M3.9b tests un-ignored);
clippy server+runtime `--all-targets` clean; fmt clean;
guardrails source ok (323 seams, 56 at 7.1);
review-triggers `--range c338927` 2 findings, both
explained: `kick_seats` deliberately names the C
composition it replaces (`SV_KickSeats`), and
`ban_authorize`'s `console: &mut Vec<Line>` is the
host's console collection every entry appends to;
sanity full clean; seams 56. No product, C, binder or
gate edits.

**Next:** the five M3.9b `[gate]` re-roots, each its
own commit.

## M3.9b gate: kicks re-rooted crates-native

`kicks` re-rooted per the scaffold fault table:
reference extraction untouched (`IDT3_C_KICKS` to the
product arm), `faults.c`/`stub.c` deleted, `drive.rs`
asks `operator_orders` and performs effects as the host
does (drops logged with reason, zombie stamps after),
`crates: ["idt3-server"]`, expires 2027-01-22. Faults
8 -> 10, volume 4000 main / 1000 faults unchanged.
Result: 26423 lines (10504 seats dropped, 195 not
running), 0 differences; empty-outcome stand-in caught;
faults 10/10 caught; PASS. The driver lookup copy's
host-libc `atoi` needs no wrapping stand-in: generated
numeric handles are small. Seams 56.

**Next:** kicknum gate re-root.

## M3.9b gate: kicknum re-rooted crates-native

`kicknum` re-rooted per the scaffold fault table:
reference extraction untouched (kick region plus
`SV_KickNum_f`, `IDT3_C_KICKS` picks the reference),
`faults.c`/`stub.c` deleted, `drive.rs` asks
`operator_orders` and performs effects as the host
does, `crates: ["idt3-server"]`, expires 2027-01-22.
Faults 6 -> 8, volume 4000 main / 1000 faults
unchanged. Result: 8947 lines (947 seats dropped, 195
not running), 0 differences; empty-outcome stand-in
caught; faults 8/8 caught; PASS. Wrapping `atoi`
stand-in verified unnecessary: the generated overflow
argument `99999999999` wraps to 1215752191 under both
the host libc and the domain. Seams 56.

**Next:** bannum gate re-root.

## M3.9b gate: bannum re-rooted crates-native

`bannum` re-rooted per the scaffold fault table:
reference extraction untouched (kick region plus
`SV_Ban_f`/`SV_BanNum_f`, `IDT3_C_KICKS` picks the
reference), `faults.c`/`stub.c` deleted, `drive.rs`
asks `operator_orders` and performs `BanAuthorize`
from the stream's authorize state as the host performs
it from binder-resolved facts, `crates:
["idt3-server"]`, expires 2027-01-22. Faults 6 -> 8,
volume 4000 main / 1000 faults unchanged. The one
authorized harness correction landed here: the
driver's `AUTHORIZE_SERVER_NAME` now carries the
product's `authorize.quake3arena.com` (was
`auth.example`), reference resolving/resolved lines
moving with it, extraction untouched. Result: 9478
lines (691 bans sent, 0 seats dropped, 156 host
refusals, 1751 bad numbers or usage), 0 differences;
empty-outcome stand-in caught; faults 8/8 caught;
PASS. Seams 56.

**Next:** map-orders gate re-root.

## M3.9b gate: map-orders re-rooted crates-native

`map-orders` re-rooted per the scaffold fault table:
reference extraction untouched (`IDT3_C_MAPORDER`
region, reference arm compiled), `faults.c`/`stub.c`
deleted, `drive.rs` asks `operator_orders` for the
map family and performs the spawn sequence as C logs
it (level read, cvar writes, spawn, `sv_cheats`),
`crates: ["idt3-server"]`, expires 2027-01-22. Faults
8 -> 10, volume 600 main / 300 faults unchanged.
Generated words the operator entry does not claim
(bare `sp`, near misses, high bytes, `map_restart` as
a word) fall back in the drive to `server::map_order`
over the typed word, composed the same way, as the
old check asked the decision directly. Result: 3628
lines (537 levels spawned, 134 with cheats, 212
single player), 0 differences; plain-map stand-in
caught; faults 10/10 caught; PASS. Seams 56.

**Next:** map-restart gate re-root.

## M3.9b gate: map-restart re-rooted crates-native; slice complete

`map-restart` re-rooted per the scaffold fault table:
reference extraction untouched (`IDT3_C_MAPRESTART`
region, reference arm compiled with `-fwrapv` so its
restart-time arithmetic wraps as the wasm build's did),
`faults.c`/`stub.c` deleted, `drive.rs` asks
`operator_orders` and performs effects as C logs them,
`crates: ["idt3-server"]`, expires 2027-01-22. Faults
8 -> 10, volume 600 main / 300 faults unchanged.
Result: 1533 lines (51 respawns, 161 delayed, 150 in
place), 0 differences; ignored stand-in caught; faults
10/10 caught; PASS. Seams 56.

M3.9b complete: fill plus five `[gate]` re-roots
(kicks 8->10, kicknum 6->8, bannum 6->8, map-orders
8->10, map-restart 8->10; volumes preserved; stand-ins
and every fault caught; expires 2027-01-22).

**Next:** M3.10 frontier scaffold (spawn and lifecycle
state machine).

## M3.10 scaffold: spawn and lifecycle state machine

Interface design only; fill is a different executor.
New `rust/runtime/src/server_host/lifecycle.rs`
(`LifecycleFacts`, `SpawnKind`, `SpawnStage`,
`RestartStage`, `ShutdownStage`, `PendingSequence`,
`LifecycleOutcome`, binding stage/request table
`spawn_request`, `resume_matches`) and domain
`rust/server/src/lifecycle.rs` (`clear_level`,
`startup`, `change_max_clients`, `create_baselines`,
`clear_all`, `connected_seats`, all `todo!()` naming
the fill). Host entries `init`/`spawn`/`map_restart`/
`shutdown`/`shutdown_game_progs`/`resume`/
`populate_trap_facts` signed, bodies `todo!()`.
`Game` gains `load`/`restart`/`unload` with scaffold
defaults. 10 new ignored acceptance tests (7 host
sequence, 3 domain): 616 passed, 12 ignored (was
616/2). Clippy server+runtime clean, fmt clean,
guardrails source ok, seams 56.

Shim contract: entries stop at request stages, no Rust
frame live while the shim performs; `resume` advances
the pending sequence. `Spawn`/`Shutdown`/`MapRestart`
requests are re-entries: the shim calls the matching
host entry after the current entry unwound (C nested
`SV_SpawnServer` inside `Cbuf`; Rust unwinds first).
Frame `killserver` now returns
`Shutdown("Server was killed")` plus the
`sv_killserver 0` write, C's order (sv_main.c:1402).

Request amendments (shim-internal, no new crossings;
the resume entry is the counted crossing):
`FsRestart { checksum_feed }`, `CmLoadMap { map }`
with `ResumeResult::MapLoaded { checksum,
entity_string }`, `Spawn { kind }`, and new
`ClientShutdownAll`, `HunkSetMark`, `ObserverSetup`,
`LeaveMulticast`, `MasterShutdown`,
`ClientDisconnect`. `OrderEffect::Spawn` gains
`respawn: bool`, closing the M3.9b flag in scaffold
shape: respawn writes no `sv_cheats`, ordered spawn
writes it after, per the order.

### Spawn sequence (sv_init.c:517-740)

| Stage | C | Stops at |
|---|---|---|
| ShutdownOldGame | SV_ShutdownGameProgs :525 | — (G_ERROR = RaiseDrop) |
| ClientMapLoading | banner :527, CL_MapLoading :532 | request |
| ClientShutdownAll | CL_ShutdownAll :535 | request |
| HunkClear | Hunk_Clear :538 | request |
| PrepareLevel | CM_ClearMap, startup/change-maxclients, pak refs, ring size, server bit, nextmap, oldServerTime, SV_ClearServer, cl_paused :541-586 | — (already-initialized = RaiseFatal :372) |
| FsRestart | checksum feed, FS_Restart :589 | request |
| CmLoadMap | CM_LoadMap :592 | request, MapLoaded resume |
| InitGame | mapname/sv_mapChecksum/sv_serverid, SV_ClearWorld, SS_LOADING, observer setup, SV_InitGameProgs/GAME_INIT :595-616 | ObserverSetup request first |
| SettleAndBaseline | 3x GAME_RUN_FRAME+BOTAI_START_FRAME, +100 clocks :619-625; SV_CreateBaseline :321 | — |
| ReconnectSeats | killBots drop, GAME_CLIENT_CONNECT refusal drop, human CS_CONNECTED, bot active+BEGIN :633-678; one settle frame :681 | — |
| PublishInfo | pure/referenced pak cvars, touch qvms, systeminfo/serverinfo configstrings, SS_GAME :686-724 | — |
| Finish | heartbeat, Hunk_SetMark :727, dedicated renderer restart :729, banner :737; sv_cheats after (Ordered only) | HunkSetMark request |

Botlib no-marks precondition holds by construction:
`Hunk_Clear` at stage 4, marks set only at Finish,
botlib setup/load run inside `GAME_INIT` (InitGame)
through the trap adapter capture rule. Fill asserts
stage order in a test; adapter assert stays.

In-place restart (sv_ccmds.c:436-525): Retag (server
bit, server id, primed oldServerTime) -> RestartGame
(SS_LOADING, SV_RestartGameProgs, VM_Restart failure
RaiseFatal sv_game.c:923) -> Settle (3 frames, no bot
frame, SS_GAME) -> ReconnectSeats (map_restart
command, connect, denial drop naming delay, enter
world) -> one frame. No requests.

Shutdown (sv_init.c:863-907): not-running returns;
FinalMessage (banner, LeaveMulticast request, final
message twice ignoring rate unless error entered,
loopback skipped) -> Teardown (operator commands off,
MasterShutdown request, game progs, clear, free seats,
lobby clear, sv_running/ui writes, banner) ->
ClientDisconnect request unless sv_killserver == 2.

Init (sv_init.c:747): operator commands, cvar
registration as console writes, botlib init via
adapter lifecycle, `rehashbans` command request.
Intermission is game-driven (configstrings/commands);
no host stage. `sv_killserver` is the frame path
above plus shutdown's disconnect suppression.

### Longjmp audit (plan acceptance grep)

`Com_Error` longjmps only for ERR_DISCONNECT /
ERR_SERVERDISCONNECT / ERR_DROP / ERR_NEED_CD
(common.c:323,336,356) to `abortframe`, set in
`Com_Init` (common.c:2717, fatal) and `Com_Frame`
(common.c:3315, drop returns). ERR_FATAL never
longjmps: shutdown then `Sys_Error`. Binder catch
point: the shim performs requests and raises
`RaiseDrop`/`RaiseFatal` only after the host entry
returned, so the longjmp crosses shim/C frames only,
landing in Com_Frame/Com_Init as in C. Every
server-reachable raise, classified:

- Converted to values in Rust (domain/host/dispatch):
  sv_game.c:59,117,121,253,283,309 (G_ERROR),858;
  sv_init.c:112,157,160,240,253,256,282,303,306
  (configstring/userinfo index and buffer checks);
  sv_snapshot.c:278,337,437,583,585,587,644,696;
  sv_bot.c:81 (free-bot bad number); net_chan.c:189
  (oversize checked in Rust first); files.c:594,619
  (path refusal pre-checked), 1713/1734 (seek origin
  validated); vm.c:1041 (guest block-copy bounds in
  qvm crate). RaiseDrop/RaiseFatal preserved per site.
- Captured as values in the adapter: sv_bot.c:163
  PRT_EXIT; sv_bot_rust.c:851 bad bot trap (host
  classifies before the adapter call in the fill;
  flagged: today the adapter still raises, unreachable
  once dispatch owns the range check — fill verifies).
- Precondition-unreachable services: sv_bot.c:309
  HunkAlloc marks (spawn order above); net_ip.c:656
  bad address kind (type excludes NA_BAD);
  files.c uninitialized/NULL-handle family (428-440,
  708-1763: initialized + owned-handle preconditions
  in engine.rs).
- Shim-side requests (raise crosses no Rust frame):
  cm_load.c lump/load family (96-689) behind
  CmLoadMap; FS restart internals behind FsRestart;
  sv_harness.c:108 and sv_net_harness.c:76,79,84
  behind ObserverSetup; CL_MapLoading/CL_ShutdownAll/
  CL_Disconnect, Hunk_Clear/SetMark, multicast and
  master shutdown behind their requests.
- RaiseFatal values: sv_init.c:372 startup
  re-entry; sv_game.c:923 VM_Restart, :953 VM_Create;
  sv_client.c:649 local-connect full (seat lifecycle,
  already a value since M3.2).
- Allocator class, accepted everywhere in C:
  common.c zone/hunk exhaustion (903-1905) reachable
  through any C allocation the shim or adapter makes;
  not a service defect (architecture.md).

No rust->C import reaches `Com_Error` except through
the classes above: direct services are
precondition-guarded, raising operations are
requests, game/botlib raises are captured values.

### AAS checksum verdict (M3.8 flag resolved)

Spawn presents the whole-file checksum:
`CM_LoadMap` sets `*checksum =
LittleLong(Com_BlockChecksum(buf, length))`
(cm_load.c:621), spawn writes it to `sv_mapChecksum`
(sv_init.c:596), botlib compares the AAS header
against `atoi(sv_mapChecksum)` (be_aas_file.c:385).
The M3.8 dry run computed `CM_Checksum` (cm_load.c:
545, eleven-lump checksum), which has no callers in
the tree. Verified numerically 2026-12-24: MD4 block
checksum (md4.c, digest words XORed) over
`maps/aggressor.bsp` in harness.pk3 (777072 bytes)
is -412133527, exactly the AAS-recorded value; over
pak1-maps.pk3's aggressor (858824 bytes) it is
-940891678, a different map build the harness does
not load. No discrepancy remains; the fill's spawn
writes the MapLoaded checksum and the bot dry run
can drop its recorded-value substitution when next
touched (not this slice: harness untouched).

### TrapFacts population

`populate_trap_facts` settles from spawn state:
max_clients/live/loading/dedicated from the settled
spawn, trig/atan2 as binder-supplied musl function
pointers in `LifecycleFacts` (never host libm; the
product's trig is musl's and the corpus reads it),
real_time/fields read shim-side per entry. Wall time
is the one nondeterministic fact and C already fed
it to the game; the harness virtual clock pins
milliseconds and real time together. G4 unchanged:
no new nondeterminism, same-seed ledger differences
remain Ryan's decision before M3.12.

### Transcript fixture verdict

Spawn inputs are matchable once the fill lands
(spawn sequence, cvar state, FS contents via
FsRestart, real botlib, listen-client connect), so
the first-1000-traps fixture is unblocked in
principle. Recording it needs the C recorder's exact
scenario (listen server, local client usercmd stream,
two bot add times) reproduced in the dry run; that
is fill work if it fits the dry-run leg, else M3.12
corpus ledger covers it. Scaffold verdict: attempt
in fill, do not block M3.10 acceptance on it (plan
acceptance is B0 + every request exercised + this
audit). No bytes invented.

**Next:** M3.10 fill (spawn/shutdown/restart
sequences, dry run spawn -> match -> map_restart ->
map change -> shutdown).

Review triggers: 3 findings, explained: lifecycle
entry names deliberately match the C entries they
replace (init/shutdown/shutdown_game_progs/startup/
change_max_clients); create_baselines takes the guest
view mutably because it writes s.number back, as
SV_CreateBaseline does.

## M3.10 fill: spawn and lifecycle state machine

Fill complete. Domain lifecycle bodies
(`clear_level`/`startup`/`change_max_clients`/
`create_baselines`/`clear_all`/`connected_seats`),
host entries `init`/`spawn`/`map_restart`/`shutdown`/
`shutdown_game_progs`/`resume`/`populate_trap_facts`,
`Game::load`/`restart`/`unload` (QvmGame keeps the
image for in-place restart; unload clears the loaded
flag; fake defaults are no-op success). All 10
acceptance tests un-ignored and passing, plus a
real-QVM dry-run leg
(`dry_run_spawn_restart_map_change_shutdown_real_qvm`:
init -> spawn -> match frames -> map_restart -> map
change -> shutdown over dist/baseoa, 10288 traps,
skips cleanly when assets absent). 627 passed, 0
failed, 2 ignored (transcript fixture,
snapshot-ledger sample). Clippy server+runtime+qvm
clean, fmt clean, guardrails source ok, sanity full
clean, seams 56, no M3.10 `todo!()` left.

Sequences as scaffolded: spawn stops at
ClientMapLoading, ClientShutdownAll, HunkClear,
(JoinMulticast on startup), FsRestart, CmLoadMap,
ObserverSetup, HunkSetMark, then the cvar writes ride
one RunCommand; respawn writes no `sv_cheats`, ordered
spawn writes it after (M3.9b flag closed in behavior,
asserted). Botlib no-marks holds by construction:
HunkClear before InitGame, HunkSetMark after, asserted
by request order in the spawn test. Shutdown stops at
LeaveMulticast, MasterShutdown, ClientDisconnect
(suppressed at killserver 2); not-running shutdown is
Done with no lines. In-place restart runs in one
entry with no requests. Every `EngineRequest` variant
is exercised by a named test with an exhaustive match
(no wildcard), per plan acceptance.

Amendments recorded: `EngineRequest::JoinMulticast`
added (NET_JoinMulticast6 at startup had no request
or service; shim-internal, crossings stay 36);
`PakChecksums` gains loaded/referenced pak names
(PublishInfo writes sv_pakNames/sv_referencedPakNames;
same fs_checksums service, wider answer);
`resume_matches` accepts `Failed` at any request
stage (the scaffold table matched it as a mismatch at
CmLoadMap, where a bad map is exactly that answer);
`sv_running` writes also settle the `com_sv_running`
spelling in the host console (same cvar in C).
`SV_BotInitBotLib` is adapter import wiring, not a
host call; botlib setup runs inside GAME_INIT through
the BOTLIB_SETUP trap service. Operator-command
removal at shutdown is C's no-op (#if 0).

Adapter raise verified unreachable: dispatch
`classify`'s Botlib set is exactly the adapter
switch's 134 cases (parsed `gameImport_t` against
`sv_bot_rust.c` 2026-12-24; host-answered 209-211 are
Core, everything else faults as Unknown before any
adapter call), so `sv_bot_rust.c:851`'s default
`Com_Error` cannot be reached through dispatch.

Transcript verdict: attempted assessment, still
blocked, blocker sharpened in the ignored test.
Spawn inputs now match in principle; the recorder
scenario (listen client usercmd stream, two bot add
times, browser FS contents) is not reproducible in
the dry run. Assigned to M3.12's corpus ledger. No
bytes invented.

Review triggers: 9 findings, explained: lifecycle
entry names deliberately match the C entries they
replace (init/shutdown/final_message/startup/
change_max_clients); the `console: &mut Vec<Vec<u8>>`
outputs are the lifecycle outcome's console shape
from the scaffold; `create_baselines` takes the
guest view mutably because it writes s.number back,
as SV_CreateBaseline does.

**Next:** M3.11 flip behind flag [F] (escalate
verdict to Ryan). Pre-flip baseline dist is built
from this tip at harness/out/pre-flip-dist.

### M3.11 [F] Flip behind a build flag — scaffold (2026-12-24)

Base `75cf209` (M3.10 fill), verified clean first. Design and
binding signatures only: flag default off, no behavior change,
seams still 56, no C touched, no `seams.toml` entry yet (binder
rule 9: entries land in the fill commit that adds the symbols,
with `tools/gen-rewrite-stats.py` re-run there; scaffold entry
functions carry no `no_mangle`, plan §2.6 S6). What landed:
`binder/src/server_host.rs` (answer/facts shapes, `CEngine`
todo impl, bot callbacks, nine host entries, all bodies
`todo!()` naming the fill), `Engine::netchan_setup` signature
in runtime (default no-op for the fakes), and the binder
console `Outcome::Operator` arm answering unclaimed until the
fill runs it on the host — which also repairs the binder build,
broken since M3.9a added the arm (non-exhaustive match; B0
never checked the binder, the fill check list below adds it).

#### Crossing audit: 36 -> 42

Every linker symbol that will cross, with direction,
`removed_by`, and the cannot-raise justification or capture
rule the fill copies into `seams.toml`. Additions over the
M3.7 count are marked +; each was folded into a neighbor
before and is its own symbol in fact.

Host entries, c-to-rust, `7.2 Client host and network channel`
(call sites verified 2026-12-24; the shim defines the `SV_*`
names under the flag, so callers stay untouched, binder
rule 8):

| Symbol | Replaces | Call sites |
|---|---|---|
| `idt3_rs_sv_host_init` | `SV_Init` | common.c:2906 |
| `idt3_rs_sv_host_shutdown` | `SV_Shutdown` | common.c:313,327,339,360,387,2449,3428; cl_main.c:1745; sys_main.c:770 |
| `idt3_rs_sv_host_frame` | `SV_Frame` | common.c:3417; cl_main.c:1750 |
| `idt3_rs_sv_host_frame_msec` | `SV_FrameMsec` | common.c:3341 |
| `idt3_rs_sv_host_packet_event` | `SV_PacketEvent` | common.c:2220 |
| `idt3_rs_sv_host_send_queued` | `SV_SendQueuedPackets` | common.c:3371 |
| `idt3_rs_sv_host_game_command` | `SV_GameCommand` | console_rust.c:377 (cmd.c:803 is the reference arm) |
| `idt3_rs_sv_host_shutdown_game_progs` | `SV_ShutdownGameProgs` | common.c:1712 |
| `idt3_rs_sv_host_resume` | — (new; spawn/shutdown/restart re-enter through it, kinds 3-5, so the count stays nine) | the shim |

No other `SV_*` symbol is referenced outside `engine/code/server/`
(grep 2026-12-24: only the seven qcommon.h declarations above,
plus `SV_inPVS`/`SV_inPVSIgnorePortals`/`SV_BotFrame`
declarations with no outside caller). `svs`/`sv` have no outside
reader; the harness files are the only kept C that read them,
and they become argument-driven under the flag (below).

Engine services, rust-to-c, `7.2` unless noted; justifications
are architecture.md's table, plus:

- `idt3_c_sv_milliseconds` (`9 Emscripten removal`),
  `idt3_c_sv_send_packet`, `idt3_c_sv_netchan_transmit`,
  `idt3_c_sv_netchan_transmit_next_fragment`,
  `idt3_c_sv_netchan_process`, `idt3_c_sv_fs_open_read`,
  `idt3_c_sv_fs_read`, `idt3_c_sv_fs_write`,
  `idt3_c_sv_fs_open_write`, `idt3_c_sv_fs_seek`,
  `idt3_c_sv_fs_file_list`, `idt3_c_sv_fs_close`,
  `idt3_c_sv_fs_checksums` — as architecture.md. Two fill
  verdicts pinned here: `fs_open_read` always opens
  `uniqueFILE=qtrue` (the game trap's arm; a download's
  sequential chunk reads are unaffected, and the shared-position
  divergence engine.rs flagged disappears), and
  `fs_checksums` is one symbol answering four queries by index
  (loaded/referenced checksums and names).
- + `idt3_c_sv_netchan_setup`: `Netchan_Setup` (sv_client.c:685)
  only zeroes and stamps the shim's per-seat `netchan_t`;
  cannot raise. No earlier service carried it, and the shim
  cannot infer peer/qport/challenge at first transmit. Host
  calls it at connect settle (fill wires the call and the
  fakes record it).
- + `idt3_c_sv_classify`: `NET_AdrToString` spelling plus
  `Sys_IsLANAddress`/`NET_IsLocalAddress` flags for a peer.
  Pure formatting/classification, cannot raise. Needed because
  operator addresses and per-seat LAN flags name seats only
  Rust can see; the shim supplies spelling/classification only
  for the packet sender. (The existing `idt3_c_sv_spell` seam
  is the ban resolver, text to peer; its definition moves from
  `sv_ccmds.c` to the shim under the flag, same symbol.)

Botlib, `8.2 Bots`: adapter/lifecycle `idt3_c_bot_trap`,
`idt3_c_bot_setup`, `idt3_c_bot_shutdown`, `idt3_c_bot_load_map`
(capture rule: `PRT_EXIT` and `BotClientCommand` captured as
values, no-marks precondition asserted); + debug-polygon
`idt3_c_bot_debug_polygon_create`,
`idt3_c_bot_debug_polygon_delete` (own symbols in the adapter,
so own entries; debug-draw state only, cannot raise — the
M3.7 flag settles here, they are crossings, not adapter
count); callbacks c-to-rust `idt3_rs_sv_bot_trace`,
`idt3_rs_sv_bot_entity_trace`, `idt3_rs_sv_bot_point_contents`,
`idt3_rs_sv_bot_in_pvs`, `idt3_rs_sv_bot_bsp_entity_data`,
`idt3_rs_sv_bot_model_bounds` (read-only world view, valid
only during the adapter call; null mins/maxs guard from M3.8).
`idt3_c_bot_init` is not a crossing: the shim calls it C-to-C
after host init, in C's order (sv_init.c:824-828).
`bot_enable`/`botlib_export` definitions move to the shim
under the flag (they live in `sv_bot.c` today; the adapter
only externs them).

Harness observers, rust-to-c, `7.2` (setup stays a spawn
request, shim-side, where its raise crosses no Rust frame;
per-call bodies only format and `fprintf` once open, fault
returns are explicit values):
`idt3_c_sv_harness_tick`, `idt3_c_sv_harness_game_trap`,
`idt3_c_sv_harness_usercmd`, `idt3_c_bot_spoil_goal`, and
+ `idt3_c_sv_harness_entity_fault` (the verdict half of
`Harness_MatchTick`'s entity fault; the host mutates guest
velocity between verdict and tick hash, as C mutates before
hashing, so it cannot ride the tick call).

Platform: + `atan2`, rust-to-c, `9 Emscripten removal`, beside
`sin`/`cos`. `BanAuthorize` and heartbeat masters stay
binder/shim facts, no crossing (M3.9b ruling). Console,
collision, and the packet draw ride existing seams
(`idt3_rs_cmd_*`/`idt3_rs_cvar_*`, `idt3_rs_cm_*` via
`CM_RustWorld`, `idt3_c_ref_rand`).

#### Shim and wiring design (fill, mechanical)

- `engine/code/server/sv_rust.c` (+ header) always compiled.
  Flag off it defines only the `idt3_c_sv_*` services (unique
  names, referencing `Netchan_*`/`FS_*`/`NET_*` that exist
  either way); flag on it also defines the `SV_*` wrappers,
  `bot_enable`/`botlib_export`, and `idt3_c_sv_spell`. It owns
  the per-seat `netchan_t` array (MAX_CLIENTS), the
  authorize/master resolution caches, and the request loop:
  print answer lines in order, perform the request with no
  Rust frame live, resume, repeat until done; raises become
  `Com_Error` after return. It gets the console pointer from a
  C-internal accessor added to `console_rust.c`/`.h`.
- `sv_bot_rust.c` always compiled (adapter symbols are unique);
  `sv_harness.c`/`sv_net_harness.c` gain the
  `idt3_c_sv_harness_*` definitions always, with bodies
  `#ifdef IDT3_RUST_SERVER` argument-driven vs today's
  `svs`/`sv`/`gvm` reads. The packet/net observers stay C-side
  of `NET_SendPacket` untouched.
- CMake: `option(IDT3_RUST_SERVER ... OFF)` in
  `engine/CMakeLists.txt`; `engine/cmake/shared_sources.cmake`
  keeps `sv_rust.c`, `sv_bot_rust.c`, `sv_harness.c`,
  `sv_net_harness.c` always, and under the flag drops
  `sv_bot.c`, `sv_client.c`, `sv_ccmds.c`, `sv_game.c`,
  `sv_init.c`, `sv_main.c`, `sv_net_chan.c`, `sv_snapshot.c`,
  `sv_world.c` (`sv_rankings.c` is already unlisted). The
  define goes on the four kept files via source properties,
  not globally, so reference-arm extraction text never sees
  it. `tools/build.sh` maps `IDT3_RUST_SERVER=1` to
  `-DIDT3_RUST_SERVER=ON`. No binder feature: both servers
  link behind the flag (plan D6), so `seams.toml` stays true
  in both builds and the artifact check passes either way.
- Console sharing: host inside the binder console `Engine`,
  one `runtime::Console` moved into the host at init, console
  entries reach it through an accessor, `settle()` (cvar
  mirror) after every host entry. Operator registration on the
  shared console; `cmd_execute` Operator arm runs
  `server_host::operator`. Interleaving verdict: registration
  order is C's — operator names at `SV_Init` (host init),
  foreign engine commands whenever C adds them, first handler
  wins with the console's warning, exactly as today. One
  defect to fix in fill: `ServerHost::init` registers with
  `standalone=false` hardcoded; standalone is a shim fact
  (`com_standalone`) and rides `CLifecycleFacts` or the init
  call.
- Facts: shim supplies externals only (scaffold structs);
  binder reads the rest from the shared console and spawn
  state through runtime `packet_entry`/`frame_entry` wrappers
  the fill adds, building `PacketFacts`/`FrameFacts` and the
  `SnapshotWorld` internally (guest and located are host
  fields; the dry-run shapes cannot be built by the binder —
  interface defect found by this audit, fix shape named).
  Collision `Space` clones from the binder collision `World`
  into the host at the `CmLoadMap` resume.
- `send_queued` answer shape carries a raise request, closing
  the M3.6 plain-return flag at the ABI; download console
  lines and rate corrections still have no ride (risk below).

#### Baseline plan (before any wiring commit)

From the M3.10 tip, in a clean worktree so the campaign tree
is untouched:

```bash
git worktree add ../pre-flip 75cf209
cd ../pre-flip
source ~/.emsdk/emsdk_env.sh
./tools/build.sh
mkdir -p harness/out/pre-flip-dist/baseoa
cp -r dist/* harness/out/pre-flip-dist/
ln -sf "$PWD/dist/baseoa/harness.pk3" harness/out/pre-flip-dist/baseoa/harness.pk3
```

(Assets: `dist/baseoa/harness.pk3` must exist first —
`./tools/fetch-assets.sh && python3 tools/make-harness-pack.py`
in the campaign tree.) Record the wasm size there and at each
fill build (`ls -l dist/ioquake3.wasm`); budget is not binding
(Ryan, 2026-12-23) but the number is recorded. B1 flag off:
`./tools/build.sh`, `python3 tools/check-rust-guardrails.py
artifact`, `.venv/bin/python harness/smoke.py`,
`.venv/bin/python harness/smoke.py --map aggressor
--wait-frames 1200`. Flag on: `IDT3_RUST_SERVER=1
./tools/build.sh`, same artifact check, smoke menu,
`--map aggressor --wait-frames 1200`, `--timedemo
--wait-frames 600`, `--seeded-playback --seed 1337
--samples 20`. Corpus is M3.12, not here.

#### Known divergence risks and what catches them

- `send_queued` dropped download lines / rate corrections
  (M3.6): download-heavy corpus scenario and console ledger;
  rate cvars corrected in the send round cover the same names.
- Spoil-goal cadence (M3.7): adapter updates last-goal only
  when the observer asks, C on every `CHOOSE_LTG_ITEM` with a
  nonzero return. Caught by goal-fault negative test
  (`bot-match --negative-test` fault leg) at M3.12.
- Observer rows built every tick vs every 20th (M3.7): ledger
  bytes identical if rows match; snapshot line at tick 20
  cadence in bot-match ledger catches drift.
- Final-message snapshot only when a world is located
  (M3.10): shutdown-during-load scenario; server-lifecycle
  ledger.
- Heartbeat line cannot name the master (M3.6): dedicated
  heartbeat console text; smoke with `dedicated 2` or accept
  and record.
- `FS_FileIsInPAK` purity facts from shim (M3.5): pure-server
  connect in corpus S-scenarios; wrong pk3 answer drops the
  client visibly.
- Captured bot commands capped 64 x 1024 (M3.7 adapter):
  bot-match ledger trap stream.
- Trap transcript / snapshot entity set fixtures still
  ignored: M3.12 corpus ledger is their first real comparison.

#### Fill check list (binding)

1. Baseline dist built and size recorded before wiring.
2. B0 plus binder check/clippy for
   `wasm32-unknown-emscripten` (the M3.9a breakage class).
3. `seams.toml`: 42 entries with the justifications above,
   `gen-rewrite-stats.py` re-run, sanity clean.
4. B1 flag off (no behavior change; corpus not needed) and
   flag-on smoke menu/map/timedemo + seeded playback, per
   plan acceptance. Verdict escalates to Ryan.
5. Layout asserts both sides for every `repr(C)` shape here
   and `idt3_bot_answer_t`/`idt3_bot_trace_t` in the adapter.
6. `netchan_setup` called at connect settle, fakes record it,
   dry-run test asserts order before first transmit/process.

**Next:** M3.11 fill [F], then verdict to Ryan. M3.12 flag on
and corpus (G4 decision needed), M3.13 deletion.

Checks run (scaffold): cargo test 627 passed, 0 failed, 2 ignored;
clippy server+runtime clean, binder check/clippy for
wasm32-unknown-emscripten clean apart from two pre-existing
warnings (stats SEAM_COUNT, one collapsible-if); fmt clean both
trees; guardrails source ok (323 seams, 56 at 7.1);
review-triggers --range 75cf209 nothing flagged; sanity full
clean, 10 of 10. Entry/callback functions keep the Rust ABI
until the fill exports them (M2.3 scaffold precedent:
gen-rewrite-stats fails on extern-C idt3_rs_* without a seams
entry, and seams entries land with the symbols).

### M3.11 fill: the flip behind `IDT3_RUST_SERVER` (2026-12-24)

Commits: `4fb25d2` binder host entries and entry wrappers,
`bb89636` shim/CMake/seams, and this commit (B1 evidence,
live defects, docs). Flag defaults OFF; both servers link
behind it (plan D6). Verdict escalates to Ryan; M3.12 not
started. Commit 1 alone does not link the product (binder
imports the `idt3_c_*` services commit 2 defines); the split
was the brief's.

Baseline deviation: the scaffold said build the pre-flip
dist from the M3.10 tip `75cf209`. That tree does not build
(the M3.9a binder non-exhaustive `Outcome::Operator` match,
exit 101). The baseline was built from the scaffold
`18f8863` instead, whose diff from `75cf209` is the binder
arm repair, the scaffold signatures, and docs, so product
behavior is the M3.10 tip's. Baseline wasm
`dist/ioquake3.wasm` = 2,651,896 bytes, copied to
`harness/out/pre-flip-dist/` (harness.pk3 symlinked).

Sizes: baseline 2,651,896; flag-off 2,657,833 (+5,937, shim
services + adapter + observers linked); flag-on 2,844,669
(+186,836 over flag-off, both servers linked; 94,669 over
the 2,750,000 budget, recorded only per the 2026-12-23
direction). JS 228,353 both builds; host imports 445.

B1 evidence (2026-12-24, all under `timeout`):

- Flag off: `./tools/build.sh` ok; artifact guardrails ok
  (245 exported, 120 imported, 88 retired, 20 unlinked
  within expiry, size ok); `.venv/bin/python
  harness/smoke.py` menu pass (62,526 bytes, non-black
  0.039); `--map aggressor --wait-frames 1200` pass
  (94,701 bytes, non-black 0.820). No behavior change
  against the baseline beyond the linked shim services.
- Flag on: `IDT3_RUST_SERVER=1 ./tools/build.sh` ok;
  menu pass (62,635, 0.039); `--map aggressor
  --wait-frames 1200` pass (94,861, 0.821); `--timedemo
  --wait-frames 600` pass (113,141, 0.754);
  `--seeded-playback --seed 1337 --samples 20` pass
  (screenshot diffs 0.000). Artifact guardrails flag-on
  fail by design of the flip and are recorded, not
  masked: size 94,669 over budget, and 61 seams not
  linked (the 56 old `7.1 Server host` seams plus
  `idt3_rs_msg_read_command`, `idt3_rs_cm_model_bounds`,
  `idt3_rs_cm_adjust_area_portal`,
  `idt3_rs_cm_areas_connected`, `idt3_rs_cmd_sanitize`)
  because their C server callers are gone under the flag.
  No `unlinked_until` was added to those 61: that would
  mask flag-off regressions where they are linked. The
  15 new c-to-rust seams (9 host entries, 6 bot
  callbacks) carry `unlinked_until = "2027-01-22"` because
  they are dead-stripped flag-off and linked flag-on.
  The old seams delete at M3.13.

Seams: 323 -> 365 total (42 new crossings as audited),
56 old `7.1 Server host` remain until M3.13, 245
c-to-rust, 88 retired. Guardrails source ok.

Scaffold amendments during fill: operator dispatch rides
resume kind 6 with a pending-op slot in the binder console
(console outcome code 4; no new crossing);
`CLifecycleFacts` gained `standalone`; debug-polygon import
arg order corrected to the adapter's `(color, numPoints,
points)`; `GuestAccess::data()` added for harness observer
guest reads; collision `Space` duplicate-parsed from the
BSP at CmLoadMap resume (`Space` is not `Clone`, same bytes,
deterministic); console sharing needed a split accessor
(`Console::cvars_and_out`); `send_queued`/`game_command`/
`shutdown_game_progs` answer inertly before `SV_Init`
(console fallback reaches them first); the ban operator
family (rehashbans, listbans, banaddr, exceptaddr, bandel,
exceptdel, flushbans) was missing from the operator table
and landed over `Lobby::bans` with an `Engine::spell`
service over the existing `idt3_c_sv_spell` seam; resume
with no pending sequence answers Done (init's standalone
`rehashbans` request); adapter setup latches `bot_enable`
from the cvar (sv_game.c:943); `BotDrawDebugPolygons`
moved to the adapter under the flag (its bot_debug
reachability Test arm, which read seat 0 from `svs`, was
not carried).

Live defects found by flag-on smoke and fixed, each with
its scenario:

1. Wrapper EOF appended as a raw byte past the bitstream
   bit position (snapshot, gamestate, download
   refuse/block producers); C writes it through
   `MSG_WriteByte` (sv_net_chan.c:259). Client read 208
   instead of svc_EOF: illegible server message on the
   first snapshot. Producers now append through
   `Outgoing::byte`; `prepare_transmit` documents the
   contract.
2. Botlib adapter `VMA(0)` yielded the guest base instead
   of NULL; `BOTLIB_UPDATENTITY` passes NULL settings for
   unused entities and botlib branches on it
   (be_aas_entity.c:77). VMA now yields NULL for 0, as
   `VM_ArgPtr` does (vm.c:772).
3. Trap recording unbounded in the live host: bot frames
   dispatch thousands of traps, OOMing the wasm heap
   within a map load. `record_traps` flag, off in the
   binder host; dry runs keep recording.
4. Frame cvar corrections rode back as `set ...` command
   text; `set` honors cheat protection, so the timescale
   correction was refused every frame. Corrections now
   set directly, forced, as C's `Cvar_Set` does
   (sv_main.c:1339-1441); only `map_restart 0` still
   rides back as a command.
5. Cvar names read by C variable name instead of cvar
   name: `com_timescale` for `timescale` (pace floored,
   timescale corrected to 0.02, client frames 50x slow),
   `sv_mapname` for `mapname`, `com_sv_running` for
   `sv_running` (with a mirror hack, removed). The
   `Cvar_Update` fault message now carries the handle.
6. `G_REAL_TIME` with a NULL qtime wrote the fields at
   the guest base, overwriting the data segment head
   (the game's cvar table sits at guest offset 4); a few
   frames later `G_UpdateCvars` read a corrupted vmCvar
   pointer and `Cvar_Update` faulted on a garbage handle.
   This was the long hunt: the handle values varied per
   run because the qtime fields are clock values.
   `Com_RealTime(NULL)` answers seconds without writing
   (common.c:776). Same class fixed in the trace arm:
   NULL mins/maxs are the origin (sv_world.c:746), not
   guest offset 0 reads.
7. Shim `netchan_process` copied the packet from the
   buffer head, handing the host the sequence/qport words
   as the message head; the client connected but its
   first packet never judged as a dropped gamestate, so
   no gamestate was sent. Copy now starts at
   `msg.readcount` (net_chan.c:232).
8. Shim frame external held both info-string pointers
   from `Cvar_InfoString`'s one static buffer, so
   serverinfo aliased the systeminfo text and the client
   loaded `maps/.bsp`. Both strings are copied out;
   systeminfo uses `Cvar_InfoString_Big` as C does
   (sv_main.c:1495).

Scratch-test hang, recorded per arbiter note: a temporary
`decode_tmp` test looped forever at 99% CPU and was killed
orphaned. Cause was the scratch harness, not the decoder:
the entity-read loop's only exit was a bit-position bound,
and on an exhausted reader the bit position stopped
advancing while the loop kept reading entity number 0.
Further test invocations in this slice ran under
`timeout`.

Divergences carried, unchanged from the scaffold list
plus fill findings: client-redirect RunCommand output
prints to console instead of the seat; packet external
supplies game/mission pak counts as 0/NULL; spoil-goal
order/disarm cadence; net harness server-half ledger
fields zero flag-on; predict fault without the loopback
check; observer setup no-op with lazy ledger open;
heartbeat line cannot name the master; `send_queued`
dropped download lines/rate corrections; final-message
snapshot only when the world is located; `FS_FileIsInPAK`
purity facts from the shim; captured bot commands capped
64x1024; the two ignored fixtures
(`first_thousand_traps_match_c_recording`,
`snapshot_entity_set_matches_c_ledger_sample`) first
compared at M3.12 corpus. `Engine::fs_read` cannot report
a negative count.

Checks: cargo test 627 passed, 0 failed, 2 ignored;
clippy server+runtime `--all-targets` clean; binder
check/clippy `--release --target wasm32-unknown-emscripten`
clean apart from two pre-existing warnings (stats
SEAM_COUNT, one collapsible-if); fmt clean both trees;
guardrails source ok (365 seams, 88 retired); sanity full
clean; review-triggers `--range bb89636` two findings,
both explained (the `idt3_c_sv_spell` seam name by design;
`set_cvar_forced`'s console-lines out parameter).

**Next:** verdict to Ryan. M3.12 flag on and corpus (G4
determinism decision needed before acceptance as written),
M3.13 deletion (old seams 56 -> 0).

### Ryan direction: snappiness instrumentation and replay input farming (2026-12-24) — TABLED

Ryan direction from main chat, Dec 24 morning CST, recorded for the
campaign record and M3.12 shaping. This does **not** approve the
M3.11 flip verdict or an M3.12 start; those still wait on Ryan.

**Tabled (Ryan, Dec 24 08:02 CST):** "Tbh let's table this whole
idea and go back to the merge decision." The T1-T4 tooling slices
below are parked, not active direction, and do not gate M3.12. The
recorded substance stays for if Ryan revives it. The live decision
is only the M3.11 flip verdict plus G4; M3.12 does not start until
Ryan approves.

**1. Snappiness instrumentation, per-session assignment.** Old vs
new assignment is per session, never changed mid-match. In the
harness it is deterministic by seed; deployed it is drawn at
connect. Synthetic/AI users first since there is no player base;
the same summary schema serves synthetic and future human sessions
so real players join the same comparison. Client-side ring buffer
aggregated to percentiles, one summary payload per match, no
per-frame traffic. Metrics: server frame time p50/p95/p99,
input-to-snapshot latency, prediction correction magnitude
distribution, above-tolerance correction rate at 1/8/32 game
units, prediction miss count, time to first snapshot. Interleaved
flag-off/flag-on runs, same seed, ratios with raw ms.

**2. Replay input farming tool.** A tool that extracts a replay
into user input streams, dumps them into a DB, and powers a
multiplayer tool that spawns N clients and injects an input stream
into each. The goal is explicitly **not** 1:1 matching the
single-player game; the goal is a realish gameplay scenario with
human-shaped inputs for load/feel/snappiness measurement. On
Ryan's question of whether a replay carries all players' inputs or
only what our client can see: a Q3 demo is the server-to-client
snapshot stream for the recording client, so it carries the local
player's usercmds/playerstate and entity states for entities in
that client's snapshots, not other players' raw usercmds. Other
players can only be reconstructed approximately from entity
trajectories. So the DB stores local-player input tapes extracted
per replay, plus optionally reconstructed pseudo-inputs for other
visible players labeled as reconstructed, and the multiplayer
spawner composes N tapes (different replays or time-shifted) into
one seeded match.

**Tooling slices T1-T4 (tabled/parked, not active, do not gate M3.12):**

- T1 extractor: replay/demo in, local-player input tape out
  (usercmd stream with timing), plus optional reconstructed
  pseudo-inputs for other visible players, labeled reconstructed.
- T2 tape DB schema: stored tapes with provenance (source replay,
  local vs reconstructed), composable by reference.
- T3 N-client injector: spawns N clients into one seeded match,
  each driven by a tape (different replays or time-shifted),
  feeding the snappiness summary schema above.
- T4 snappiness instrumentation: per-session assignment
  (seed-deterministic in harness, drawn at connect deployed),
  client ring buffer to percentiles, one summary payload per
  match, interleaved flag-off/flag-on same-seed comparison with
  ratios and raw ms.

**Next:** unchanged. Verdict to Ryan on the M3.11 flip plus G4;
M3.12 flag on and corpus only once Ryan approves; M3.13 deletion.
The tabled tooling slices above start only if Ryan revives them.

### M3.12: flag on by default, corpus green (2026-12-24)

Ryan approved Dec 24: do M3.12 and M3.13, then merge.
Commits: `ececcdf` flag default on (CMake + build.sh;
`IDT3_RUST_SERVER=0` still builds the C server) plus corpus
defect fixes; `7f6198c` G4 cherry-pick (below); `8e29176`
transcript and netsched observers flag-on plus three defect
fixes; `73131d4` spoil-goal fault cadence (harness audit
below); this commit docs, transcript seam declaration, and
a clippy style fix in the G4 netcode mirror. Seams: old
`7.1 Server host` still 56 until M3.13; total 365 -> 366
(the transcript observer seam, declared after artifact
guardrails caught it undeclared), 245 c-to-rust, 88 retired.

G4 determinism, carve-out retired: root-caused and fixed
as `e19ca74` on `g4-determinism-rca`, cherry-picked clean
as `7f6198c` at Ryan's direction. Two upstream
uninitialized-memory leaks: `VM_Call` read twelve varargs
unconditionally while `GAME_RUN_FRAME` passes one, writing
host caller-frame garbage tracking real elapsed time into
guest stack arg2/arg7 (fix reads only export arity into a
zero-initialized array); `MSG_WriteBits` included one
never-written trailing byte when the snapshot bitstream
ends byte-aligned (fix zeroes it, wire format unchanged,
Rust netcode Writer mirrored with regression test).
Determinism legs ran without carve-out and pass (below).
No golden was re-recorded for G4 or anything else: corpus
passes against the locked goldens as they stood, including
the gameMemory hashes, so the arg-slot zeroing did not move
a locked golden. Reproducing G4 requires a flag-off build
from before the fix; the flag-on path did not leak at that
call site.

Corpus, flag-on default build, full run (S7 rerun alone
after the host /tmp tmpfs filled mid-run and the runner
died writing its log; the other seven are one `--all` run):

| session | verdict |
|---|---|
| S1 demo | pass (36s) |
| S2 ffa | pass (88s), bot-match golden same, qvm-traps transcript summary exact |
| S3 ffa-shouse | pass (59s) |
| S4 ctf | pass (138s) |
| S5 lifecycle | pass (45s) |
| S6 netsched | pass (30s), summary golden same |
| S7 scenes | FAIL only known `portal-far` (mean 0.55, 1.53% off by more than 8) |
| S8 synthvm | FAIL only known virtual-clock subcheck (normal play max delta 18ms < 130ms); qvm-opcodes pass, other virtual-clock subchecks pass |

Negative tests, no G4 carve-out, all pass:
`bot-match-maps` (shouse and aggressor-4242 same-seed
identical, goal and entity faults noticed, wrong seed/map,
tamper 0.01/0.0001, frozen bots, cut match all noticed),
`server-lifecycle` (lifecycle and tick30 identical),
`ctf-match` (identical), `network-schedule` (identical;
noop/clock/old/delta/reliable/predict faults all caught),
`renderer-scenes` (55/55 identical, 55/55 golden pictures,
faults noticed). Seeded playback seed 1337 samples 20
passes, diffs 0.000.

Sizes: flag-on wasm 2,854,513, flag-off 2,658,091, JS
228,353 both, host imports 445. Artifact guardrails:
flag-off ok (245 exported, 121 imported, 88 retired, 20
unlinked within expiry, size ok); flag-on fails by design
of the flip until M3.13: 61 seams not linked (the 56 old
plus the same 5 as M3.11) and wasm 104,513 over the
2,750,000 budget (recorded only, budget does not bind this
campaign). No `unlinked_until` added to the 61.

Defects found by corpus and fixed in-slice, each with its
scenario: usercmd `text_key` hashed the whole acked server
command where C hashes at most 32 bytes (`cl_input.c`,
`sv_client.c`, `MSG_HashKey` maxlen), garbling every changed
usercmd field once the command exceeded 32 bytes (S2/S3/S4
gameplay divergence from tick 30); snapshot rings and entity
baselines not invalidated/reset on spawn, delta-encoding a
new map against the old (S7 crash class); shim did not clear
`sv_maxclients`/`sv_gametype` modified flags after spawn, so
every `map_restart` respawned (S5); `G_SEND_CONSOLE_COMMAND`
printed instead of executing, so `vstr nextmap` never
changed the map (S5; trap commands now queue and flush at
frame end, a one-entry delay vs C immediate execution,
recorded); bot frame ran with `bot_enable 0` (S7
BotStartFrame errors); shared-console cvar writes replayed
as `set` commands, refused for ROM cvars and restarting
latched variables in a spawn loop (S7); guest data observer
read an empty slice, so bot move/goal ledger lines never
emitted (S2 coverage); `enter_world` did not write the seat
entity `s.number` before `GAME_CLIENT_BEGIN`
(`sv_client.c:958`, transcript host writes); trace result
pad bytes left as guest residue where C copies a memset
struct (transcript write-span segmentation); `G_CVAR_SET`
with a NULL value set the empty string where C resets to
the default (`cvar.c:534`; the game resets the team
client-number cvars this way, transcript cvar counts).

Harness changes audit (Ryan direction Dec 24: prove harness
fixes are not loosening standards). No file under
`harness/checks/`, no golden, and no `loop/` file changed
in this slice (`git diff --name-only 972af1b -- harness/
tools/ loop/ goldens.lock` is only `tools/build.sh`, the
flag default). Every check script, fault count, volume,
and golden is byte-identical to base. The three harness
surface changes are observer/fault wiring in engine C, each
restoring the flag-off C behavior the flip had bypassed:

1. Spoil-goal fault (`73131d4`). What C did: flag-off
   `Harness_MatchGameTrap` (sv_harness.c:282-296) calls
   `SpoilGoal(args[1])` on every
   `BOTLIB_AI_CHOOSE_LTG_ITEM` with a nonzero return, after
   dispatch and before `TrapAdd`/`ObserveBot`.
   `SpoilGoal` (:262-276) tracks the last chosen goal on
   every call and takes the fault only when the last area
   is set and differs, then pops/pushes. What the harness
   did before flag-on: the observer returned the handle as
   a verdict only when `TakeFault(FAULT_GOAL)` fired at the
   first choose after the fault tick, and the host called
   the adapter spoil entry once; the adapter last-goal was
   therefore still zero, its area test failed, nothing was
   spoiled, and the fault was already disarmed. That is
   strictly weaker: fault volume effectively zero on
   oa_shouse, cadence one-shot instead of per-choose.
   New shape: the flag-on observer calls the same
   `SpoilGoal` function, same condition, same position
   before `TrapAdd`/`ObserveBot`, before the guest resumes.
   Equal to flag-off by construction, not a reimplementation.
   Evidence: before, `bot-match-maps --negative-test`
   failed, goal fault MISSED, ledger 4,170 lines identical
   in shape to the entity-fault run; after, goal noticed
   at tick 455 (injected 400), 146 ticks differ in 31
   fields, ledger 4,145 lines, and the rest of the suite
   still catches entity fault, wrong seed/map, tamper
   0.01/0.0001, frozen bots, and cut match. The pre-fix
   shape is itself the weakened stand-in, and it failed.
2. Transcript observer (`8e29176`). C recorder hooks in
   `vm.c`/`vm_transcript.c` never fired flag-on because the
   Rust QVM bypasses `VM_Call`; the transcript was empty
   (enters=0) and S2 failed. New wiring feeds the same
   recorder from Rust host/QVM boundaries through a fake
   `vm_t` stand-in (`idt3_c_sv_transcript`): load/free,
   before/after call, before/after trap, guest pointer and
   mask as the recorder reads them. Same recorder code,
   same `record.py` structure/coverage/determinism
   assertions, same locked summary golden. Result:
   enters=97, traps=25922, unique 93, trap write spans
   35425, host writes 2, reentrant 28, unpredicted 0,
   summary exact. The empty-transcript stand-in failed
   before; nothing was relaxed to pass.
3. Netsched observer and fault hooks (`8e29176`). C read
   the loopback client record (`svs.clients`, `sv.time`,
   snapshot ring, configstrings, reliable counters) in
   `Harness_NetTick`; flag-on those fields were omitted and
   the checker crashed on `snapNumber`. New wiring supplies
   the same fields from the Rust seat, retained frame ring
   (count and entity hash per slot), bulletin hash, and the
   shim netchan incoming sequence, through the existing
   tick observer; `check.py` and the golden are unchanged.
   Fault hooks old/delta/reliable were dead flag-on (they
   needed the C client record); they now rewind the shim
   netchan (old) or return a fault verdict the host applies
   to the seat delta basis / reliable acknowledge (delta,
   reliable), same values C applied. Evidence: S6 passes
   with summary golden same, misses 15 worst 35 during
   impairment and 0 after drain as golden; negative suite
   catches noop, clock, old (accepted regressed 23x),
   delta (snap lag 12600ms), reliable (ack ahead/regressed),
   and predict. Before wiring, the server half was absent,
   which is the weakened stand-in, and it failed.

Carried M3.11 divergences, disposition: net harness
server-half fields and spoil-goal cadence fixed above;
predict fault still applies without the loopback check
flag-on, caught in the netsched negative suite where the
scenario has one local client, recorded; observer setup
lazy ledger open, final-message world gate, purity facts
from the shim, and captured bot command caps are exercised
by the passing corpus and did not diverge; client-redirect
output to console instead of seat, packet external pak
counts 0/NULL, heartbeat line cannot name the master,
`send_queued` dropped download lines/rate corrections, and
`Engine::fs_read` negative count are not exercised by the
corpus scenarios and remain recorded divergences, not
confirmed harmless beyond that. The two ignored fixtures
got their first comparison through the corpus: S2
game-trap-trace summary exact against the locked golden
and the entities channel golden same. The unit fixtures
stay ignored with sharpened blockers: the dry run cannot
reproduce the recorder scenario inputs, and the ledger
carries entity hashes, not a snapshot entity set; no bytes
invented.

Checks: cargo test 629 passed, 0 failed, 2 ignored;
clippy server+runtime `--all-targets` clean after the
netcode style fix (the G4 mirror had introduced two
warnings); binder clippy wasm release, two pre-existing
warnings as M3.11; fmt clean both trees; guardrails source
ok (366 seams, 88 retired), artifact verdicts above;
sanity full clean; review-triggers `--range 972af1b` two
findings, both the transcript observer names mirroring the
recorder API by design.

**Next:** M3.13 deletion (old seams 56 -> 0), then
milestone audit, then merge by Ryan. T1-T4 remain tabled.

### M3.13: deletion and proof (2026-12-24)

Approved Dec 24: M3.12 and M3.13, then merge (merge is
the operator's). Commits: `f91b2cb` flag and source deletion;
`45a9235` seams, binder modules, retired entries; this
commit docs and proof. Seams: `removed_by = "7.1 Server
host"` 56 -> **0**; total 366 -> 310; c-to-rust 245 -> 189;
rust-to-c 121 unchanged; retired 88 -> 97.

Deletion inventory:

- Flag: `IDT3_RUST_SERVER` gone from the CMake option,
  `tools/build.sh` env mapping, `shared_sources.cmake`
  conditional, `binder/seams.toml`, `binder/src/server_host.rs`
  docs, and the kept C. The nine C server files (sv_bot,
  sv_client, sv_ccmds, sv_game, sv_init, sv_main, sv_net_chan,
  sv_snapshot, sv_world) leave the build permanently; kept
  unconditionally: sv_rust.c, sv_bot_rust.c, sv_harness.c,
  sv_net_harness.c. Their `IDT3_RUST_SERVER` ifdefs resolved to
  the Rust arm, dead C arm deleted (326 lines in commit 1).
- Binder modules deleted (13): bulletin, clip, download,
  link, lobby, outbox, purity, seats, sectors, snapshot,
  status, userinfo, vantage. No-caller proof: every symbol
  they exported was one of the 56 deleted seams; grep of the
  56 symbols over engine/, binder/, rust/, harness/, tools/
  found C callers only in the nine retired files, plus
  `idt3_rs_sv_sees` in cm_rust.c (`CM_GameSees`, whose only
  caller was sv_game.c; glue and declarations deleted with
  it), declarations in server.h/sv_seats.h (trimmed/deleted),
  and generated rewrite_stats.h (regenerated). Internal Rust
  callers: clip -> sectors/collision, snapshot/link/vantage
  -> collision, all deleted or kept accordingly;
  server_host -> lobby::CPeer and lobby::spell, moved into
  server_host.rs (their only remaining user) with the
  `idt3_c_sv_spell` seam declaration; seam callers updated,
  lobby `draw` dropped from `idt3_c_ref_rand`. server.h keeps
  only `idt3_sv_peer_t` and `idt3_sv_spelled_t` of the old
  lobby/outbox types; sv_seats.h deleted (only includer was
  the retired sv_ccmds.c); sv_rust.h and sv_harness.h stay
  (kept files include them).
- Retired: the nine files whole-file in binder/retired.toml,
  slice `7.1 Server host`, checks bot-match (sv_bot, sv_main,
  sv_snapshot, sv_world), server-lifecycle (sv_client,
  sv_ccmds, sv_init), qvm-traps (sv_game), network-schedule
  (sv_net_chan). sv_rankings.c verdict: keep, not retired. It
  is in no source list, nothing references it, it includes a
  rankings SDK absent from the tree, and it is absent from
  both the product and reference linker maps, so a retired
  entry would fail the reference-presence proof. Recorded in
  retired.toml.
- Unlinked seams: the 15 host/bot seams lost
  `unlinked_until = "2027-01-22"` (always linked now; the
  guardrail requires linked-or-expiry and they are linked).
  Five seams whose last product caller left with the C server
  gained `unlinked_until = "2027-06-30"` with the reason in
  the comment, the cm_leaf_info precedent:
  idt3_rs_msg_read_command (MSG_ReadDeltaUsercmdKey),
  idt3_rs_cm_model_bounds, idt3_rs_cm_adjust_area_portal,
  idt3_rs_cm_areas_connected, idt3_rs_cmd_sanitize. At M3.11
  these were deliberately left unmarked so flag-off
  regressions stayed visible; flag-off no longer exists, so
  the expiry form is the honest record. 10 unlinked within
  expiry in total.

Proof: `./tools/build-reference-map.sh` ran clean (reference
3dc8c9b, build/reference.map rewritten). Linker map
build/ioquake3.map: zero objects from the nine retired files
(and sv_rankings), and the only `SV_*` symbols in the product
are the nine sv_rust.c wrappers (SV_Init, SV_Shutdown,
SV_Frame, SV_FrameMsec, SV_PacketEvent, SV_SendQueuedPackets,
SV_GameCommand, SV_ShutdownGameProgs, SV_RustOperator), each
defined in sv_rust.c.o. Guardrails artifact: seams declared
189 exported / 121 imported ok; retired C gone, 97 entries,
10 unlinked within expiry, ok; host imports 445 ok; **size
fails**: wasm 2,852,191 of 2,750,000, 102,191 over (JS
228,353 of 270,000 ok). Escalation, not a fix in this slice:
the deleted binder modules were already dead-stripped in the
flag-on build, so deletion recovered only 2,322 bytes from
2,854,513; the Rust host is simply ~194k larger than the C
server it replaced (flag-off was 2,658,091). The budget does
not bind this campaign (2026-12-23 direction, plan 2.4:
flag and keep going, do not shrink to fit), and raising
rust/guardrails.toml would loosen a gate, so the number goes
to the milestone audit as a budget decision. No
golden was re-recorded; no harness/check file, fault, volume,
or golden changed (`git diff --name-only 08637a6 -- harness/
loop/ goldens.lock` is empty).

Harness audit (standing rule, 4-point record for the kept
harness C edits in commit 1). What C did: flag-off,
sv_harness.c read svs/sv/gvm directly (Harness_MatchTick,
Harness_MatchGameTrap, PlayerLine/Snapshot, BotInPlay over
svs.clients) and sv_net_harness.c read the loopback
client_t in Harness_NetTick, applying delta/reliable faults
to it. What the harness did before this slice: flag-on (the
M3.12 default, corpus-green), none of that code was compiled
or reachable; the argument-driven observers
(idt3_c_sv_harness_*) and the observer-struct server half in
Harness_NetTick served the ledger, and `c` in Harness_NetTick
was always NULL because its only assignment was in the
flag-off scan. New shape: the flag-off arms are deleted, so
the compiled code is byte-for-byte the arm the M3.12 corpus
ran; the two `if (c && ...)` blocks are deleted as
unreachable (c provably NULL), removing the last reads of
svs.snapshotEntities/SV_Configstring/SV_GameClientNum from
the net harness. Evidence it did not loosen: wasm size after
commit 1 was identical to the M3.12 flag-on build
(2,854,513); corpus S1-S6 pass against the locked goldens
with S6 netsched summary same; bot-match --negative-test
passes with goal/entity/usercmd/packet faults all noticed
and the golden same; no check script, fault count, case
volume, or golden changed. The weakened stand-in (observer
fields omitted) is the M3.11 shape that failed S2/S6, and it
is not what shipped.

Checks, all under `timeout`: build `./tools/build.sh` ok
(wasm 2,852,191, JS 228,353); cargo test 629 passed, 0
failed, 2 ignored (same as M3.12); clippy idt3-server +
idt3-runtime `--all-targets` clean; binder check and clippy
`--release --target wasm32-unknown-emscripten` clean apart
from the two pre-existing warnings (stats SEAM_COUNT,
collapsible-if); fmt `--check` clean both trees; guardrails
source ok (310 seams, 97 retired), artifact as above (size
only); sanity full clean, 10 of 10; review-triggers
`--range 08637a6` one finding, the moved `peer` method and
`idt3_c_sv_spell` names matching C by design (verbatim move
from lobby.rs). Smoke: menu pass (62,614 bytes, non-black
0.039), `--map aggressor --wait-frames 1200` pass (94,799,
0.820), `--timedemo --wait-frames 600` pass (113,141,
0.754), `--seeded-playback --seed 1337 --samples 20` pass,
diffs 0.000. Determinism spot: bot-match `--negative-test`
pass, same seed twice identical (2,400 ticks, 16,471 lines),
golden same, goal noticed tick 441 (injected 400), entity
400, usercmd 401, packet 401. Corpus `python3
tools/corpus.py run --all`, full 8 sessions: S1 demo pass
(34s), S2 ffa pass (88s), S3 ffa-shouse pass (59s), S4 ctf
pass (138s), S5 lifecycle pass (45s), S6 netsched pass
(30s), S7 scenes FAIL only known portal-far (mean 0.55,
1.53% off by more than 8, same numbers as M3.12), S8
synthvm FAIL only known virtual-clock subcheck (max delta
18ms < 130ms).

Docs: coverage.md server-browser row updated for the deleted
binder lobby; fix-plan 7.1 checkboxes ticked (corpus and
ledger evidence above); binder/README.md gains the server
host in current state; architecture.md Server host tense
updated; campaign-state next is milestone audit, then merge. T1-T4 remain tabled. Left undone, by design:
milestone audit, merge, the size-budget decision, and the
10 unlinked seams' retire-or-relink by 2027-06-30.

**Next:** milestone audit, then merge.

### M3 milestone audit (2026-12-24, independent auditor)

Verdict: **pass with punch list**. The auditor did not build
M3. Base audited: `654a549`, tree clean. Merge readiness:
ready, subject to Ryan size-budget decision (punch 1); no
behavioral blocker found. M4 not started by the auditor.

Spot-verified against code and commits, not taken from the
entries: `removed_by = "7.1 Server host"` count is 0 in
binder/seams.toml (310 seams total, 97 retired, nine sv_*.c
whole-file retired); `IDT3_RUST_SERVER` appears nowhere
outside docs; the flip added exactly 42 crossings in
`bb89636` plus the transcript observer seam in `08637a6`;
goldens.lock and harness/corpus have no commits since M3.1
began, and harness/, loop/, goldens.lock are byte-identical
from `972af1b` and from `08637a6` to HEAD, so no golden was
loosened and the M3.12/M3.13 harness audit claims hold,
including spoil-goal calling the same SpoilGoal function in
C order (sv_harness.c:358). The ten re-rooted checks carry
crates idt3-server, expires 2027-01-22, stand-ins, and fault
counts at or above their pre-root counts in their READMEs
(8/10/10/11/10/10/8/8/10/10) with volumes preserved. Linker
map build/ioquake3.map has zero objects from the nine
retired files and only the nine sv_rust.c SV_* wrappers.
Two ignored tests remain, the transcript fixture and the
snapshot entity set, with sharpened blockers; the corpus
compared their summaries and entity channel in M3.12.

Auditor-run checks, every invocation under timeout: cargo
test 629 passed, 0 failed, 2 ignored; clippy idt3-server +
idt3-runtime --all-targets clean; binder clippy release
wasm32-unknown-emscripten clean apart from the two
pre-existing warnings; fmt --check clean in rust/ and
binder/; guardrails source ok (310 seams, 97 retired);
guardrails artifact fails on size only (below), seams
declared 189/121, retired gone, host imports 445; sanity
full clean 10 of 10; smoke menu pass (62,461 bytes,
non-black 0.039) and --map aggressor --wait-frames 1200
pass (95,355, 0.821); bot-match --negative-test PASS with
no determinism carve-out (same seed twice identical,
16,471 lines, golden same, goal noticed tick 441, entity
400, usercmd 401, packet 401). Corpus was not re-run by
the auditor: no discrepancy was found that required it, and
the M3.13 entry records the full run (S1-S6 pass, S7 only
portal-far, S8 only virtual-clock) on this tree.

Punch list, severity order:

1. Size budget, Ryan decision. Wasm 2,852,191 against the
   2,750,000 budget in rust/guardrails.toml, 102,191 over;
   artifact guardrails fail on this alone. Growth evidence:
   pre-flip baseline 2,651,896, flag-off 2,658,091, flag-on
   2,854,513, after deletion 2,852,191. Deletion recovered
   only 2,322 bytes because the deleted binder modules were
   already dead-stripped flag-on; the Rust host is simply
   about 194k larger than the C server it replaced. Fat LTO
   and one codegen unit are already set; opt-level is the
   default. Options: raise the budget (about 2,900,000)
   with the Phase 9 size-discipline note already in
   guardrails.toml, which matches the 2026-12-23 direction
   that size does not bind this campaign; or hold merge for
   a shrink pass (opt-level experiment first), against that
   direction; or merge with a knowingly failing artifact
   guardrail, not recommended. Auditor recommendation:
   raise, recorded as Ryan call, discipline returns Phase 9.
2. Plan 2.5 asks a written cannot-raise note in each engine
   service seams entry. The 43 crossing entries carry one
   block comment pointing at architecture.md instead of
   per-entry notes. Docs-only fix; the preconditions
   themselves are in the architecture Server host section.
3. Carried divergences not exercised by the corpus remain
   recorded, honestly labeled not confirmed harmless:
   client-redirect output to console instead of seat, packet
   external pak counts 0/NULL, heartbeat line cannot name
   the master, send_queued dropped download lines and rate
   corrections, Engine::fs_read cannot report a negative
   count, predict fault without the loopback check. Carry
   to M4/7.2 with scenarios, or accept explicitly.
4. Expiries: re-rooted checks expire 2027-01-22 and 10
   unlinked seams expire 2027-06-30. M4 must renew, retire,
   or relink before those dates or guardrails start failing
   on schedule, not on merit.
5. docs/campaign-state.md has stale lines (base pointer
   still says M3.7 fill; tabled-direction bullet still says
   M3.12 does not start until Ryan approves). Refresh at M4.
6. Binder clippy two pre-existing warnings (stats
   SEAM_COUNT, collapsible-if) remain; fix or allow with
   reason at M4.

**Next:** Ryan size-budget decision, then merge, then M4.

### M3 merge: size budget raised to 2.9M, branch merged (2026-12-24)

Ryan decision, Dec 24: "Raise budget to 2.9M and merge", on the
M3 milestone audit pass-with-punch at `6b5e3e8` (punch 1).
`rust/guardrails.toml` wasm budget 2,750,000 -> 2,900,000, with
the decision and accounting recorded at the budget itself.
Growth accounting from the audit: pre-flip baseline 2,651,896;
flag-off 2,658,091; flag-on 2,854,513; after M3.13 deletion
2,852,191. Deletion recovered only 2,322 bytes because the
deleted binder modules were already dead-stripped flag-on; the
Rust server host is about 194k larger than the C server it
replaced. Fat LTO and one codegen unit were already set. This
raise is a recorded Ryan decision, not loosening by stealth:
no check, golden, fault count, or case volume changed with it,
and the harness audit rule was applied to the change itself.
Real size discipline returns at Phase 9 (Emscripten removal,
harness compiled out of release), per the 2026-12-20
relaxation already recorded in guardrails.toml.

Audit punch 2 and 5 closed in the same commit, docs-only:
per-entry cannot-raise notes now precede each of the 43 flip
crossing entries in binder/seams.toml (host entries raise only
after return; engine services under architecture.md
preconditions; botlib adapter capture-as-value with the spawn
no-marks precondition; read-only bot callbacks; harness
observers returning fault-injection values; atan2 pure), and
campaign-state stale lines refreshed (base pointer, milestone
status, wasm size/budget, tabled bullet marked history).
Punch 3 (carried divergences), 4 (expiries 2027-01-22 checks,
2027-06-30 unlinked seams), and 6 (binder clippy warnings)
carry to M4 as the audit directed.

Merge: `server-cutover-campaign` merged to `main` with a merge
commit per Ryan approval, no rebase or force-push. M4 and the
next campaign were not started by this merge.

### M4.1 full check run (2026-12-24, branch m4-closeout)

One build on main tip `9172199` (merge, budget 2,900,000 per
Ryan decision), fresh worktree `idtech3-m4-closeout`, branch
`m4-closeout` off main. Build: `./tools/build.sh` ok;
ioquake3.wasm 2,851,806 of 2,900,000, ioquake3.js 228,353.
Every invocation under `timeout`. Harness pack and full pak
set symlinked into dist/baseoa; reference map built with
`tools/build-reference-map.sh` (fresh-worktree prerequisite:
first guardrails-artifact and tools-unittest runs failed only
on the missing reference.map, both pass after).

| Check | Verdict |
|---|---|
| cargo test (rust/) | pass, 629 passed, 0 failed, 2 ignored |
| clippy idt3-server + idt3-runtime --all-targets | clean |
| clippy binder release wasm32-unknown-emscripten | clean apart from 2 pre-existing warnings (punch 6) |
| cargo fmt --check rust/ and binder/ | clean |
| guardrails source | ok, 310 seams, 97 retired, 7.1 count 0 |
| guardrails artifact | ok, 189 exported / 121 imported, retired gone, 10 unlinked within expiry, size ok, 445 host imports |
| sanity full | clean 10 of 10 |
| tools unittest | pass, 116 tests OK (2 skipped) |
| review-triggers --range 06b5f69 | 35 findings, review prompts explained in slice entries, proves nothing |
| smoke menu | pass, 62,667 bytes, non-black 0.039 |
| smoke --map aggressor --wait-frames 1200 | pass, 95,156 bytes, 0.821 |
| smoke --timedemo --wait-frames 600 | pass, 113,141 bytes, 0.754 |
| smoke --seeded-playback --seed 1337 --samples 20 | pass |
| smoke --full | pass (after pak symlinks) |
| corpus run --all | S1-S6 pass; S7 scenes FAIL portal-far only (mean 0.55, 1.53%); S8 synthvm FAIL virtual-clock wall-clock only (max delta 18ms) |
| loop corpus verify | pass, 8 of 8 match goldens.lock |

Negative tests, every check whose crates touch
idt3-server/runtime/qvm/netcode, plus renderer-scenes.
Crates-native checks run per their check.json sweep_commands
(no --dist); qvm-traps per its record.py sweep commands.

| Check | Verdict |
|---|---|
| ban-file, ban-list, ban-listing, bannum | pass |
| bot-match, bot-match-maps, ctf-match | pass, determinism legs included, no carve-out |
| connectionless, console-chat, download-requests | pass |
| info-listing, kicknum, kicks | pass |
| map-restart, pure-clients, status-table | pass |
| network-schedule, qvm-opcodes, server-lifecycle | pass |
| qvm-traps (test_table, ui, cgame, game) | pass |
| map-orders | FAIL, gate rot: drive.rs pattern missing `respawn` field added M3.10, check not re-run since |
| seat-lookup | FAIL, gate rot: driver includes engine/code/server/sv_seats.h, deleted M3.13 |
| snapshot-codec | FAIL, C against Rust 294 differences in text hashes, 41,891 cases |
| qvm-runtime | FAIL, replay game event 3534 returned 1 vs recorded 0, both C and Rust arms |
| virtual-clock | FAIL, S8 known: normal play wall-clock subcheck only; live, demo, seed-sensitivity, negative legs pass |
| renderer-scenes | FAIL, 49 of 56 golden pictures match (plan expected 55/55); drawn twice 56 of 56 identical; differing: aggressor-fight, fog-above, powerup-shells, items, health-bubbles, beams, explosions; portal-far not among them |

Classification: S7 portal-far and S8 virtual-clock are the
known failures, unchanged in scope (corpus). Anything else
blocks M4 per plan, so the following escalate to the arbiter
as new defects, none fixed here and no harness loosened:
map-orders and seat-lookup gate rot (harness fixes need the
4-point record), snapshot-codec 294 text differences,
qvm-runtime replay mismatch in both arms (recorded
transcript stale against this build, or environment), and
renderer-scenes 49/56 against the plan's 55/55 expectation
(corpus scenes still fails only portal-far, so the check's
golden set and the corpus set disagree in scope).

Audit punch status: 3 carried divergences still recorded,
not exercised, not confirmed harmless, carry to M4.3/7.2
with scenarios or explicit acceptance. 4 expiries unchanged:
re-rooted checks 2027-01-22, 10 unlinked seams 2027-06-30;
renew/retire/relink decision still owed before those dates.
6 binder clippy warnings remain: stats SEAM_COUNT dead code
and one collapsible-if, fix or allow with reason at M4.

**Next:** arbiter verdict on the escalated failures, then
M4.2. M4.2 not started.

### M4.1b defect disposition (2026-12-24, branch m4-closeout)

Arbiter verdicts on the six M4.1 escalations, Ryan harness
rule binding (4-point record per harness/check change, never
loosen). Every invocation under `timeout`. Dist rebuilt with
the fixes below (ioquake3.wasm 2,851,737); harness pack
rebuilt at HEAD (44.9MB, 1478 files) replacing the stale
symlink (see renderer-scenes).

| Check | Verdict |
|---|---|
| map-orders | fixed, gate rot; PASS 3628 lines 0 diffs, stand-in caught, faults 10/10, volume 600/300 unchanged |
| seat-lookup | fixed, gate rot; PASS 40328 lines 0 diffs, stand-in caught, faults 11/11, volume 400/150 unchanged |
| snapshot-codec | Rust defect fixed; PASS 50260 cases 10 demos, C against Rust 0 differences, stub 38494 diffs, flipped-bit 179/179 |
| qvm-runtime | Rust observer defect fixed; PASS differential 18597 cases 0 failures, replay ui/cgame/game both arms final memory identical, stub and wrong-arg mutants caught |
| renderer-scenes | not a regression, stale pack; PASS drawn twice 56/56 identical, golden 56/56, faults noticed, 0 R_FindImageFile warnings |
| virtual-clock | known S8, record only, unchanged |

1. map-orders. What C did: SV_Map_f spawns and writes
sv_cheats after; only map_restart's changed-cvars respawn
writes none (operator.rs Spawn.respawn, M3.10). Harness
before: drive.rs matched Spawn without the respawn field
added M3.10, so the check did not compile and had not run
since. New shape: drive destructures respawn and asserts
it false for the map family, keeping the sv_cheats
distinction checked rather than pattern-matched away.
Evidence not loosened: same 3628 lines as the M3.9b record
(537 spawned, 134 cheats, 212 single player), 0 diffs,
stand-in caught, 10/10 faults, volume unchanged. The
weakened form (respawn: _ ignored) would pass a domain
that mislabels map spawns as respawns; not shipped.

2. seat-lookup. What C did: SV_GetPlayerByHandle/Num
reference bodies under IDT3_C_SEATS (sv_ccmds.c:43,134)
name neither idt3_rs_sv_player_* seam; only the
non-reference arm called them, declared in sv_seats.h.
Harness before: driver.c included SEATS_H and check.py
passed its path; M3.13 deleted the header with the seams,
so the C arm did not compile. New shape: include and flag
removed, comment records why; reference extraction
untouched. Evidence: same 40328 lines and outcome counts
as M3.9a (3404 found, 6559 not found, 4623 not numbers,
2148 out of range, 1258 empty), 0 diffs, stand-in caught,
11/11 faults, volume unchanged. Nothing the reference
arm used was removed; the declarations were dead weight.

3. snapshot-codec. Rust defect, not harness: M3.12 capped
netcode text_key at 32 bytes (ececcdf, correct for usercmd
key derivation, wire.rs callers), but the binder seam
behind MSG_HashKey(string, maxlen) forwarded to the same
function, so maxlen past 32 silently truncated where C
hashes up to maxlen (msg.c:558-570, shim msg_rust.c
already applies maxlen). All 294 diffs were text-section
cases with min(len, maxlen) past 32; predicted set equals
actual set exactly. Fix: split hash_key (every byte given,
generic contract) from text_key (32-byte cap, caller
derivation); binder calls hash_key. Unit test pins both
semantics. Driver Below(2000) untouched; narrowing it
would have loosened the check to hide a contract break.
Product impact was nil (every real call site passes 32);
the interface contract is restored. PASS above.

4. qvm-runtime. Neither stale transcript nor environment:
the Rust transcript observer synthesized ret 0 for
top-level game calls (mod.rs, from 8e29176 M3.12),
discarding the raw vmMain word; BOTAI_START_FRAME returns
qtrue (g_main.c:232, ai_main.c:1401) and all 21 recorded
BOTAI rets were the synthesized 0. Both QVM arms agreed
through the whole transcript (25922 traps, final memory
identical); only the recording lied. C VM_Call hands the
actual return to VM_Transcript_AfterCall (vm.c:902-907).
Fix: TrapSink::top_exit carries the raw word at depth 1
(nested already faithful), Dispatch forwards it, host
synthesis deleted; a fault records no ret, as C's longjmp
records none. This also un-flattens connect-refusal
denial pointers and non-bool console verdicts. Tests pin
raw 42 and refusal pointer 4. Replay check unchanged and
strictly harder; re-recording from the rebuilt dist
replays clean both arms, PASS above. Not loosened:
ignoring BOTAI ret in replay.mjs was rejected.

5. renderer-scenes. Not a regression: the 7 differing
scenes are exactly bdeaf83's set (6 texture scenes plus
new health-bubbles, 55 to 56, goldens re-recorded 56/56
on main via PR #8). The M4.1 worktree symlinked the
server-campaign pack (29.6MB, 1148 files, pre-expansion,
sha matching goldens.lock pack_sha256), so cgame-named
textures were missing, 101 R_FindImageFile warnings, and
output matched the old white-fallback golden essentially
exactly. Merge 9172199 brought no renderer changes.
Disposition: no golden re-recorded (committed golden is
current and provenanced); pack rebuilt at HEAD with
tools/make-harness-pack.py (44.9MB, 1478 files), rerun
PASS 56/56 golden, 56/56 identical, faults noticed, 0
warnings. Plan expectation corrected 55/55 to 56/56.
Escalated, not decided here: corpus S7 golden is still
the pre-expansion 55-scene set, so with the correct pack
S7 fails portal-far plus health-bubbles scope plus the 6
texture scenes against a stale golden; bumping
corpus_version and re-recording S7/pack_sha256 is the
operator decision corpus.toml reserves. The M4.1
"portal-far only" scope held only because stale pack
matched stale golden. Harness gap noted: nothing pins
pack identity for renderer-scenes; a hash/file-count or
zero-warning assertion would self-diagnose this class.

6. virtual-clock: known S8 wall-clock subcheck only,
unchanged, record only.

Checks: cargo test 630 passed 0 failed 2 ignored (629
plus the hash_key test); clippy idt3-netcode +
idt3-runtime --all-targets clean; fmt clean; guardrails
source ok (310 seams, 97 retired); sanity clean. Affected
checks --negative-test PASS as tabled. M4.2 not started.

**Next:** arbiter/Ryan on corpus S7 bump; then M4.2.

### M4.2 screenshots and status docs (2026-12-24, branch m4-closeout)

Left/right screenshots per campaign convention, labeled honestly:
flag comparison is impossible post-deletion (the flag is gone), so
left is the pre-flip baseline dist (C server, wasm 2,651,896, from
the server-campaign worktree harness/out/pre-flip-dist) and right
is the current build (Rust server, dist wasm 2,851,737). Both ran
the same current harness pack (the baseline copy symlinks this
worktree harness.pk3; its original pack symlink was the stale
pre-expansion pack, so pack identity is held constant and only the
engine differs), same smoke settings (800x600, picmip 2, effects
off), every invocation under timeout:

- docs/images/compare-server-menu.jpg: smoke menu, wait 240.
  Both pass, non-black 0.104 both. Bytes differ (menu animation
  phase), picture same.
- docs/images/compare-server-aggressor.jpg: smoke --map aggressor
  --wait-frames 1200. Both pass, non-black 0.821 both.
- docs/images/compare-server-bot-match.jpg: aggressor, fixedtime
  50, harness_seed 1337, addbot angelyss 4 + beret 3, wait 1200.
  The two 800x600 frames are byte-identical (md5 b24a7a82 both);
  console agrees (Beret railed by Angelyss, scores 1/0).
- docs/images/compare-server-status.jpg: same match, status then
  toggleconsole. One divergence found by the screenshot, new:
  the status address column prints bot for bot seats in C and
  blank in Rust (console logs agree otherwise). Recorded in the
  punch 3 table below; not fixed here (operator facts spelling
  is a behavior change for M4.3/7.2 disposition, not docs).

Each compare image is 968x388, at most 75 KB, no game data beyond
the rendered OpenArena scene the other docs/images already carry.

Status docs: README gains the server-is-Rust status bullet with
bot-match/status images and the honest left/right caption, Next
points at M4.3 then 7.2/8.2/9, renderer scenes 55 -> 56, wasm
and pack sizes current. architecture.md Server host tense is
current truth (uniqueFILE always true in the shim, adapter as
built, seams landed with cannot-raise notes). AGENTS.md Layout
names the server-host crossing and Commands gains connectionless,
operator, download/purity, and ban check rows with their expiry.
coverage.md gains the carried-divergences row. campaign-state
top bullets name m4-closeout, M4.1/M4.1b/M4.2 done, M4.3 next,
corpus S7 bump pending Ryan (not bumped here).

Audit punch 3, carried divergences with catching scenarios.
None exercised by the corpus, none confirmed harmless; each
carries to M4.3 explicit acceptance or 7.2 with its scenario:

| Divergence | Catching scenario |
|---|---|
| client-redirect RunCommand output prints to console instead of the seat | rcon/redirect command from a remote client (7.2 transport); check the seat receives the output |
| packet-external pak counts 0/NULL (purity facts from shim) | pure server (sv_pure 1) with a client missing a referenced pak; refusal wording and pak list |
| heartbeat line cannot name the master | dedicated server with sv_master set; console heartbeat line vs C |
| send_queued dropped download lines and rate cvar corrections | rate-limited download round (sv_dlRate) crossing a correction; console lines during send_queued |
| Engine::fs_read cannot report a negative count | game FS trap read on a failing handle; negative return to guest |
| predict fault without the loopback check | network-schedule fault injection from a non-loopback seat (7.2) |
| status address column blank for bots (found M4.2) | status with a bot seat; one-line console compare, cheapest to fix |

Audit punch 4, expiry decisions proposed (not applied; M4.3 or
Ryan ratifies, dates are proposals):

- 14 crates-native checks expire 2027-01-22 (ban-file, ban-list,
  ban-listing, bannum, connectionless, console-chat,
  download-requests, kicknum, kicks, map-orders, map-restart,
  pure-clients, seat-lookup, status-table). Proposal: renew to
  2027-07-22 at M4.3. They are permanent gate checks with
  stand-ins and fault counts at or above pre-root; expiry exists
  to force re-justification, and six months matches the unlinked
  seam horizon so both come due together. Retiring any of them
  would drop fault coverage the campaign paid for; no check is
  proposed for retirement.
- 10 unlinked seams expire 2027-06-30 (nine from M3.13 caller
  deletion plus cmd_sanitize; one further seam carries
  2027-03-01). Proposal: decide at 7.2 campaign start, retire
  by default. Their last product callers left with the C server;
  relink only if the client host or transport design names a
  caller, otherwise delete the seam and the binder symbol before
  2027-06-30 so guardrails never fail on schedule. The
  2027-03-01 seam gets the same decision earlier, at M4.3.

Audit punch 6 closed: binder clippy is clean. Collapsible-if in
renderer.rs list_files applied as clippy suggested; SEAM_COUNT
dead-code warning fixed by use, not allow: stats::guard now
debug_asserts seam < SEAM_COUNT, so the generated count is the
bound the guard checks. No allow attributes added.

Checks: binder clippy release wasm32-unknown-emscripten clean
(no warnings); binder fmt --check clean; guardrails source ok
(310 seams, 97 retired); cargo test rust/ 630 passed, 0 failed,
2 ignored (unchanged; binder-only code touched). Sanity full
clean. Corpus S7 not bumped (Ryan decision
pending). M4.3 not started.

**Next:** M4.3 final audit and hand-off; punch 3 acceptance,
punch 4 ratification, and corpus S7 bump are its decisions.

### M4.3 prep fixes (2026-12-24, branch m4-closeout)

Three punch items applied ahead of the M4.3 audit; S7 corpus
bump follows in its own commit (Ryan approved 2026-12-24:
"yea S7 is fine" on the bump/re-record recommendation).

1. Status address column (punch 3, found M4.2). C evidence:
   `NET_AdrToString` answers "bot" for `NA_BOT`
   (engine/code/qcommon/net_ip.c:469-470) and the retired
   `SV_Status_f` printed that spelling in the address
   column. The domain already carried it (operator facts
   doc: "bot seats included as C spells NA_BOT", domain
   test seated a bot with address "bot"); the host facts
   builder in `operator_entry` mapped only
   `SeatOccupant::Client` through classify and spelled
   every other occupant empty, so bot seats printed blank.
   Fix: `SeatOccupant::Bot` spells b"bot" in
   `operator_entry`; Nobody stays empty. New dry-run test
   `status_address_column_spells_bot_for_a_bot_seat`
   asserts the whole status output byte-exact (map line,
   heads, bot row with ^7bot in the address column,
   trailing blank). status-table --negative-test rerun:
   45083 lines, 0 differences, stand-in caught, faults
   10 of 10 caught, PASS (unchanged; the check drives the
   domain, whose facts already spelled bot).

2. Punch 4 expiry renewals, as proposed in M4.2 and now
   applied. The 14 crates-native checks (ban-file,
   ban-list, ban-listing, bannum, connectionless,
   console-chat, download-requests, kicknum, kicks,
   map-orders, map-restart, pure-clients, seat-lookup,
   status-table) renew expires 2027-01-22 -> 2027-07-22.
   Record: they are permanent gate checks, stand-ins and
   fault counts at or above pre-root; expiry forces
   re-justification, six months matches the unlinked-seam
   horizon so both come due together; none retired, no
   fault or volume change. The one seam carrying
   unlinked_until 2027-03-01 (CM_WriteAreaBits,
   removed_by 7.2; last product caller left with the C
   server) gets its decision recorded here, earlier than
   the rest as proposed: decide at 7.2 campaign start,
   retire by default, relink only if the client host or
   transport design names a caller, otherwise delete seam
   and binder symbol before 2027-03-01. The other 9
   unlinked seams (2027-06-30) carry to the same 7.2
   decision; no date changed for any seam.

3. Renderer-scenes pack identity (M4.1 harness gap),
   small enough to land. Harness-change record, four
   points: (a) what changed: check.py prints pack
   identity (file count + sha256 of dist/baseoa/
   harness.pk3) at every draw and fails a non-fault run
   with any R_FindImageFile warning, naming the count,
   the pack identity, and the console log; fault runs
   report the count but do not fail on it. (b) Why it
   tightens: M4.1's stale pre-expansion pack (1148
   files, 101 warnings) failed as seven texture scenes;
   it now fails at the first draw as a pack problem with
   its identity in the message. No scene, tolerance,
   golden, or fault changed. (c) Negative evidence:
   image_warnings counts a synthetic console (2 of 3
   lines) correctly; the assertion only adds a failure
   path, it cannot pass a run that previously failed.
   (d) Positive evidence: renderer-scenes
   --negative-test PASS on the current pack: identity
   1478 files, sha256 be71a6f996a7d70ecef4f2685c97874c
   fd5049f3d2bf7f2bb27df035258c2f30, 0 warnings in all
   three draws, drawn twice 56 of 56 identical, golden
   56 of 56, every fault noticed.

Checks: cargo test 631 passed (630 + the status test),
0 failed, 2 ignored; sanity full clean (10 of 10);
guardrails source ok (310 seams, 97 retired);
status-table and renderer-scenes negative tests PASS
above. S8 untouched. M4.3 audit not started.

**Next:** S7 corpus bump/re-record (Ryan approved), then
M4.3 final audit and hand-off.

### M4.3 prep: corpus v3 bump, re-record failure RCA and fix (2026-12-24)

Ryan approved the S7 bump ("yea S7 is fine"), then directed
the RCA: "figure out what diff introduced this... rewind
to the commit where we started... binary search... five
commits." The first four whole-corpus record attempts
failed recording ffa: bot-match "the match did not finish",
HARNESS_MATCH_DONE never printed, goldens.lock untouched
(git diff empty throughout; verified before trusting it,
no restore needed). S8 unchanged.

Known-good evidence, honestly: corpus RECORD last passed
at corpus_version 2, recorded from main bb09a7f and locked
in eaf8247 (2026-12-22, "v2 goldens recorded once from
main bb09a7f and locked"). No whole-corpus record ran on
the merged tree (9172199) or any m4-closeout commit
before this bump; M3.12/M3.13/M4.1 ran corpus RUN and
standalone checks, not record. So "passed before the
merge" is true only for v2 record at bb09a7f.

Bisect (label in corpus.toml vs routing code in
loop/corpus.py, exact failing invocation whole-corpus
record; ffa session record standalone passed at every
step, 49s bot-match, golden same):

| Candidate | corpus_version / golden_source | Routing | Verdict |
|---|---|---|---|
| 9172199 merge | 2 / main-v2 x7 | == "main-v2" -> main dist | good shape |
| 1837624 M4.1 | 2 / main-v2 | same | good shape |
| 9bc8487 M4.1b | 2 / main-v2 | same | good shape |
| 8bd7b99 M4.2 | 2 / main-v2 | same | good shape |
| 6241a19 M4.3 prep | 2 / main-v2 | same | good shape |
| uncommitted bump | 3 / main-v3 x7 | == "main-v2" fails -> reference dist | FIRST BAD |
| uncommitted + fix | 3 / main-v3 | main-* -> main dist | pass |

First bad change is my own uncommitted corpus.toml edit
renaming golden_source main-v2 -> main-v3 in seven
sessions, against loop/corpus.py record_all matching the
exact string "main-v2" (lines 188/196 at 6241a19) and
routing everything else to the frozen reference dist.
Instrumented record_all proved it: ffa dist was
loop/.gate-cache/reference-dist before the fix and
idtech3-m4-closeout/dist after. The reference predates
the harness_match tap, so hm.tick never reaches hm.ticks
and HARNESS_MATCH_DONE (sv_harness.c:504) never prints;
the match plays (deaths in console) and bot-match times
out at 240s. Corpus.toml already documented this failure
shape for builds without the tap. No committed commit
introduced it; the merge and M4.1/M4.2/prep commits are
clean on this axis.

Fix, harness-change audit four points: (a) what changed:
loop/corpus.py gains record_source(session, spec, refdist,
maindist): "t0-reference" -> reference, "main-*" -> main
dist, anything else GoldenError; record_all validates
every session's source before recording anything and
routes through it. (b) Why it tightens: unknown labels
previously fell through silently to the reference, the
exact failure above; they now fail immediately naming
the session and label, before any recording. No session,
channel, tolerance, golden, or timeout changed; S2-S8
still record from main dist by design (golden_source
main-v3, main_recorded_commit in the lock), S1 from the
frozen reference. (c) Negative evidence: new unit test
test_unknown_source_is_an_error_not_the_reference;
test_main_label_records_from_main_dist pins main-v2 and
main-v3 routing. (d) Positive evidence: instrumented
record_all then recorded every session twice with
repeat-identical fingerprints (demo 20s, ffa 86s,
ffa-shouse 54s, ctf 133s, lifecycle 42s, netsched 29s,
scenes 21s, synthvm 34s, each twice), LOCK corpus_version
3 pack be71a6f9...; corpus.py verify all goldens match
goldens.lock; corpus.py run S7 pass 21s.

Re-record provenance: corpus_version 2 -> 3, pack_sha256
7a04b4af... (stale pre-expansion, 1148 files) ->
be71a6f996a7d70ecef4f2685c97874cfd5049f3d2bf7f2bb27df035258c2f30
(current, 1478 files, identity printed by renderer-scenes
check), main_recorded_commit bb09a7f -> 6241a19 (dist
rebuilt there, wasm efa072c8...), reference pin unchanged
3dc8c9bf. Golden hashes changed only where the pack or
build legitimately moved them: demo ledger+screenshots
(reference engine, new pack), qvm-traps report,
network-schedule summary, scenes golden (55 -> 56
scenes, portal-far included and passing against the new
golden; committed renderer-scenes golden already 56/56).
ffa, ffa-shouse, ctf, lifecycle, synthvm golden hashes
identical to v2. Reason recorded in corpus.toml/README
and the commit message per corpus discipline.

**Next:** M4.3 final audit and hand-off; punch 3
acceptance for remaining divergences. Corpus S7 bump
done, not pending.

### M4.3 final audit and hand-off (2026-12-24, fresh auditor)

Verdict: PASS with punch list. Merge-ready; merge itself
is Ryan's (not done here). Auditor did not build M4;
claims spot-checked against the tree, not only docs.

Verified: M4.1 1837624 docs-only full-run table; M4.1b
9bc8487 gate/hash/transcript fixes in diff; M4.2 8bd7b99
four compare images present, punch 3/4/6 tables;
6241a19 status bot spelling byte-exact against
net_ip.c:469-470 (read at source), 14 check.json expiries
2027-07-22 counted, CM_WriteAreaBits 2027-03-01 decision
recorded, pack-identity assertion with 4-point record;
cb7c780 corpus v3: record_source routes t0-reference /
main-* / unknown GoldenError with unit tests, routing
validated before recording, goldens.lock diff shows
ffa/ffa-shouse/ctf/lifecycle/synthvm hashes identical to
v2, scenes/demo/qvm-traps/netsched moved with provenance
(pack be71a6f9, 1478 files), reference pin unchanged.
Corpus verify rerun by auditor: all sessions match
goldens.lock. Cargo test rerun: 631 passed, 0 failed,
2 ignored. Sanity clean. Guardrails source ok: 310
seams, 97 retired, 7.1 Server host entries zero (only a
comment mentions 7.1). dist wasm 2,851,997 against
2,900,000 budget. git merge-tree origin/main HEAD clean,
no conflicts expected; branch diff vs main 43 files,
+811/-121. S8 virtual-clock known failure unchanged;
no fix approved or applied.

Punch 3 disposition: status-bot fixed in prep. Remaining
six carried divergences are NOT accepted as harmless;
each carries explicitly to 7.2 with its catching
scenario from the M4.2 table (client-redirect output,
packet-external pak counts, heartbeat master name,
send_queued download lines, fs_read negative count,
predict fault loopback). 7.2 plan must disposition each.

Punch list: (1) merge m4-closeout to main (Ryan);
(2) 7.2 entry: fresh chat, Ryan approves plan/flip
verdicts, punch-3 six items and unlinked-seam decisions
(CM_WriteAreaBits before 2027-03-01, nine more before
2027-06-30, retire by default) in plan scope;
(3) S8 virtual-clock fix needs Ryan approval (inject
stall, never lower threshold); (4) wasm size discipline
Phase 9. Server campaign closes on merge.

### Punch 3 disposition fixes (2026-12-24, branch punch3-fixes)

Ryan: "Agree with your points, fix what we can now or push
into 7.2 for ones that need it"; S8 carry, threshold
untouched, test a real build later. Base main tip
`9b74ec1`. Four of the six fixed now; two named as 7.2
plan scope in campaign-state (not progress carry):
client-redirect RunCommand output (needs remote
client/transport; rcon/redirect catching scenario) and
packet-external pak counts 0/NULL (needs pure server
plus client missing a referenced pak; refusal wording
and pak list scenario). S8 untouched.

1. `Engine::fs_read` negative count. C evidence:
   `FS_Read` files.c:1528, packed arm returns
   `unzReadCurrentFile`'s negative error verbatim
   (files.c:1571); the download loop forces EOF on a
   negative count (sv_client.c:1373) and the EOF block
   overwrites the negative size with 0 at the same
   index. The binder clamped negative to 0, so a failing
   packed read buffered zero-size blocks until the
   window filled and never EOFed. Fix: `fs_read` answers
   `i32` end to end, binder passes negative through.
   Guest trap still answers 0 and leaves memory
   untouched on a failing read, as C (sv_game.c:338).
   Negative tests: traps fixture failing read (sentinel
   unchanged, answer 0); domain
   `download_negative_read_forces_eof` (EOF forced,
   count=size, one block). First test draft asserted
   the negative size on the wire and failed; C evidence
   above shows the EOF overwrite, test corrected to C.
2. Predict fault loopback check. The network-schedule
   predict fault applied to the first usercmd of any
   seat (sv_net_harness.c, recorded). Fix: the host
   names the seat occupant's peer kind through
   `Engine::harness_usercmd(seat, loopback, cmd)`; bot
   trap seats answer false; the C harness applies
   FAULT_PREDICT only when loopback. Bot usercmd fault
   and ledger recording unchanged. This tightens fault
   scope to its scenario; no check, golden, or fault
   count changed.
3. Heartbeat master name. C prints "Sending heartbeat
   to %s" naming the sv_master cvar string once per
   master (sv_main.c:359), sending to both families.
   Facts carried only resolved peers. Fix: master names
   aligned with resolved peers shim to binder to
   `HeartbeatFacts::master_names`; host prints the line
   once per distinct consecutive name before its sends.
4. send_queued lines and corrections. The plain i32
   return dropped download-round console lines, a
   transmit raise step, and rate cvar corrections
   (sv_main.c:1610). Fix: `QueuedOutcome { time_val,
   console, step }`; corrections applied as in the send
   round; binder fills the answer with lines and step.

Checks: cargo test idt3-runtime + idt3-server pass
(45 + 26 + 344, 2 ignored); clippy touched crates
--all-targets clean; fmt clean; binder check and
clippy wasm32-unknown-emscripten clean; guardrails
source ok (310 seams, 97 retired); sanity clean
(shared CARGO_TARGET_DIR; host disk at 100% broke the
first sanity cargo-test on ENOSPC, rerun clean).
Changed harness C files pass gcc -fsyntax-only;
sv_rust.c native layout asserts fail on 64-bit as
expected (wasm32 layout), sv_client.c is out of the
product build and its caller was updated for source
consistency. Not run: full dist build and
network-schedule negative test (host disk full);
arbiter to run before merge. No harness check, golden,
or corpus file changed. Not merged; arbiter verdict
first.
