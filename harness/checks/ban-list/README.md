# Ban list (re-rooted, M2.4a)

Checks what the operator's `banaddr`, `exceptaddr`, `bandel` and `exceptdel` commands do to the ban
list and what they print: the supersede refusals, the sweep of narrower entries, delete by address
and by number (counting one kind), edge subnets (0, 33, -1, 99, 129, non-numbers), IPv4 and IPv6,
players named by number (the seat lookup's messages), free and bot and loopback seats, and the server
not running. The Rust side is `server::Lobby::bans` (`rust/server/src/lobby.rs`), answered over the
seats the reference names; the rules are `server::judge`, `swept`, `lifted` and `nth`
(`rust/server/src/bans.rs`).

    .venv/bin/python harness/checks/ban-list/check.py --negative-test

- `driver.c`: the **reference arm**, extracted by `check.py` from `sv_ccmds.c` (`SV_DelBanEntryFromList`
  through `SV_DelBanFromList`, built with `-DIDT3_C_BANS`, and `SV_GetPlayerByNum` with
  `-DIDT3_C_SEATS`) and `net_ip.c` (`NET_CompareBaseAdrMask`). It generates the sessions, runs them, and
  writes `ban-list.stream`.
- `drive.rs`: the **Rust arm**, a generated Cargo package over `rust/server` (never the binder). It
  reads the stream, builds the seats, and runs each command through `Lobby::bans`. `--faults` prints the
  number of faults; `STUB` is a lobby that does nothing.
- Both arms print the command's header, its console lines, and the list after it, in listbans'
  layout (`Ban #n: address/subnet`, then `Except #n`). The header shows the arguments as typed (the
  reference cuts the slash out of `Cmd_Argv(1)` in place).

Not compared, on purpose:

- **The connect probe (`SV_IsBanned`).** M2.4a's connect still reads `Facts::bans`, not the owned list,
  so a probe here could not see this list. The connectionless check covers `SV_IsBanned` against
  `Facts::bans`, and M2.4b's `connect_reads_the_owned_ban_list` covers the owned list.
- **The ban file** (`SV_RehashBans_f`, `SV_WriteBans`): `harness/checks/ban-file`. The saved file is what
  the list looks like after a command, so the file's bytes are checked there.
- **`NA_BAD` spelled as `""`** (M2.4 D1, an accepted divergence): the stub's `NET_AdrToString` gives `""`
  for an address that did not read, as the Rust side does.

`--negative-test` also runs a lobby that does nothing and seven faults in `drive.rs` (an exception added
as a ban, a delete number off by one, running ignored, every seat in use, a clientnum mask ignored, the
last console line lost, `Deleting` spelled differently). All must be caught.
