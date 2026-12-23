# Ban list

Checks who the server turns away and how the operator's `banaddr`, `exceptaddr`,
`bandel` and `exceptdel` commands change the list: the supersede refusals, the sweep of
narrower entries, delete by address and by number (counting one kind), edge subnets (0, 33,
-1, 99, 129, non-numbers), IPv4 and IPv6, players named by number, and `SV_IsBanned` (an
exception overrules a ban). The rules are `server::judge`, `swept`, `lifted`, `nth` and
`is_banned` (`rust/server/src/bans.rs`) through `idt3_rs_sv_ban_*` (`binder/src/bans.rs`).
C keeps `serverBans`, parses the text and prints. The C bodies stay under `IDT3_C_BANS`.

`check.py` extracts the ban region of `sv_ccmds.c`, `SV_IsBanned` of `sv_client.c` and the
verbatim `NET_CompareBaseAdrMask`, builds `driver.c` around them with and without
`-DIDT3_C_BANS`, runs the same generated operator sessions through both (after every step the
list and six probes of the connect check are printed) and compares byte for byte.

`--negative-test` also runs a library that does nothing and eleven faults: all must be caught.

Not covered: the ban file (`SV_RehashBans_f`, `SV_WriteBans`) and `listbans`, which stay C.
The corpus never runs a ban command.
