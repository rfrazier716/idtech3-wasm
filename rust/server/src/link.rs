//! Entity linking: what the server records about an entity when the game
//! links it (`trap_LinkEntity`): the size clients predict with, the box it
//! occupies in the world, and the areas and clusters that box touches.
//!
//! The game owns the entity; this only answers from its fields, and the
//! caller writes the answers back.
use collision::{Space, Vec3, square_root};

/// How many leaves one entity's box may name (`MAX_TOTAL_ENT_LEAFS`).
pub const MAX_LEAVES: usize = 128;
/// How many clusters are kept by number (`MAX_ENT_CLUSTERS`).
pub const KEPT_CLUSTERS: usize = 16;

const CONTENTS_SOLID: i32 = 1;
const CONTENTS_BODY: i32 = 0x2000000;
/// What `solid` reads for a brush entity; a box never encodes to it.
pub const SOLID_BMODEL: i32 = 0xffffff;

/// The fields of a game entity that decide where it lives.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub brush: bool,
    pub contents: i32,
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub origin: [f32; 3],
    pub angles: [f32; 3],
}

/// Size and box of a linked entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// What entity state carries for client prediction.
    pub solid: i32,
    pub absmin: [f32; 3],
    pub absmax: [f32; 3],
}

/// Where an entity's box sits in the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Home {
    /// Leaves the box touches; none means outside the world.
    pub leaves: usize,
    /// First and second area touched, -1 for none.
    pub areas: [i32; 2],
    /// Times a third distinct area turned up (the game should never do it).
    pub crowded: u32,
    pub clusters: [i32; KEPT_CLUSTERS],
    pub cluster_count: usize,
    /// The cluster of the last leaf, when the list above was cut short.
    pub last_cluster: i32,
}

impl Home {
    const NOWHERE: Home = Home {
        leaves: 0,
        areas: [-1, -1],
        crowded: 0,
        clusters: [0; KEPT_CLUSTERS],
        cluster_count: 0,
        last_cluster: 0,
    };
}

/// A brush entity that turns is boxed by the sphere around its bounds.
fn radius(mins: [f32; 3], maxs: [f32; 3]) -> f32 {
    // `a > b ? a : b`, so a NaN bound loses to the other one
    let far = |i: usize| {
        let (a, b) = (mins[i].abs(), maxs[i].abs());
        if a > b { a } else { b }
    };
    let c = [far(0), far(1), far(2)];
    square_root(c[0] * c[0] + c[1] * c[1] + c[2] * c[2])
}

/// Truncates like the stock `int i = float`, then clamps into one byte.
fn byte(value: f32) -> i32 {
    (value as i32).clamp(1, 255)
}

pub fn place(body: &Body) -> Placement {
    let solid = if body.brush {
        SOLID_BMODEL
    } else if body.contents & (CONTENTS_SOLID | CONTENTS_BODY) != 0 {
        // x and y are taken as symmetric; z is not, and may be negative
        let (i, j, k) = (
            byte(body.maxs[0]),
            byte(-body.mins[2]),
            byte(body.maxs[2] + 32.0),
        );
        (k << 16) | (j << 8) | i
    } else {
        0
    };
    // any turn at all, NaN included, but not negative zero
    let turned = body.angles.iter().any(|&a| a != 0.0);
    let (mut absmin, mut absmax) = if body.brush && turned {
        let r = radius(body.mins, body.maxs);
        (
            core::array::from_fn(|i| body.origin[i] - r),
            core::array::from_fn(|i| body.origin[i] + r),
        )
    } else {
        (
            core::array::from_fn(|i| body.origin[i] + body.mins[i]),
            core::array::from_fn(|i| body.origin[i] + body.maxs[i]),
        )
    };
    // clipping stops an epsilon short of an edge, so boxes that nearly
    // touch must still be tested
    for i in 0..3 {
        absmin[i] -= 1.0;
        absmax[i] += 1.0;
    }
    Placement {
        solid,
        absmin,
        absmax,
    }
}

/// Areas and clusters under `placement`'s box in the loaded map.
pub fn home(space: &Space, placement: &Placement) -> Home {
    let mut leaves = [0usize; MAX_LEAVES];
    let bounds = collision::Bounds {
        mins: Vec3(placement.absmin),
        maxs: Vec3(placement.absmax),
    };
    let touched = space.leaves_in_box(bounds, &mut leaves);
    settle(
        &leaves[..touched.count.min(MAX_LEAVES)],
        touched.last_leaf,
        |leaf| space.area_of_leaf(leaf as i32).unwrap_or(-1),
        |leaf| space.cluster_of_leaf(leaf as i32).unwrap_or(-1),
    )
}

/// The map-independent part of `home`: reads areas and clusters off a list
/// of touched leaves.
pub fn settle(
    leaves: &[usize],
    last_leaf: usize,
    area_of: impl Fn(usize) -> i32,
    cluster_of: impl Fn(usize) -> i32,
) -> Home {
    if leaves.is_empty() {
        return Home::NOWHERE;
    }
    let mut home = Home {
        leaves: leaves.len(),
        ..Home::NOWHERE
    };
    // a door may straggle two areas; a third is only noted
    for &leaf in leaves {
        let area = area_of(leaf);
        if area == -1 {
            continue;
        }
        if home.areas[0] != -1 && home.areas[0] != area {
            if home.areas[1] != -1 && home.areas[1] != area {
                home.crowded += 1;
            }
            home.areas[1] = area;
        } else {
            home.areas[0] = area;
        }
    }
    let mut cut = false;
    for &leaf in leaves {
        let cluster = cluster_of(leaf);
        if cluster != -1 {
            home.clusters[home.cluster_count] = cluster;
            home.cluster_count += 1;
            if home.cluster_count == KEPT_CLUSTERS {
                cut = true;
                break;
            }
        }
    }
    if cut {
        home.last_cluster = cluster_of(last_leaf);
    }
    home
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> Body {
        Body {
            brush: false,
            contents: CONTENTS_BODY,
            mins: [-15.0, -15.0, -24.0],
            maxs: [15.0, 15.0, 32.0],
            origin: [100.0, 200.0, 300.0],
            angles: [0.0; 3],
        }
    }

    #[test]
    fn a_player_box_encodes_its_size_and_grows_a_unit_each_way() {
        let f = place(&body());
        assert_eq!(f.solid, (64 << 16) | (24 << 8) | 15);
        assert_eq!(f.absmin, [84.0, 184.0, 275.0]);
        assert_eq!(f.absmax, [116.0, 216.0, 333.0]);
    }

    #[test]
    fn sizes_are_cut_to_a_byte_and_never_zero() {
        let mut b = body();
        b.maxs = [0.5, 0.0, -100.0];
        b.mins[2] = 900.0;
        assert_eq!(place(&b).solid, (1 << 16) | (1 << 8) | 1);
        b.maxs = [1000.0, 0.0, 300.0];
        b.mins[2] = -1000.0;
        assert_eq!(place(&b).solid, (255 << 16) | (255 << 8) | 255);
    }

    #[test]
    fn a_box_that_is_neither_solid_nor_body_encodes_nothing() {
        let mut b = body();
        b.contents = 0x40000; // trigger-like
        assert_eq!(place(&b).solid, 0);
        b.contents = CONTENTS_SOLID;
        assert_ne!(place(&b).solid, 0);
    }

    #[test]
    fn a_brush_entity_is_a_bmodel_and_only_a_turned_one_is_a_sphere() {
        let mut b = body();
        b.brush = true;
        b.mins = [-3.0, -4.0, 0.0];
        b.maxs = [3.0, 4.0, 12.0];
        let still = place(&b);
        assert_eq!(still.solid, SOLID_BMODEL);
        assert_eq!(still.absmin, [96.0, 195.0, 299.0]);
        b.angles = [0.0, 90.0, 0.0];
        let turned = place(&b);
        // corner (3, 4, 12): sqrt(9 + 16 + 144) = 13
        assert_eq!(turned.absmin, [86.0, 186.0, 286.0]);
        assert_eq!(turned.absmax, [114.0, 214.0, 314.0]);
        b.angles = [-0.0, 0.0, 0.0];
        assert_eq!(place(&b), still);
        b.angles = [f32::NAN, 0.0, 0.0];
        assert_ne!(place(&b), still);
    }

    #[test]
    fn a_turned_non_brush_keeps_its_box() {
        let mut b = body();
        b.angles = [0.0, 45.0, 0.0];
        assert_eq!(place(&b).absmin, [84.0, 184.0, 275.0]);
    }

    fn areas(table: &[i32]) -> Home {
        let leaves: [usize; 8] = core::array::from_fn(|i| i);
        settle(&leaves[..table.len()], 0, |l| table[l], |l| l as i32)
    }

    #[test]
    fn no_leaves_is_outside_the_world() {
        let h = settle(&[], 0, |_| 3, |_| 4);
        assert_eq!(h, Home::NOWHERE);
        assert_eq!(h.areas, [-1, -1]);
    }

    #[test]
    fn two_areas_fill_both_slots_and_a_third_is_counted() {
        assert_eq!(areas(&[2, 2, -1]).areas, [2, -1]);
        assert_eq!(areas(&[2, 5, 2]).areas, [2, 5]);
        let h = areas(&[2, 5, 7]);
        assert_eq!((h.areas, h.crowded), ([2, 7], 1));
        // 7 then 5: each is a stranger to the second slot
        assert_eq!(areas(&[2, 5, 7, 5]).crowded, 2);
    }

    #[test]
    fn clusters_skip_solid_leaves_and_cut_off_after_sixteen() {
        let leaves: [usize; 40] = core::array::from_fn(|i| i);
        let h = settle(
            &leaves,
            39,
            |_| 0,
            |l| if l % 2 == 0 { -1 } else { l as i32 },
        );
        assert_eq!(h.cluster_count, 16);
        assert_eq!(h.clusters[15], 31);
        assert_eq!(h.last_cluster, 39);
        // exactly sixteen on the last leaf still reads the last one
        let few: [usize; 16] = core::array::from_fn(|i| i);
        let h = settle(&few, 15, |_| 0, |l| l as i32 + 100);
        assert_eq!((h.cluster_count, h.last_cluster), (16, 115));
        let h = settle(&few[..15], 14, |_| 0, |l| l as i32 + 100);
        assert_eq!((h.cluster_count, h.last_cluster), (15, 0));
    }
}
