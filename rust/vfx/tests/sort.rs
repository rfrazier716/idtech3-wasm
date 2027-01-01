//! Back-to-front depth order.
//!
//! Oracle: a plain stable sort of `(index, depth)` by depth descending
//! (`Vec::sort_by` with `total_cmp`, the definition of the order, not
//! a transcription); Tremulous `CG_CompactAndSortParticles` is the
//! behavioral precedent only.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: positions at seeded depths: indices() yields farthest first by (p - eye) . forward"]
fn orders_far_to_near_along_forward() {}

#[test]
#[ignore = "fill: several positions at one depth (side by side): their indices stay ascending"]
fn equal_depths_keep_age_order() {}

#[test]
#[ignore = "fill: seeded position sets with duplicates: equals the stable-sort oracle exactly"]
fn seeded_sets_match_stable_sort() {}

#[test]
#[ignore = "fill: NaN coordinates: no panic, same order on repeated calls and across fresh DepthOrders"]
fn nan_positions_sort_deterministically() {}

#[test]
#[ignore = "fill: a second sort over fewer positions yields only the new indices"]
fn reuse_replaces_previous_order() {}

#[test]
#[ignore = "fill: no positions: indices() is empty"]
fn empty_is_empty() {}
