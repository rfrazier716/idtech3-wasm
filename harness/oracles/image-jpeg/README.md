# JPEG check

`rust/formats/src/image/jpeg.rs` (through `tr_image_rust.c`) against
`R_LoadJPG` in `tr_image_jpg.c` with libjpeg 9f.

`check.py` loads the packs' JPEG files plus files libjpeg's own encoder
writes in every coding it has (`gen.c`: color spaces, sampling factors,
progressive scans, restart intervals, arithmetic coding), each also
damaged (truncated, corrupted headers and scan data), plus one file whose
header claims 30000x30000 so the wrapper's pixel-count refusal (the
"too large" outcome) is exercised. It links `driver.c` once with the C
reader and once with the Rust library and compares messages, sizes, and
pixel hashes line by line. Coverage requires every outcome kind (picture,
no picture, error, error with picture, warning with picture, too large)
and at least 20 distinct libjpeg messages.

    .venv/bin/python harness/oracles/image-jpeg/check.py --negative-test

`--negative-test`: a library that does nothing (`stub.c`) and 10 faults
(`faults.c`, wrapped around the seam functions) must each change the output.

Known intended difference: Rust refuses jpeg-9 "SmartScale" block sizes
other than 8, which C decodes; such lines are counted, not compared.
