# Remote console

Checks whether an `rcon` packet is obeyed and which command it runs: `SVC_RemoteCommand`.
The rules are `server::RemoteConsole` (`rust/server/src/rcon.rs`) through `idt3_rs_sv_rcon`
(`binder/src/rcon.rs`). C still asks the per-address flood limit, prints, redirects the reply
and runs the command. The C body (the static bad-password bucket, the password test, the walk
over `Cmd_Cmd`) stays under `IDT3_C_RCON`.

`check.py` extracts the region from `sv_main.c` and builds `driver.c` around it with and
without `-DIDT3_C_RCON`. It runs one long generated packet stream through both: `rcon` in
several cases, quoted, or after leading blanks (the walk skips four bytes, so a leading blank
makes it take `con` for the password); blanks or tabs between words; passwords that are right,
wrong by case, quoted, with a blank inside, or missing; server passwords that change, including
none; commands with runs of blanks, and some long enough to be cut at 1023 bytes; a clock that
bursts, jumps and runs backwards; and the per-address limit refusing now and then. Every print,
redirect and executed command is compared. `--negative-test` also runs a library that does
nothing and the faults in `faults.c`. All of them must be caught.

Not covered: the engine's real tokenizer (`Cmd_TokenizeString`; the driver has a smaller one,
and both builds get the same words) and the network reply (`SV_FlushRedirect`).
