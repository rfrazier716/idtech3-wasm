# PC script parser port: design

Ryan decision 2026-12-25: port the PC parser first in the botlib
campaign, as a shared Rust crate in its right functional spot, not in
the bots crate. This doc is the scaffold contract; the crate is
`rust/script`.

## What it is

A C-preprocessor-style script tokenizer: load a text file, handle
defines, macro expansion, conditional inclusion (`#if`, `#ifdef`,
`#else`, `#elif`, `#endif`), includes, and hand back tokens with type,
subtype, numeric values, and source line. C home today:
`engine/code/botlib/l_precomp.c` (3,236 lines) and `l_script.c`
(1,445 lines), because botlib shipped standalone and parsed its own
config. It is not bot behavior.

Consumers, all through host services, guest bytecode unchanged:

- cgame guests: `CG_PC_ADD_GLOBAL_DEFINE`, `CG_PC_LOAD_SOURCE`,
  `CG_PC_FREE_SOURCE`, `CG_PC_READ_TOKEN`, `CG_PC_SOURCE_FILE_AND_LINE`
  (`engine/code/cgame/cg_public.h`), dispatched in
  `engine/code/client/cl_cgame.c` to `botlib_export->PC_*`.
- UI guests: the same five as `UI_PC_*` (`engine/code/ui/ui_public.h`),
  dispatched in `engine/code/client/cl_ui.c`.
- Botlib internally: character, chat, goal, weapon, and weight file
  parsers (`be_ai_char.c`, `be_ai_chat.c`, `be_ai_goal.c`,
  `be_ai_weap.c`, `be_ai_weight.c`, `l_struct.c`) call `LoadSourceFile`,
  `PC_ReadToken`, expect/check/skip/unread helpers directly.

## Crate placement

`rust/script`, package `idt3-script`, library name `script`, following
the `idt3-formats`/`formats` convention. Dependencies: none, not even
`abi`; the binder marshals `pc_token_t` at the trap boundary, so the
crate speaks plain Rust types. Guardrails (`rust/guardrails.toml`):
`bots`, `client`, `runtime`, `binder`, and `check` may depend on
`script`; `script` depends on nothing. `no_std` plus `alloc`,
`forbid(unsafe_code)`, like every system crate. It is distinct from
`formats::script`/`formats::tokens`, which tokenize shader and menu
text without preprocessing; if the two token syntaxes prove identical
under differential tests, merging the lexical layer is a later cleanup,
not a scaffold assumption.

## API surface

Mirrors the `PC_*` exports as safe Rust types; full signatures and
rationale in `rust/script/src/lib.rs`.

- `Token { text, ty, subtype, int_value, float_value, line,
  lines_crossed, whitespace_before }`. `ty` is `TokenType` with C's
  `TT_*` numeric values (guest-visible through `pc_token_t.type`);
  subtype keeps C's bit values. Text truncates at `MAX_TOKEN` (1024)
  where C truncates.
- `Source`: one open file with include stack, macro table, conditional
  state. `load` / `from_memory`, `read_token`, `unread`,
  `expect_string`, `check_string`, `skip_until_string`, `add_define`,
  `file_and_line`, `take_warnings`. This is the unit botlib's internal
  callers use when the bots crate arrives.
- `SourceSet`: the guest handle table (`load`/`free`/`read_token`/
  `file_and_line` by integer handle, `open_handles` for the leak
  warning). One set per guest module; C shares one table across cgame
  and UI, and whether that sharing is observable is a differential
  question, not an assumption.
- `GlobalDefines`: `add` / `remove` / `clear`, applied to every source
  opened afterwards. Order and duplicate handling follow C, pinned by
  tests.
- `FileLoader` trait: bytes are an input. Product wires it to the VFS,
  checks to the harness pack. Includes resolve through the same loader.
- `Error`: `NotFound`, `Syntax { filename, line, message }`,
  `BadHandle`. C collapses these into zero returns plus console
  warnings; the binder maps back exactly, warning text verbatim and in
  C's order (`take_warnings` exists for that).

Builtin defines (`__LINE__`, `__FILE__`, `__DATE__`, `__TIME__`,
`__STDC__`) take values from caller inputs, never a clock read in the
crate; C's values are pinned differentially.

## Wiring and flip

Trap numbers and guest ABI do not change. The binder gains the five
`PC_*` crossings (seam ledger entries naming this cutover), dispatch in
`cl_cgame.c` / `cl_ui.c` calls the binder instead of
`botlib_export->PC_*` when the flip flag is on, C otherwise. Flag
pattern follows the campaign standard: build-time or cvar flip default
off, differential evidence, Ryan flip verdict, default on, then
deletion. Botlib's internal C callers keep using C until the bots
crate consumes `Source` directly; that does not block the guest flip,
but it does block deleting the C files (below).

## Differential test plan

Exact, deterministic, no statistics. Reference: C tokenizer run over
the same bytes. Compared per token: text, type, subtype, int/float
values, line, lines crossed, whitespace flag, plus warning text and
order, handle allocation/reuse, and EOF/error returns.

Corpus, in order:

1. Synthetic fixtures committed in `rust/script/tests/` (defines,
   conditionals, macro parameters, includes, punctuation sets, number
   formats hex/octal/binary/float, truncation, malformed directives).
   Scaffold tests are ignored until bodies land; un-ignoring is part of
   the executor slice, weakening a test is a scaffold-defect flag.
2. Real pack scripts from the harness pack, never committed: botfiles
   character/chat/goal/weapon/weight files and UI menu scripts, every
   file the pack carries that either consumer loads.
3. Product paths: menu boot and bot match checks with the flip on,
   corpus goldens unchanged flag-off.

Negative tests: missing include, unterminated conditional, recursive
macro, bad handle, leaked handles at module shutdown. Each must warn
and return exactly as C does.

## Deletion criteria for the C files

`l_precomp.c` and `l_script.c` leave the product build when all hold:

- Guest flip default-on with differential corpus green (above).
- Botlib internal callers no longer link them: either the bots crate
  consumes `script::Source`, or, if that lands later, the internal C
  callers are the only remaining users and deletion waits for the bots
  cutover, named as such in `binder/retired.toml` when it happens.
- `be_interface.c` export table no longer names `PC_*`, seam ledger
  crossings for the parser at zero, retired entries recorded.
- Corpus and bot-match checks green with the files unlinked.

## Executor slices

1. Lexical layer: script tokenizing (`l_script.c` behavior) behind
   `Source::from_memory` + `read_token` without preprocessing.
2. Preprocessor: defines, macros with parameters, conditionals,
   includes, builtins, warnings.
3. Handle table + binder crossings + flip flag, differential corpus
   over the harness pack, flip evidence package.

Each slice flags scaffold defects with evidence rather than contorting
code or improvising signatures.
