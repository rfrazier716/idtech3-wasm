//! What is solid in a map, and what can be seen from where.
//!
//! [`Space`] holds a loaded map and answers questions about it: how far a box
//! or capsule can move ([`Space::sweep`]), what a point is inside of, which
//! leaves a box touches, which areas are connected. Nothing here knows about
//! entities. A host that moves one of the map's models passes a [`Pose`].
//!
//! Results are gameplay: jumps depend on the last bit of a fraction. So the
//! order of operations, and where an intermediate value has 64 bits, follow
//! the C engine. `harness/oracles/collision/` compares the two.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod areas;
mod capsule;
mod curve;
mod load;
mod map;
mod mover;
mod outline;
mod patch;
mod polygon;
mod space;
mod tree;
mod vector;

pub use load::LoadError;
pub use outline::Outline;
pub use patch::Oddity;
pub use space::{BOX, CAPSULE, Effort, Pose, Rules, Space, Sweep, Touched, Trace, TracePlane};
pub use vector::{Bounds, Vec3};
