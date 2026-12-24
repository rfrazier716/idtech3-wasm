# Kicks

Checks which seats the operator's `kick <handle>`, `kickall` and `kickbots` drop, and what the
operator is told: the handle named no one, or named the host's own seat. `kick all` and
`kick allbots` (any case) sweep when no player has that name. The composition is
`server::Server::operator_orders` (`rust/server/src/operator.rs`) over the `server::kick`
decision (`rust/server/src/kicks.rs`), asked by `SV_Kick_f`, `SV_KickAll_f` and `SV_KickBots_f`
in `sv_ccmds.c`. The C bodies stay under `IDT3_C_KICKS` as the reference.

`check.py` extracts the reference bodies, builds `driver.c` around them natively, and builds
`drive.rs` as a generated Cargo package over `rust/server` (never the binder). The C arm
generates the rooms and commands, runs the reference, and writes the stream the Rust arm
reads; the console and the clients dropped (in order, zombie stamps after) compare byte for
byte over 4000 cases. `--negative-test` also runs an empty outcome and ten faults over 1000
cases; all must be caught.

Re-rooted crates-native in M3.9b (expires 2027-01-22): `faults.c`/`stub.c` deleted, the
reference extraction untouched, case volume unchanged. The lookup copy in `driver.c` reads
handles with the host libc `atoi`; generated numeric handles are small (`%u` under 20, name
bits `0`/`12`), so no wrapping stand-in is needed here (contrast seat-lookup).

## Faults

The eight pre-M3.9b `faults.c` classes, mapped to drive spoils, plus two composition spoils:

1. kickall as kickbots (typed word swapped)
2. kickbots as kickall
3. host seat presented as a plain client
4. free seats presented occupied
5. last seat hidden from the lookup (seat limit one lower, kick only)
6. unknown-player line dropped
7. host-refusal line dropped
8. sweep drops one fewer (last drop removed after an unknown line)
9. not-running ignored (drive presents running)
10. usage spoil: a second word added to the kick line

The corpus never runs the kick commands.
