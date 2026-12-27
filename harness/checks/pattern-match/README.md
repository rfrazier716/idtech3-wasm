# Name patterns

Checks which names a wildcard means: `Com_Filter` (behind `cvarlist` and `cmdlist`) and
`Com_FilterPath` (directory listings on the host) in `common.c`. `*` is any text, `?` any
character, `[a-c]` one of a set, `[[` a `[`; a pattern matches the start of the text, and
what follows a `*` is looked for once. Paths read `\` and `:` as `/` and compare only their
first 63 bytes; names of cvars and commands do neither. The matcher is
`rust/vfs/src/pattern.rs` (`vfs::matches_name`, `vfs::path_matches`); the C bodies
stay under `IDT3_C_PATTERN` as the reference.

`check.py` builds the C reference (`driver.c` around the region of `common.c` with
`IDT3_C_PATTERN`) with emcc and the Rust arm (`drive.rs`, calling rust/vfs
natively, case generation mirroring `driver.c` exactly; E5 re-root), runs fixed
and generated patterns and names through both, and compares every answer.
`--negative-test` also runs a library that does nothing (fault 7 in `drive.rs`,
`stub.c` semantics) and six faults (faults 1-6 in `drive.rs`, `faults.c`
semantics: paths read like names, names like paths, long texts wrong, sets never
match, dashes in the text, empty text): all must be caught.

Only case-insensitive matching is answered: every caller passes `qfalse`.
The corpus never lists cvars by pattern.
