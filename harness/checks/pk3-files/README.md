# pk3 files: Rust against files.c, unzip.c and zlib

Fix-plan 5.1. Builds the C reference from `driver.c` with the C
file system as it was (`files.c` with `IDT3_C_VFS`, `unzip.c`, `ioapi.c`,
zlib) as Wasm for node, and the Rust arm as a native binary from
`drive.rs`, calling `rust/vfs` (`Mounts`, `Pack`, `PackedFile`,
`Listing`) directly and mirroring the file-system layer of `files.c`
and `files_rust.c`, host.c, and the cases of `driver.c` (E5 re-root;
no binder). Both run on real files, and print one line
per case with everything a caller can see: return values, handles, positions,
hashes of contents, and what the engine printed. The lines must be equal.

```sh
.venv/bin/python harness/checks/pk3-files/check.py --negative-test
```

`VERBOSE=1 node harness/out/pk3-files/c.js 0 harness/out/pk3-files/corpus dist lookup`
shows the printed text of one section of the C arm, and the same with
`harness/out/pk3-files/drive/target/release/drive` for the Rust arm. `expected.txt` and `got.txt` in the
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
`host.c` has the few engine functions `files.c` calls, for the C arm;
`drive.rs` mirrors it. Wildcards and directory
lists of the host are taken from `common.c` and `sys_unix.c` as they are
for the C arm, and mirrored in `drive.rs` for the Rust arm.

## Negative test

`--negative-test` shows that the comparison has teeth:

- A file system that does nothing (fault 32 in `drive.rs`, `stub.c`
  semantics) has to differ in every section, against a fresh C run.
- Faults 1-31 in `drive.rs` (`faults.c` semantics at the boundary the
  binder wrapper showed) spoil one thing at a time (a rule ignored, an
  order reversed, a byte or a checksum changed). Each has to be
  caught, against a fresh C run of the same section.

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
