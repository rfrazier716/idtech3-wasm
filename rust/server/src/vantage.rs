//! Whether the game may see one point from another: `trap_InPVS`,
//! `trap_InPVSIgnorePortals`, and botlib's `inPVS` import. The stock
//! server's answers (`SV_inPVS`, `SV_inPVSIgnorePortals` in `sv_game.c`) are
//! the reference.
//!
//! - Each point stands in the leaf the collision tree puts it in, so in that
//!   leaf's cluster and area. A point in solid has neither.
//! - The target's cluster must be lit in the eye's row of the potentially
//!   visible set. An eye in solid reads the first row; a target in solid
//!   reads the byte before the eye's row (see `Space::cluster_lit`).
//! - Only when the row admits the target, and only if doors count, the two
//!   areas must be joined through open area portals (or `cm_noAreas` on).
//!   A point in solid has no area, so with doors counted it sees nothing and
//!   is seen by nothing.

use collision::{AreaError, Space, Vec3};

/// Whether closed area portals (doors) block the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doors {
    Block,
    Ignored,
}

/// The answer, with the tree lookups it took (the collision counters count
/// them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glance {
    pub seen: bool,
    pub lookups: u32,
}

/// Why there is no answer; the C host raises the stock error for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blind {
    /// No map is loaded, so no leaf has a cluster.
    NoMap,
    /// A leaf names an area the map does not have.
    AreaOutOfRange,
}

impl From<AreaError> for Blind {
    fn from(_: AreaError) -> Self {
        Blind::AreaOutOfRange
    }
}

/// The cluster and area a point stands in, and the tree lookups it took
/// to find them.
struct Stand {
    cluster: i32,
    area: i32,
    lookups: u32,
}

fn stand(space: &Space, point: Vec3) -> Result<Stand, Blind> {
    let (leaf, effort) = space.point_leaf(point);
    let leaf = leaf as i32;
    match (space.cluster_of_leaf(leaf), space.area_of_leaf(leaf)) {
        (Ok(cluster), Ok(area)) => Ok(Stand {
            cluster,
            area,
            lookups: effort.point_lookups,
        }),
        _ => Err(Blind::NoMap),
    }
}

/// Whether `target` may be seen from `eye`.
pub fn glance(
    space: &Space,
    eye: Vec3,
    target: Vec3,
    doors: Doors,
    no_areas: bool,
) -> Result<Glance, Blind> {
    let from = stand(space, eye)?;
    let to = stand(space, target)?;
    let lit = space
        .cluster_lit(from.cluster, to.cluster)
        .ok_or(Blind::NoMap)?;
    let seen = lit
        && match doors {
            Doors::Ignored => true,
            Doors::Block => space.are_areas_joined(from.area, to.area, no_areas)?,
        };
    Ok(Glance {
        seen,
        lookups: from.lookups + to.lookups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use collision::Scratch;

    /// Splits on x = 0, 128 and 256 into four leaves, left to right: one in
    /// solid (no cluster, no area), then clusters 0, 1, 2 in areas 0, 1, 1.
    /// `rows` is the visibility lump's data, one byte per cluster; empty
    /// means the map was never vised.
    fn map(rows: &[u8]) -> Space {
        let mut lumps: [Vec<u8>; 17] = core::array::from_fn(|_| Vec::new());
        lumps[0] = b"{\"classname\" \"worldspawn\"}\n\0".to_vec();
        lumps[1].extend_from_slice(&[0u8; 64]);
        lumps[1].extend_from_slice(&0_i32.to_le_bytes());
        lumps[1].extend_from_slice(&1_i32.to_le_bytes());
        for dist in [128.0_f32, 0.0, 256.0] {
            for f in [1.0_f32, 0.0, 0.0, dist] {
                lumps[2].extend_from_slice(&f.to_le_bytes());
            }
        }
        // node 0: x = 128, back to node 1, front to node 2
        // node 1: x = 0, back to the solid leaf, front to leaf 1
        // node 2: x = 256, back to leaf 2, front to leaf 3
        for (plane, front, back) in [(0_i32, 2_i32, 1_i32), (1, -2, -1), (2, -4, -3)] {
            for v in [plane, front, back] {
                lumps[3].extend_from_slice(&v.to_le_bytes());
            }
            lumps[3].extend_from_slice(&[0u8; 24]);
        }
        for (cluster, area) in [(-1_i32, -1_i32), (0, 0), (1, 1), (2, 1)] {
            lumps[4].extend_from_slice(&cluster.to_le_bytes());
            lumps[4].extend_from_slice(&area.to_le_bytes());
            lumps[4].extend_from_slice(&[0u8; 40]);
        }
        for f in [-4096.0_f32, -4096.0, -4096.0, 4096.0, 4096.0, 4096.0] {
            lumps[7].extend_from_slice(&f.to_le_bytes());
        }
        lumps[7].extend_from_slice(&[0u8; 16]);
        if !rows.is_empty() {
            lumps[16].extend_from_slice(&(rows.len() as i32).to_le_bytes());
            lumps[16].extend_from_slice(&1_i32.to_le_bytes());
            lumps[16].extend_from_slice(rows);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"IBSP");
        out.extend_from_slice(&46_i32.to_le_bytes());
        let mut offset = 8 + 17 * 8;
        for lump in &lumps {
            out.extend_from_slice(&(offset as i32).to_le_bytes());
            out.extend_from_slice(&(lump.len() as i32).to_le_bytes());
            offset += lump.len();
        }
        for lump in &lumps {
            out.extend_from_slice(lump);
        }
        let mut space = Space::default();
        space.load(&out, &mut Scratch::default()).unwrap();
        space
    }

    const SOLID: Vec3 = Vec3([-64.0, 0.0, 0.0]);
    const C0: Vec3 = Vec3([64.0, 0.0, 0.0]);
    const C1: Vec3 = Vec3([192.0, 0.0, 0.0]);
    const C2: Vec3 = Vec3([320.0, 0.0, 0.0]);

    fn sees(space: &Space, eye: Vec3, target: Vec3, doors: Doors) -> bool {
        glance(space, eye, target, doors, false).unwrap().seen
    }

    #[test]
    fn the_eye_row_decides_and_is_not_symmetric() {
        // cluster 0 sees 0 and 1, cluster 1 sees only 1, cluster 2 sees all
        let s = map(&[0b011, 0b010, 0b111]);
        assert!(!sees(&s, C1, C2, Doors::Ignored));
        assert!(sees(&s, C2, C1, Doors::Ignored));
        assert!(sees(&s, C0, C1, Doors::Ignored));
        assert!(!sees(&s, C1, C0, Doors::Ignored));
        let g = glance(&s, C0, C1, Doors::Ignored, false).unwrap();
        assert_eq!(g.lookups, 2);
    }

    #[test]
    fn closed_doors_block_only_when_they_count() {
        let mut s = map(&[0b111, 0b111, 0b111]);
        assert!(!sees(&s, C0, C1, Doors::Block));
        assert!(sees(&s, C0, C1, Doors::Ignored));
        assert!(glance(&s, C0, C1, Doors::Block, true).unwrap().seen);
        // same area, no door between
        assert!(sees(&s, C1, C2, Doors::Block));
        s.set_area_portal(0, 1, true).unwrap();
        assert!(sees(&s, C0, C1, Doors::Block));
    }

    #[test]
    fn an_eye_in_solid_reads_the_first_row() {
        let s = map(&[0b100, 0b000, 0b000]);
        assert!(sees(&s, SOLID, C2, Doors::Ignored));
        assert!(!sees(&s, SOLID, C1, Doors::Ignored));
        // no area in solid: doors counted, nothing is seen
        assert!(!sees(&s, SOLID, C2, Doors::Block));
        assert!(glance(&s, SOLID, C2, Doors::Block, true).unwrap().seen);
    }

    #[test]
    fn a_target_in_solid_reads_the_top_bit_of_the_previous_row() {
        let s = map(&[0x80, 0x00, 0x7f]);
        // row of cluster 1 is preceded by row 0 (0x80): seen
        assert!(sees(&s, C1, SOLID, Doors::Ignored));
        // row of cluster 2 is preceded by row 1 (0x00): not seen
        assert!(!sees(&s, C2, SOLID, Doors::Ignored));
        // nothing precedes the first row
        assert!(!sees(&s, C0, SOLID, Doors::Ignored));
        assert!(!sees(&s, C1, SOLID, Doors::Block));
    }

    #[test]
    fn an_unvised_map_sees_every_cluster() {
        let s = map(&[]);
        assert!(sees(&s, C0, C2, Doors::Ignored));
        assert!(sees(&s, C2, C0, Doors::Ignored));
        assert!(!sees(&s, C0, SOLID, Doors::Ignored));
    }

    #[test]
    fn no_map_gives_no_answer() {
        let s = Space::default();
        assert_eq!(glance(&s, C0, C1, Doors::Ignored, false), Err(Blind::NoMap));
    }
}
