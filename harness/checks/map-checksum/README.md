# Map checksum

Checks the checksum a map is known by (`Com_BlockChecksum` of `qcommon/md4.c`: MD4,
folded to 32 bits by XOR of its four words). `CM_LoadMap` in `cm_rust.c` reports it;
the server publishes it as `sv_mapChecksum`. It is answered by `vfs::block_checksum`
(`rust/vfs/src/digest.rs`) through `idt3_rs_block_checksum` (`binder/src/vfs.rs`), the
same function that checksums pk3 contents. `md4.c` has left the product.

`check.py` builds `driver.c` twice with emcc, with `md4.c` and with the Rust library,
and compares: every length from 0 to 300 bytes in three patterns (zeros, ones, random),
3,000 random lengths up to a megabyte, one 4 MB buffer, and every `.bsp` of
`dist/baseoa`. Run on 2026-12-23: 3,975 checksums (72 maps), 0 differences.

`--negative-test` also runs a library that does nothing and five faults (bytes after
the last whole word lost, first byte skipped, empty input not special, words read
big-endian, length not given its own padding block): all caught.

Quirks kept: an empty buffer mixes its only padding block twice; the bit length is
kept in 32 bits. Intentional difference: a negative length counts as none, where C
would copy a negative size; `CM_LoadMap` never passes one.
