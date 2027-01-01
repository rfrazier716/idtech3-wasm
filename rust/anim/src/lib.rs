//! Deterministic, renderer-independent animation evaluation over
//! game-owned state, in two layers that share no state.
//!
//! This is an SDK crate (rust/README.md, "Engine and SDK"). It owns
//! nothing and runs only when a game calls it; a game that never names
//! it (push-cube, a static-mesh or vehicle game, legacy QVM OpenArena)
//! is complete without it, and the engine does not know it exists.
//!
//! **Layer 1, frame-indexed timelines** ([`timeline`], [`swing`]):
//! the stock client frame runner ([`step_lerp_frame`] over a game
//! table of [`ClipDesc`]) and angular chase damping
//! ([`step_swing_angle`]), writing `frame`, `old_frame` and
//! `back_lerp` into `contracts::SceneEntity`. Usable today for MD3
//! characters, first-person weapons, buildables, animated map objects
//! and shell previews.
//!
//! **Layer 2, skeletal poses** ([`format`], [`rig`], [`clips`],
//! [`pose`], [`output`]): loads a baked [`Rig`] and [`ClipSet`] from
//! anim's own versioned blob format, evaluates any number of masked
//! [`LayerPlay`]s with crossfades and additive overlays into a
//! caller-owned [`Pose`], and derives socket frames, a skinning palette
//! and relative-space oriented [`HitBox`]es. Any hierarchy; no joint
//! name is special. The server and the client evaluate the same layers
//! at the same game time and get the same bits, which is the point:
//! hit boxes on a dedicated server agree with what clients draw.
//!
//! What it refuses to decide, because it is game policy or engine
//! capability: which clip plays on jump, crouch, pain or reload; any
//! humanoid structure (legs, torso, aim, lean, move direction, crouch
//! are layers and masks the game builds, never fields here); condition
//! languages such as `.animscript`; how cursors are packed into wire
//! words; ragdoll, full-body IK, runtime glTF parsing; GPU buffers;
//! collision storage and tracing. The hit-box and skinning types are
//! anim's own until #116 lands contract types, and have no contract
//! status.
//!
//! Errors: one [`AnimError`]; nothing panics on any input, and a
//! function that returns `Err` leaves what it was handed unchanged.
//!
//! Deterministic: `no_std` plus `alloc`, no statics, no clocks or
//! randomness; time is an argument in integer milliseconds and frame
//! positions are integer arithmetic. Rotation math (quaternions, axis
//! rows, 3x4 transforms, angle wrap) is the shared
//! [`deterministic_math`] foundation's, not a private copy here.
//! Allocation happens at load and when sizing a [`Pose`] or an output
//! `Vec`, never during evaluation of a sized pose.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod bake;
pub mod clips;
pub mod error;
pub mod format;
pub mod output;
pub mod pose;
pub mod rig;
pub mod swing;
pub mod timeline;

pub use clips::{ClipId, ClipInfo, ClipKind, ClipSet};
pub use contracts::Vec3;
pub use deterministic_math::{Mat3, Mat3x4, Quat};
pub use error::{AnimError, BlobFault, Limit};
pub use output::{HitBox, Placement, compute_hit_boxes, compute_palette, compute_socket};
pub use pose::{
    ClipCursor, JointTransform, LayerMask, LayerPlay, MAX_SPEED_PERMILLE, Pose, evaluate_local,
    evaluate_pose, resolve_model,
};
pub use rig::{JointId, Rig, SocketId};
pub use swing::{SwingAngle, SwingParams, step_swing_angle};
pub use timeline::{ClipDesc, LerpFrame, step_lerp_frame};
