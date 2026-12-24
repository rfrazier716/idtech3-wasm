# Map restart

Checks whether the operator's `map_restart` runs: nothing in the frame a restart already ran
or while a delayed one counts down; "Server is not running."; a delay (five seconds unless
given, read like `atoi`) with `g_doWarmup` off only sets `restart_at = time + delay * 1000`
and announces it as the warmup configstring; changed `sv_maxclients`/`g_gametype` spawn the
level again; otherwise the game restarts in place. The composition is
`server::Server::operator_orders` (`rust/server/src/operator.rs`) over the
`server::map_restart` decision (`rust/server/src/orders.rs`); effects are performed by the
drive as C logs them. The C body (`SV_MapRestartOrder`) stays under `IDT3_C_MAPRESTART` as
the reference.

`check.py` extracts the region, builds `driver.c` around it natively with
`-DIDT3_C_MAPRESTART -fwrapv` (the reference's restart-time arithmetic wraps as the wasm
build's did, which is the domain's wrapping arithmetic), and builds `drive.rs` as a generated
Cargo package over `rust/server` (never the binder). The C arm generates the situations, runs
the reference, and writes the stream the Rust arm reads; every print, configstring, respawn,
restart time and delay compares byte for byte over 600 cases. `--negative-test` also runs an
ignored stand-in and ten faults over 300 cases; all must be caught.

Re-rooted crates-native in M3.9b (expires 2027-01-22): `faults.c`/`stub.c` deleted, the
reference extraction untouched, case volume unchanged.

## Faults

The eight pre-M3.9b `faults.c` classes, mapped to drive spoils, plus two composition spoils:

1. pending ignored (drive presents no countdown)
2. padded delay unread (space-padded argument presented as `0`)
3. restart time off by a second
4. changed variables restart in place (drive presents unchanged)
5. default delay lost
6. negative delay ignored (scheduled restart performed in place)
7. silent when not running
8. delay ignored (scheduled restart performed in place at once)
9. warmup configstring dropped
10. respawn print dropped

Not covered: the in-place restart itself (VM frames, clients re-entering), which the
`server-lifecycle` corpus check covers for `map_restart 0`.
