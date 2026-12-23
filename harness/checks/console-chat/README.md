# Console chat

Checks what the operator's `say`, `tell` and `sayto` speak: the prefix (`console: `,
`console_tell: `, `console_sayto: `), the typed words (a leading quote drops itself and the
last byte), and for `sayto` the seat whose name, color codes and unprintable bytes taken out,
equals the typed name ignoring case. The rules are `server::console_line` and
`server::sayto_seat` (`rust/server/src/console.rs`) through `idt3_rs_sv_console_line` and
`idt3_rs_sv_sayto_seat` (`binder/src/seats.rs`), asked by `SV_ConSay_f`, `SV_ConTell_f` and
`SV_ConSayto_f` in `sv_ccmds.c`. The C bodies stay under `IDT3_C_CONSAY` as the reference.

`check.py` extracts both sets of bodies, builds `driver.c` around each with emcc and compares
the console and the commands sent (and to which seat) over generated commands byte for byte.
`--negative-test` also runs a library that does nothing and eight faults; all must be caught.

The corpus never runs the console chat commands.
