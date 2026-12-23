# Info listing

Checks what the console prints when an info string is listed for the operator:
`serverinfo`, `systeminfo`, `dumpuser` and the client's `clientinfo` all go through
`Info_Print` in `common.c`. One line per entry: the key padded with spaces to 20
columns (longer keys whole), a space, the value; a last key with no `\` after it is
followed by `MISSING VALUE` and ends the listing. Only one leading `\` is skipped, so a
doubled one lists an empty key. Each half of the line is printed by its own
`Com_Printf`, so each is cut at the 4096-byte message limit as before. The layout is
`netcode::info::listing` (`rust/netcode/src/info.rs`) through `idt3_rs_info_line`
(`binder/src/info.rs`). The C body stays under `IDT3_C_INFOPRINT` as the reference.

`check.py` extracts both `Info_Print` bodies from `common.c` and builds `driver.c` around
each with emcc, with a `Com_Printf` that cuts at `MAXPRINTMSG` like the engine's. It runs
fixed edge strings and generated ones (leading, doubled and trailing separators, keys
around the pad, empty keys and values, dangling keys, values past 4096 bytes, carets and
high bytes, up to `BIG_INFO_STRING`) through both and compares the console byte for byte.

`--negative-test` also runs a library that does nothing and eight faults (long keys cut at
the column, long values cut short, missing value shown as empty, listing stops early,
column one short, next key loses a letter, empty keys skipped, long keys' values lost):
all must be caught.

The corpus never lists an info string.
