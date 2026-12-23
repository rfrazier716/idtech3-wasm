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
