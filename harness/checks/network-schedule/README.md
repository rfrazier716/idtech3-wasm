# Network schedule: loss, delay, reordering, duplicates, and prediction misses

The seeded demo plays recorded snapshots with no prediction or loss, and
`bot-match` runs loopback with instant, lossless delivery. This check plays a
short live bot match (`aggressor`, two bots, scripted local player with periodic
`say` commands for reliable traffic) under the seeded loopback impairment hook
in `engine/code/server/sv_net_harness.c` (`+set harness_net`).

```sh
.venv/bin/python harness/checks/network-schedule/check.py --negative-test
```

Measured runtime: ~3 minutes 6 seconds total (10 runs at ~18–23 s each on
Firefox/llvmpipe: `ref`, `run1`, `run2`, and the negative tests with `clock`
run twice).

## Scenario

- 460 server ticks (23 s of game time at `sv_fps 20`, `fixedtime 50`),
  `cg_showmiss 1`, seed 4242, `r_customwidth 320`, `r_customheight 240`.
- Impairment window: ticks `100 <= tick < 340` (12 s), both directions
  (`fromClient` and `fromServer`), schedule `200 150 250 2 2`:
  - 20% drop, 15% duplicate, 25% reorder (+2 frames so a later packet overtakes
    even at jitter 0), base latency 2 frames (100 ms), jitter 0..2 frames
    (0..100 ms).
- Settle window: ticks `340 <= tick < 460` (6 s). New packets flow directly
  while held packets drain out of the bounded queue (`MAX_HELD 64`).
- Runs: `ref` (`harness_net_off 1`, no impairment), `run1`, and `run2` (same
  seed twice). With `--negative-test`, also runs all six faults (`clock` twice).

## What is checked

1. **Impairment exercised in both directions**: `dropped`, `delayed`,
   `duplicated`, `copies` are all > 0 at end; `late` is > 0 strictly before
   `until`; `pkt` lines contain at least one release-order inversion per
   direction; packet conservation holds (`pkt` count, `copies == duplicated`,
   `arrived == sent_impaired - dropped + duplicated`).
2. **Prediction misses**: `misses > 0` during `[100, 340)` (via `cg_showmiss 1`
   and `CG_PRINT`), and `misses == 0` once both held queues drain.
3. **Health and drain**: no disconnect, timeout, reliable overflow, or
   `ERR_DROP` in console; state stays `[CS_ACTIVE, CA_ACTIVE]` (`[4, 8]`) after
   connecting; both queues drain by `until + 12` with `held == 0` and
   `overflow == 0` throughout.
4. **Protocol invariants across the run**: server `incomingSequence`
   (`accepted[0]`) is monotonically non-decreasing; server
   `reliableAcknowledge` never exceeds client `serverCommandSequence` and never
   regresses; client `reliableAcknowledge` never exceeds `lastClientCommand`;
   both reliable command queues drain (`seq == cmdSeq == ack`) by end of settle.
5. **Post-settle convergence**: after `until + 12`, snapshot lag stays within
   100 ms (50 ms at end), `client` snapshot `playerState_t` matches
   `server(snapTime)` across all 12 recorded fields (floats within `1e-3`,
   discrete exact), entity counts match (`entitiesSent[0] == entitiesGot[0]`),
   configstring hashes match, `accepted[1] == snapNumber`, and `snapNumber`
   advances. Entity raw hashes are not compared because `MSG_WriteDeltaEntity`
   normalizes `-0.0f` to `+0.0f` and omits bits outside `field->bits`, so raw
   `sizeof(entityState_t)` hashes differ even on the lossless `ref` run.
6. **Against the no-impairment reference**: final state and snapshot lag match
   `ref` (`[4, 8]`, 50 ms), view angles within `0.1°`, and origin within `16.0`
   units (dropped client usercmds during impairment slightly shift the server-side
   path compared with `ref`).
7. **Determinism**: `run1` and `run2` produce identical `pkt` and `net` ledger
   streams.

What this check does **not** exercise: fragmented packets during impairment
(the 2 `fromServer` fragments occur at ticks 3–4 during connect, before
`from=100`), reliable command overflow, connection timeouts, or `rate`/
`sv_maxRate` throttling. Those remain `UNKNOWN` in
[docs/coverage.md](../../../docs/coverage.md).

## Negative test

`--negative-test` runs all six faults supported by `sv_net_harness.c` and
requires each to trigger its specific failure tag(s):

| Fault | Injection in `sv_net_harness.c` | Caught by |
|---|---|---|
| `noop` | Bypasses impairment completely | `impairment`, `misses_imp` |
| `clock` | XORs schedule seed with `gettimeofday()` (run twice) | `determinism` |
| `old` | Sets server `incomingSequence = seq - 1` before receiving client packets | `accepted_monotonic` |
| `delta` | Forces `deltaMessage = outgoingSequence - 1` from `from` onward | `convergence` (snapshot freezes; lag grows to ~18 s) |
| `reliable` | Sets `reliableAcknowledge = max(reliableAcknowledge, reliableSent)` after each tick from `from` onward | `reliable_ack` (`reliableAcknowledge > serverCommandSequence` and regressions) |
| `predict` | Adds `+1820` (10°) to server-side loopback usercmd yaw and sets forwardmove 127 from `until` onward | `misses_settle`, `ref_match` |

Note on `reliable`: because `Harness_NetTick` raises `reliableAcknowledge`
after snapshot send, the next un-dropped client packet overwrites it in
`SV_ExecuteClientMessage` and triggers retransmission, so the fault stalls
reliable delivery and violates ack causality/monotonicity during the run rather
than leaving `serverCommandSequence < reliableSequence` permanently at tick 460.
