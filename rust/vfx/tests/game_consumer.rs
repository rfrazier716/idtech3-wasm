//! Plays the game consumer end to end.
//!
//! A test `ClientGame`-shaped struct owns, in its session state, an
//! `EffectPool<OaEffect>` (its own enum: smoke puff, gib fragment,
//! sprite explosion, rail ribbon), a `MarkPool`, a `DepthOrder` and a
//! seeded LCG of its own, all sized at `session_begin` and dropped at
//! `session_end`. Its `session_frame(now_ms, frame_ms)` steps the pool
//! with `step`, samples `FadeCurve`s, steps fragments over a
//! `PlaneWorld` trace closure, leaves a mark through `ImpactFrame` on a
//! bounce (clipping is the test's own square-on-floor clip, standing in
//! for the engine's `mark_fragments`), spawns puffs from a trail
//! effect, frees fragments in a no-drop zone by its own policy, emits
//! billboards and ribbons back to front, and submits marks into a
//! `RecordingScene`. Sounds and policy are logged by the test game; the
//! crate makes none.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: a burst of seeded gibs over a floor: each bounces with a mark, comes to rest, and is removed at its end time; marks fade and vanish on schedule"]
fn gib_shower_bounces_marks_and_rests() {}

#[test]
#[ignore = "fill: a rocket-like effect spawning a puff every step: puffs are drawn the frame they are spawned (stock walk order) and fade with stock bytes"]
fn smoke_trail_spawns_puffs_the_same_frame() {}

#[test]
#[ignore = "fill: thousands of spawns at capacity 64: the pool never exceeds 64, the oldest effects vanish first, frame output stays bounded"]
fn firefight_stays_bounded() {}

#[test]
#[ignore = "fill: puffs at seeded depths are submitted farthest first"]
fn blended_effects_draw_back_to_front() {}

#[test]
#[ignore = "fill: a rail effect emits a ribbon whose quads face the view from two camera positions"]
fn rail_ribbon_faces_the_camera() {}

#[test]
#[ignore = "fill: session_end then a new session_begin: no effect, mark or trail from the old session is submitted"]
fn session_end_drops_everything() {}

#[test]
#[ignore = "fill: only add_poly appears in the recording from crate calls; entities, lights, clear and render come from the game's own code"]
fn crate_makes_no_scene_calls_of_its_own() {}
