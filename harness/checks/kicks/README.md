# Kicks

Checks which seats the operator's `kick <handle>`, `kickall` and `kickbots` drop, and what the
operator is told: the handle named no one, or named the host's own seat. `kick all` and
`kick allbots` (any case) sweep when no player has that name. The rules are `server::kick`
(`rust/server/src/kicks.rs`) through `idt3_rs_sv_kick` (`binder/src/seats.rs`), asked by
`SV_Kick_f`, `SV_KickAll_f` and `SV_KickBots_f` in `sv_ccmds.c`. The C bodies stay under
`IDT3_C_KICKS` as the reference.

`check.py` extracts both sets of bodies, builds `driver.c` around each with emcc and compares the
console and the clients dropped (in order) over generated rooms and commands byte for byte.
`--negative-test` also runs a library that does nothing and eight faults; all must be caught.

The corpus never runs the kick commands.
