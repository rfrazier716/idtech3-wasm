//! Ribbons and trails.
//!
//! Oracle: `oracle_rail_core` transcribes `RB_SurfaceRailCore` and
//! `DoRailCore` (`engine/code/renderergl1/tr_surface.c`) for one
//! segment (side vector, spans and `t`), in f32.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: a two-point ribbon with u 0 and len/256: quad positions within 1e-5 of the oracle's four vertices, t 0 on +side and 1 on -side"]
fn two_points_match_rail_core() {}

#[test]
#[ignore = "fill: seeded polylines: quad i's b+/b- equal quad i+1's a+/a- bit for bit (no cracks)"]
fn consecutive_quads_share_edges() {}

#[test]
#[ignore = "fill: each quad is a+, a-, b-, b+ with s = point u, per-point rgba"]
fn fan_order_and_attributes() {}

#[test]
#[ignore = "fill: a point on the view line or a repeated point takes the nearest earlier valid side, else the nearest later; all degenerate emits nothing and answers 0"]
fn degenerate_sides_borrow_neighbours() {}

#[test]
#[ignore = "fill: 0 or 1 points: no calls, answers 0; ribbon_quad_count matches the answer for valid input"]
fn short_ribbons_emit_nothing() {}

#[test]
#[ignore = "fill: push past capacity drops the oldest; points_mut and times stay aligned and oldest first"]
fn trail_is_bounded_oldest_first() {}

#[test]
#[ignore = "fill: expire(now, max_age) drops points laid more than max_age before now, across i32 wrap"]
fn trail_expires_by_age() {}

#[test]
#[ignore = "fill: RibbonTrail::emit records the same polys as emit_ribbon over points_mut()"]
fn trail_emit_equals_emit_ribbon() {}
