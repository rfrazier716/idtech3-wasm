# QVM Opcode Semantics Check (Phase 2.4)

Assembles a synthetic `ui.qvm` bytecode module in memory (zero committed
binaries) and executes it inside the candidate raw build (`dist/host_web.wasm` +
`raw.html`), injected as `vm/ui.qvm` in the harness overlay pack
to test QVM opcode edge cases:

- `OP_CVFI` across positive, negative, halfway (ties-to-even), exact boundary,
  out-of-range, `+/-Inf`, and `NaN` inputs, verifying the accepted C Wasm
  `lrintf` (`f32.nearest` + `i32.trunc_sat_f32_s`) contract.
- `OP_DIVI(i32::MIN, -1) == i32::MIN` and `OP_MODI(i32::MIN, -1) == 0`, plus
  normal signed/unsigned division and remainder cases.
- Oversized and negative shifts (`OP_LSH`, `OP_RSHI`, `OP_RSHU`) with shift
  count masked to 5 bits (`& 31`).
- Division and modulo by zero (`OP_DIVI`, `OP_DIVU`, `OP_MODI`, `OP_MODU`):
  raises a clean VM runtime fault (`Com_Error(ERR_DROP, ...)`), never an
  uncaught Wasm `RuntimeError` trap, and the engine recovers cleanly.

Full specification: `docs/qvm-opcodes.md`.

## Run

```bash
.venv/bin/python harness/checks/qvm-opcodes/check.py --negative-test
```
