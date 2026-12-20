# pk3 files: Rust against files.c, unzip.c and zlib

Fix-plan 5.1. Builds two programs from the same `driver.c`: one with the C
file system as it was (`files.c` with `IDT3_C_VFS`, `unzip.c`, `ioapi.c`,
zlib), one with what the product links (`files.c` with `files_rust.c`, and the
Rust library). Both are Wasm, run in node on real files, and print one line
per case with everything a caller can see: return values, handles, positions,
hashes of contents, and what the engine printed. The lines must be equal.

```sh
.venv/bin/python harness/oracles/pk3-files/check.py --negative-test
```

`VERBOSE=1 node harness/out/pk3-files/c.js 0 harness/out/pk3-files/corpus dist lookup`
shows the printed text of one section. `expected.txt` and `got.txt` in the
same directory hold all lines.

| Section | What |
|---|---|
| `lookup` | Names in all spellings over two base paths, 12 packs, two `.pk3dir`s and loose files; whole files in pieces of several sizes; `FS_ReadFile`, `FS_FileIsInPAK` |
| `games` | Changing `fs_game` and `fs_basegame`, the search path, module search (`FS_FindVM`) |
| `seek` | Random seeks and reads on several open files |
| `list` | Lists by extension and pattern, with and without loose files |
| `pure` | Pure servers: allowed packs, their order, missing packs, references, proofs |
| `damaged` | pk3 files with cut or changed directory, headers and data |
| `build` | Every file in the packs of the build under test |

`corpus.py` generates the game directories from a seed; nothing is committed.
`host.c` has the few engine functions `files.c` calls. Wildcards and directory
lists of the host are taken from `common.c` and `sys_unix.c` as they are.

## Negative test

`--negative-test` shows that the comparison has teeth:

- `stub.c`, a file system that does nothing, has to differ in every section.
- `faults.c` sits between the C shim and the Rust library and spoils one thing
  at a time (31 faults: a rule ignored, an order reversed, a byte or a checksum
  changed). Each has to be caught.

## Where Rust differs on purpose

The corpus leaves these out. The first is a C accident, the others are about
damaged packs or handles.

- A `:` in a file name equals `/` in C only if both names happen to fall into
  the same hash bucket. In Rust it is an ordinary character.
- Files that claim 2 GB or more are not found. C finds them, fails to open them
  and loses a file handle each time.
- What C reads after an error is whatever the buffer held. All failed reads
  count as equal here, whatever their error number.
- C shares one position between all files that are open in one pack, unless
  they were opened as "unique". In Rust each has its own. The driver opens
  files as "unique" when it uses several at once.
