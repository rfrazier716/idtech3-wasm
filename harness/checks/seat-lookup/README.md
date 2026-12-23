# Seat lookup

Checks which player an operator means by what follows `kick`, `clientkick`, `banClient`,
`tell`: `SV_GetPlayerByHandle` (a number or a name, case ignored, color codes and unprintable
bytes ignored, the empty string meaning seat 0, numbers that wrap) and `SV_GetPlayerByNum`
(digits only; not a number, out of range and empty seat each worded differently). The rules
are `server::by_handle` and `by_number` (`rust/server/src/seats.rs`) through
`idt3_rs_sv_player_*` (`binder/src/seats.rs`). C keeps the clients and prints.
The C bodies stay under `IDT3_C_SEATS`.

`check.py` extracts both functions from `sv_ccmds.c` plus `Q_CleanStr`, `Q_IsColorString`
and `Q_stricmpn` from `q_shared.c`, builds `driver.c` around them with and without
`-DIDT3_C_SEATS`, runs the same generated seatings and arguments through both and compares
the console and the chosen seat byte for byte. `--negative-test` also runs a library that
does nothing and the faults in `faults.c`: all must be caught.

Not covered: the commands that call the lookup (kick, tell) beyond what the corpus lifecycle
scenario does (`kick Angelyss`, `clientkick 2`).
