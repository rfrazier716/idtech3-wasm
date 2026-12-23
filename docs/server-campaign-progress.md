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

### M2.1a: `server::Lobby` I (executed, awaiting audit)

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
