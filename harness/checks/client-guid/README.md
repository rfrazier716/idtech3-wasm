# Client guid

Checks the client's identity, `cl_guid`: the MD5 of the key file (`qkey`, 2048 bytes)
after the server's address, as 32 upper-case hex digits. It is computed by
`vfs::md5_hex` (`rust/vfs/src/identity.rs`) through `idt3_rs_md5_hex` (`binder/src/vfs.rs`),
asked by `CL_UpdateGUID` in `cl_main.c`. `qcommon/md5.c` (`Com_MD5File`) has left the
product.

`check.py` builds `driver.c` twice with emcc: with `md5.c`, whose `Com_MD5File` reads an
in-memory file, and with the Rust library called the way `CL_UpdateGUID` calls it.
It compares every length from 1 to 300 bytes with four prefixes (none, empty, an
address, a long one) and random 2048-byte keys.

`--negative-test` also runs a library that does nothing and five faults (prefix
ignored, last byte lost, lower-case digits, prefix after the data, length not given
its own padding block): all must be caught.

Quirks kept: an empty prefix string counts as none; an empty key file has no identity
(`CL_UpdateGUID` never asks, it needs exactly 2048 bytes). The key file is read with a
single `FS_Read`; `Com_MD5File`'s chunk loop and length clamp went with it.
