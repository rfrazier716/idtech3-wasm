//! The renderer slices' seams from before the cutover: one C file of
//! `engine/code/renderergl2` at a time asked `rust/render` a question here.
//!
//! The product does not build this: since the cutover the whole renderer is
//! Rust behind `refexport_t` (`renderer.rs`), and `renderergl2` is not linked.
//! It is compiled only for the stand-alone drivers in `harness/checks/` that
//! compare a slice of Rust with its C through these symbols, and for the
//! C-renderer baseline build (`tools/build-c-renderer.sh`). The symbols are
//! listed in `binder/legacy-seams.toml`, not `seams.toml`, because none of
//! them crosses in the product. All of it goes when those checks are retired
//! into `renderer-scenes` and the corpus.

mod batch;
mod brightness;
mod cubeface;
mod cull;
mod decal;
mod deform;
mod detail;
mod farclip;
mod flare;
mod fog;
mod frustum;
mod half;
mod image;
mod lettering;
mod light;
mod material;
mod motion;
mod noise;
mod order;
mod overbright;
mod patch;
mod placement;
mod portal;
mod projection;
mod rig;
mod roundup;
mod shrink;
mod sight;
mod sky;
mod sphere;
mod sprite;
mod tangent;
mod viewpoint;
