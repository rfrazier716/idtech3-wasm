# Virtual Clock Check (Phase 2.1)

Assembles tiny synthetic `qagame.qvm`, `cgame.qvm`, and `ui.qvm` probes in
memory (zero committed binaries) and runs them on the candidate raw build
(`dist/host_web.wasm` + `raw.html`, guests in the harness overlay pack) to
verify:

1. One virtual clock under `Sys_Milliseconds` serves `CG_MILLISECONDS`,
   `G_MILLISECONDS`, `UI_MILLISECONDS`, and `GAME_INIT`'s `Com_Milliseconds()`
   seed argument when the harness asks (`+set harness_seed N` or
   `+set harness_vclock <ms>`).
2. Guests seeded from these values produce identical random streams across two
   runs even under an injected 180ms real wall-clock stall, including
   PRNG-driven client-side sound effects (`CG_S_STARTLOCALSOUND` recorded in
   `HARNESS_LEDGER`).
3. Different `harness_seed` values produce distinct deterministic streams.
4. Normal play (no `harness_seed` / `harness_vclock`) keeps the real wall clock.
5. Negative test: disabling the virtual clock (`+set harness_vclock 0`,
   simulating an unpinned clock) causes the determinism check to fail.

## Run

```bash
.venv/bin/python harness/checks/virtual-clock/check.py --negative-test
```
