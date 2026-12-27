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
   in the same commit, and `python3 tools/gen-rewrite-stats.py` is re-run
   in that commit so the rewrite-share table, header, and guards cover the
   new seam set (sanity fails until they do). A slice is not done while a
   seam it should remove exists.

## Current state

- **QVM runtime** (`src/guest.rs`, called by `engine/code/qcommon/vm_rust.c`).
  Rust returns to the C shim for every trap and fault, and the shim calls the
  trap handler or `Com_Error`, so no Rust frame is live when C may `longjmp`.
  The state of a call is an opaque struct in the shim's own frame: an error
  that jumps past the frame needs no cleanup, and nested calls are separate.
  C still allocates guest memory and keeps direct access to it for the
  client/cgame modules; the server host (7.1, done) owns its guest
  layout in Rust. Rust borrows guest memory only while the guest runs.
- **Message codec** (`src/message.rs`, called by
  `engine/code/qcommon/msg_rust.c`). C keeps `msg_t` and the buffer and lends
  them for one call. The shim keeps the `MSG_*` and `Huff_*` names, raises
  errors, and prints `cl_shownet` output from what Rust reports. The server host no longer uses it (7.1, done); it goes when the
  client host no longer uses `msg_t` (7.2).
- **Renderer** (`src/renderer.rs` and `src/gl.rs`, called by
  `engine/code/renderergl2/tr_rust.c`). The whole renderer is `rust/render`
  behind `refexport_t`: `tr_rust.c` fills the table with thin functions that
  call `idt3_rs_ref_*`, keeps the renderer as one opaque pointer, and raises
  `ri.Error` after Rust returns a fault. Rust asks the engine for files, the
  clock, the console, cinematics, JPEG/AVI output and the swap through
  `idt3_c_ref_*`, thin functions in `tr_rust.c` that cannot raise an error
  (an empty file name is answered "not found" before `FS_ReadFile` would).
  `src/gl.rs` draws through Emscripten's GLES3 entry points, which are WebGL2
  calls. The product links nothing else of `renderergl2` or `renderercommon`
  but the JPEG writer.
- **Legacy renderer seams** (`src/legacy/`, feature `legacy-renderer`, listed
  in `legacy-seams.toml`). The pre-cutover slices of the renderer, one C file
  asking `rust/render` one question each. Not in the product: `build.sh`
  turns the feature on only for stand-alone drivers (`harness/checks/`
  compare those slices with their C through them) and for the C-renderer
  baseline (`tools/build-c-renderer.sh`). They go with those checks.
- **Server host** (`src/server_host.rs`, called by
  `engine/code/server/sv_rust.c`). The nine `SV_*` host entries and
  the `idt3_c_sv_*` engine services behind `runtime::ServerHost`;
  the C server retired at M3.13 and the 56 decision-helper seams
  and their binder modules (snapshot, sectors, clip, link, vantage,
  bulletin, outbox, userinfo, seats, status, download, purity,
  lobby) are deleted. What crosses is host entries, cannot-raise
  engine services, botlib callbacks, and harness observers, all
  debt for 7.2/8.2/9.
- **Cbot instrument** (`src/cbot.rs`, feature `cbot`). The
  client-side bot test instrument's two crossings, declared
  `feature = "cbot"` in `seams.toml`. Off by default and never in
  distribution builds: `tools/build.sh` enables the feature only
  for `IDT3_CBOT=1` profiling/harness builds, together with the
  CMake option that compiles `cl_cbot.c`. Artifact guardrails
  require these seams absent without `--feature cbot` and present
  with it.
- **PC parser** (`src/pc.rs`, feature `rust-pc`). The script parser
  crossings behind `engine/code/qcommon/pc_rust.c`, declared
  `feature = "rust-pc"` in `seams.toml`. Product default since the
  M5 flip: `tools/build.sh` enables the feature unless
  `IDT3_RUST_PC=0` (the C escape hatch), together with the CMake
  `IDT3_RUST_PC` option that repoints the botlib export table and
  compiles the shim. The Rust botlib crossings (`feature =
  "rust-botlib"`, `IDT3_RUST_BOTLIB=0` escape hatch) flipped with
  it. Harness guardrails judge that default, so these seams must
  be present and linked, cbot's absent; `--without-feature` judges
  an escape-hatch build, where they must be absent instead.
- **Heap** (`src/heap.rs`). Rust allocates with C's `malloc` and `free`, the
  only calls from Rust to C. Decoded guest code lives there, owned by Rust,
  and is freed through `vm_t.destroy`. The codec allocates only for the
  `connect` packet.

CI compares `seams.toml` with the library's symbols. The binder
links only the harness/reference build since the raw entry flip.
After `tools/build-harness.sh`, with emsdk on `PATH`:

```bash
python3 tools/check-rust-guardrails.py harness
# after an IDT3_CBOT=1 profiling build instead:
python3 tools/check-rust-guardrails.py harness --feature cbot
# after an IDT3_RUST_PC=0 / IDT3_RUST_BOTLIB=0 escape-hatch build:
python3 tools/check-rust-guardrails.py harness --without-feature rust-pc --without-feature rust-botlib
```

## Retiring C

A slice that replaces C lists it in `retired.toml`. The same command then
shows, from the linker maps, that the C code is absent from the product and
was present in the all-C reference (`tools/build-reference-map.sh`). Rust
may export the same symbol name.

## Contract vs seam

Every `[[seam]]` entry in `seams.toml` carries `kind`. `contract`
is the outside-world surface (QVM traps, host/platform calls, file
formats, subsystem interfaces that survive as Rust-internal API):
permanent, not debt. `seam` is scaffolding inside a subsystem C
still owns (C entry point and state calling Rust for pieces of
its job): debt, deleted by its named cutover, end state zero.
Test: if the engine entry point were Rust, would this crossing
still exist? Yes is contract, no is seam. The ledger keeps both
kinds while the binder exists; only seams are debt.
