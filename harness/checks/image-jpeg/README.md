# JPEG check

`rust/formats/src/image/jpeg.rs` against `R_LoadJPG` in
`tr_image_jpg.c` with libjpeg 9f. The Rust arm is driven natively
through `drive.rs` (E5 re-root, never the binder), mirroring the
reporting of `tr_image_rust.c` and the line format of `driver.c`.

`check.py` loads the packs' JPEG files plus files libjpeg's own encoder
writes in every coding it has (`gen.c`: color spaces, sampling factors,
progressive scans, restart intervals, arithmetic coding), each also
damaged (truncated, corrupted headers and scan data), plus one file whose
header claims 30000x30000 so the wrapper's pixel-count refusal (the
"too large" outcome) is exercised. It builds the C arm with emcc and
the Rust arm as a native binary over the same corpus list, and
compares messages, sizes, and pixel hashes line by line. Coverage requires every outcome kind (picture,
no picture, error, error with picture, warning with picture, too large)
and at least 20 distinct libjpeg messages.

    .venv/bin/python harness/checks/image-jpeg/check.py --negative-test

`--negative-test`: a library that does nothing (fault 11, the old
`stub.c` semantics) and 10 faults (faults 1-10 in `drive.rs`, the old
`faults.c` semantics at the start/finish boundary) must each change
the output.

Known intended difference: Rust refuses jpeg-9 "SmartScale" block sizes
other than 8, which C decodes; such lines are counted, not compared.
