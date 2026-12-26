# C guest against the generated header package

`template_game.c` is the C twin of `guest/template`: a minimal game
module written against the generated trap prototypes and shared
types (`harness/checks/qvm-traps/generated/`) instead of the engine
header tree. The recipe for a C author is alias the generated
`qvm_` types to their plain names, stub the types the module does
not touch, include `game_trap_prototypes.h`, and write `vmMain`.

`stddef.h` beside it is the one shim q3lcc needs: the generated
shared types include `<stddef.h>` and use host layout assertions
(`_Static_assert`, `_Alignof`, `offsetof`), which q3lcc does not
have. The shim compiles the assertions away in a guest build; they
already ran at generation time and in the qvm-traps check
(`shared_types_assert.c` on the host compiler). q3lcc prints an
empty-declaration warning per emptied assertion. That noise is the
visible seam, ledgered here rather than hidden.

The guest check compiles this file with q3lcc, links it with the
generated `game_syscalls.asm`, and drives it through the same
export sequence as the Rust template, proving the generated headers
drop in. Tutorial 03 covers the author experience end to end.
