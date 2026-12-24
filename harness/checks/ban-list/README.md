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

- **The connect probe (`SV_IsBanned`).** At M2.4a a connect still read `Facts::bans`, so a probe here
  could not see this list. Since M2.4b the connect reads the owned list; the connectionless check
  seeds that list (`2fb0aea`) and compares `SV_IsBanned` there, and `connect_reads_the_owned_ban_list`
  covers it in the crate.
- **The ban file** (`SV_RehashBans_f`, `SV_WriteBans`): `harness/checks/ban-file`. The saved file is what
  the list looks like after a command, so the file's bytes are checked there.
- **`NA_BAD` spelled as `""`** (M2.4 D1, an accepted divergence): the stub's `NET_AdrToString` gives `""`
  for an address that did not read, as the Rust side does.

`--negative-test` also runs a lobby that does nothing and sixteen faults in `drive.rs`. All must be
caught.

## Faults

The pre-M2.4a check (`3cd4bbb`, `faults.c` wrapping the four rule calls) had eleven. The re-root
(`drive.rs` over `Lobby`, no wrapper) first had seven, and seven old classes were lost (M2 audit G1).
Faults 8 to 16 put every old class back. A rule inside `Lobby` cannot be wrapped from here, so these
work through what the drive can reach: the arguments, the console lines, or the list itself. The
facts set a ban file, so every change is saved and the drive always holds the list in order as its
saved text; `reload` puts a (spoiled) text back as the list with `rehashbans` + `Lobby::read_bans`.
A reload of the unspoiled text changes nothing (tried: fault 9 with the flip removed is missed), so
a fault is caught for what it spoils, not for the reload.

| `drive.rs` | What it spoils | Old `faults.c` |
|---|---|---|
| 1 | `exceptaddr` done as `banaddr` | 1 (exceptions ignored; that was in the connect probe, which is not here, see above) |
| 2 | a delete by number one too high | 10 (counted from zero: the same `number + 1`) |
| 3 | not running ignored | new |
| 4 | every seat in use | new |
| 5 | a clientnum ban's mask ignored | new |
| 6 | the last console line lost | new |
| 7 | `Deleting` spelled differently | new |
| 8 | a typed subnet one bit short (9..128) | 2 (subnet one bit short; was the connect probe's view, now the stored entry) |
| 9 | the list seen with its kinds swapped (the listing after each command) | 3 |
| 10 | nothing swept: the entries a new one supersedes stay | 5 |
| 11 | the two refusals swapped (each refusal printed in the other's form) | 6 |
| 12 | the wrong entry named: a refusal names the list's first entry | 7 |
| 13 | a delete's typed mask one bit long (1..31) | 9 |
| 14 | the last entry unseen by a delete by number | 11 |
| 15 | the wrong kind lifted by a delete by address | 8 |
| 16 | a new entry judged (and swept) as the other kind, stored and printed as typed | 4 |

Volume: before, 400 sequences of 40 steps (16,000 commands) with each fault on the first 150
(6,000), plus six connect probes per step. The re-root lowered it to 100 sequences; it is back to
400 (`--sequences`, the same generator): 16,000 commands, every fault on all of them. The connect
probes are not restored here (see "Not compared").
