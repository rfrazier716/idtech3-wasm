//! What a model tells others: how large it is, and where to attach things to
//! it.
use alloc::boxed::Box;

use formats::model::{Model, Placement};

use crate::vector::{plus, times, unit, Vec3};

/// The tags of a model in every frame. Where they came from, a list of tags or
/// a skeleton, makes no difference any more.
pub struct Rig {
    bounds: [Vec3; 2],
    names: Box<[Box<[u8]>]>,
    /// All tags of the first frame, then all of the second, and so on.
    places: Box<[Placement]>,
    last_frame: usize,
}

impl Rig {
    pub fn new(model: &Model) -> Self {
        let tags = 0..model.tag_count();
        let places = (0..model.frame_count())
            .flat_map(|frame| tags.clone().map(move |tag| model.placement(frame, tag)));
        Self {
            bounds: model.bounds(0),
            places: places.collect(),
            names: tags.clone().map(|tag| model.tag_name(tag).into()).collect(),
            last_frame: model.frame_count() - 1,
        }
    }

    /// Lowest and highest corner of the first frame, whatever the others are.
    pub fn bounds(&self) -> [Vec3; 2] {
        self.bounds
    }

    /// Where a tag is on the way from one frame to another. Frames that do not
    /// exist are the nearest that does: guests ask for them while they change
    /// models. `part` may lie outside 0 to 1.
    pub fn place(&self, tag: &[u8], [from, to]: [i32; 2], part: f32) -> Option<Placement> {
        let tag = self.names.iter().position(|name| **name == *tag)?;
        let at = |frame: i32| {
            let frame = usize::try_from(frame).unwrap_or(0).min(self.last_frame);
            &self.places[frame * self.names.len() + tag]
        };
        let (from, to) = (at(from), at(to));
        let between = |a, b| plus(times(a, 1.0 - part), times(b, part));
        Some(Placement {
            origin: between(from.origin, to.origin),
            axes: core::array::from_fn(|axis| unit(between(from.axes[axis], to.axes[axis]))),
        })
    }
}
