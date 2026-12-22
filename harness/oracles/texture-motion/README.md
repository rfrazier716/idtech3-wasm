# Texture motion oracle

`render::Motion` (`rust/render/src/motion.rs`) against the `tcMod` matrices of
`renderergl2/tr_shade_calc.c`: scroll, scale, stretch, transform, rotate.

`check.py` extracts the real C functions (`TableForFunc`, `EvalWaveForm` and
the five `RB_Calc*TexMatrix`, with their `#else` arms, which are the C
reference) and builds them natively behind `stand_in.h`. `driver.c` prints the
five function tables and 100,000 queries (clocks negative, large and whole;
parameters of three magnitudes, five wave shapes) with inputs and the six
floats of every answer as bit patterns. `rust/render/examples/motion_oracle.rs`
compares bit for bit. 3 seeds, 0 differences. `--negative-test`: six faults and
a library that does nothing, all caught.

The product asks Rust (`idt3_rs_texmotion`); under `IDT3_C_MOTION` and in this
native build C answers. Not covered: the turbulent factors and entity scroll,
which stay in C.
