# Map orders

Checks what the operator's `map`, `devmap`, `spmap` and `spdevmap` commands do besides loading
the level (`SV_Map_f`): a command word starting with `sp` (any case) sets the gametype to single
player, switches warmup off, latches eight seats and kicks bots, and allows cheats only when the
rest is exactly `devmap` (any case); any other word allows cheats and kicks bots only when it is
exactly `devmap`, and sends a running single-player game back to free-for-all. Only ASCII
letters fold. The composition is `server::Server::operator_orders`
(`rust/server/src/operator.rs`) over the `server::map_order` decision
(`rust/server/src/orders.rs`); the level lookup (`maps/<name>.bsp`, cut to 63 bytes), the cvar
writes around the spawn and `sv_cheats` after it are performed by the drive as C logs them.
The C body stays under `IDT3_C_MAPORDER` as the reference.

`check.py` extracts the `IDT3_C_MAPORDER` region of `sv_ccmds.c`, builds `driver.c` around it
natively with `-DIDT3_C_MAPORDER`, and builds `drive.rs` as a generated Cargo package over
`rust/server` (never the binder). The C arm generates the commands, runs the reference, and
writes the stream the Rust arm reads; every cvar write, file read, spawn and print compares
byte for byte over 600 cases. `--negative-test` also runs a plain-map stand-in and ten faults
over 300 cases; all must be caught.

Re-rooted crates-native in M3.9b (expires 2027-01-22): `faults.c`/`stub.c` deleted, the
reference extraction untouched, case volume unchanged. Generated words the operator entry
does not claim (bare `sp`, near misses, high bytes, which the old check asked the decision
with directly) fall back in the drive to `server::map_order` over the typed word, composed
the same way; the claimed names go through `operator_orders`.

## Faults

The eight pre-M3.9b `faults.c` classes, mapped to drive spoils, plus two composition spoils:

1. `DevMap` case kept (drive presents `map`)
2. `sp` prefix case kept (drive presents `map`)
3. no cheats in single player
4. devmap keeps bots
5. single player kept (gametype write dropped)
6. spmap keeps bots
7. wrong gametype written
8. warmup/seat latch dropped
9. missing-map print dropped (drive presents the file present)
10. spawn logged before the cvar writes

Not covered: `map_restart` (its own check). The server-lifecycle check changes map with
`map`, but no corpus scenario types `devmap` or `spmap`.
