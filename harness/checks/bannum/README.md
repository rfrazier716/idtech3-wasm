# Ban by seat

Checks what the operator's `banUser <name>` and `banClient <n>` (`SV_Ban_f`, `SV_BanNum_f`) do:
the lookup's refusals, `Cannot kick host player` for the host's own loopback seat, otherwise
the authorize-server lookup and the `banUser a.b.c.d` packet, dropping nobody. The composition
is `server::Server::operator_orders` (`rust/server/src/operator.rs`) over the `server::kick`
decision (`rust/server/src/kicks.rs`); the authorize half is performed by the drive from the
stream's authorize state, as the host performs it from binder-resolved facts. The C bodies
stay under `IDT3_C_KICKS` as the reference.

`check.py` extracts the kick region and both ban bodies, builds `driver.c` around them
natively with `IDT3_C_KICKS`, and builds `drive.rs` as a generated Cargo package over
`rust/server` (never the binder). The C arm generates the rooms and arguments, runs the
reference, and writes the stream the Rust arm reads; the console, including the packets sent,
compares byte for byte over 4000 cases. `--negative-test` also runs an empty outcome and eight
faults over 1000 cases; all must be caught.

Re-rooted crates-native in M3.9b (expires 2027-01-22): `faults.c`/`stub.c` deleted, the
reference extraction untouched, case volume unchanged. One harness define corrected in the
gate commit, as the scaffold flagged and the arbiter allowed: the driver's
`AUTHORIZE_SERVER_NAME` was `"auth.example"` where the product prints
`authorize.quake3arena.com`; the define now carries the product name and the reference
resolving/resolved lines move with it, extraction untouched.

## Faults

The six pre-M3.9b `faults.c` classes, mapped to drive spoils, plus two composition spoils:

1. host seat presented as a plain client
2. bots presented as the host
3. numbered ban as kickall (typed word swapped after a successful lookup)
4. seat number one higher (after a successful lookup)
5. host-refusal line dropped
6. unknown line added before the authorize work of a found seat
7. authorize packet sent for the host's seat (refusal bypassed in the drive's performance)
8. banned line dropped

The corpus never runs the ban commands.
