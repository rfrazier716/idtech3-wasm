# Status table

Checks what the server console prints when an operator types `status`: the map line,
the column heads, and per occupied seat the seat number, score, ping (or `CON`/`ZMB`),
the name padded by its visible letters (color codes take no room), `^7`, the address
padded to 39 bytes, and the rate. The layout is `server::status_head` and
`server::status_line` (`rust/server/src/status.rs`) through `idt3_rs_sv_status_head` and
`idt3_rs_sv_status_line` (`binder/src/status.rs`), asked by `SV_Status_f` in
`sv_ccmds.c`. The C body stays under `IDT3_C_STATUS` as the reference.

`check.py` extracts both `SV_Status_f` bodies from `sv_ccmds.c` and builds `driver.c`
around each with emcc, with stand-ins for the console, the seats, the game's player
states and the verbatim `Q_IsColorString`. It runs the same generated server states
through both and compares the console byte for byte.

`--negative-test` also runs a library that does nothing and eight faults (map not named,
leaving shown as connecting, primed shown as connecting, leading color dropped, seats
counted from one, rate column wrong, ping cap one lower, line cut): all must be caught.

The corpus never runs `status`.
