# Door lights

Checks which dynamic lights may reach a door or platform (a brush model), and
where each light is in the space of a moved body: `render::Placement::local` and
`render::lamps_near_box`, behind `R_DlightBmodel` and `R_TransformDlights`
(`engine/code/renderergl2/tr_light_rust.c`, through `binder/src/light.rs`),
against the C text, which stays in `tr_light.c` under `IDT3_C_LIGHTING` as the
reference. The front end asks it for each door it draws (the bits go to the
door's surfaces and decide whether the door asks for lights at all); the back
end asks for the places whenever it draws another lit entity, and for the world.

`check.py` builds `tr_light.c` with emcc twice, with `IDT3_C_LIGHTING` and with
the Rust library, and compares one hash per case for 100,000 random cases: the
places of all lights bit for bit, the light bits of every surface (faces,
curves and triangles take them, other kinds not), and the entity's flag. 0 to
32 lights placed near and far from the box, turned, exact and scaled axes,
boxes inside out, zero, NaN and infinity, a negative light count, and the back
end's call alone. Every kind must occur.

`python3 check.py --negative-test` also runs a library that does nothing
(`stub.c`) and nine faults (`faults.c`, via `ld --wrap`): places not written,
axes transposed, the body's origin ignored, box corners swapped, the last light
forgotten, reach 1% short, bits one light off, the first light dropped, one
place off; all must be caught.

Quirks kept: a light counts unless it is farther than its radius from the box
along some axis, so a light whose place or radius is not a number counts, and
an inside-out box can still be reached; every face, curve and triangle surface
of the door gets the bits, also those this view does not draw (the drawn ones
get their own afterwards, `R_AddBrushModelSurfaces`).
