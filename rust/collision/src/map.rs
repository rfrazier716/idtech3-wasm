//! Flat collision map data structures.
use alloc::vec::Vec;
use core::ops::Range;

use crate::patch::PatchMesh;
use crate::vector::{Bounds, Vec3};

/// `CONTENTS_BODY` from `surfaceflags.h`, used by the temporary entity box and
/// capsule-vs-capsule hits.
pub const CONTENTS_BODY: i32 = 0x0200_0000;

/// Reserved handle for the temporary axis-aligned box collider.
pub const BOX: i32 = 255;

/// Reserved handle for the temporary capsule collider.
pub const CAPSULE: i32 = 254;

/// Maximum number of submodels a map may define (including world model 0).
pub(crate) const SUBMODEL_LIMIT: usize = 256;

/// One oriented plane in the BSP tree or on a brush side.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapPlane {
    pub normal: Vec3,
    pub dist: f32,
    pub plane_type: u8,
    pub sign_mask: u8,
}

/// Which side(s) of a splitting plane a bounding box lies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxSide {
    Front,
    Back,
    Both,
}

impl MapPlane {
    pub(crate) fn from_raw(normal: Vec3, dist: f32) -> Self {
        Self {
            normal,
            dist,
            plane_type: normal.positive_axis().unwrap_or(3),
            sign_mask: normal.sign_mask(),
        }
    }

    /// Classifies an axis-aligned box against this plane.
    pub(crate) fn box_side(&self, bounds: &Bounds) -> BoxSide {
        if self.plane_type < 3 {
            let axis = self.plane_type as usize;
            if self.dist <= bounds.mins[axis] {
                return BoxSide::Front;
            }
            if self.dist >= bounds.maxs[axis] {
                return BoxSide::Back;
            }
            return BoxSide::Both;
        }

        let mut d0 = 0.0_f32;
        let mut d1 = 0.0_f32;
        for axis in 0..3 {
            if ((self.sign_mask >> axis) & 1) == 0 {
                d0 += self.normal[axis] * bounds.maxs[axis];
                d1 += self.normal[axis] * bounds.mins[axis];
            } else {
                d0 += self.normal[axis] * bounds.mins[axis];
                d1 += self.normal[axis] * bounds.maxs[axis];
            }
        }

        match (d0 >= self.dist, d1 < self.dist) {
            (true, false) => BoxSide::Front,
            (false, true) => BoxSide::Back,
            _ => BoxSide::Both,
        }
    }

    pub(crate) fn point_distance(&self, point: Vec3) -> f32 {
        if self.plane_type < 3 {
            point[self.plane_type as usize] - self.dist
        } else {
            self.normal.dot(point) - self.dist
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Node {
    pub(crate) plane: usize,
    /// Non-negative: child node index. Negative: leaf `-1 - child`.
    pub(crate) children: [i32; 2],
}

#[derive(Clone, Debug)]
pub(crate) struct Leaf {
    pub(crate) cluster: i32,
    pub(crate) area: i32,
    pub(crate) brushes: Range<usize>,
    pub(crate) surfaces: Range<usize>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BrushSide {
    pub(crate) plane: usize,
    pub(crate) surface_flags: i32,
}

#[derive(Clone, Debug)]
pub(crate) struct Brush {
    pub(crate) contents: i32,
    pub(crate) bounds: Bounds,
    pub(crate) sides: Range<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct SubModel {
    pub(crate) bounds: Bounds,
    /// Contiguous range into `MapData::brushes` (empty for model 0).
    pub(crate) brushes: Range<usize>,
    /// Contiguous range into `MapData::patches` (empty for model 0).
    pub(crate) surfaces: Range<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct PatchSlot {
    pub(crate) contents: i32,
    pub(crate) surface_flags: i32,
    pub(crate) mesh: PatchMesh,
}

#[derive(Clone, Debug)]
pub(crate) struct Visibility {
    pub(crate) num_clusters: usize,
    pub(crate) row_bytes: usize,
    pub(crate) vised: bool,
    pub(crate) data: Vec<u8>,
}

impl Visibility {
    /// Where the row of `cluster` starts: an unvised map, or a cluster it
    /// does not have (a point in solid), reads the first row.
    fn row_start(&self, cluster: i32) -> usize {
        if !self.vised || cluster < 0 || (cluster as usize) >= self.num_clusters {
            return 0;
        }
        (cluster as usize) * self.row_bytes
    }

    pub(crate) fn pvs_row(&self, cluster: i32) -> &[u8] {
        &self.data[self.row_start(cluster)..]
    }

    /// Whether `target`'s bit is set in the row of `eye`. The index is not
    /// bounded by the row, as in the stock server: a target with no cluster
    /// (-1, in solid) reads the top bit of the byte before the row, which is
    /// the last byte of the previous row. Before the first row nothing is
    /// lit (C read memory that was not the map's).
    pub(crate) fn lit(&self, eye: i32, target: i32) -> bool {
        let at = self.row_start(eye) as isize + (target >> 3) as isize;
        usize::try_from(at)
            .ok()
            .and_then(|i| self.data.get(i))
            .is_some_and(|byte| byte & (1 << (target & 7)) != 0)
    }
}

/// Which temporary collider shape was selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TempShape {
    Box,
    Capsule,
}

impl TempShape {
    pub const fn handle(self) -> i32 {
        match self {
            Self::Box => BOX,
            Self::Capsule => CAPSULE,
        }
    }
}

/// Reusable 6-plane box collider backing `BOX` (and storing bounds for `CAPSULE`).
///
/// The negative-axis faces carry plane types 3, 4, 5 (`3 + axis`), matching
/// `CM_InitBoxHull` in the C engine.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TempBox {
    pub(crate) bounds: Bounds,
    pub(crate) planes: [MapPlane; 6],
}

impl TempBox {
    pub(crate) fn new() -> Self {
        Self {
            bounds: Bounds::default(),
            planes: [
                MapPlane {
                    normal: Vec3([1.0, 0.0, 0.0]),
                    dist: 0.0,
                    plane_type: 0,
                    sign_mask: 0,
                },
                MapPlane {
                    normal: Vec3([-1.0, 0.0, 0.0]),
                    dist: 0.0,
                    plane_type: 3,
                    sign_mask: 1,
                },
                MapPlane {
                    normal: Vec3([0.0, 1.0, 0.0]),
                    dist: 0.0,
                    plane_type: 1,
                    sign_mask: 0,
                },
                MapPlane {
                    normal: Vec3([0.0, -1.0, 0.0]),
                    dist: 0.0,
                    plane_type: 4,
                    sign_mask: 2,
                },
                MapPlane {
                    normal: Vec3([0.0, 0.0, 1.0]),
                    dist: 0.0,
                    plane_type: 2,
                    sign_mask: 0,
                },
                MapPlane {
                    normal: Vec3([0.0, 0.0, -1.0]),
                    dist: 0.0,
                    plane_type: 5,
                    sign_mask: 4,
                },
            ],
        }
    }

    pub(crate) fn from_bounds(bounds: Bounds) -> Self {
        let mut temp = Self::new();
        temp.update(bounds, false);
        temp
    }

    /// Updates bounds (and planes unless `as_capsule` is true).
    pub(crate) fn update(&mut self, bounds: Bounds, as_capsule: bool) -> TempShape {
        self.bounds = bounds;
        if as_capsule {
            return TempShape::Capsule;
        }
        self.planes[0].dist = bounds.maxs[0];
        self.planes[1].dist = -bounds.mins[0];
        self.planes[2].dist = bounds.maxs[1];
        self.planes[3].dist = -bounds.mins[1];
        self.planes[4].dist = bounds.maxs[2];
        self.planes[5].dist = -bounds.mins[2];
        TempShape::Box
    }
}

/// All collision geometry parsed from one BSP file.
pub(crate) struct MapData {
    pub(crate) planes: Vec<MapPlane>,
    pub(crate) nodes: Vec<Node>,
    pub(crate) leaves: Vec<Leaf>,
    pub(crate) leaf_brushes: Vec<usize>,
    pub(crate) leaf_surfaces: Vec<usize>,
    pub(crate) brush_sides: Vec<BrushSide>,
    pub(crate) brushes: Vec<Brush>,
    pub(crate) submodels: Vec<SubModel>,
    pub(crate) patches: Vec<Option<PatchSlot>>,
    pub(crate) visibility: Visibility,
    pub(crate) entity_text: Vec<u8>,
    pub(crate) num_areas: usize,
    pub(crate) max_patch_planes: usize,
}
