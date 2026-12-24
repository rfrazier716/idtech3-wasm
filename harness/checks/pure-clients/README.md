# Pure clients

Checks what a pure server (`sv_pure`) does with a client's `cp` report: ignore it as
stale, take the client as authentic, or drop it as unpure. The judgment and the
settling are `server::Server::verify_paks` (`rust/server/src/ucmds.rs`, over
`purity::judge`), asked by the host's `execute_ucmd`. The C body stays under
`IDT3_C_PURITY` in `sv_client.c` as the reference.

Re-rooted crates-native at M3.5: `check.py` extracts the reference
`SV_VerifyPaks_f` body from `sv_client.c` exactly as before and builds `driver.c`
around it with `cc`, with stand-ins for the command tokens, the pk3 lookups
(`FS_FileIsInPAK`, `FS_LoadedPakPureChecksums`) and the drop. The driver generates
the same reports from the same seed, writes each case to a stream, and prints what
happens to the client (`gotCP`, `pureAuthentic`, snapshot reset, drop, the
"outdated" debug line). The Rust arm (`drive.rs`, a generated Cargo package over
`rust/server`, never the binder) reads the stream, settles each report on a primed
seat through `verify_paks` (not pure is the host's early return, never judged),
and prints the same lines. Case volume is unchanged by the re-root: 6000 reports,
1500 under faults and the stand-in.

## Faults

`--negative-test` also runs a domain that does nothing (every report reads as
stale, the old stub library's answer) and eight faults, all of which must be
caught. Faults 1-6 are the classes the pre-re-root `faults.c` spoiled through the
binder, mapped onto the drive's inputs; 7-8 are new print spoils, so the count
rose 6 -> 8 at the re-root (the G1 rule: fault counts never drop).

| # | faults.c class | drive.rs fault |
|---|---|---|
| 1 | stale reports judged (`feedServerId` forced low) | expectation `feed_server_id = i32::MIN` |
| 2 | game outside a pk3 accepted (`inPaks = 1`) | expectation `game = Some((cgame, ui))` from the stream |
| 3 | server's pk3 list ignored (`loaded = ""`) | expectation `loaded` empty |
| 4 | wrong feed (`feed ^= 1`) | expectation `feed ^= 1` |
| 5 | closing count lost (`count--`) | last word dropped when more than 4 |
| 6 | cgame and ui swapped | expectation `game` pair swapped |
| 7 | new: verdict inverted on print | printed `pure` 1<->0 when judged |
| 8 | new: stale line miscounted | printed `ignored` flipped when pure |

The corpus runs with `sv_pure 0`, so no session reaches this path.
