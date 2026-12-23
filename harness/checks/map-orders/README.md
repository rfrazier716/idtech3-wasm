# Map orders

Checks what the operator's `map`, `devmap`, `spmap` and `spdevmap` commands do besides loading
the level (`SV_Map_f`): a command word starting with `sp` (any case) sets the gametype to single
player, switches warmup off, latches eight seats and kicks bots, and allows cheats only when the
rest is exactly `devmap` (any case); any other word allows cheats and kicks bots only when it is
exactly `devmap`, and sends a running single-player game back to free-for-all. Only ASCII
letters fold. The rule is `server::map_order` (`rust/server/src/orders.rs`) through
`idt3_rs_sv_map_order` (`binder/src/seats.rs`). C keeps the level lookup (`maps/<name>.bsp`,
cut to 63 bytes), the cvar writes and the spawn. The C body stays under `IDT3_C_MAPORDER`.

`check.py` extracts the `IDT3_C_MAPORDER` region of `sv_ccmds.c`, builds `driver.c` around it
with and without `-DIDT3_C_MAPORDER`, runs the same generated commands through both (every cvar
write, file read, spawn and print is logged) and compares the logs byte for byte.

`--negative-test` also runs a library that does nothing and eight faults: all must be caught.

Not covered: `map_restart`, which stays C. The server-lifecycle check changes map with `map`,
but no corpus scenario types `devmap` or `spmap`.
