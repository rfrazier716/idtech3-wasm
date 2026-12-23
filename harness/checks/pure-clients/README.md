# Pure clients

Checks what a pure server (`sv_pure`) does with a client's `cp` report: ignore it as
stale, take the client as authentic, or drop it as unpure. The judgment is
`server::judge_purity` (`rust/server/src/purity.rs`) through `idt3_rs_sv_purity`
(`binder/src/purity.rs`), asked by `SV_VerifyPaks_f` in `sv_client.c`. The C body
stays under `IDT3_C_PURITY` as the reference.

`check.py` extracts both `SV_VerifyPaks_f` bodies from `sv_client.c` and builds
`driver.c` around each with emcc, with stand-ins for the command tokens, the pk3
lookups (`FS_FileIsInPAK`, `FS_LoadedPakPureChecksums`) and the drop. It runs the
same generated reports through both and compares what happens to the client
(`gotCP`, `pureAuthentic`, snapshot reset, drop, the "outdated" debug line).

`--negative-test` also runs a library that does nothing and six faults (stale reports
judged, a game outside any pk3 accepted, the server's pk3 list ignored, wrong feed,
closing count lost, cgame and ui swapped): all must be caught.

The corpus runs with `sv_pure 0`, so no session reaches this path.
