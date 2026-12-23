//! Snapshot selection: from a client's eye, which entities go into its
//! snapshot and which areas it is told it can see.
//!
//! The rules, as the stock server keeps them (`SV_AddEntitiesVisibleFromPoint`
//! in `sv_snapshot.c` is the reference):
//!
//! - hidden entities never go; audience filters (one client, all but one, a
//!   mask of clients) are applied next, and a mask with a client number of
//!   32 or more is a refusal;
//! - broadcast entities always go and never open their portal view;
//! - others go when an area they touch is joined to the eye's area and a
//!   cluster they touch is in the eye's potentially visible set;
//! - a portal entity that goes also adds everything seen from its camera,
//!   unless it has a range and the eye is farther than that;
//! - an entity is picked once, the viewer's own entity never, and past the
//!   limit picks are silently dropped (traversal order decides which), but a
//!   dropped portal still opens its view and its areas;
//! - the final list is in entity number order, and the area bits are
//!   inverted into the mask the renderer wants.

use alloc::vec::Vec;

use collision::{AreaError, Space, Vec3};

/// Clusters linking found an entity in; past the listed ones it only keeps
/// the highest cluster touched.
pub const LISTED_CLUSTERS: usize = 16;

/// Which clients an entity is meant for. The three filters may be combined;
/// each one that is set must admit the client.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Audience {
    /// Only the client numbered `value`.
    pub only: bool,
    /// Everyone but the client numbered `value`.
    pub all_but: bool,
    /// Clients whose bit is set in `value`.
    pub mask: bool,
    pub value: i32,
}

impl Audience {
    fn admits(&self, client: i32) -> Result<bool, Refusal> {
        if self.only && self.value != client {
            return Ok(false);
        }
        if self.all_but && self.value == client {
            return Ok(false);
        }
        if self.mask {
            if client >= 32 {
                return Err(Refusal::MaskedClientOver31);
            }
            return Ok(self.value & (1 << client) != 0);
        }
        Ok(true)
    }
}

/// Where an entity touches the map, as linking left it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Footprint {
    /// The area it is in, and a second one when it straddles two (else -1).
    pub areas: [i32; 2],
    pub clusters: [i32; LISTED_CLUSTERS],
    pub cluster_count: usize,
    /// The highest cluster touched when there were more than could be
    /// listed, else 0.
    pub last_cluster: i32,
}

impl Footprint {
    fn in_sight(&self, row: &[u8]) -> bool {
        let lit = |cluster: i32| {
            usize::try_from(cluster)
                .ok()
                .and_then(|c| row.get(c >> 3).map(|byte| byte & (1 << (c & 7)) != 0))
                .unwrap_or(false)
        };
        let listed = &self.clusters[..self.cluster_count.min(LISTED_CLUSTERS)];
        let Some(&from) = listed.last() else {
            return false;
        };
        if listed.iter().any(|&c| lit(c)) {
            return true;
        }
        if self.last_cluster == 0 {
            return false;
        }
        // Quirk: the unlisted range is searched from the last listed cluster
        // and counts as hidden only when the first lit cluster is the last
        // one; with nothing lit at all the entity is sent.
        (from..=self.last_cluster).find(|&c| lit(c)) != Some(self.last_cluster)
    }
}

/// A portal entity's second view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Portal {
    /// Where the portal surface stands.
    pub at: Vec3,
    /// Where its camera looks from.
    pub camera: Vec3,
    /// Beyond this distance from the eye the view is not added; 0 for none.
    pub range: i32,
}

impl Portal {
    fn reaches(&self, eye: Vec3) -> bool {
        if self.range == 0 {
            return true;
        }
        let d = [
            self.at.0[0] - eye.0[0],
            self.at.0[1] - eye.0[1],
            self.at.0[2] - eye.0[2],
        ];
        let range = self.range as f32;
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= range * range
    }
}

/// A linked entity the server may send.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entity {
    pub number: u16,
    /// Never sent to anyone.
    pub hidden: bool,
    /// Sent to everyone its audience admits, wherever they are.
    pub broadcast: bool,
    pub audience: Audience,
    pub footprint: Footprint,
    pub portal: Option<Portal>,
}

/// The client a snapshot is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewer {
    pub eye: Vec3,
    pub client: i32,
}

/// Why no snapshot could be chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// An entity sent by client mask met a client numbered 32 or more.
    MaskedClientOver31,
    /// An entity names an area the map does not have.
    AreaOutOfRange,
    /// The eye is in no leaf of the map (no map loaded).
    BadLeaf,
}

impl From<AreaError> for Refusal {
    fn from(_: AreaError) -> Self {
        Refusal::AreaOutOfRange
    }
}

/// What a snapshot holds.
#[derive(Debug, PartialEq)]
pub struct Picked<'a> {
    /// Entity numbers, ascending.
    pub numbers: &'a [u16],
    /// Bytes of the area mask the map uses.
    pub area_bytes: usize,
    /// Points looked up in the map, for the collision statistics.
    pub point_lookups: u32,
}

/// Chooses snapshots; keeps its buffers from one to the next.
#[derive(Default)]
pub struct Picker {
    seen: Vec<bool>,
    picked: Vec<u16>,
}

struct Walk<'a> {
    space: &'a Space,
    no_areas: bool,
    client: i32,
    entities: &'a [Entity],
    limit: usize,
    mask: &'a mut [u8],
    area_bytes: usize,
    point_lookups: u32,
}

impl Picker {
    pub fn new() -> Self {
        Self::default()
    }

    /// The snapshot `viewer` gets of `entities` (linked ones, ascending by
    /// number), at most `limit` of them. `mask` receives the inverted area
    /// bits over its whole length.
    pub fn pick(
        &mut self,
        space: &Space,
        no_areas: bool,
        viewer: Viewer,
        entities: &[Entity],
        limit: usize,
        mask: &mut [u8],
    ) -> Result<Picked<'_>, Refusal> {
        let span = entities
            .iter()
            .map(|e| usize::from(e.number) + 1)
            .max()
            .unwrap_or(0)
            .max(usize::try_from(viewer.client).map_or(0, |c| c + 1));
        self.seen.clear();
        self.seen.resize(span, false);
        self.picked.clear();
        if let Ok(own) = usize::try_from(viewer.client) {
            self.seen[own] = true;
        }
        mask.fill(0);

        let mut walk = Walk {
            space,
            no_areas,
            client: viewer.client,
            entities,
            limit,
            mask,
            area_bytes: 0,
            point_lookups: 0,
        };
        walk.look_from(viewer.eye, &mut self.seen, &mut self.picked)?;
        let (area_bytes, point_lookups) = (walk.area_bytes, walk.point_lookups);
        for byte in walk.mask.iter_mut() {
            *byte = !*byte;
        }

        self.picked.sort_unstable();
        Ok(Picked {
            numbers: &self.picked,
            area_bytes,
            point_lookups,
        })
    }
}

impl Walk<'_> {
    fn look_from(
        &mut self,
        eye: Vec3,
        seen: &mut [bool],
        picked: &mut Vec<u16>,
    ) -> Result<(), Refusal> {
        let (leaf, effort) = self.space.point_leaf(eye);
        self.point_lookups += effort.point_lookups;
        let leaf = leaf as i32;
        let area = self
            .space
            .area_of_leaf(leaf)
            .map_err(|_| Refusal::BadLeaf)?;
        let cluster = self
            .space
            .cluster_of_leaf(leaf)
            .map_err(|_| Refusal::BadLeaf)?;
        self.area_bytes = self.space.mark_joined_areas(area, self.no_areas, self.mask);
        let empty: &[u8] = &[];
        let row = self.space.pvs_row(cluster).unwrap_or(empty);

        for entity in self.entities {
            if entity.hidden || !entity.audience.admits(self.client)? {
                continue;
            }
            let n = usize::from(entity.number);
            if seen[n] {
                continue;
            }
            if !entity.broadcast {
                let [first, second] = entity.footprint.areas;
                if !self.space.are_areas_joined(area, first, self.no_areas)?
                    && !self.space.are_areas_joined(area, second, self.no_areas)?
                {
                    continue; // behind a closed door
                }
                if !entity.footprint.in_sight(row) {
                    continue;
                }
            }
            seen[n] = true;
            if picked.len() < self.limit {
                picked.push(entity.number);
            }
            if entity.broadcast {
                continue;
            }
            if let Some(portal) = entity.portal
                && portal.reaches(eye)
            {
                self.look_from(portal.camera, seen, picked)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn footprint(clusters: &[i32], last: i32) -> Footprint {
        let mut f = Footprint {
            areas: [0, -1],
            cluster_count: clusters.len(),
            last_cluster: last,
            ..Footprint::default()
        };
        f.clusters[..clusters.len()].copy_from_slice(clusters);
        f
    }

    fn row(lit: &[usize]) -> Vec<u8> {
        let mut r = vec![0u8; 8];
        for &c in lit {
            r[c >> 3] |= 1 << (c & 7);
        }
        r
    }

    #[test]
    fn listed_clusters_decide() {
        let f = footprint(&[3, 9], 0);
        assert!(f.in_sight(&row(&[9])));
        assert!(!f.in_sight(&row(&[4])));
        assert!(!footprint(&[], 0).in_sight(&row(&[0, 1, 2])));
    }

    #[test]
    fn unlisted_range_quirk() {
        let mut listed = [0i32; LISTED_CLUSTERS];
        for (i, c) in listed.iter_mut().enumerate() {
            *c = i as i32;
        }
        // Nothing lit anywhere: sent anyway.
        assert!(footprint(&listed, 40).in_sight(&row(&[])));
        // Lit between the last listed and the last one: sent.
        assert!(footprint(&listed, 40).in_sight(&row(&[30])));
        // The first lit one is the last cluster itself: hidden.
        assert!(!footprint(&listed, 40).in_sight(&row(&[40])));
        // Lit beyond the last cluster does not count; nothing lit before: sent.
        assert!(footprint(&listed, 40).in_sight(&row(&[41])));
    }

    #[test]
    fn audience_filters_combine() {
        let only = Audience {
            only: true,
            value: 3,
            ..Audience::default()
        };
        assert_eq!(only.admits(3), Ok(true));
        assert_eq!(only.admits(4), Ok(false));
        let all_but = Audience {
            all_but: true,
            value: 3,
            ..Audience::default()
        };
        assert_eq!(all_but.admits(3), Ok(false));
        let mask = Audience {
            mask: true,
            value: 0b1010,
            ..Audience::default()
        };
        assert_eq!(mask.admits(1), Ok(true));
        assert_eq!(mask.admits(2), Ok(false));
        assert_eq!(mask.admits(32), Err(Refusal::MaskedClientOver31));
        let both = Audience {
            only: true,
            all_but: false,
            mask: true,
            value: 0b1000,
        };
        assert_eq!(both.admits(3), Ok(false)); // `only` names client 8
    }

    #[test]
    fn portal_range_is_inclusive() {
        let p = Portal {
            at: Vec3([3.0, 4.0, 0.0]),
            camera: Vec3([0.0; 3]),
            range: 5,
        };
        assert!(p.reaches(Vec3([0.0; 3])));
        let p = Portal { range: 4, ..p };
        assert!(!p.reaches(Vec3([0.0; 3])));
        let p = Portal { range: 0, ..p };
        assert!(p.reaches(Vec3([1e9, 0.0, 0.0])));
    }

    #[test]
    fn no_map_is_refused() {
        let space = Space::default();
        let mut mask = [0u8; 4];
        let viewer = Viewer {
            eye: Vec3([0.0; 3]),
            client: 0,
        };
        let mut picker = Picker::new();
        let got = picker.pick(&space, false, viewer, &[], 256, &mut mask);
        assert_eq!(got, Err(Refusal::BadLeaf));
    }
}
