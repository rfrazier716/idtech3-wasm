# Ban file

Checks what the server reads back from its ban file (`sv_banFile`, the `rehashbans` command and
startup) and what it writes after every change: the kind byte (anything but `0` is an
exception) and the skipped byte after it, the address up to the next space even across a
newline, the subnet read like C `atoi` up to the newline, the unended last line that is lost,
the 1024-line cap, the subnet repair by family (IPv4 outside 1..32 becomes 32, IPv6 outside
1..128 becomes 128, a loopback keeps what was written), the slot of a line whose address does
not read keeping its entry from before, short files, no file and no file name, and the
`kind address subnet` line written back. The lines are `server::read_saved_bans`,
`saved_subnet` and `write_saved_ban` (`rust/server/src/banfile.rs`) through
`idt3_rs_sv_ban_file_*` (`binder/src/bans.rs`). C keeps `serverBans`, the files and turning the
address text into an address. The C bodies stay under `IDT3_C_BANFILE`.

`check.py` extracts the `IDT3_C_BANFILE` region of `sv_ccmds.c`, builds `driver.c` around it with
and without `-DIDT3_C_BANFILE`, feeds the same generated ban files through both (after each
rehash the list is printed and written back) and compares byte for byte.

`--negative-test` also runs a library that does nothing and ten faults: all must be caught.

Not covered: `listbans`, which stays C. The corpus never reads or writes a ban file.
