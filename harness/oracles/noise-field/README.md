# Noise field oracle

`render::Noise` (`rust/render/src/noise.rs`) against `renderercommon/tr_noise.c`.

`driver.c` builds the C source natively with `rand()` redirected to a seeded
stream, prints the 512 draws `R_NoiseInit` consumes and 100,000 queries
(positive, negative and whole coordinates, three scales, large times) with
every answer as bit patterns. `rust/render/examples/noise_oracle.rs` builds the
Rust field from the same draws and compares bit for bit. 3 seeds, 0
differences. `--negative-test`: draws swapped, wrong `RAND_MAX`, shifted
coordinate, truncation instead of floor: all caught.

Not linked yet: `R_NoiseGet4f` is still called by C, so no C leaves the product.
