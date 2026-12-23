# Ban listing

Checks what the operator's `listbans` (`SV_ListBans_f`) prints: every ban numbered from 1 as
`Ban #n: address/subnet`, then every exception numbered from 1 as `Except #n: ...`, each kind
counting on its own whatever order the list holds them in, one console line each. The numbering
and layout are `server::listing` (`rust/server/src/banfile.rs`) through `idt3_rs_sv_ban_listing`
(`binder/src/bans.rs`); C keeps the list and the address text. The reference body stays under
`IDT3_C_BANLISTING`.

`check.py` extracts the region, builds `driver.c` around it with and without the define and
compares the console byte for byte over generated lists. `--negative-test` also runs a library
that does nothing and six faults. The corpus never runs a ban command.
