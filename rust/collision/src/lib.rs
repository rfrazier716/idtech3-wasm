//! What is solid in a map, and what can be seen from where.
//!
//! [`Space`] holds a loaded map and answers questions about it: how far a box
//! or capsule can move ([`Space::sweep`]), what a point is inside of, which
//! leaves a box touches, which areas are connected. Nothing here knows about
//! entities. A host that moves one of the map's models passes a [`Pose`].
//! [`OrientedBox`] traces against one free-standing box with its own axes.
//!
//! Results are gameplay: jumps depend on the last bit of a fraction. So the
//! order of operations, and where an intermediate value has 64 bits, follow
//! the C engine. `harness/checks/collision/` compares the two.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod areas;
mod capsule;
mod grid;
mod load;
mod map;
mod oriented;
mod patch;
mod polygon;
mod space;
mod sweep;
mod vector;

pub use grid::GridError;
pub use load::LoadError;
pub use map::{BOX, CAPSULE, CONTENTS_BODY, MapPlane, TempShape};
pub use oriented::{OrientedBox, OrientedHit};
pub use patch::{DebugPoly, DebugSurface, Oddity, PatchError};
pub use space::{AreaError, HandleError, IndexError, LoadReport, Space};
pub use sweep::{
    DebugHit, Effort, Pose, Rules, Scratch, Sweep, SweepOutcome, Touched, Trace, TracePlane,
};
pub use vector::{Bounds, Vec3, square_root};
