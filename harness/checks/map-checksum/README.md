# Map checksum

Checks the checksum a map is known by (`Com_BlockChecksum` of `qcommon/md4.c`: MD4,
folded to 32 bits by XOR of its four words). `CM_LoadMap` in `cm_rust.c` reports it;
the server publishes it as `sv_mapChecksum`. It is answered by `vfs::block_checksum`
(`rust/vfs/src/digest.rs`), the same function that checksums pk3 contents. `md4.c`
has left the product.

`check.py` builds the C reference (`driver.c` with `md4.c`) with emcc and the Rust
arm (`drive.rs`, calling `vfs::block_checksum` natively, case generation mirroring
`driver.c` exactly; E5 re-root), and compares: every length from 0 to 300 bytes in
three patterns (zeros, ones, random), 3,000 random lengths up to a megabyte, one
4 MB buffer, and every `.bsp` of `dist/baseoa`.

`--negative-test` also runs a library that does nothing (fault 6 in `drive.rs`,
`stub.c` semantics) and five faults (faults 1-5 in `drive.rs`, `faults.c`
semantics: bytes after the last whole word lost, first byte skipped, empty input
not special, words read big-endian, length not given its own padding block): all
caught.

Quirks kept: an empty buffer mixes its only padding block twice; the bit length is
kept in 32 bits. Intentional difference: a negative length counts as none, where C
would copy a negative size; `CM_LoadMap` never passes one.
