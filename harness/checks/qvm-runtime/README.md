# QVM runtime check (fix-plan 4.1)

Compares the Rust QVM runtime (`rust/qvm`) with the C interpreter it
replaced. `engine/code/qcommon/vm_interpreted.c` is no longer in the product;
this check compiles it from the tree, so expected results always come from
the C code. Both run in one Wasm test module under Node, and the Rust side
goes through `vm_rust.c` (reference) over the check-local shim in
`shim/`, which calls the rust/qvm API directly (E5 re-root; this check
never links the binder). Differential cases, replay, mutants, and
negatives are unchanged.

1. **Differential** (`differential.mjs`): synthetic guests run on both. Each
   opcode with edge-case operands, address wrapping, block-copy limits, every
   fault and its message, refused bytecode, nested calls, an error that
   abandons nested calls, and 400 random programs. Result, traps, and all of
   guest memory must match. Cases that are undefined behavior in C run on
   Rust only, against a stated result.
2. **Replay** (`replay.mjs`): `../qvm-traps/record.py` records the game (live
   server with bots), cgame, and ui transcripts from the candidate build.
   Each is replayed into C and into Rust. Trap numbers, arguments, return
   values, nesting, and the hash of final guest memory must match. C
   accepting a transcript recorded on Rust means that they agree.

The demo gate runs no server and no game QVM, hence the replay.

**Negative test** (`--negative-test`): a runtime that does nothing, one
changed trap argument, and, for every opcode, a guest in which that opcode is
exchanged for another must each be caught.

```bash
.venv/bin/python harness/checks/qvm-runtime/check.py --negative-test
# replay transcripts recorded earlier, e.g. from an all-C build:
.venv/bin/python harness/checks/qvm-runtime/check.py --transcripts DIR
```

Needs emsdk and cargo, like the build. No game data is stored here: the guests
come from the harness pack of the build under test.
