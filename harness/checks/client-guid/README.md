# Client guid

Checks the client's identity, `cl_guid`: the MD5 of the key file (`qkey`, 2048 bytes)
after the server's address, as 32 upper-case hex digits. It is computed by
`vfs::md5_hex` (`rust/vfs/src/identity.rs`), asked by `CL_UpdateGUID` in
`cl_main.c`. `qcommon/md5.c` (`Com_MD5File`) has left the product.

`check.py` builds the C arm with emcc and `md5.c`, whose `Com_MD5File`
reads an in-memory file, and builds the Rust arm natively (`drive.rs`,
calling `vfs::md5_hex` directly, E5 re-root). It compares every length
from 1 to 300 bytes with four prefixes (none, empty, an address, a long
one) and random 2048-byte keys. Case generation in `drive.rs` mirrors
`driver.c` exactly.

`--negative-test` also runs a library that does nothing (fault 6, the
old `stub.c` semantics) and five faults (faults 1-5 in `drive.rs`, the
old `faults.c` semantics: prefix ignored, last byte lost, lower-case
digits, prefix after the data, length not given its own padding
block): all must be caught.

Quirks kept: an empty prefix string counts as none; an empty key file has no identity
(`CL_UpdateGUID` never asks, it needs exactly 2048 bytes). The key file is read with a
single `FS_Read`; `Com_MD5File`'s chunk loop and length clamp went with it.
