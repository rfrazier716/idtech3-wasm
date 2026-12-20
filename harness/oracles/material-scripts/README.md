# Material scripts: Rust against tr_shader.c

Fix-plan 6.1. Builds two programs from the same `driver.c`, which includes the
renderer's own `tr_shader.c`: one with the C code for finding definitions in
`.shader` files (`IDT3_C_SHADER_TEXT`), one with what the product links
(`tr_shader_rust.c` and the Rust library). Both are Wasm, run in node, load the
same sets of scripts, and look the same names up. They print the result of each
lookup, with a hash of all text from the definition to the end, and a hash of
everything the engine printed, warnings about refused scripts included. The
lines must be equal.

```sh
.venv/bin/python harness/oracles/material-scripts/check.py --negative-test
```

| Sets | What |
|---|---|
| `synth*` | 1,500 sets of up to five generated scripts: duplicate names in other case, quoted names, comments in odd places, `.mtr` files, empty and missing files, and random damage |
| `build-*` | The scripts of every pack in the build under test, and of all packs together. Looked up: the names defined, some in other case, and other words |

`VERBOSE=1 node harness/out/material-scripts/c.js 0 harness/out/material-scripts/corpus`
shows the printed text. `expected.txt` and `got.txt` hold all lines. Nothing
from the corpus is committed.

What a definition means is not covered: `ParseShader` is still C.

## Negative test

`--negative-test` shows that the comparison has teeth:

- `stub.c`, a library that does nothing, has to be noticed.
- `faults.c` sits between the C shim and the Rust library and spoils one thing
  at a time (15 faults: the first script wins instead of the last, a wrong line
  number, case matters, line breaks lost). Each has to be caught.

## Where Rust differs on purpose

An unclosed quote makes the C parser step over the NUL behind the text and read
whatever follows. In Rust the text ends there. So:

- The driver fills the memory behind the text with zeros for C.
- The corpus has no file with a NUL inside quotes.
