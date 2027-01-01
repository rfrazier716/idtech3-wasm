//! Client-only transient visual effects over game-owned state: bounded
//! pools, lifetime curves, bouncing fragments, camera-facing quads,
//! ribbons, and wall decals, all submitted through `contracts::Scene`.
//!
//! This is an SDK crate (rust/README.md, "Engine and SDK"). It owns
//! nothing and runs only when a game calls it; a headless server,
//! push-cube, or a game with bespoke effects never names it, and the
//! engine does not know it exists. It runs in the client session phase
//! only: the game creates its pools at session begin, steps them in its
//! session frame, and drops them whole at session end.
//!
//! **Pools** ([`pool`]): [`EffectPool<T>`] is a fixed-capacity pool of
//! the game's own effect type. Storage is reserved at construction
//! when the capacity is reservable and never grows past it; spawning
//! into a full pool evicts the oldest live effect (stock
//! `CG_AllocLocalEntity`). Iteration is always oldest to newest, and
//! [`EffectPool::step`] lets a stepping effect spawn children that
//! are stepped in the same pass, after every older effect. Stock's
//! walk also reaches children of older entities the same frame; the
//! crate differs only for children of the newest entity (stepped
//! here, missed by stock) and grandchildren (deferred here, stepped
//! by stock when their parent was not the newest), bounding work
//! per pass where stock's walk can run forever (see [`pool`]).
//!
//! **Curves** ([`curve`]): [`FadeCurve`] answers a 0..=1 fade at an
//! integer millisecond time with an optional fade-in ramp and a
//! fade-out window (stock `lifeRate` arithmetic, bits kept);
//! [`ScaleCurve`] maps that fade to a radius the stock puff way.
//!
//! **Fragments** ([`fragment`]): [`step_fragment`] advances a
//! [`FragmentMotion`] (a `sync` [`Trajectory`] plus a bounce factor)
//! to a frame time, traces from where the fragment was drawn to where
//! its trajectory puts it through the caller's trace closure, and on a
//! hit reflects the velocity at the hit time, restarts the trajectory
//! at the hit point, and decides whether it comes to rest (stock
//! `CG_AddFragment` / `CG_ReflectVelocity`). The full trace comes back
//! so the game can leave marks, play sounds, or free the fragment in a
//! no-drop zone.
//!
//! **Ordering** ([`sort`]): [`DepthOrder`] sorts positions back to
//! front along the view direction into a caller-owned scratch list,
//! deterministically (ties keep pool age order), for games that draw
//! blended effects and care about order.
//!
//! **Geometry** ([`billboard`], [`ribbon`]): [`emit_billboard`] builds
//! a camera-facing quad from the view axes with optional roll (stock
//! `RB_SurfaceSprite` corner and texture layout) and submits it with
//! `Scene::add_poly`; [`emit_ribbon`] builds a view-aligned strip
//! through a list of [`RibbonPoint`]s, one quad per segment with
//! shared edges and the caller's texture `u` per point;
//! [`RibbonTrail`] keeps a bounded, time-stamped point history for
//! trails.
//!
//! **Decals** ([`mark`]): [`MarkPool`] stores polygons the caller has
//! already clipped to world surfaces, evicts the oldest impact when
//! full, fades them by alpha or color near the end of their lifetime
//! in integer arithmetic, and submits them (stock `cg_marks.c`).
//! [`ImpactFrame`] builds the square to clip and the texture
//! projection around an impact point (stock `CG_ImpactMark`'s axis
//! and `st` math); the clipping itself is the engine's or the game's.
//!
//! What it refuses to decide, because it is game policy or the
//! engine's: no effect script languages (`.particle`, `.trail`,
//! `.efx`) and no presets (blood, gibs, brass, rail spirals, smoke,
//! weather, score plums); no bounce sounds, mark shaders, radii,
//! lifetimes or `cg_addMarks`-style preferences; no world-surface
//! clipping (`CM_MarkFragments` needs engine-owned geometry); no
//! server use and no authoritative state.
//!
//! Deterministic: `no_std` plus `alloc`, no statics, no clocks and no
//! randomness. Time is integer milliseconds the game passes in; any
//! jitter an effect wants comes from the game's own seeded generator
//! before it reaches this crate. Pools with reservable capacities
//! allocate at construction only; an unreservable capacity grows on
//! demand instead of panicking (see [`pool`]).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod billboard;
pub mod curve;
pub mod fragment;
pub mod mark;
pub mod pool;
pub mod ribbon;
pub mod sort;

pub use billboard::{Billboard, billboard_quad, emit_billboard};
pub use contracts::{Scene, SceneVertex, ShaderHandle, TraceResult, Vec3};
pub use curve::{FadeCurve, ScaleCurve, fade_byte};
pub use fragment::{
    BounceParams, FragmentMotion, FragmentOutcome, reflect_velocity, step_fragment,
};
pub use mark::{ImpactFrame, MARK_MAX_VERTS, MarkPoly, MarkPool, color_bytes};
pub use pool::{EffectPool, Spawner};
pub use ribbon::{RibbonPoint, RibbonTrail, emit_ribbon, ribbon_quad_count};
pub use sort::DepthOrder;
pub use sync::{Trajectory, TrajectoryKind};
