# Ban listing (re-rooted, M2.4a)

Checks what the operator's `listbans` prints: every ban numbered from 1 as `Ban #n: address/subnet`,
then every exception numbered from 1 as `Except #n: ...`, each kind counting on its own whatever order
the list holds them in, one console line each, and the server not running. The Rust side is
`server::Lobby` (`rehashbans` through `Lobby::bans` and `read_bans`, then `listbans`), and the layout is
`server::listing` (`rust/server/src/banfile.rs`).

    .venv/bin/python harness/checks/ban-listing/check.py --negative-test

- `driver.c`: the **reference arm**, extracted by `check.py` from the `IDT3_C_BANLISTING` region of
  `sv_ccmds.c` (built with `-DIDT3_C_BANLISTING`). It generates lists the way the ban file holds them
  (`kind address subnet` lines), seeds its own `serverBans` from those lines through `NET_StringToAdr`,
  prints what `SV_ListBans_f` prints, and writes the stream the Rust arm reads.
- `drive.rs`: the **Rust arm**, a generated Cargo package over `rust/server`. It reads each case's file
  into a fresh lobby the way `rehashbans` does, then `listbans`.

The generated lists are the states a read of the ban file can leave: IPv4 and IPv6 with and without a
port, loopback with any subnet, and valid subnets for the address family (a read repairs a subnet
outside its range, which is the ban-file check's business). Bot entries are not generated: the product
never puts one in the list. Lists of up to 1024 entries, the server not running, and kinds mixed,
alternating, and all bans or all exceptions are generated.

`--negative-test` also runs a lobby that does nothing and six faults in `drive.rs` (kinds swapped, the
last entry lost, subnets one bit wider, the server reported as running, the listing reversed, the first
line without its prefix). All must be caught. The corpus never runs a ban command.
