# Kick by number

Checks what the operator's `kicknum <n>` and `clientkick <n>` (`SV_KickNum_f`) do: the number
lookup's refusals, then drop the named seat (with the zombie `lastPacketTime` stamp) or refuse
with `Cannot kick host player` when it is the host's own loopback seat. The composition is
`server::Server::operator_orders` (`rust/server/src/operator.rs`) over the `server::kick`
decision (`rust/server/src/kicks.rs`). The C body stays under `IDT3_C_KICKS` as the reference.

`check.py` extracts the kick region and `SV_KickNum_f`, builds `driver.c` around them natively
with `IDT3_C_KICKS`, and builds `drive.rs` as a generated Cargo package over `rust/server`
(never the binder). The C arm generates the rooms and arguments, runs the reference, and
writes the stream the Rust arm reads; the console, the clients dropped and the zombie stamps
compare byte for byte over 4000 cases. `--negative-test` also runs an empty outcome and eight
faults over 1000 cases; all must be caught.

Re-rooted crates-native in M3.9b (expires 2027-01-22): `faults.c`/`stub.c` deleted, the
reference extraction untouched, case volume unchanged. The lookup copy in `driver.c` reads
with the host libc `atoi`; for the generated overflow argument (`99999999999`) its 32-bit
wrap (1215752191) is the domain's wrapping value, so no wrapping stand-in is needed here
(contrast seat-lookup, where a 20-digit handle clamps instead).

## Faults

The six pre-M3.9b `faults.c` classes, mapped to drive spoils, plus two composition spoils:

1. host seat presented as a plain client
2. bots presented as the host
3. numbered kick as kickall (typed word swapped after a successful lookup)
4. seat number one higher (after a successful lookup)
5. host-refusal line dropped
6. unknown line added before the drop of a found seat
7. usage word case spoil: typed `KickNum`/`ClientKick` presented to the domain, whose usage
   names the typed word, against the reference's lower-case word
8. zombie stamp omitted in the drive's drop performance

The corpus never runs the kick commands.
