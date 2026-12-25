# Headless match runner (botlib campaign M1)

Runs a bot match with no client and no renderer: the Rust
server host over the real game QVM, real botlib through the
M3.7 adapter (`engine/code/server/sv_bot_rust.c`,
host-linked by `build.rs`), dedicated mode. It drives the
product frame path — `ServerHost::init` and `spawn` (the
lifecycle state machine, with its requests performed here
as the binder shim performs them) and `frame_entry` once
per 50 ms tick — so dedicated bot-frame timing, ping
calculation, configstring settling, and the harness tick
observer run as in product. Per-tick bot rows come from
that observer; recording is purely additive observation
and nothing feeds back into the match.

This crate is a host-only harness tool. It sits outside
the rust workspace and the product build, like
`harness/bot-dry-run`, whose engine/adapter FFI shape it
shares. The release profile uses fat LTO and the build
targets the host CPU (`.cargo/config.toml`, `-march=native`
for the C side with float contraction off): trap dispatch
is the hot path at roughly 100 botlib traps per bot per
tick. Rust does not contract float operations and the C
side is told not to, so match arithmetic stays IEEE-exact
per operation; the record hash is identical with and
without these flags.

## Usage

From the repo root, with the harness pack built
(`python3 tools/make-harness-pack.py`):

```sh
cargo build --release --manifest-path harness/match-runner/Cargo.toml
harness/match-runner/target/release/match-runner \
  --map aggressor --seed 1337 --ticks 2400 --bots 8 \
  --out harness/out/match-runner/aggressor-1337
```

One JSON summary line goes to stdout; botlib and console
chatter goes to stderr. Exit codes: 0 success, 1 match or
asset failure, 2 bad configuration.

| Flag | Meaning |
|---|---|
| `--map NAME` | Map in the pack (default `aggressor`; `oa_shouse` and `oa_ctf2` also work). A map name containing `ctf` defaults to gametype 4 with bots alternating red/blue. |
| `--seed N` | Match seed (default 1337). Seeds the game RNG through `GAME_INIT` and botlib's random stream through the stub, with the harness ledger's LCG (`seed ^ 0x626f7473`, `sv_harness.c` `BotLib_Rand`), so a native match and a Wasm harness match at the same seed draw the same botlib randoms. |
| `--ticks N` | Server ticks to run at 20 Hz (default 2400 = 2 minutes). Roster warmup frames are not counted. |
| `--bots N` | First N of the default roster (angelyss, beret, sarge, penguin, kyonshi, ayumi, major, skelebot, …), skills 2,3,4,5 repeating. |
| `--bots name:skill,…` | Explicit roster, skill 1–5. |
| `--skills s,s,…` | Override roster skills; one per bot. |
| `--pack PK3\|DIR` | Harness pack (default `dist/baseoa/harness.pk3`). A pk3 is extracted (botfiles, scripts, the map's BSP/AAS, `vm/qagame.qvm`) under `<out>/pack` for botlib's C FS; an extracted directory is used as-is. |
| `--out DIR` | Output directory (default `harness/out/match-runner`). The record lands at `<out>/record.jsonl`. |
| `--record per-tick\|none` | Schema-2 per-tick full bot rows (ammo, powerup expiries incl. flags, stats, persistant, weapon_state) plus entity event/item change rows (default), or meta and summary only. |
| `--lib-assignment c,rust,…` | Per-slot botlib assignment in roster order (roster order is seat order), recorded in the record meta. A `rust` slot is served by the Rust botlib instance through mixed-lib dispatch (campaign M3): per-slot traps route by owner, world-global traps fan out to both implementations, and the summary gains a `dispatch` object with served-trap counts per side. All-`c` runs keep the pure C path. |
| `--gametype N` | Override the gametype (default 0, or 4 for `ctf` maps). |
| `--matches N` | Sweep mode: run N matches (default 1, a single match). Match *i* uses seed `base + i` (wrapping), recorded in its record meta and in the aggregate summary. |
| `--jobs J` | Sweep concurrency cap (default 1). `J > N` is fine; effective concurrency caps at N. `--jobs 0` and `--matches 0` are errors. |
| `--self-check` | Run the match twice in child processes and compare record hashes; nonzero exit on mismatch. Does not combine with `--matches > 1`. |
| `--verbose` | Console lines and FS misses to stderr. |

Bots join staggered five frames apart, as the Wasm harness
configs add them. The cvar set is identical every run, so
guest cvar handles never shift between runs. One cvar is
load-bearing and easy to miss: `timescale` is registered
by common in the product (default 1) and nothing registers
it here, so the runner sets it explicitly — without it the
frame reads 0 and ticks floor to 1 ms, running game time
fifty times slow while still looking superficially alive.

## Producer boundary

This runner is a producer only: it runs matches and saves
records to files. It has no viewer, replay, or cross-run
aggregation logic, and it should not grow any. A separate
viewer (campaign M1c) loads one or more runs, toggles and
compares run to run, and does aggregations across runs;
statistics over runs (M1d) belong to that layer too. The
per-match summary and the sweep index are the ceiling
here.

The record is the contract between the two tools, so it
is self-describing: the meta line carries the schema
version and the full match config (map, seed, ticks,
gametype, record mode, roster with skills and lib
assignment), each match gets its own directory, and the
sweep index names every match directory and record path.
A viewer given only the output directory can enumerate
runs and load any of them without the runner present.

Storage stays files — one JSONL record per match — not a
shared database: parallel child processes must never
contend on a database lock, and per-match files hash,
diff, and archive cleanly. If the viewer later wants an
index, it builds a derived one on load; the files are
the source of truth.

## Sweep mode

```sh
harness/match-runner/target/release/match-runner \
  --map aggressor --seed 1337 --ticks 2400 --bots 8 \
  --matches 50 --jobs 8 \
  --out harness/out/match-runner/sweep-1337
```

Each match runs as a separate child process re-execing
this binary in single-match mode, never as a thread: C
botlib is a process singleton with global state (one
`aasworld`, one routing cache, handle tables), so process
isolation is the correctness boundary. The pack is
extracted once under `<out>/pack` and shared read-only.
Each match gets `<out>/match-NNNN/` with its
`record.jsonl`, `summary.json`, and `stderr.log`; the
sweep writes `<out>/sweep-summary.json` (also printed to
stdout) with per-match seed, scores, deaths, frag total,
record/guest hashes, ticks/sec, and wall time, plus
totals. Seeds are `base + index`, so match 0 is the
single-match run at `--seed`. Any match failing (nonzero
child exit, missing record, unparseable summary) makes
the sweep exit nonzero naming the failed match index and
seed; completed matches' records stay on disk and the
aggregate is still written.

Determinism is within this tool: `--self-check` proves two
runs at the same seed produce byte-identical records, and
a different seed changes the hash. Native matches are not
bit-identical to Wasm matches — host trig stands in for
musl's, as in bot-dry-run — so cross-path comparison is
statistical (scores and milestones), which is the
campaign's evaluation shape anyway.

## Record schema (version 2)

JSONL at `<out>/record.jsonl`:

- `{"t":"meta","schema":2,"map":…,"seed":…,"ticks":…,"gametype":…,"record":…,"roster":[{"name":…,"skill":…,"lib":"c"},…]}`
  — one line, first.
- `{"t":"bot","tick":N,"c":seat,"o":[x,y,z],"v":[x,y,z],"a":[pitch,yaw,roll],"hp":…,"armor":…,"weap":…,"score":…,"ammo":[16],"pw":[16],"stats":[16],"pers":[16],"ws":…,"ef":…,"pm":…,"pmf":…,"ge":…}`
  — one full player row per bot per tick (schema 2 host
  widening: ammo, powerup expiry ms with flags at pw 7/8/9,
  stats, persistant score/hits/team/attacker/captures,
  weapon_state, e_flags, pm_type/pm_flags, ground entity),
  floats at 0.1 precision. Tick 1 is the first match tick
  after roster warmup.
- `{"t":"ev","tick":N,"id":…,"et":…,"ev":…,"parm":…,"other":…,"other2":…,"model":…,"weap":…,"owner":…,"client":…,"o":[x,y,z]}`
  — entity EV_* changes only (the event field persists;
  toggle bits distinguish repeats; temp entities encode
  ET_EVENTS+event in `et`). `parm` is means-of-death on
  EV_OBITUARY (other=victim, other2=killer) and the
  bg_itemlist index on item pickups.
- `{"t":"item","tick":N,"id":…,"model":…,"model2":…,"ef":…,"o":[x,y,z]}`
  — ET_ITEM state changes (pickup/respawn/drop/flag state;
  origin keys flag items only, dropped weapons bounce).
- `{"t":"summary","ticks":…,"scores":[…],"deaths":[…],"score_sum":…,"bot_traps":…,"usercmds":…,"guest_hash":"…","record_hash":"…","path_units":[…],"sim_s":…,"ticks_per_s":…,"wall_s":…}`
  — one line, last, also printed to stdout. `path_units`
  is per-bot traveled distance with teleport/respawn jumps
  excluded. `record_hash` is FNV-1a over the meta, bot, ev,
  and item lines plus the final guest-memory hash, so
  `--record none` still self-checks the match outcome.

## Measured throughput

On the shared VM under load, aggressor, seed 1337, release
build: 8 bots, 2400 ticks at **204–206 ticks/sec** sim
(about 12.3 s wall including pack extraction reuse and
spawn); 4 bots at 277 ticks/sec. A 10-minute match
(12,000 ticks, 8 bots) is roughly a minute of wall time,
and matches are independent processes, so sweeps parallelize
across cores. The frame path costs real time over calling
the game directly — the harness observer hashes guest
memory every tick and bot seats build snapshots — and that
cost is the product's own, paid deliberately so the match
being measured is the match the product runs.

Equivalence spot-check against the Wasm dedicated spike
ledger (same map, seed, roster, skills): frag totals at
600/1200/2400 ticks were 16/35/81 in Wasm and 19/36/78
native; final deaths 84 versus 92. The bots genuinely
play at product intensity, which the earlier direct-call
dry-run shape did not reach.

Assets are never committed; a missing pack or a map the
pack does not contain fails loudly with the blocker named.
