# Name patterns

Checks which names a wildcard means: `Com_Filter` (behind `cvarlist` and `cmdlist`) and
`Com_FilterPath` (directory listings on the host) in `common.c`. `*` is any text, `?` any
character, `[a-c]` one of a set, `[[` a `[`; a pattern matches the start of the text, and
what follows a `*` is looked for once. Paths read `\` and `:` as `/` and compare only their
first 63 bytes; names of cvars and commands do neither. The matcher is
`rust/vfs/src/pattern.rs` through `idt3_rs_pattern_matches` (`binder/src/pattern.rs`); the
C bodies stay under `IDT3_C_PATTERN` as the reference.

`check.py` builds `driver.c` around the region of `common.c` with and without
`IDT3_C_PATTERN`, runs fixed and generated patterns and names through both, and compares
every answer. `--negative-test` also runs a library that does nothing and six faults (paths
read like names, names like paths, long texts wrong, sets never match, dashes in the text,
empty text): all must be caught.

Only case-insensitive matching is answered: every caller passes `qfalse`.
The corpus never lists cvars by pattern.
