# Model tags and bounds: Rust against tr_model.c

Fix-plan 6.4. A model file says where other models are attached to it (tags:
the head on the torso, the weapon in the hand) and how large it is. Guests ask
for both: `CG_R_LERPTAG`, `CG_R_MODELBOUNDS`, and the same for the ui.

`check.py` builds the C arm with emcc (`driver.c` with the C code of
`tr_model.c`, `IDT3_C_TAGS`, as the reference) and the Rust arm with cargo:
`drive.rs` calls `render::Rig` in `rust/render` natively (E5 re-root), with
`formats::model::Model` opening the file. The registry,
loaders and shim glue around the crate (`RE_RegisterModel`, the MD3 and MDR
loaders, `R_PlaceOfTag`, `R_SizeOfModel`, and the answers for brush models
and hand-built IQM models) are made in `drive.rs` as the C glue made them,
warnings included. Case generation in `drive.rs` mirrors `driver.c` exactly,
including the rows `VectorClear(axis[Random(3)])` clears: the macro writes
its argument three times, in component order 2, 1, 0. Both arms ask the same
questions and print a hash of each answer, as before. The lines must be
equal. There is no tolerance.

```sh
.venv/bin/python harness/checks/model-tags/check.py --negative-test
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

`--negative-test` shows that the comparison has teeth, against a fresh C run:

- A library that does nothing (fault 18, `stub.c` semantics in `drive.rs`)
  has to be noticed.
- 17 faults (`faults.c` semantics in `drive.rs`, each in the entry point it
  sat in: the tags of the model before, names in any case, rows for columns,
  one number off by its last bit). Each has to be caught.

## Where Rust differs on purpose

The driver does not ask for these, because C reads memory that does not belong
to the model:

- A negative frame is the first one.
- Frames or tags that do not lie inside the file, or a tag on a bone that does
  not exist: the model has no tags and no size, and there is a warning. It is
  still drawn if C could load it.
- A model of which only the coarser versions exist has no size.

`rust/render/tests/rig.rs` covers the first two.
