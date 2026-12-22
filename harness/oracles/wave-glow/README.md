# Waveform glow oracle

`render::Wave` (`rust/render/src/motion.rs`) against the waveform values of
`renderergl2/tr_shade_calc.c`: `EvalWaveForm`, `EvalWaveFormClamped` (stage
alpha waves) and the function-table branch of `RB_CalcWaveColorSingle` (stage
color waves, times `tr.identityLight`, held to 0..1).

`check.py` extracts the real C functions (their `#else` arms are the reference)
and builds them natively behind `stand_in.h`. `driver.c` prints the function
tables and queries (clocks negative, large and whole; parameters of three
magnitudes, five shapes, four overbright factors) with the answer as a bit
pattern. `rust/render/examples/wave_oracle.rs` compares bit for bit, NaN
included. `--negative-test`: seven faults and a library that answers zero, all
caught.

The product asks Rust (`idt3_rs_wave`); under `IDT3_C_WAVE` and in this native
build C answers. Not covered: the noise branch (`R_NoiseGet4f`, answered by
Rust separately), and the per-vertex deform waves, which still index the table
in C.
