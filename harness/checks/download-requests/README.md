# Download requests

Checks the first `SV_WriteDownloadToClient` call for a name a client asked for:
whether the file is served (and the first block written) or refused, and the exact
console line and message either way. The judgment is `download::judge`/`words` and
the round is `server::Server`'s download round (`rust/server/src/ucmds.rs`:
`download_open_step`, `settle_download_open`, `write_download_block`), asked by the
host's download round. The C body stays under `IDT3_C_DOWNLOADS` in `sv_client.c`
as the reference.

Re-rooted crates-native at M3.5: `check.py` extracts the reference body from
`sv_client.c` exactly as before and builds `driver.c` around it with `cc`, with
stand-ins for the filesystem (a name containing `exists` is a 3000-byte file that
reads forever), the message writers and the console. The driver generates the
same requests from the same seed, writes each case to a stream, and prints the
return, the client fields it leaves and every console/message call. The Rust arm
(`drive.rs`, a generated Cargo package over `rust/server` and `rust/netcode`,
never the binder) reads the stream, settles each request as the host does
(including the `beginning` line the host prints when its open settles), decodes
the composed message with the netcode reader, and prints the same lines. The
composed message's leading `lastClientCommand` long and trailing `svc_EOF` are
the send wrapper's, outside the reference call, so they are not logged. Case
volume is unchanged by the re-root: 6000 requests, 1500 under faults and the
stand-in.

Four harness corrections rode the re-root, recorded here. Two driver defines
were wrong against the product headers and the arbiter allowed correcting them
in the gate commit: `svc_download` 7 -> 6 (`qcommon.h`) and
`MAX_DOWNLOAD_WINDOW` 8 -> 48 (`qcommon.h:187`); the fake read never ends, so
the window stops the read-ahead and the printed count/current block depend on
it. The third: the driver's `MSG_WriteString` stand-in logged the raw string,
but the real one portable-izes on the wire (bytes above 127 and `%` become
`.`), and the Rust arm can only print what the composed message carries, so
the stand-in now logs the portable form, what the wire carries. The fourth:
the case generator's referenced-list buffers were 4096 bytes for a list that
can reach ~4200 (the past-the-token-limit shape), an overflow the emcc build
tolerated and the native build segfaults on; both buffers are now 8192, and
the generated cases are unchanged. The reference extraction is untouched by
all four.

One header field is modeled, not settled: the reference assigns the open's
return to `downloadSize`, so a missing file leaves `size=-1` in its header;
the domain seat keeps 0 (the name is cleared either way, and the next open
overwrites size). `drive.rs` prints -1 for that case to match the reference
header.

## Faults

`--negative-test` also runs a domain that does nothing (no return, the name
left, zeroes elsewhere, no log) and ten faults, all of which must be caught.
Faults 1-8 are the classes the pre-re-root `faults.c` spoiled through the
binder, mapped onto the drive's inputs and prints; 9-10 are new print spoils,
so the count rose 8 -> 10 at the re-root (the G1 rule: fault counts never
drop).

| # | faults.c class | drive.rs fault |
|---|---|---|
| 1 | switch ignored (`allow \|= 1`) | policy `allow \|= ENABLE` |
| 2 | Team Arena paks downloadable (`missionDir = 0`) | policy `mission = None` |
| 3 | pak8 downloadable (`gamePaks = 8`) | policy game count 8 |
| 4 | UDP limit ignored (`allow &= ~4`) | policy `allow &= !NO_UDP` |
| 5 | referenced list ignored (`referenced = ""`) | policy `referenced` empty |
| 6 | wrong advice when disabled (`pure` flipped) | pure fact flipped |
| 7 | Team Arena worded as id (code 3 -> 2) | printed refusal text spoiled to the id wording |
| 8 | console line cut (`consoleCap = 8`) | printed console suffix cut to 7 bytes |
| 9 | new: refusal size printed 0 | decoded size -1 printed as 0 |
| 10 | new: beginning line lost | `beginning` print suppressed |
