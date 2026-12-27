# Box on plane side

Checks `render::side_of_box` (behind `BoxOnPlaneSide` in
`engine/code/qcommon/q_math.c`) against the C text, which stays in
`q_math.c` as the reference: the product compiles it with
`IDT3_RUST_BOXSIDE` (`shared_sources.cmake`), this check builds it without.
Callers: the world walk (`R_RecursiveWorldNode`, door surfaces) and impact marks.

`check.py` builds the C arm with emcc and the Rust arm natively
(`drive.rs`, calling `render::side_of_box` directly, E5 re-root), and
compares the answers (1, 2 or 3) for 200,000 random planes and boxes:
axial and slanted planes, boxes touching a plane, sign bits of 8 and
up, inside-out boxes, zero, NaN and infinity. Case generation in
`drive.rs` mirrors `driver.c` exactly. Every kind must occur.

`python3 check.py --negative-test` also runs a library that sees every
box in front (fault 7, the old `stub.c` semantics) and six faults
(faults 1-6 in `drive.rs`, the old `faults.c` semantics); all must be
caught.

Quirks kept: an axial plane touching a box's low face counts as in front only,
its high face as behind only; sign bits of 8 and up zero both corner sums; the
`type` byte alone decides what is axial.
