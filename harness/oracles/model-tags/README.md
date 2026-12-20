# Model tags and bounds: Rust against tr_model.c

Fix-plan 6.4. A model file says where other models are attached to it (tags:
the head on the torso, the weapon in the hand) and how large it is. Guests ask
for both: `CG_R_LERPTAG`, `CG_R_MODELBOUNDS`, and the same for the ui.

Builds two programs from the same `driver.c`: one with the C code in
`tr_model.c` (`IDT3_C_TAGS`), one with what the product links
(`tr_model_rust.c` and the Rust library). Both are Wasm, run in node, and load
models with the renderer's own `RE_RegisterModel`. They ask the same questions
and print a hash of each answer. The lines must be equal. There is no tolerance.

```sh
.venv/bin/python harness/oracles/model-tags/check.py --negative-test
```

`--all-models` takes the models of all packs in the build, not only those of
the harness pack. Nothing from them is committed.

| | What |
|---|---|
| Models | Those of the pack (MD3); 480 generated ones: MD3 with 0 to 2 coarser versions that have tags of their own, MDR with plain and with packed bones, wrong versions; parts of maps; IQM, which is still C behind the same calls |
| Names | Those of the file, twice in a file, empty, up to the last byte of the field, in other case, cut off, unknown |
| Frames | Inside the model and behind its end |
| Parts | 0 to 1, outside of that, infinite and undefined |
| Handles | Also of failed models, and of none; 41 restarts of the renderer, which begin to count again |

## Negative test

`--negative-test` shows that the comparison has teeth:

- `stub.c`, a library that does nothing, has to be noticed.
- `faults.c` sits between the C shim and the Rust library and spoils one thing
  at a time (17 faults: the tags of the model before, names in any case, rows
  for columns, one number off by its last bit). Each has to be caught.

## Where Rust differs on purpose

The driver does not ask for these, because C reads memory that does not belong
to the model:

- A negative frame is the first one.
- Frames or tags that do not lie inside the file, or a tag on a bone that does
  not exist: the model has no tags and no size, and there is a warning. It is
  still drawn if C could load it.
- A model of which only the coarser versions exist has no size.

`rust/render/tests/rig.rs` covers the first two.
