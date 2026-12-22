# QVM Opcode Edge-Case Semantics

Specification of edge-case QVM bytecode semantics for `idtech3-wasm`
(Phase 2.4 of [fix-plan.md](fix-plan.md)). Both the C Wasm reference
interpreter (`engine/code/qcommon/vm_interpreted.c`, no longer in the
product) and the Rust runtime that replaced it (`rust/qvm`, Phase 4.1)
implement this contract; `harness/checks/qvm-runtime/` compares them.

Verified directly on the C Wasm build (`dist/ioquake3.wasm`) via the
slice check `harness/checks/qvm-opcodes/check.py`.

## 1. `OP_CVFI`: Accepted Divergence from Desktop x86 Quake 3

**Decision (Ryan, 2026-12-19):** keep the C Wasm build's behavior. There
is no desktop Quake 3 interop to preserve, and the C Wasm build is the
reference.

- In `engine/code/qcommon/vm_interpreted.c`, `OP_CVFI` calls
  `Q_ftol(f)`.
- On x86 desktop builds (`id386` / `idx64`), `Q_ftol` calls
  `qftolsse` / `qftolx87` (`cvttss2si` / `fistp`), which **truncates
  toward zero** (and returns `INT32_MIN` (`0x80000000`) for all
  out-of-range values, `+/-Inf`, and `NaN`).
- On WebAssembly (`wasm32-unknown-emscripten`), `q_shared.h:466` defines
  `#define Q_ftol lrintf`, which emsdk 6.0.12 (LLVM 24) lowers to:

  ```wat
  (i32.trunc_sat_f32_s (f32.nearest (f32.load ...)))
  ```

- **Contract:** `OP_CVFI(x)` rounds `x` to the nearest integer with
  IEEE-754 **ties to even** (`f32.nearest`), then performs a
  **saturating** signed 32-bit float-to-int conversion
  (`i32.trunc_sat_f32_s`):
  - Finite values in `[-2147483648.0, 2147483520.0]`: round to nearest
    integer, ties to even.
  - `x >= 2147483648.0` (`2^31`) or `+Inf`: saturate to `INT32_MAX`
    (`2147483647`).
  - `x <= -2147483648.0` (`-2^31`) or `-Inf`: saturate to `INT32_MIN`
    (`-2147483648`).
  - Any `NaN` (`+qNaN`, `-qNaN`, payload `NaN`, `sNaN`): `0`.
  - Rust equivalent (bit-for-bit identical on all `f32` inputs):
    `x.round_ties_even() as i32`.

### Recorded C Wasm Results vs Desktop x86

Recorded by running `harness/checks/qvm-opcodes/check.py` on
`dist/ioquake3.wasm` (49/49 `OP_CVFI` cases):

| Category | Input (`f32`) | Input bits | C Wasm (`OP_CVFI`) | Desktop x86 (`cvttss2si`) | Diverges? |
|---|---|---|---:|---|---|
| Zero | `+0.0`, `-0.0` | `0x00000000`, `0x80000000` | `0` | `0` | No |
| Positive | `+0.1`, `+0.4`, `+0.49999997`, `+1e-30` | `0x3dcccccd`..`0x3effffff` | `0` | `0` | No |
| Positive | `+0.50000006`, `+0.6`, `+0.9` | `0x3f000001`, `0x3f19999a`, `0x3f666666` | `1` | `0` | **Yes** |
| Positive | `+1.4` | `0x3fb33333` | `1` | `1` | No |
| Positive | `+1.6`, `+42.75` | `0x3fcccccd`, `0x422b0000` | `2`, `43` | `1`, `42` | **Yes** |
| Negative | `-0.1`, `-0.4`, `-0.49999997`, `-1e-30` | `0xbdcccccd`..`0xbeffffff` | `0` | `0` | No |
| Negative | `-0.50000006`, `-0.6`, `-0.9` | `0xbf000001`, `0xbf19999a`, `0xbf666666` | `-1` | `0` | **Yes** |
| Negative | `-1.4` | `0xbfb33333` | `-1` | `-1` | No |
| Negative | `-1.6`, `-42.75` | `0xbfcccccd`, `0xc22b0000` | `-2`, `-43` | `-1`, `-42` | **Yes** |
| Halfway (+) | `+0.5`, `+2.5`, `+4.5` | `0x3f000000`, `0x40200000`, `0x40900000` | `0`, `2`, `4` | `0`, `2`, `4` | No |
| Halfway (+) | `+1.5`, `+3.5` | `0x3fc00000`, `0x40600000` | `2`, `4` | `1`, `3` | **Yes** |
| Halfway (-) | `-0.5`, `-2.5`, `-4.5` | `0xbf000000`, `0xc0200000`, `0xc0900000` | `0`, `-2`, `-4` | `0`, `-2`, `-4` | No |
| Halfway (-) | `-1.5`, `-3.5` | `0xbfc00000`, `0xc0600000` | `-2`, `-4` | `-1`, `-3` | **Yes** |
| Boundary | `2147483520.0`, `-2147483520.0` | `0x4effffff`, `0xceffffff` | `2147483520`, `-2147483520` | exact | No |
| Boundary | `-2147483648.0` (`-2^31`) | `0xcf000000` | `-2147483648` | `-2147483648` | No |
| Out-of-range (+) | `2^31`, `2^32`, `1e20`, `f32::MAX`, `+Inf` | `0x4f000000`..`0x7f800000` | `2147483647` (`i32::MAX`) | `INT32_MIN` | **Yes** |
| Out-of-range (-) | `-2147483904.0`, `-2^32`, `-1e20`, `-f32::MAX`, `-Inf` | `0xcf000001`..`0xff800000` | `-2147483648` (`i32::MIN`) | `INT32_MIN` | No |
| NaN | `+qNaN`, `-qNaN`, payload `NaN`, `sNaN` | `0x7fc00000`, `0xffc00000`, `0x7fc12345`, `0x7f800001` | `0` | `INT32_MIN` | **Yes** |

## 2. Defined Semantics for C-Undefined QVM Opcodes

C99 leaves division/modulo by zero, `INT32_MIN / -1`, `INT32_MIN % -1`,
oversized/negative shifts, signed left-shift overflow, and out-of-range
float-to-int conversions undefined or unspecified. Unchecked Wasm
`i32.div_s`/`div_u`/`rem_s`/`rem_u` would abort the entire Wasm module
with an unrecoverable `RuntimeError` trap.

| Opcode(s) | Edge case | Defined result | Rust (`rust/qvm`) | C Wasm (`vm_interpreted.c`) |
|---|---|---|---|---|
| `OP_DIVI`, `OP_DIVU`, `OP_MODI`, `OP_MODU` | Divisor `r0 == 0` | **Clean VM runtime fault (`DivideByZero`)**: host raises `Com_Error(ERR_DROP, "VM division by zero in OP_...")`, never an uncaught Wasm trap; engine recovers cleanly. | `Exit::Fault(VmFault::DivideByZero)` -> shim calls `Com_Error(ERR_DROP, ...)` | Explicit `r0 == 0` guard resets VM interpreter state and calls `Com_Error(ERR_DROP, ...)` |
| `OP_DIVI` | `i32::MIN / -1` (`-2147483648 / -1`) | **`i32::MIN` (`-2147483648`)** (wrapping two's-complement division, consistent with `OP_NEGI(i32::MIN)` and `OP_MODI(i32::MIN, -1)`). | `r1.wrapping_div(r0)` (after `r0 == 0` fault check) | Explicit `r1 == INT32_MIN && r0 == -1` branch returns `INT32_MIN` |
| `OP_MODI` | `i32::MIN % -1` (`-2147483648 % -1`) | **`0`** (consistent with Wasm `i32.rem_s` and `a == q.wrapping_mul(b).wrapping_add(r)`). | `r1.wrapping_rem(r0)` (after `r0 == 0` fault check) | Explicit `r1 == INT32_MIN && r0 == -1` branch returns `0` |
| `OP_LSH` | Shift count `< 0` or `>= 32`, or negative/overflowing LHS | Shift count masked to 5 bits (`r0 & 31`), wrapping 32-bit left shift. Matches Wasm `i32.shl`. | `r1.wrapping_shl(r0 as u32)` | `(int)((unsigned)r1 << (r0 & 31))` |
| `OP_RSHI` | Shift count `< 0` or `>= 32` | Shift count masked to 5 bits (`r0 & 31`), arithmetic (sign-extending) right shift. Matches Wasm `i32.shr_s`. | `r1.wrapping_shr(r0 as u32)` | `r1 >> (r0 & 31)` |
| `OP_RSHU` | Shift count `< 0` or `>= 32` | Shift count masked to 5 bits (`r0 & 31`), logical (zero-filling) right shift. Matches Wasm `i32.shr_u`. | `((r1 as u32).wrapping_shr(r0 as u32)) as i32` | `((unsigned)r1) >> (r0 & 31)` |
| `OP_CVFI` | Out-of-range, `+/-Inf`, `NaN` | Saturates to `[i32::MIN, i32::MAX]`, `NaN -> 0` (section 1). Matches Wasm `i32.trunc_sat_f32_s(f32.nearest(x))`. | `x.round_ties_even() as i32` | `Q_ftol(x)` (`lrintf`) |

## 3. Executable Check

`harness/checks/qvm-opcodes/check.py` (registered in
`harness/checks/qvm-opcodes/check.json`; retired into corpus session
S8 synthvm, which the gate runs on every candidate, with its
negative test in the sweep) dynamically assembles a synthetic
`ui.qvm` and executes all 100 test cases (49 `OP_CVFI`, 46 integer
div/mod/shift, 5 div/mod-by-zero fault + recovery) directly on the
candidate's `ioquake3.wasm`, plus 6 negative fault-injection checks.

## 4. Rust Runtime: Where C Had No Defined Result

Phase 4.1. Everything the C interpreter defines is the same in Rust,
including guest memory byte for byte. The cases below ran off a table or
corrupted memory in C, and now end in an `ERR_DROP`:

| Case | C Wasm | Rust runtime |
|---|---|---|
| Opcode byte above 59 | Ignored | Refused at load |
| Branch to the instruction after the last one | Read past the table | Refused at load |
| Code segment outside the file, or shorter than the instruction count | Read past the buffer | Refused at load |
| Running past the last instruction, or into an operand | Read past the code | `VM pc out of range` |
| Return address beyond the decoded code but below its byte length | Read past the code | `VM program counter out of range in OP_LEAVE` |
| Program stack outside guest memory at a call or return | Wrote outside it | `VM program stack out of range` |
| `OP_BLOCK_COPY` whose end overflows 32 bits | Wasm trap | `OP_BLOCK_COPY out of range!` |

Kept on purpose: a block copy that ends exactly at the end of memory is
refused; the program stack may grow below its 64 KiB reserve without an
error; return addresses in guest memory have the same values as in C, because
uninitialized locals can expose them; the operand stack wraps at 256 slots.
