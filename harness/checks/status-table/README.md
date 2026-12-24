# Status table

Checks what the server console prints when an operator types `status`: the map line,
the column heads, and per occupied seat the seat number, score, ping (or `CON`/`ZMB`),
the name padded by its visible letters (color codes take no room), `^7`, the address
padded to 39 bytes, and the rate, and the not-running line. The composition is
`server::Server::operator_command` (`rust/server/src/operator.rs`, over
`status_head`/`status_line`), asked by the host's operator dispatch. The C body stays
under `IDT3_C_STATUS` in `sv_ccmds.c` as the reference.

Re-rooted crates-native at M3.9a: `check.py` extracts the reference `SV_Status_f`
body from `sv_ccmds.c` exactly as before and builds `driver.c` around it with `cc`,
with stand-ins for the console, the seats, the game's player states and the verbatim
`Q_IsColorString`. The driver generates the same server states from the same seed,
writes each case to a stream, and prints the reference console. The Rust arm
(`drive.rs`, a generated Cargo package over `rust/server` and `rust/formats`, never
the binder) reads the stream, seats the generated state, asks for `status` through
the operator composition with the score and spelled address as facts, and prints the
same lines. Case volume is unchanged by the re-root: 4000 cases, 1000 under faults
and the stand-in. The driver's `MAX_CLIENTS 16` is the generated shape in both arms
(maxclients capped there), not a product constant.

## Faults

`--negative-test` also runs a domain that does nothing (the table has no text, the
old stub library's answer) and ten faults, all of which must be caught. Faults 1-8
are the classes the pre-re-root `faults.c` spoiled through the binder, mapped onto
the drive's inputs and prints; 9-10 are new composition spoils, so the count rose
8 -> 10 at the re-root (the G1 rule: fault counts never drop).

| # | faults.c class | drive.rs fault |
|---|---|---|
| 1 | map not named | facts `map_name` empty |
| 2 | leaving shown as connecting | zombie seat state fed Connected |
| 3 | primed shown as connecting | primed seat state fed Connected |
| 4 | leading color dropped | name stripped of its leading color code |
| 5 | seats counted from one | printed seat numbers +1 |
| 6 | rate column wrong | rate fed the ping |
| 7 | ping cap one lower | ping capped at 9998 |
| 8 | line cut | printed rows cut at 60 bytes |
| 9 | new: not-running line suppressed | running fact forced true |
| 10 | new: trailing blank dropped | final blank line removed on print |

The corpus never runs `status`.
