# Ban file (re-rooted, M2.4a)

Checks what the server reads back from its ban file (`sv_banFile`, the `rehashbans` command and
startup) and what it writes after a change: the kind byte (anything but `0` is an exception) and the
skipped byte after it, the address up to the next space even across a newline, a NUL inside an
address ending it (C strings), the subnet read like C `atoi` up to the newline, the unended last line
that is lost, the 1024-line cap, the subnet repair by family (IPv4 outside 1..32 becomes 32, IPv6 outside
1..128 becomes 128, a loopback keeps what was written), the slot of a line whose address does not read
keeping its entry from before (M2.4 D1), short files, no file and no file name, and the
`kind address subnet` line written back. The Rust side is `server::Lobby::bans` (`Rehash`, the save after
a change) and `Lobby::read_bans`, in `rust/server/src/lobby.rs`, over `banfile.rs`.

    .venv/bin/python harness/checks/ban-file/check.py --negative-test

- `driver.c`: the **reference arm**, extracted by `check.py` from the `IDT3_C_BANFILE` region of
  `sv_ccmds.c` (built with `-DIDT3_C_BANFILE`). Every case starts from one of four seed lists (so the
  stale slots are the same on both sides), reads the case's file, prints the count, and writes the stream
  the Rust arm reads: the seeds, the cases, and every address the host resolved once.
- `drive.rs`: the **Rust arm**, a generated Cargo package over `rust/server`. The host is the file
  system: it reads the file the way the reference's stubs do, and keeps what was last written (a write
  attempt clears it, as `FS_BaseDir_FOpenFileWrite_HomeState` does). The count is the listing's length,
  and the write is a save: `bandel 203.0.113.250/32` names nothing in the list, so it ends in the save and
  changes nothing.

Not compared: the per-slot netadr type and the stale slot contents past the count. The save shows the
kind, the text and the subnet of every slot in order, which is what the file holds.

`--negative-test` also runs a lobby that does nothing and twelve faults in `drive.rs`. All must be
caught.

## Faults

The pre-M2.4a check (`3cd4bbb`, `faults.c` wrapping the C-facing reader) had ten. The re-root
(`drive.rs` over `Lobby`, no wrapper) first kept eight with two classes changed and four lost (M2
audit G1). Faults 9 to 12 put those back as edits to the text the reader reads (`read_input`), placed
with `server::read_saved_bans` so each lands on the line the old fault spoiled.

| `drive.rs` | What it spoils | Old `faults.c` |
|---|---|---|
| 1 | an unended last line kept | 1 |
| 2 | the list capped at 1000 lines | 2 (a smaller list) |
| 3 | the last line lost | 5 |
| 4 | kinds swapped on the way out | 9 |
| 5 | no newline between lines | 10 |
| 6 | a written 0 read as 8 | 8 (a written 0 kept: the list cannot hold a 0 read from a file, so the nearest input is a 0 that does not repair) |
| 7 | IPv6 spelled one digit off | new |
| 8 | the count one too many | new |
| 9 | only `1` is an exception (any other kind byte read as `0`) | 3 |
| 10 | no sign (a negative subnet read as positive) | 4 |
| 11 | the address read one byte early (the gap byte before it included) | 6 |
| 12 | an IPv6 subnet repaired as IPv4's (33..128 becomes 32) | 7 |

Volume: 600 cases before and after (`--cases`, the same generator), every fault on all 600.

`listbans` is checked by `harness/checks/ban-listing`.
