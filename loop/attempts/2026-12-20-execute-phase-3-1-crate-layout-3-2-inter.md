# Attempt 2026-12-20-execute-phase-3-1-crate-layout-3-2-inter

- Branch: `attempt/2026-12-20-execute-phase-3-1-crate-layout-3-2-inter`
- Baseline: `5151c03b5e7f`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `9d6b047c-9dcc-4493-92d1-d07fff84142c`
- Agent time: 629s
- Tokens: in 1,559, cache read 1,104,849, cache write 112,412, out 27,030
- Cost, imputed API-equivalent, not billed (subscription plans): $1.6671 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T02:06:14+00:00

Progress (ours vs legacy C): 0.001% legacy execution eliminated vs fixed baseline (ours share 0.0%, perf ratio 1.0); 0.097% static LOC proxy (ours 424 + shim 61 vs legacy 501017 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 3.1-3.3: first Rust crates (abi, qvm), interface rules, binder rules and seam manifest

Behavior: none substituted; enabling slice for the QVM runtime (order 1)

Operator-assigned. VM_CallInterpreted is 18.33% of legacy executed instructions and first in substitution order with the narrowest boundary, but it cannot be replaced until the crates it lands in and the rules for crossing into them exist. This attempt adds only those: ABI value types, the opcode table as data, and the binder manifest. Validation risk is low because the linked Rust code must compute the same probe value.

Oracle for paths the seeded demo does not exercise: No engine path changes, so no new slice oracle. Rust unit and integration tests compare the opcode numbering, operand encodings and ABI constants with the C sources; the existing qvm-opcodes, qvm-traps and virtual-clock oracles still apply.

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 0.001 (error +0.001 pts)

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.3 |
| build | pass | 0 | 32.9 |
| smoke | pass | 0 | 16.2 |
| seeded-compare | pass | 0 | 76.9 |
| reference-compare | pass | 0 | 38.0 |
| oracles | pass | 0 | 538.3 |
| measure-progress | pass | 0 | 81.3 |
