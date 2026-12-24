# Seat lookup

Checks which player an operator means by what follows `kick`, `clientkick`, `banClient`,
`tell`, `dumpuser`: `SV_GetPlayerByHandle` (a number or a name, case ignored, color codes
and unprintable bytes ignored, the empty string meaning seat 0, numbers that wrap) and
`SV_GetPlayerByNum` (digits only; not a number, out of range and empty seat each worded
differently), including the refusal lines and the silent not-running answer. The
composition is `server::Server::player_by_handle` and `player_by_number`
(`rust/server/src/operator.rs`, over `by_handle`/`by_number`), shared with M3.9b's
kicks. The C bodies stay under `IDT3_C_SEATS` in `sv_ccmds.c` as the reference.

Re-rooted crates-native at M3.9a: `check.py` extracts both functions from `sv_ccmds.c`
plus `Q_CleanStr`, `Q_IsColorString` and `Q_stricmpn` from `q_shared.c` exactly as
before, builds `driver.c` around them with `cc -DIDT3_C_SEATS`, and the driver
generates the same seatings and arguments from the same seed, writes each sequence to
a stream, and prints the reference console and chosen seat. The Rust arm (`drive.rs`,
a generated Cargo package over `rust/server`, never the binder) reads the stream and
prints the same lines. Case volume is unchanged by the re-root: 400 sequences of 30
steps, 150 under faults and the stand-in.

## Faults

`--negative-test` also runs a domain that does nothing (nobody is ever found and
nothing prints, the old stub library's answer) and eleven faults, all of which must
be caught. Faults 1-9 are the classes the pre-re-root `faults.c` spoiled through the
binder, mapped onto the drive's inputs and prints; 10-11 are new print spoils, so the
count rose 9 -> 11 at the re-root (the G1 rule: fault counts never drop).

| # | faults.c class | drive.rs fault |
|---|---|---|
| 1 | names matched by first three letters | handle cut to 3 bytes |
| 2 | last seat unseen (handle) | seat limit one short for handle |
| 3 | empty handle names nobody | empty handle refused |
| 4 | last match, not first | duplicate-name answer moved to last |
| 5 | number that misses not tried as name | numeric miss refused outright |
| 6 | last seat out of range (number) | seat limit one short for number |
| 7 | sign accepted | leading `-` stripped |
| 8 | empty seat worded as out of range | refusal line swapped |
| 9 | wrong number quoted | quoted number +1 on print |
| 10 | new: miss line names nobody | handle blanked in miss line |
| 11 | new: no-player line dropped | refusal line emptied |

Not covered: the commands that call the lookup beyond the operator composition
(`tell`/`dumpuser` here, kicks in M3.9b) and what the corpus lifecycle scenario does
(`kick Angelyss`, `clientkick 2`).

One harness correction rode the re-root, recorded here: the reference bodies call
`atoi`, whose overflow behavior differs between the product's wasm libc (wraps at
32 bits, which is what `seats::by_number`/`by_handle` reproduce) and native glibc
(clamps through `strtol`, reading a 20-digit handle as -1). `driver.c` therefore
reads the reference through a wrapping `atoi` stand-in, the form the product has.
The reference extraction is untouched.
