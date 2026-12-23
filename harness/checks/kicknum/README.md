# Kick by number

Checks what the operator's `kicknum <n>` and `clientkick <n>` (`SV_KickNum_f`) do once the number
names an occupied seat: drop it (with the zombie `lastPacketTime` stamp), or refuse with
`Cannot kick host player` when it is the host's own loopback seat. The decision is
`server::kick(Kick::Seat)` (`rust/server/src/kicks.rs`) through `idt3_rs_sv_kick` kind 3
(`binder/src/seats.rs`). The C body stays under `IDT3_C_KICKS` as the reference.

`check.py` extracts the kick bodies and `SV_KickNum_f`, builds `driver.c` around them with and
without `IDT3_C_KICKS` and compares the console, the clients dropped and the zombie stamps over
generated rooms and arguments byte for byte. The number lookup itself (`SV_GetPlayerByNum`) is
held at the C reference here; the seat-lookup check covers it. `--negative-test` also runs a
library that does nothing and six faults; all must be caught.

The corpus never runs the kick commands.
