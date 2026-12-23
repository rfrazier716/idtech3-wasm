# Map restart

Checks whether the operator's `map_restart` runs (`SV_MapRestartOrder` in `sv_ccmds.c`): nothing in
the frame a restart already ran or while a delayed one counts down; "Server is not running."; a
delay (five seconds unless given, read like `atoi`) with `g_doWarmup` off only sets
`sv.restartTime = time + delay * 1000` and announces it as the warmup configstring; changed
`sv_maxclients`/`g_gametype` spawn the level again; otherwise the game restarts in place. The rule
is `server::map_restart` (`rust/server/src/orders.rs`) through `idt3_rs_sv_map_restart`
(`binder/src/seats.rs`). C keeps the clients, the VM and the spawn. The C body stays under
`IDT3_C_MAPRESTART`.

`check.py` extracts the region, builds `driver.c` around it with and without the define, runs the
same generated situations through both and compares every logged effect byte for byte.
`--negative-test` also runs a library that does nothing and eight faults: all must be caught.

Not covered: the in-place restart itself (VM frames, clients re-entering), which the
`server-lifecycle` corpus check covers for `map_restart 0`.
