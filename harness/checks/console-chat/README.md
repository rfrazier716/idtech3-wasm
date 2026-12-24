# Console chat

Checks what the operator's `say`, `tell` and `sayto` speak: the prefix (`console: `,
`console_tell: `, `console_sayto: `), the typed words (a leading quote drops itself and the
last byte), the seat `tell` names by number and `sayto` by plain name (color codes and
unprintable bytes taken out, hex escapes in the typed name decoded), the usage and
not-running lines, and the 1022-byte composed-command refusal. The composition is
`server::Server::operator_command` (`rust/server/src/operator.rs`, over `console_line`
and `sayto_seat`), asked by the host's operator dispatch. The C bodies stay under
`IDT3_C_CONSAY` in `sv_ccmds.c` as the reference.

Re-rooted crates-native at M3.9a: `check.py` extracts the reference bodies from
`sv_ccmds.c` exactly as before and builds `driver.c` around them with `cc`. The driver
generates the same commands from the same seed, writes each case to a stream, and
prints the reference console and the commands sent seat by seat. The Rust arm
(`drive.rs`, a generated Cargo package over `rust/server` and `rust/formats`, never
the binder) reads the stream, asks the operator composition, expands a broadcast post
to every seat under the limit in order, and prints the same lines. Case volume is
unchanged by the re-root: 4000 cases, 1000 under faults and the stand-in. The driver's
`MAX_CLIENTS 16` is the generated shape in both arms (maxclients capped there), not a
product constant.

Harness corrections rode the re-root, recorded here; the reference extraction is
untouched by all of them. The old driver stood in for the send, the by-number lookup
and the hex name decode with simplified forms, because the check then covered only
the chat line and the sayto seat; the operator composition now owns those answers, so
the stand-ins are faithful: `SV_SendServerCommand` refuses a composed command over
1022 bytes whole and broadcasts to every seat under the limit (it printed one
`to -1` line before), `SV_GetPlayerByNum` words its refusals as the product does (it
printed `no such client` before, and read the number with `atoi`, whose overflow
wraps in the product's wasm libc and clamps in native glibc, so the stand-in reads
through a wrapping form), and `Com_FieldStringToPlayerName` decodes `\0xXX` escapes
(it copied the name before). The long-words generation for `say` now reaches past the
send limit (1005 bytes against 900), so the refusal is exercised; the seed, the case
count and every other generated shape are unchanged.

## Faults

`--negative-test` also runs a domain that does nothing (no text, nobody named, the
old stub library's answer) and ten faults, all of which must be caught. Faults 1-8
are the classes the pre-re-root `faults.c` spoiled through the binder, mapped onto
the drive's inputs and prints; 9-10 are new composition spoils, so the count rose
8 -> 10 at the re-root (the G1 rule: fault counts never drop).

| # | faults.c class | drive.rs fault |
|---|---|---|
| 1 | quote dropped, last byte kept | words pre-stripped of leading quote |
| 2 | tell speaks as say | tell line prefix swapped on print/post |
| 3 | sayto speaks as tell | sayto line prefix swapped on print/post |
| 4 | line cut | printed/posted line cut at 60 bytes |
| 5 | last seat cannot be named | seat limit one short for sayto |
| 6 | empty seats named | free seats fed occupied for sayto |
| 7 | sayto off by one | post seat +1 |
| 8 | no such player becomes first | miss posted to seat 0 |
| 9 | new: oversize chat posted | 1022-byte refusal skipped |
| 10 | new: broadcast narrowed | broadcast post seat set to first seat |

The corpus never runs the console chat commands.
