# Door lights

Checks which dynamic lights may reach a door or platform (a brush model), and
where each light is in the space of a moved body: `render::Placement::local` and
`render::lamps_near_box` in `rust/render`, driven natively by `drive.rs`
(E5 re-root), against the C `R_DlightBmodel` and `R_TransformDlights`, which
stay in `engine/code/renderergl2/tr_light.c` under `IDT3_C_LIGHTING` as the
reference. The front end asks it for each door it draws (the bits go to the
door's surfaces and decide whether the door asks for lights at all); the back
end asks for the places whenever it draws another lit entity, and for the world.
The surface marking around the crate is made in `drive.rs` as the C glue made it.

`check.py` builds the C arm with emcc, builds `drive.rs` with cargo, and
compares one line per case for 100,000 random cases: the entity's flag, every
surface's kind and light bits, and the places of all lights bit for bit
(NaN as `nan`), the sentinels nobody wrote included. 0 to 32 lights placed
near and far from the box, turned, exact and scaled axes, boxes inside out,
zero, NaN and infinity, a negative light count, and the back end's call alone.
Every kind must occur. Case generation in `drive.rs` mirrors `driver.c` exactly.

`python3 check.py --negative-test` also runs a library that does nothing
(fault 10, `stub.c` semantics in `drive.rs`) and nine faults (`faults.c`
semantics in `drive.rs`, each in the entry point it sat in: places not
written, axes transposed and the body's origin ignored spoil the back end's
place-only call; box corners swapped, the last light forgotten, reach 1%
short, bits one light off, the first light dropped and one place off spoil
the door's near-box call); all must be caught.

Quirks kept: a light counts unless it is farther than its radius from the box
along some axis, so a light whose place or radius is not a number counts, and
an inside-out box can still be reached; every face, curve and triangle surface
of the door gets the bits, also those this view does not draw (the drawn ones
get their own afterwards, `R_AddBrushModelSurfaces`).

Run: `python3 check.py [--negative-test]`.
