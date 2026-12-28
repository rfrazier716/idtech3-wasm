//! Entity sectors: where the server files each linked entity, and which
//! entities a box query finds.
//!
//! The rules, as the stock server keeps them (`SV_ClearWorld`, the sector
//! walk in `SV_LinkEntity`, `SV_UnlinkEntity` and `SV_AreaEntities` in
//! `sv_world.c` are the reference):
//!
//! - the world box is halved four times, each time across its longer
//!   horizontal side (y on a tie), giving 31 sectors;
//! - an entity is filed in the deepest sector whose split its box does not
//!   cross; filing again first takes it out of where it was;
//! - a query walks the sectors from the top, upper half before lower half,
//!   and within a sector lists the most recently filed entity first;
//! - membership is decided by the entity's box as it is *at query time*
//!   (the game may move a box without filing it again), not when filed;
//! - a query that fills its list stops in the sector it is in, counts one
//!   overflow there and skips the halves below it; sibling halves still
//!   pending are walked, where the next match overflows again.
use alloc::vec::Vec;

/// How many times the world box is halved.
pub const SECTOR_DEPTH: u32 = 4;

/// An axis-aligned box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
}

impl Bounds {
    /// Whether the two boxes overlap, touching faces included. Written as
    /// "not apart" so that a NaN edge never keeps an entity out.
    fn meets(&self, other: &Bounds) -> bool {
        !(0..3).any(|i| self.mins[i] > other.maxs[i] || self.maxs[i] < other.mins[i])
    }
}

/// A split across one horizontal axis; the halves are the indices of the
/// sectors above and below `at`.
#[derive(Clone, Copy, Debug)]
struct Split {
    axis: usize,
    at: f32,
    above: usize,
    below: usize,
}

#[derive(Debug, Default)]
struct Sector {
    split: Option<Split>,
    /// Entity numbers, oldest filing first.
    residents: Vec<u16>,
}

/// The sector index of one map.
#[derive(Debug, Default)]
pub struct Sectors {
    sectors: Vec<Sector>,
    /// Per entity number, the sector it is filed in.
    filed: Vec<Option<u8>>,
}

/// What a query found.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// Entity numbers, in walk order.
    pub numbers: Vec<u16>,
    /// How many times a full list turned a match away (the stock server
    /// prints `SV_AreaEntities: MAXCOUNT` for each).
    pub overflows: u32,
}

impl Sectors {
    /// Builds the empty index of a world box.
    pub fn new(world: Bounds) -> Self {
        let mut index = Sectors::default();
        index.reset(world);
        index
    }

    /// Forgets every entity and rebuilds the sectors for a new world box.
    pub fn reset(&mut self, world: Bounds) {
        self.sectors.clear();
        self.filed.clear();
        self.split(world, 0);
    }

    fn split(&mut self, region: Bounds, depth: u32) -> usize {
        let here = self.sectors.len();
        self.sectors.push(Sector::default());
        if depth == SECTOR_DEPTH {
            return here;
        }
        let size = |i: usize| region.maxs[i] - region.mins[i];
        let axis = if size(0) > size(1) { 0 } else { 1 };
        let at = 0.5 * (region.maxs[axis] + region.mins[axis]);
        let (mut upper, mut lower) = (region, region);
        upper.mins[axis] = at;
        lower.maxs[axis] = at;
        let above = self.split(upper, depth + 1);
        let below = self.split(lower, depth + 1);
        self.sectors[here].split = Some(Split {
            axis,
            at,
            above,
            below,
        });
        here
    }

    /// Files entity `number` with box `bounds`, taking it out of any sector
    /// it was in first. Does nothing before the index has a world.
    pub fn file(&mut self, number: u16, bounds: &Bounds) {
        self.unfile(number);
        if self.sectors.is_empty() {
            return;
        }
        let mut here = 0;
        while let Some(split) = self.sectors[here].split {
            if bounds.mins[split.axis] > split.at {
                here = split.above;
            } else if bounds.maxs[split.axis] < split.at {
                here = split.below;
            } else {
                break;
            }
        }
        self.sectors[here].residents.push(number);
        let slot = usize::from(number);
        if self.filed.len() <= slot {
            self.filed.resize(slot + 1, None);
        }
        // At most 31 sectors, so the index always fits.
        self.filed[slot] = Some(here as u8);
    }

    /// Takes entity `number` out of its sector; whether it was filed.
    pub fn unfile(&mut self, number: u16) -> bool {
        let Some(here) = self
            .filed
            .get_mut(usize::from(number))
            .and_then(Option::take)
        else {
            return false;
        };
        let residents = &mut self.sectors[usize::from(here)].residents;
        if let Some(at) = residents.iter().position(|&n| n == number) {
            residents.remove(at);
        }
        true
    }

    /// How many entities sector `index` holds (0 past the last sector).
    pub fn count(&self, index: usize) -> usize {
        self.sectors.get(index).map_or(0, |s| s.residents.len())
    }

    /// Lists up to `limit` filed entities whose current box, as `bounds_of`
    /// reads it, meets `query`.
    pub fn find(
        &self,
        query: &Bounds,
        limit: usize,
        bounds_of: impl Fn(u16) -> Bounds,
        found: &mut Found,
    ) {
        found.numbers.clear();
        found.overflows = 0;
        if self.sectors.is_empty() {
            return;
        }
        // The walk is depth first over a tree SECTOR_DEPTH deep, and each
        // step leaves at most one sibling waiting: a fixed stack never
        // grows, so a query allocates nothing.
        let mut pending = [0usize; SECTOR_DEPTH as usize + 2];
        let mut waiting = 1;
        while waiting > 0 {
            waiting -= 1;
            let here = pending[waiting];
            let sector = &self.sectors[here];
            let mut full = false;
            for &number in sector.residents.iter().rev() {
                if !bounds_of(number).meets(query) {
                    continue;
                }
                if found.numbers.len() == limit {
                    found.overflows += 1;
                    full = true;
                    break;
                }
                found.numbers.push(number);
            }
            if full {
                // The halves below a sector that overflowed are not walked.
                continue;
            }
            if let Some(split) = sector.split {
                // Pushed in reverse: the upper half is walked first.
                if query.mins[split.axis] < split.at {
                    pending[waiting] = split.below;
                    waiting += 1;
                }
                if query.maxs[split.axis] > split.at {
                    pending[waiting] = split.above;
                    waiting += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn a_nan_edge_never_keeps_an_entity_out() {
        let mut index = world();
        let odd = Bounds {
            mins: [f32::NAN, -1.0, -1.0],
            maxs: [1.0, 1.0, 1.0],
        };
        index.file(9, &odd);
        assert_eq!(
            find_all(&index, &cube(-2.0, 2.0), &[(9, odd)], 4).numbers,
            vec![9]
        );
    }

    fn cube(lo: f32, hi: f32) -> Bounds {
        Bounds {
            mins: [lo; 3],
            maxs: [hi; 3],
        }
    }

    fn at(x: f32, y: f32) -> Bounds {
        Bounds {
            mins: [x - 1.0, y - 1.0, -1.0],
            maxs: [x + 1.0, y + 1.0, 1.0],
        }
    }

    fn world() -> Sectors {
        // Wider in x than in y: the first split is across x at 0.
        Sectors::new(Bounds {
            mins: [-1024.0, -512.0, -64.0],
            maxs: [1024.0, 512.0, 64.0],
        })
    }

    fn find_all(index: &Sectors, query: &Bounds, boxes: &[(u16, Bounds)], limit: usize) -> Found {
        let mut found = Found::default();
        index.find(
            query,
            limit,
            |n| boxes.iter().find(|(m, _)| *m == n).unwrap().1,
            &mut found,
        );
        found
    }

    #[test]
    fn four_halvings_make_31_sectors_split_on_the_longer_side() {
        let index = world();
        assert_eq!(index.sectors.len(), 31);
        let root = index.sectors[0].split.unwrap();
        assert_eq!(
            (root.axis, root.at, root.above, root.below),
            (0, 0.0, 1, 16)
        );
        // The upper x half is 1024 by 1024: a tie goes to y.
        let next = index.sectors[1].split.unwrap();
        assert_eq!((next.axis, next.at), (1, 0.0));
        assert!(index.sectors[30].split.is_none());
        assert_eq!(index.count(63), 0);
    }

    #[test]
    fn a_box_crossing_a_split_stays_above_it() {
        let mut index = world();
        index.file(7, &at(0.0, 300.0));
        assert_eq!(index.count(0), 1);
        index.file(8, &at(900.0, 300.0));
        assert_eq!(index.count(0), 1);
        // Filing again moves the entity rather than duplicating it.
        index.file(7, &at(900.0, 300.0));
        assert_eq!(index.count(0), 0);
        assert!(index.unfile(7));
        assert!(!index.unfile(7));
        assert!(!index.unfile(500));
    }

    #[test]
    fn newest_first_then_upper_half_before_lower() {
        let mut index = world();
        let boxes = [
            (1, at(-500.0, 0.0)),
            (2, at(0.0, 0.0)),
            (3, at(500.0, 100.0)),
            (4, at(0.0, 10.0)),
        ];
        for (n, b) in &boxes {
            index.file(*n, b);
        }
        let found = find_all(&index, &cube(-2000.0, 2000.0), &boxes, 64);
        assert_eq!(found.numbers, vec![4, 2, 3, 1]);
        assert_eq!(found.overflows, 0);
        // A query only below the root split never visits the upper half.
        let low = Bounds {
            mins: [-600.0, -600.0, -10.0],
            maxs: [-400.0, 600.0, 10.0],
        };
        assert_eq!(find_all(&index, &low, &boxes, 64).numbers, vec![1]);
    }

    #[test]
    fn membership_uses_the_box_at_query_time() {
        let mut index = world();
        index.file(5, &at(-500.0, 0.0));
        let moved = [(5, at(-100.0, 0.0))];
        let near_old = Bounds {
            mins: [-510.0, -10.0, -10.0],
            maxs: [-490.0, 10.0, 10.0],
        };
        assert!(find_all(&index, &near_old, &moved, 8).numbers.is_empty());
        let near_new = Bounds {
            mins: [-110.0, -10.0, -10.0],
            maxs: [-90.0, 10.0, 10.0],
        };
        assert_eq!(find_all(&index, &near_new, &moved, 8).numbers, vec![5]);
        // Touching faces count.
        let touching = Bounds {
            mins: [-99.0, 1.0, 1.0],
            maxs: [-50.0, 50.0, 50.0],
        };
        assert_eq!(find_all(&index, &touching, &moved, 8).numbers, vec![5]);
    }

    #[test]
    fn a_full_list_overflows_once_per_sector_and_keeps_walking() {
        let mut index = world();
        let boxes = [
            (1, at(0.0, 0.0)),
            (2, at(0.0, 5.0)),
            (3, at(0.0, 9.0)),
            (4, at(500.0, 300.0)),
            (5, at(-500.0, 300.0)),
        ];
        for (n, b) in &boxes {
            index.file(*n, b);
        }
        // Overflowing at the root skips everything below it.
        let found = find_all(&index, &cube(-2000.0, 2000.0), &boxes, 2);
        assert_eq!(found.numbers, vec![3, 2]);
        assert_eq!(found.overflows, 1);
        assert_eq!(
            find_all(&index, &cube(-2000.0, 2000.0), &boxes, 0).overflows,
            1
        );
        // Without root residents, a full list overflows in the upper x half
        // and in the lower one: the sibling is still walked.
        index.unfile(1);
        index.unfile(2);
        index.unfile(3);
        let found = find_all(&index, &cube(-2000.0, 2000.0), &boxes, 0);
        assert_eq!(found.overflows, 2);
        let found = find_all(&index, &cube(-2000.0, 2000.0), &boxes, 1);
        assert_eq!((found.numbers, found.overflows), (vec![4], 1));
    }

    #[test]
    fn reset_forgets_every_entity() {
        let mut index = world();
        index.file(3, &at(0.0, 0.0));
        index.reset(cube(-10.0, 10.0));
        assert!(!index.unfile(3));
        assert_eq!(index.count(0), 0);
        let empty = Sectors::default();
        assert!(
            find_all(&empty, &cube(-1.0, 1.0), &[], 4)
                .numbers
                .is_empty()
        );
    }
}
