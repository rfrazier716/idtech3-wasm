# Download requests

Checks what a server does when a client asks to download a file: refuse it (not on the
referenced list, an id or Team Arena pak, autodownload off, file missing) with the
console line and the text sent to the client, or open it and begin. The judgment is
`server::judge_download` and `server::download_words` (`rust/server/src/download.rs`)
through `idt3_rs_sv_download_judge` and `idt3_rs_sv_download_words`
(`binder/src/download.rs`), asked by `SV_WriteDownloadToClient` in `sv_client.c`. The C
body stays under `IDT3_C_DOWNLOADS` as the reference.

`check.py` extracts both `SV_WriteDownloadToClient` bodies from `sv_client.c` and builds
`driver.c` around each with emcc, with stand-ins for the console, the message writers,
the file system and the verbatim `Cmd_TokenizeString2`. It runs the same generated first
calls through both and compares the return value, the console, the message and what is
left in the client.

`--negative-test` also runs a library that does nothing and eight faults (switch ignored,
Team Arena paks allowed, pak8 allowed, UDP limit ignored, list ignored, pure advice
swapped, Team Arena worded as id, console line cut): all must be caught.

The corpus never asks for a download.
