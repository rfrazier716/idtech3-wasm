//! Swept character kinematics: the locomotion primitives a game runs
//! over its own character state and its own collision trace.
//!
//! This is an SDK crate (rust/README.md, "Engine and SDK"). It owns
//! nothing and runs only when a game calls it. Every value here is a
//! plain struct the game owns: a server game keeps one
//! [`KinematicBody`] and [`GroundState`] per character, a client game
//! keeps its predicted ones in session state, and both sides run the
//! same primitives over their own copies. A game that never names this
//! crate is still a complete game; the engine does not know it exists.
//!
//! What it provides:
//!
//! - velocity clipping against impact planes ([`clip_velocity`]);
//! - multi-plane slide movement with a crease solver ([`slide_move`])
//!   and step-up slide movement along any up direction
//!   ([`step_slide_move`]);
//! - ground contact with all-solid recovery ([`ground_trace`],
//!   [`correct_all_solid`]);
//! - friction and acceleration ([`apply_friction`], [`accelerate`]);
//! - fluid submersion sampling ([`sample_water_level`]);
//! - input normalization, view angles and command slicing
//!   ([`cmd_scale`], [`update_view_angles`], [`slice_command_time`]).
//!
//! What it refuses to decide, because it is game policy: whether a
//! jump, double jump, wall jump or any other impulse applies (the game
//! changes the velocity before calling a primitive); weapons, firing
//! and switching; stance hull sizes (crouch, prone, dead); stamina,
//! limping and powerup multipliers; fall damage; footsteps; animation;
//! and what touching an entity does (touched entity numbers come back
//! in a [`SlideReport`], and nothing here acts on them). It never reads
//! input devices or wire words: the game copies the fields it needs
//! into these structs.
//!
//! Collision is the caller's. Every primitive that sweeps takes a
//! trace closure, `FnMut(Sweep) -> Result<TraceResult, E>`: the game
//! adds its pass entity, content mask and capsule choice to the
//! [`Sweep`] and answers it, on the server through `World::trace`
//! (where `E` is `GameFault`). An `Err` from the closure stops the
//! primitive and is returned as is; the primitive then has not changed
//! any state it was handed. Fluid sampling takes a point-contents
//! closure of the same shape.
//!
//! Deterministic: `no_std`, no allocation, no statics, no clocks or
//! randomness. Time is an argument; the same inputs and the same trace
//! answers give the same bits on every target. Square roots go through
//! [`math::sqrt`], which is correctly rounded, because `core` has no
//! float square root.
#![no_std]
#![forbid(unsafe_code)]

mod accel;
mod clip;
mod ground;
mod input;
pub mod math;
mod slide;
mod water;

pub use accel::{AccelMode, Friction, GroundFriction, accelerate, apply_friction};
pub use clip::clip_velocity;
pub use contracts::{HitEntity, TraceResult, Vec3};
pub use ground::{GroundParams, GroundState, correct_all_solid, ground_trace};
pub use input::{
    CommandSlice, CommandSlices, MoveAxes, SliceLimits, cmd_scale, slice_command_time,
    update_view_angles,
};
pub use slide::{
    SLIDE_BUMPS, SLIDE_PLANES, SlideParams, SlideReport, StepParams, TOUCH_CAPACITY, slide_move,
    step_slide_move,
};
pub use water::{WaterProbe, WaterSample, sample_water_level};

/// A character's kinematic state: where it is, how fast it moves, its
/// collision hull, and which way is up for it. Game-owned; the game
/// sizes the hull for its stances and sets `up_normal` (unit length)
/// for wall walking or ceiling clinging, `[0.0, 0.0, 1.0]` otherwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KinematicBody {
    pub origin: Vec3,
    /// Units per second.
    pub velocity: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub up_normal: Vec3,
}

/// One box sweep a primitive asks the caller to trace: the body's hull
/// from `start` to `end`. A point probe has `start == end`.
///
/// The caller supplies what is game policy: which entity the sweep
/// passes through, which contents stop it, and box or capsule
/// ([`Sweep::request`] builds the contracts request from those).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    pub start: Vec3,
    pub end: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
}

impl Sweep {
    /// The `World::trace` request for this sweep, with the caller's
    /// pass entity (stock number word), content mask and shape.
    pub fn request(
        self,
        pass_entity: i32,
        content_mask: i32,
        capsule: bool,
    ) -> contracts::TraceRequest {
        contracts::TraceRequest {
            start: self.start,
            end: self.end,
            mins: self.mins,
            maxs: self.maxs,
            pass_entity,
            content_mask,
            capsule,
        }
    }
}
