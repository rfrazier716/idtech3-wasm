# Texture size

Checks the round-up of a picture's width and height to a power of two
(`NextPowerOfTwo`, asked by `R_CreateImage` when the card cannot do other sizes):
`render::next_power_of_two` behind `engine/code/renderergl2/tr_extramath.c` through
`binder/src/roundup.rs`, against the C loop that stays without `IDT3_RUST_ROUNDUP`.

`check.py` builds `tr_extramath.c` twice with emcc and compares 100,000 sizes: zero
and negative, exact powers, beside them, up to 2^30, and ordinary picture sizes.

`--negative-test` also runs a library that does nothing and six faults.

Quirks kept: anything below one gives one; an exact power stays. Past 2^30 the C
loop wrapped round and never ended; Rust stops at 2^30 (not checked: C hangs).
