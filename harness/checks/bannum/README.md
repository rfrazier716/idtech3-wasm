# Ban by seat

Checks what the operator's `banUser <name>` and `banClient <n>` (`SV_Ban_f`, `SV_BanNum_f`) do
once a seat is named: refuse with `Cannot kick host player` when it is the host's own loopback
seat, otherwise carry on to the authorize-server lookup and the `banUser a.b.c.d` packet, and
drop nobody. The host decision is `server::kick(Kick::Seat)` through `idt3_rs_sv_kick` kind 3
(kind 4+3 in `SV_KickSeats`: ask, drop no one). The C test stays under `IDT3_C_KICKS`.

`check.py` extracts the kick region and both ban bodies, builds `driver.c` around them with and
without `IDT3_C_KICKS` and compares the console (including the packets sent) over generated rooms
and arguments. The seat lookup is held at the C reference. `--negative-test` also runs a library
that does nothing and six faults. The corpus never runs the ban commands.
