//! Billboards.
//!
//! Oracles: `oracle_sprite` transcribes `RB_SurfaceSprite` and
//! `RB_AddQuadStampExt` (`engine/code/renderergl1/tr_surface.c`) with
//! `sin`/`cos` in f32 (xyz within 1e-5 when rotated; bit for bit at
//! rotation 0); `oracle_particle_quad` transcribes the
//! `P_BUBBLE` arm of `CG_AddParticleToScene`
//! (`engine/code/cgame/cg_particles.c`) for width != height.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: rotation 0: four corners, st and modulate equal the oracle bit for bit for seeded origins, radii and view axes"]
fn unrotated_sprite_matches_stock_bits() {}

#[test]
#[ignore = "fill: seeded rotations: corners within 1e-5 of the oracle; st unchanged"]
fn rotated_sprite_matches_stock() {}

#[test]
#[ignore = "fill: half_width != half_height: corners span the given extents along left and up (cg_particles precedent)"]
fn width_and_height_are_independent() {}

#[test]
#[ignore = "fill: emit_billboard records exactly one Poly with the shader and billboard_quad's vertices"]
fn emit_submits_one_poly_of_four() {}

#[test]
#[ignore = "fill: for seeded view axes the quad normal is parallel to view forward"]
fn faces_the_camera() {}
