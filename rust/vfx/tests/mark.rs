//! Wall decals.
//!
//! Oracles: `oracle_marks` transcribes `CG_InitMarkPolys`,
//! `CG_AllocMark`, `CG_FreeMarkPoly` and `CG_AddMarks`
//! (`engine/code/cgame/cg_marks.c`) with `MARK_TOTAL_TIME` and
//! `MARK_FADE_TIME` as parameters, minus the energy-shader arm;
//! `oracle_impact_frame` transcribes `CG_ImpactMark`'s axis, corner,
//! projection and `st` math with `PerpendicularVector` and
//! `RotatePointAroundVector` (`engine/code/qcommon/q_math.c`), in f32.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: seeded impact streams (1-4 fragments each, same-time groups) at capacity 256 and small capacities: live marks and submitted order equal the oracle every frame"]
fn seeded_impacts_match_stock_pool() {}

#[test]
#[ignore = "fill: full pool: add evicts the oldest mark and every following mark with the same created_ms, answers the count"]
fn full_pool_evicts_the_oldest_impact_group() {}

#[test]
#[ignore = "fill: seeded times in the fade window: alpha_fade writes modulate[3] = 255 * t / fade (integer); color fade writes (color * fade) as u8 per rgb; both equal the oracle bytes"]
fn fade_matches_stock_bytes() {}

#[test]
#[ignore = "fill: now - created == lifetime still submits (fade 0); one ms later it is removed; across i32 wrap"]
fn expires_strictly_after_lifetime() {}

#[test]
#[ignore = "fill: submission order is newest to oldest, one Poly per mark with its shader and verts"]
fn submits_newest_first() {}

#[test]
#[ignore = "fill: a 14-point fragment stores and submits 10 points (stock MAX_VERTS_ON_POLY)"]
fn long_polygons_truncate_to_ten() {}

#[test]
#[ignore = "fill: fade_ms <= 0: no fade, full color until removal"]
fn fade_never_divides_by_zero() {}

#[test]
#[ignore = "fill: a game applying the stock energy-burst fade through iter_mut/verts_mut before submit reproduces the oracle's energy arm bytes"]
fn energy_rule_is_a_game_hook() {}

#[test]
#[ignore = "fill: seeded origin, dir, orientation and radius: axes, corners, projection(20) and vertex st within 1e-5 of the oracle; modulate bytes exact"]
fn impact_frame_matches_stock() {}

#[test]
#[ignore = "fill: radius <= 0 or a zero dir answer None"]
fn impact_frame_refuses_bad_input() {}

#[test]
#[ignore = "fill: color_bytes equals stock colors[i] = c * 255 bytes for seeded in-range colors; out-of-range saturates"]
fn color_bytes_match_stock() {}
