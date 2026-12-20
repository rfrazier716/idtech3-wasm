# Material definitions: Rust against ParseShader

Fix-plan 6.6. Both sides read the same definitions and print the material, what
it requests (pictures, videos), what it changes outside itself (sun, exposure,
cloud height) and every message, word for word. The lines must be equal.

```sh
.venv/bin/python harness/oracles/material-parse/check.py --negative-test
```

- **C:** `driver.c` includes the renderer's own `tr_shader.c`, unchanged, and
  runs `ParseShader` and `FinishShader`. Built to Wasm, run in node.
- **Rust:** `dump.rs` prints `render::Definition`. It is a native program: the
  parser is **not in the product** yet, so this oracle says nothing about the
  build under test, only about the source. `check.py` writes its `Cargo.toml`
  into the output directory.

| Cases | What |
|---|---|
| `form` | Every command with every choice, cut off behind each word, with odd numbers; all pairs of blend factors; all surface properties; hand-written cases for what a mistake leaves behind, limits, and order. Each with six configurations |
| `synth` | 30,000 random definitions, from none to 40% of the lines with a mistake |
| `pack` | Every definition in the packs of the build under test, with three configurations |

The configurations vary all twelve console variables that the parser reads, and
whether the surface has a lightmap and the map light directions. Pictures whose
name contains `missing` cannot be found. The check fails if one of the parser's
messages never occurs. `expected.txt` and `got.txt` in the output directory hold
all lines. Nothing from the packs is committed.

## Where the comparison stops

The state is printed in the middle of `FinishShader`, behind its loop over the
stages: draw order, dropped stages, default texture coordinates, and fading in
fog are in; what picks GLSL programs is not. Not compared, and not written in
Rust:

- Merging stages for `lightall` (`CollapseStagesToGLSL`), with the search for
  `_n`, `_nh` and `_s` pictures. A material that loses all its stages there gets
  the draw order of fog; here that is only so for one without any to begin with.
- `r_vertexLight`, `r_mergeLightmaps`, `r_sunlightMode`, vertex attributes, the
  fog pass.
- Materials for pictures without a definition, and for fonts.
- Remapping, the list of all materials, handles.
- Loading what is requested.

`Shine` and the angles of `Sun` are kept as written. `dump.rs` evaluates their
formulas to compare with C; the renderer does not do so yet.

## Negative test

`--negative-test` runs `dump.rs` once for each of 70 faults. Each has to change
the output:

- a parser that does nothing;
- 24 words it does not know or mistakes for another;
- 32 results spoiled, one thing at a time;
- 11 settings it ignores;
- missing pictures go unnoticed; line breaks do not matter.

## Where Rust differs on purpose

- **`tcMod` with a mistake.** C marks the slot as used but does not write its
  type, and never clears the slots: it keeps what an *earlier material* had
  there. Here the slot does nothing (`Motion::Nothing`). The driver clears the
  slots before each case, so C does the same.
- **An unclosed quote** makes C step over the NUL behind the text. The driver
  has zeros there. In Rust the text ends.
- **A second `videoMap` that cannot be loaded** leaves C with handle -1, which
  it uses as an index when drawing. Here the stage shows its last picture.
  The driver prints C's state as no video.
- The bits of a NaN are not compared.
