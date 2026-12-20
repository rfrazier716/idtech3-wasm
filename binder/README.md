# binder

Rust static library linked into the C engine's Wasm module. It exists only
while C and Rust coexist, and is deleted at the end (fix-plan phase 9).
`build.sh` builds it; `seams.toml` lists every symbol that crosses.

## Rules

From [fix-plan 3.3](../docs/fix-plan.md).

1. **All FFI is here**, and later in `rust/host-web`. No `extern "C"`,
   `no_mangle`, or raw pointer anywhere else.
2. **C calls Rust.** If Rust needs something, it is passed in or returned
   as a request. An unavoidable call the other way is listed in
   `seams.toml`.
3. **`longjmp` never crosses a Rust frame.** `Com_Error` ends in
   `longjmp`, so Rust returns a status and a C shim raises the error after
   Rust has returned. For the same reason Rust never calls C code that can
   raise an error.
4. **Panics abort.** A panic is a bug; expected failures are values. The
   crate does not compile with any other panic strategy, and the panic
   handler executes Wasm `unreachable`.
5. **Pointers are valid only during the call.** An exception is listed in
   `seams.toml` with its owner and what ends its lifetime.
6. **Shared struct layouts are asserted on both sides**: `size_of` and
   `offset_of!` in Rust, `_Static_assert` in C.
7. **No runtime switch between C and Rust in the product.** To compare the
   two, build twice; that is what the harness compares.
8. **Export the existing C symbol where practical**, and take the C file
   out of the CMake source list. Callers then stay untouched.
9. **`seams.toml` is complete.** Adding or removing a crossing changes it
   in the same commit. A slice is not done while a seam it should remove
   exists.

## Current state

One crossing, the link probe. It takes and returns an integer, so rules 3,
5, 6, and 8 have nothing to apply to yet: no status shim, no pointer, no
shared struct and therefore **no layout assertion** exists. The first slice
that needs one brings it.

To compare the manifest with the library (CI does this from fix-plan 3.4
on):

```bash
llvm-nm --extern-only build/rust/libidt3_binder.a
```

`T` is an export. `U` is an import. `__indirect_function_table` is
supplied by the linker and is not a C symbol.
