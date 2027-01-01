//! The virtual pointer cursor.
//!
//! Oracle: `oracle_mouse_event` transcribes the motion and clamp of
//! `UI_MouseEvent` in `engine/code/q3_ui/ui_atoms.c` (integer cursor,
//! truncated bias), used where the two agree (4:3 and integer-bias
//! displays); #132 records the wide-display case where stock builds
//! disagree, which is why the crate clamps to `visible()` instead.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: 800x600 Center, seeded dx/dy streams at units_per_count 1: positions equal oracle_mouse_event"]
fn motion_matches_mouse_event_at_4_3() {}

#[test]
#[ignore = "fill: 1600x900 and 1280x720 under every anchor: a long left/right/up/down push lands exactly on visible()'s edges"]
fn clamp_is_the_visible_rect() {}

#[test]
#[ignore = "fill: #132 viewports: after clamping left, the cursor's physical x (to_physical) is 0; after clamping right, the display width"]
fn journey_viewports_reach_the_edges() {}

#[test]
#[ignore = "fill: units_per_count 0.5 and 2: displacement scales, clamp unchanged"]
fn units_per_count_scales() {}

#[test]
#[ignore = "fill: units_per_count NaN or inf: cursor unchanged"]
fn non_finite_motion_is_ignored() {}

#[test]
#[ignore = "fill: set_physical at each display corner lands on visible()'s corners; mid-screen points round-trip"]
fn set_physical_inverts_the_layout() {}

#[test]
#[ignore = "fill: cursor at the wide edge, layout rebuilt for 4:3: clamp pulls it into 0..640"]
fn clamp_after_display_change() {}
