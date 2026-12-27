# Half float

Checks the half-size floats of `tr_extramath.c` (`FloatToHalf`, `HalfToFloat`):
`render::to_half` / `render::from_half` in `rust/render`, driven natively by
`drive.rs` (E5 re-root), against the C bit-field versions that stay without
`IDT3_RUST_HALF`.

`check.py` builds the C arm with emcc, builds `drive.rs` with cargo, and
compares, as bits, 100,000 floats (any bits, near both ends of the range,
zero/infinity/NaN exponents, ordinary values) and all 65,536 halves. Case
generation in `drive.rs` mirrors `driver.c` exactly.

`--negative-test` also runs a library that does nothing (fault 9, `stub.c`
semantics in `drive.rs`) and eight faults (`faults.c` semantics in
`drive.rs`); all must be caught.

Quirks kept: the fraction is cut, not rounded; the exponent is moved by 112 and clamped,
so tiny values and zero give zero and big ones, infinity and NaN give exponent 31 with
the cut fraction; a half of zero comes back as a tiny non-zero float.

Run: `python3 check.py [--negative-test]`.
