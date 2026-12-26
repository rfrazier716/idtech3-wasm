# Rust guest check

Builds the Rust guest fixtures (`guest/probe`, `guest/neg`,
`guest/bench`) through `tools/wasm2qvm/build_guest.py`, drives the
resulting `.qvm` modules through `rust/qvm` with a stub trap sink, and
asserts transcripts: formatting/hashing/BTreeMap, 208/468-byte structs
by value, f32 math, recursion, nested vmMain reentrancy, allocator
stress, panic to `trap_Error`, unknown command, i64 arithmetic breadth,
loud rejection of f64 and `memory.grow`, byte-identical repeat
transcripts, and bench checksum equality against the C twin compiled
with q3lcc/q3asm.

Expected probe values were cross-checked against the same wasm module
under Node with stub trap imports, so they pin translator semantics
rather than self-consistency. The driver is `guest/check/check.py`;
this directory is the harness delegate (see `guest/README.md` for why
the guest tree is outside the engine workspace).

```bash
python3 harness/checks/rust-guest/check.py --out /tmp/rust-guest-check
python3 harness/checks/rust-guest/check.py --out /tmp/rust-guest-check --negative-test
```
