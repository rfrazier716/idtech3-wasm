# QVM Trap Signature Table & Transcripts (Phase 2.3)

Single source of truth for the Quake 3 / OpenArena QVM trap ABI across
all three guest modules (`game`/`qagame`, `cgame`, `ui`), together with
a transcript recorder, full-memory debug verifier, and multi-QVM
scenario oracle.

## Files

- `trap_signatures.json` — Canonical table listing every active trap
  number, name, return kind, and argument kinds (`i32`, `f32`, `string`,
  `in_buf`, `out_buf` with machine-readable buffer size specs) for
  `game` (195 traps), `cgame` (99 traps), and `ui` (96 traps), plus all
  31 `vmMain` exports and explicit exception annotations.
- `gen_trap_table.py` — Validates `trap_signatures.json` against
  `engine/code/{game/g_public.h,cgame/cg_public.h,ui/ui_public.h,qcommon/qcommon.h}`
  and the active switch cases in `sv_game.c`, `cl_cgame.c`, `cl_ui.c`,
  and generates `engine/code/qcommon/vm_trap_table.h`.
- `test_table.py` — Unit tests for table schema, C header/switch parity,
  explicit exceptions, and generated header sync.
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
# Validate table & generated C header sync
python3 harness/oracles/qvm-traps/test_table.py

# Record all three QVM scenarios twice in debug hash mode + negative test
.venv/bin/python harness/oracles/qvm-traps/record.py --all --debug --repeat 2 --negative-test

# Record a single scenario (game, cgame, or ui)
.venv/bin/python harness/oracles/qvm-traps/record.py --scenario game --debug --repeat 2
```
