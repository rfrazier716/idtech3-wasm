# QVM Trap Signature Table & Transcripts (Phase 2.3)

Single source of truth for the Quake 3 / OpenArena QVM trap ABI across
all three guest modules (`game`/`qagame`, `cgame`, `ui`), together with
a transcript recorder, full-memory debug verifier, and multi-QVM
scenario check.

## Files

- `trap_signatures.json` — Canonical table listing every active trap
  number, name, return kind, and argument kinds (`i32`, `f32`, `string`,
  `in_buf`, `out_buf` with machine-readable buffer size specs) for
  `game` (195 traps), `cgame` (99 traps), and `ui` (96 traps), plus all
  31 `vmMain` exports and explicit exception annotations.
- `gen_trap_table.py` — Validates `trap_signatures.json` against
  `engine/code/{game/g_public.h,cgame/cg_public.h,ui/ui_public.h,qcommon/qcommon.h}`,
  the active switch cases in `sv_game.c`, `cl_cgame.c`, `cl_ui.c`, the
  hand guest asm equ tables entry for entry, the C prototypes in the
  module local headers, and the Rust host dispatch trap numbers.
  Generates `engine/code/qcommon/vm_trap_table.h` plus everything in
  `generated/`.
- `generated/` — Generated guest artifacts: `{game,cgame,ui}_syscalls.asm`
  equ tables, `{game,cgame,ui}_trap_prototypes.h` C prototypes, and
  `{game,cgame,ui}_traps.rs` Rust guest bindings (trap number constants
  plus typed `extern "C"` declarations for a `no_std` guest crate).
  Plus the shared struct types: `shared_types.rs` (`repr(C)` Rust),
  `shared_types.h` (C, `qvm_` prefixed names), and
  `shared_types_assert.c` (layout proof against the real headers).
- `test_table.py` — Unit tests for table schema, parity across every
  hand layer, generated output sync, Rust binding compilation, and
  negative tests proving a wrong trap number, C type, or guest symbol
  is caught. Shared type tests add wrong-size and wrong-offset negatives and compile the C layout assertions against the real headers.

## Schema 2 design note (M1, Rust QVM game libraries)

Schema 1 arg kinds (`i32`, `f32`, `string`, `in_buf`, `out_buf`) say
how the host predicts guest memory writes, but they cannot generate
typed guest bindings: an `i32` may be an `int`, a `qboolean`, a handle,
or an enum, and an `in_buf` may be a `vec3_t`, a `trace_t *`, or a
string. Schema 2 therefore adds three fields per trap: `symbol` (the
guest symbol the equ table binds to the negative trap address),
`c_ret`, and `c_params` (C prototype types, harvested from the module
local headers where a prototype exists and from the `*_syscalls.c`
wrappers or shared trap convention where it does not). Rust binding
types are derived from the C types by the mapping table in
`gen_trap_table.py`, not stored per trap: every word crossing the trap
boundary is 32 bits, so `long` maps to `i32`, handles and `qboolean`
map to `i32`, `vec3_t` decays to `*mut f32`, and struct pointers map
to opaque type aliases the guest crate replaces with `repr(C)` types
of the same names. An unmapped C type fails validation loudly.

The generated Rust bindings live beside this check rather than in a
new crate under `rust/`: that workspace is the engine, its guardrails
assume engine crates, and the guest crate is M2 work that will consume
these files. The generated asm tables likewise sit beside the check
and are validated entry for entry against the hand tables in
`engine/code/`; replacing the hand tables is a separate flip once the
M2 translator consumes the generated ones, so the engine subtree is
untouched here. What remains hand-maintained, and why: the C enums and
host switches (the host implementation), the C wrappers in
`*_syscalls.c` for native DLL builds, and the Rust host dispatch
bodies. All of them are now validated against the table, so drift
fails this check instead of shipping.

Known divergences between layers are ledgered in the JSON under
`known_divergences` and enforced by the validators: cgame testprint
traps answered by Rust but unhandled in C, game matrix/angle traps
missing from the hand asm, unhandled `CM_LOADMODEL` enum values, and
return-kind mismatches on `memset`/`memcpy`, `PC_FreeSource`, and
`UI_CM_LERPTAG`. Nothing is renumbered and no extension trap number
is allocated.

## Shared types design note (M4 lane A, generated shared types)

The struct types that cross the trap boundary are generated from one
definition: the C header that already defines each type. The JSON
`shared_types` section is a registry, not a second field list. Per
type it names the defining header, pins the size and a few key field
offsets, and records coverage. `gen_trap_table.py` harvests the field
list mechanically from that header (comma declarators and array
dimensions included, dimensions resolved from the headers' own
`#define` constants), computes the layout under the 32-bit QVM ABI,
and fails validation if the harvest does not reproduce the pinned
size and offsets. A header edit that changes a layout therefore fails
this check until the registry is updated deliberately, which is the
review point.

Coverage is full for the whole core set, including the large types:
`entityState_t` (208), `playerState_t` (468), `sharedEntity_t` (516),
`entityShared_t` (308), `usercmd_t` (24), `trace_t` (56),
`snapshot_t` (53772), `vmCvar_t` (272), `glconfig_t` (11332),
`gameState_t` (20100), `refEntity_t` (140), `refdef_t` (368), and
`pc_token_t` (1040), plus the nested dependencies `trajectory_t` (36)
and `cplane_t` (20) generated ahead of their users. There are no
opaque or reserved regions; the validator rejects a non-full coverage
entry until an opaque-region design is ledgered explicitly.

Generated outputs, all with size, alignment, and every field offset
asserted:

- `generated/shared_types.rs`: `repr(C)` Rust for `no_std` guests.
  Type names match the trap binding aliases (`EntityState`,
  `Usercmd`, `VmCvar`, `Glconfig`, `PcToken`, and so on). Field names
  are the snake_case of the C names (`ownerNum` to `owner_num`,
  `eType` to `e_type`, the C field `type` to `type_`). Enum, handle,
  and `qboolean` fields are `i32` with the C type kept as a comment;
  `char` buffers are `c_char`; `vec3_t` is the `Vec3` alias. Every
  field is plain numeric data, so `Default` is all zero bytes.
- `generated/shared_types.h`: the same layouts in C under `qvm_`
  prefixed names (`qvm_entityState_t`), standalone and includable
  beside the real headers. Enum, handle, and `qboolean` fields are
  `int` with the original type as a comment.
- `generated/shared_types_assert.c`: `_Static_assert` proof that each
  generated type matches the real header type in size, alignment, and
  every field offset. It compiles with the host compiler and include
  paths only, no engine build:

```bash
cc -std=c11 -Iengine/code -Iharness/checks/qvm-traps/generated \
    harness/checks/qvm-traps/generated/shared_types_assert.c \
    -o /tmp/shared_types_assert
```

Layout assumptions, stated plainly: `int`, `float`, enums, and handles
are 4 bytes with 4 byte alignment, as in QVM and on the host. The set
contains no pointer, `long`, `double`, or bitfield fields, so the
32-bit guest layout and the host layout coincide and the assertion
file can prove both at once. The harvester rejects such a field
loudly rather than generating a layout that might diverge. Adding a
type is a registry entry in dependency order; a leaf field type
outside the mapping table in `gen_trap_table.py` fails validation
until it is mapped deliberately.

What remains hand-defined, and why: the C headers themselves (the one
definition), the registry pins (the deliberate review point when a
layout changes), and guest-side constants and enums that are not
struct layouts (configstring indices, entity flags, export numbers;
see the ledger in `guest/pushcube-game/src/types.rs`). Trap binding
aliases for struct types outside this set (`Gentity`, `Orientation`,
`Qtime`, and similar) stay opaque `c_void` placeholders until those
types join the registry.

- `record.py` — Headless Firefox/llvmpipe scenario runner that records
  transcripts into gitignored `harness/out/transcripts/`, verifies 0
  unpredicted guest memory writes in debug hash mode, checks
  byte-for-byte determinism across repeated runs, and includes a
  fault-injection negative test proving debug mode catches omitted write
  predictions.

## Explicit exceptions in the table

Traps that do not fit plain value/buffer signatures are explicitly
tagged in `trap_signatures.json` under `"exception"`:

| Trap(s) | Exception kind | Behavior |
|---|---|---|
| `G_LOCATE_GAME_DATA` | `shared_memory_registration` | Registers persistent guest `gentities` and `gameClients` arrays that C server code reads and writes **between** `VM_Call` invocations |
| `G_LINKENTITY`, `G_UNLINKENTITY`, `G_SET_BRUSH_MODEL` | `entity_linking` | Mutates server-managed fields of `sharedEntity_t` in guest memory and updates C world sector state |
| `G_BOT_ALLOCATE_CLIENT`, `G_BOT_FREE_CLIENT` | `bot_client_alloc_entity_write` / `bot_client_free_entity_write` | Mutates `gentities[clientNum]` (`s.number` / `r.svFlags`) in guest memory via `G_LOCATE_GAME_DATA` despite taking no pointer arguments |
| `G_ADJUST_AREA_PORTAL_STATE` | `entity_portal` | Reads `sharedEntity_t.s.number` to toggle BSP area portal connectivity |
| `BOTLIB_USER_COMMAND`, `CG_UPDATESCREEN`, `UI_UPDATESCREEN` | `reentrant_vm_call` | Synchronously re-enters `VM_Call` on the same VM (`GAME_CLIENT_THINK`, `CG_DRAW_ACTIVE_FRAME`, `UI_REFRESH`) while the trap is active |
| `G_SEND_CONSOLE_COMMAND`, `UI_CMD_EXECUTETEXT` | `reentrant_console` / `reentrant_console_and_arg_rewrite` | `EXEC_NOW` can synchronously invoke commands; in 32-bit Wasm `UI_CMD_EXECUTETEXT` rewrites `args[1]` in place on `snd_restart`/`vid_restart`/`quit` |
| `G_ERROR`, `CG_ERROR`, `UI_ERROR` | `non_returning_longjmp` | Raises `Com_Error(ERR_DROP)` via `longjmp` |
| `*_PC_SOURCE_FILE_AND_LINE` | `unbounded_cstr_output` | `strcpy` into `filename` without explicit length argument |
| `BOTLIB_AI_UNIFY_WHITE_SPACES`, `BOTLIB_AI_REPLACE_SYNONYMS` | `inplace_cstr_mutation` | Mutates NUL-terminated string in place without length argument |
| `UI_GET_CDKEY` | `fixed_17_byte_write` | Writes 17 bytes when `!STANDALONE` ignoring `buflen` (or 1 byte when `STANDALONE`) |

## Transcript format (JSONL)

Generated into gitignored `harness/out/transcripts/{game,cgame,ui}.jsonl`.
Each line is one chronological event:

- `{"t":"meta", ...}` — recorder settings
- `{"t":"load","vm":...,"restart":0|1,"dataSize":...,"codeLen":...,"stack":...,"memHash":"..."}`
- `{"t":"host_write","w":[[offset,"hex"],...]}` — every guest memory byte written by C host between top-level `VM_Call`s (e.g. `SV_CreateBaseline`, `SV_ClientEnterWorld`, `SV_CalcPings`)
- `{"t":"enter","d":depth,"call":exportId,"args":[...]}`
- `{"t":"trap","d":depth,"id":trapId,"args":[...],"ret":val,"w":[[offset,"hex"],...]}` — non-reentrant trap (`"w"` omitted when 0 guest bytes changed)
- `{"t":"trap_call",...}` ... nested `enter`/`trap`/`ret` ... `{"t":"trap_ret",...}` — reentrant trap
- `{"t":"ret","d":depth,"val":retVal}`
- `{"t":"summary",...}` — event counts, unpredicted write count, final memory hash

## Commands

```bash
# Validate table, generated outputs, and shared type layouts
# (includes compiling shared_types_assert.c against the real headers)
python3 harness/checks/qvm-traps/test_table.py
python3 harness/checks/qvm-traps/gen_trap_table.py --check

# Record all three QVM scenarios twice in debug hash mode + negative test
.venv/bin/python harness/checks/qvm-traps/record.py --all --debug --repeat 2 --negative-test

# Record a single scenario (game, cgame, or ui)
.venv/bin/python harness/checks/qvm-traps/record.py --scenario game --debug --repeat 2
```
