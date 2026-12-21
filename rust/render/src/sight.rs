//! Whether one point of the map can be seen from another, as far as the
//! map's precomputed visibility knows: the answer guests get from `inPVS`.
//!
//! Only the shape of the tree and the cluster of each leaf matter here. Which
//! clusters see which comes from collision, as it does in C, so that both
//! halves of the engine agree on one table.
use alloc::vec::Vec;

use formats::bsp::{self, Bsp, Lump};

use crate::decal::Unusable;
use crate::vector::{Vec3, dot};

/// A branch of the tree: a plane and where to go on either side of it.
struct Split {
    normal: Vec3,
    dist: f32,
    /// In front and behind. [`Step::Leaf`] carries the leaf's cluster.
    sides: [Step; 2],
}

#[derive(Clone, Copy)]
enum Step {
    Split(u32),
    /// The cluster of the leaf; negative for a leaf outside every cluster.
    Leaf(i32),
}

/// Where each point of a map lies in its clusters.
pub struct Sight {
    splits: Vec<Split>,
    /// Where a walk starts: a map without splits is its first leaf.
    root: Step,
    /// Bytes in a row of visibility, as collision hands them out.
    row: usize,
}

impl Sight {
    pub fn new(map: &Bsp) -> Result<Self, Unusable> {
        let planes = map.records::<bsp::Plane>(Lump::Planes)?;
        let nodes = map.records::<bsp::Node>(Lump::Nodes)?;
        let leaves = map.records::<bsp::Leaf>(Lump::Leaves)?;

        let step = |child: i32| match child {
            0.. if (child as usize) < nodes.len() => Ok(Step::Split(child as u32)),
            0.. => Err(Unusable::NoSuch(Lump::Nodes)),
            ..0 => leaves.get(!child as usize).map(|leaf| Step::Leaf(leaf.cluster)).ok_or(Unusable::NoSuch(Lump::Leaves)),
        };
        let splits = nodes
            .iter()
            .map(|node| {
                let plane = usize::try_from(node.plane).ok().and_then(|at| planes.get(at));
                let bsp::Plane { normal, dist } = plane.ok_or(Unusable::NoSuch(Lump::Planes))?;
                Ok(Split { normal, dist, sides: [step(node.children[0])?, step(node.children[1])?] })
            })
            .collect::<Result<Vec<_>, Unusable>>()?;
        let root = match (splits.is_empty(), leaves.get(0)) {
            (false, _) => Step::Split(0),
            (true, Some(leaf)) => Step::Leaf(leaf.cluster),
            (true, None) => return Err(Unusable::NoSuch(Lump::Leaves)),
        };
        // Collision's rows: as the file says, or, without visibility, one
        // row of all-visible bytes for every cluster the leaves name.
        let vis = map.bytes(Lump::Visibility)?;
        let int = |at: usize| vis.get(at..at + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let row = match (int(0), int(4)) {
            // Without clusters collision keeps a single byte.
            (Some(clusters), Some(row)) => if clusters > 0 { row.max(0) as usize } else { 1 },
            _ => {
                let clusters = leaves.iter().map(|leaf| leaf.cluster.saturating_add(1)).max().unwrap_or(0);
                (clusters.max(0) as usize + 31) & !31
            }
        };
        Ok(Self { splits, root, row })
    }

    /// The cluster around `point`. A point exactly on a plane, or one that
    /// is not a number, counts as behind it.
    pub fn cluster(&self, point: Vec3) -> i32 {
        let mut at = self.root;
        loop {
            match at {
                Step::Leaf(cluster) => return cluster,
                Step::Split(split) => {
                    let split = &self.splits[split as usize];
                    let in_front = dot(point, split.normal) - split.dist > 0.0;
                    at = split.sides[usize::from(!in_front)];
                }
            }
        }
    }

    /// Bytes of a row of visibility that [`sees`](Self::sees) reads.
    pub fn row_bytes(&self) -> usize {
        self.row
    }

    /// Whether `to` is visible from where `seen`, the row of visibility for
    /// the cluster of the first point, was taken.
    ///
    /// A second point outside every cluster, or beyond the row, is not
    /// visible. (C read a byte before or after the row there.)
    pub fn sees(&self, seen: &[u8], to: Vec3) -> bool {
        let Ok(cluster) = usize::try_from(self.cluster(to)) else { return false };
        seen.get(cluster / 8).is_some_and(|byte| byte & (1 << (cluster % 8)) != 0)
    }
}
