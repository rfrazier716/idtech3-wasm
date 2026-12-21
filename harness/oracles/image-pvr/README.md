# PVR oracle

`rust/formats/src/image/pvr.rs` (through `tr_image_rust.c`) against
`tr_image_pvr.c`. The packs contain no PVR files and the seeded demo loads
none, so the gate alone says nothing about this reader.

`check.py` generates 1,500 PVR files from one seed (every color kind and
unsupported ones; twiddled, block, and row order, each with and without
mipmaps, and unsupported ones; sides that can and cannot be twiddled, 0, 1, 2;
`GBIX` prefixes) plus a damaged copy of each (cut, bad magic, negative `GBIX`
skips, tiny files, a random byte), links `driver.c` once with the C reader and
once with the Rust library, and compares messages, sizes, and FNV hashes of the
pixels line by line.

    .venv/bin/python harness/oracles/image-pvr/check.py --negative-test

`--negative-test`: a library that does nothing (`stub.c`) and 11 faults
(`faults.c`, wrapped around the two seam functions) must each change the output.

C reads behind the end of damaged files and before the start for negative
`GBIX` lengths. The driver surrounds every block with zeros and the corpus stays
within them; Rust reads zeros outside the file on purpose, so this is the one
intended difference, and it does not show here. New memory is filled with
`0xa5`, so pixels C never writes (odd last row or column of block pictures,
block pictures with a side under 2) are compared too.

Quirks kept, all covered by the generated corpus: 1555 colors shift by four and
lose their top bit; 4444 alpha is always 15; block pictures twiddle with the
size of the whole picture; a twiddled mipmapped picture with a power-of-two
width but a height that cannot be twiddled shows one color everywhere (C uses
its -1 marker as an index); refusals for sizes that cannot be laid out are
silent and only happen when at least one pixel is visited.

Result, 2026-12-21: 3,001 files, 0 differences; 1,076 pictures, 727 without a
picture, 703 bad magic, 307 unsupported color kinds, 188 unsupported orders;
stub caught, 11 of 11 faults caught. About 30 s.
