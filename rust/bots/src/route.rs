//! Routing travel times over precompiled AAS reachability.
//!
//! Mirrors `be_aas_route.c`: the two-level cluster/portal routing
//! caches of `AAS_AreaRouteToGoalArea`, not a plain Dijkstra over
//! the whole graph. That distinction is observable and therefore
//! contract for the exact layer:
//!
//! * Within a cluster, travel times are computed backwards from
//!   the goal area over reversed reachability. The cost of a path
//!   is `1 + sum(reachability traveltime) + sum(intra-area travel
//!   time between the entry point of one reachability and the
//!   exit point of the next, for intermediate areas)`. The goal
//!   area's interior and (unless an origin is given) the start
//!   area's interior are not charged. An origin adds
//!   `AAS_AreaTravelTime(start, origin, first reachability start)`.
//! * Across clusters, C routes through cluster portals and adds
//!   the *maximum* intra-portal-area travel time
//!   (`portalmaxtraveltimes`) instead of the exact one, and a
//!   same-cluster route is taken even if another cluster would be
//!   shorter ("NOTE: there might be a shorter route via another
//!   cluster!!! but we don't care").
//! * All cache arithmetic is `unsigned short`: travel times wrap
//!   modulo 65536, and 0 means unreachable. The same-cluster origin
//!   addition is the one place the sum widens to `int`.
//! * Filtering: a reachability is usable only if its travel-type
//!   flag (including `TFL_NOTTEAM1`/`TFL_NOTTEAM2` from the high
//!   byte) is in the caller's travel flags, the area it *enters*
//!   is not `AREA_DISABLED`, and that area's contents travel flags
//!   (air/water/slime/lava, donotenter, notteam, bridge) are in
//!   the caller's flags. The start area itself is never filtered;
//!   if either endpoint is donotenter, `TFL_DONOTENTER` is added
//!   to the flags first.
//! * At most 128 reachabilities per area take part
//!   (`AAS_CreateReversedReachability` caps the reversed links).
//! * Cache updates are C's FIFO label-correcting relaxation, in
//!   C's order (reversed links are prepended, so they are scanned
//!   newest-first), which also fixes tie-breaking between equal
//!   travel times. Caches are bounded and evict least-recently
//!   used; eviction only costs a recompute, never a different
//!   answer (C evicts by memory pressure the same way).
//!
//! Quirks kept deliberately, all observable through
//! `AAS_AreaRouteToGoalArea`:
//!
//! * `areanum == goalareanum` succeeds with travel time 1 and
//!   reachability 0 before any range check.
//! * Either endpoint having no reachabilities fails the route,
//!   even a goal that is only ever entered.
//! * A start area that is a cluster portal, with the goal outside
//!   both adjacent clusters, reads the portal cache directly:
//!   reachability is `firstreachablearea + 0` (portal caches never
//!   store reachabilities) and the call succeeds even when the
//!   cached travel time is 0 (unreachable).
//! * On the multi-cluster path with no origin, the returned
//!   reachability is 0: C only writes it when an origin is given,
//!   and the wrappers initialize it to 0.
//!
//! Not ported: `AAS_PredictRoute` and `AAS_NearestHideArea`
//! (decision-layer consumers, M3), route-cache file I/O, and
//! reachability-area tracing (`AAS_InitReachabilityAreas`, only
//! used by prediction/hide logic). Corrupt indices that C would
//! read out of bounds degrade to "unreachable" here.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use crate::Vec3;
use crate::aas::{
    AREA_BRIDGE, AREA_DISABLED, AREA_LIQUID, AREACONTENTS_DONOTENTER, AREACONTENTS_LAVA,
    AREACONTENTS_NOTTEAM1, AREACONTENTS_NOTTEAM2, AREACONTENTS_SLIME, AREACONTENTS_WATER, Aas,
    PRESENCE_NORMAL, Reachability, TRAVELTYPE_MASK, length, sub,
};

// Travel flags (`be_aas.h`). Note the gap: there is no 0x40 flag.
pub const TFL_INVALID: i32 = 0x0000_0001;
pub const TFL_WALK: i32 = 0x0000_0002;
pub const TFL_CROUCH: i32 = 0x0000_0004;
pub const TFL_BARRIERJUMP: i32 = 0x0000_0008;
pub const TFL_JUMP: i32 = 0x0000_0010;
pub const TFL_LADDER: i32 = 0x0000_0020;
pub const TFL_WALKOFFLEDGE: i32 = 0x0000_0080;
pub const TFL_SWIM: i32 = 0x0000_0100;
pub const TFL_WATERJUMP: i32 = 0x0000_0200;
pub const TFL_TELEPORT: i32 = 0x0000_0400;
pub const TFL_ELEVATOR: i32 = 0x0000_0800;
pub const TFL_ROCKETJUMP: i32 = 0x0000_1000;
pub const TFL_BFGJUMP: i32 = 0x0000_2000;
pub const TFL_GRAPPLEHOOK: i32 = 0x0000_4000;
pub const TFL_DOUBLEJUMP: i32 = 0x0000_8000;
pub const TFL_RAMPJUMP: i32 = 0x0001_0000;
pub const TFL_STRAFEJUMP: i32 = 0x0002_0000;
pub const TFL_JUMPPAD: i32 = 0x0004_0000;
pub const TFL_AIR: i32 = 0x0008_0000;
pub const TFL_WATER: i32 = 0x0010_0000;
pub const TFL_SLIME: i32 = 0x0020_0000;
pub const TFL_LAVA: i32 = 0x0040_0000;
pub const TFL_DONOTENTER: i32 = 0x0080_0000;
pub const TFL_FUNCBOB: i32 = 0x0100_0000;
pub const TFL_FLIGHT: i32 = 0x0200_0000;
pub const TFL_BRIDGE: i32 = 0x0400_0000;
pub const TFL_NOTTEAM1: i32 = 0x0800_0000;
pub const TFL_NOTTEAM2: i32 = 0x1000_0000;

/// `TFL_DEFAULT`.
pub const TFL_DEFAULT: i32 = TFL_WALK
    | TFL_CROUCH
    | TFL_BARRIERJUMP
    | TFL_JUMP
    | TFL_LADDER
    | TFL_WALKOFFLEDGE
    | TFL_SWIM
    | TFL_WATERJUMP
    | TFL_TELEPORT
    | TFL_ELEVATOR
    | TFL_AIR
    | TFL_WATER
    | TFL_JUMPPAD
    | TFL_FUNCBOB;

/// `AAS_TravelFlagForType`: travel-type word to travel flags,
/// including team bits. An out-of-range type is `TFL_INVALID`
/// alone: C drops the team bits on that path.
pub fn travel_flag_for_type(traveltype: i32) -> i32 {
    use crate::aas::*;
    let mut tfl = 0;
    if traveltype & TRAVELFLAG_NOTTEAM1 != 0 {
        tfl |= TFL_NOTTEAM1;
    }
    if traveltype & TRAVELFLAG_NOTTEAM2 != 0 {
        tfl |= TFL_NOTTEAM2;
    }
    let flag = match traveltype & TRAVELTYPE_MASK {
        TRAVEL_INVALID => TFL_INVALID,
        TRAVEL_WALK => TFL_WALK,
        TRAVEL_CROUCH => TFL_CROUCH,
        TRAVEL_BARRIERJUMP => TFL_BARRIERJUMP,
        TRAVEL_JUMP => TFL_JUMP,
        TRAVEL_LADDER => TFL_LADDER,
        TRAVEL_WALKOFFLEDGE => TFL_WALKOFFLEDGE,
        TRAVEL_SWIM => TFL_SWIM,
        TRAVEL_WATERJUMP => TFL_WATERJUMP,
        TRAVEL_TELEPORT => TFL_TELEPORT,
        TRAVEL_ELEVATOR => TFL_ELEVATOR,
        TRAVEL_ROCKETJUMP => TFL_ROCKETJUMP,
        TRAVEL_BFGJUMP => TFL_BFGJUMP,
        TRAVEL_GRAPPLEHOOK => TFL_GRAPPLEHOOK,
        TRAVEL_DOUBLEJUMP => TFL_DOUBLEJUMP,
        TRAVEL_RAMPJUMP => TFL_RAMPJUMP,
        TRAVEL_STRAFEJUMP => TFL_STRAFEJUMP,
        TRAVEL_JUMPPAD => TFL_JUMPPAD,
        TRAVEL_FUNCBOB => TFL_FUNCBOB,
        // Type 0 and 20..32 map to TFL_INVALID in the C table.
        _ => return TFL_INVALID,
    };
    tfl | flag
}

/// `AAS_GetAreaContentsTravelFlags`. Invalid areas have no flags
/// here; C reads out of bounds.
pub fn area_contents_travel_flags(aas: &Aas, areanum: i32) -> i32 {
    let Some(settings) = aas.settings(areanum) else {
        return 0;
    };
    let contents = settings.contents;
    let mut tfl = if contents & AREACONTENTS_WATER != 0 {
        TFL_WATER
    } else if contents & AREACONTENTS_SLIME != 0 {
        TFL_SLIME
    } else if contents & AREACONTENTS_LAVA != 0 {
        TFL_LAVA
    } else {
        TFL_AIR
    };
    if contents & AREACONTENTS_DONOTENTER != 0 {
        tfl |= TFL_DONOTENTER;
    }
    if contents & AREACONTENTS_NOTTEAM1 != 0 {
        tfl |= TFL_NOTTEAM1;
    }
    if contents & AREACONTENTS_NOTTEAM2 != 0 {
        tfl |= TFL_NOTTEAM2;
    }
    if settings.areaflags & AREA_BRIDGE != 0 {
        tfl |= TFL_BRIDGE;
    }
    tfl
}

/// `AAS_AreaCrouch`: no normal presence.
pub fn area_crouch(aas: &Aas, areanum: i32) -> bool {
    aas.settings(areanum)
        .is_none_or(|settings| settings.presencetype & PRESENCE_NORMAL == 0)
}

/// `AAS_AreaSwim`.
pub fn area_swim(aas: &Aas, areanum: i32) -> bool {
    aas.settings(areanum)
        .is_some_and(|settings| settings.areaflags & AREA_LIQUID != 0)
}

/// `AAS_AreaDoNotEnter`.
pub fn area_do_not_enter(aas: &Aas, areanum: i32) -> bool {
    aas.settings(areanum)
        .is_some_and(|settings| settings.contents & AREACONTENTS_DONOTENTER != 0)
}

/// `AAS_AreaTravelTime`: centiseconds to cross an area from
/// `start` to `end`, distance scaled by presence/liquid, at
/// least 1, wrapping as C's `unsigned short` return does.
pub fn area_travel_time(aas: &Aas, areanum: i32, start: Vec3, end: Vec3) -> u16 {
    const DISTANCEFACTOR_CROUCH: f32 = 1.3;
    const DISTANCEFACTOR_SWIM: f32 = 1.0;
    const DISTANCEFACTOR_WALK: f32 = 0.33;
    let mut dist = length(sub(start, end));
    if area_crouch(aas, areanum) {
        dist *= DISTANCEFACTOR_CROUCH;
    } else if area_swim(aas, areanum) {
        dist *= DISTANCEFACTOR_SWIM;
    } else {
        dist *= DISTANCEFACTOR_WALK;
    }
    let intdist = dist as i32;
    if intdist <= 0 { 1 } else { intdist as u16 }
}

/// `AAS_ReachabilityFromNum`: the zero reachability when out of
/// range.
pub fn reachability_from_num(aas: &Aas, num: i32) -> Reachability {
    aas.reachability(num).copied().unwrap_or_default()
}

/// `AAS_NextAreaReachability`: iterate an area's reachability
/// numbers; start with 0, 0 means done.
pub fn next_area_reachability(aas: &Aas, areanum: i32, reachnum: i32) -> i32 {
    if areanum <= 0 || areanum as usize >= aas.areas.len() {
        return 0;
    }
    let Some(settings) = aas.settings(areanum) else {
        return 0;
    };
    if reachnum == 0 {
        return settings.firstreachablearea;
    }
    if reachnum < settings.firstreachablearea {
        return 0;
    }
    let reachnum = reachnum + 1;
    if reachnum >= settings.firstreachablearea + settings.numreachableareas {
        return 0;
    }
    reachnum
}

/// `AAS_NextModelReachability`: next elevator/funcbob
/// reachability for a model number; start with 0, 0 means done.
pub fn next_model_reachability(aas: &Aas, num: i32, modelnum: i32) -> i32 {
    use crate::aas::{TRAVEL_ELEVATOR, TRAVEL_FUNCBOB};
    let start = if num <= 0 {
        1
    } else if num as usize >= aas.reachability.len() {
        return 0;
    } else {
        num + 1
    };
    for i in start..aas.reachability.len() as i32 {
        let reach = &aas.reachability[i as usize];
        match reach.traveltype & TRAVELTYPE_MASK {
            TRAVEL_ELEVATOR if reach.facenum == modelnum => return i,
            TRAVEL_FUNCBOB if reach.facenum & 0x0000_ffff == modelnum => return i,
            _ => {}
        }
    }
    0
}

/// `AAS_BridgeWalkable`: unconditionally false in C.
pub fn bridge_walkable(_areanum: i32) -> bool {
    false
}

/// `AAS_AreaVisible`: unconditionally false in C.
pub fn area_visible(_srcarea: i32, _destarea: i32) -> bool {
    false
}

/// One successful route: `AAS_AreaRouteToGoalArea`'s outputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Route {
    /// Travel time in centiseconds.
    pub travel_time: i32,
    /// First reachability number to take from the start area
    /// (0 when C does not write one; see the module docs).
    pub reach_num: i32,
}

#[derive(Clone, Copy)]
struct RevLink {
    /// Area the reachability leaves.
    areanum: i32,
    /// Reachability number.
    linknum: i32,
}

#[derive(Clone, Default)]
struct Cache {
    traveltimes: Vec<u16>,
    reachabilities: Vec<u8>,
}

/// Bound on each cache map; eviction is answer-neutral.
const MAX_CACHES: usize = 256;

/// Routing state over one [`Aas`]: reversed reachability,
/// intra-area travel times, portal maxima, disabled areas, and
/// the bounded cluster/portal caches.
pub struct Router<'a> {
    aas: &'a Aas,
    reversed: Vec<Vec<RevLink>>,
    /// `[area][outgoing reachability][reversed link]` intra-area
    /// travel times (`aasworld.areatraveltimes`).
    area_travel_times: Vec<Vec<Vec<u16>>>,
    portal_max_travel_times: Vec<i32>,
    contents_travel_flags: Vec<i32>,
    disabled: Vec<bool>,
    area_caches: BTreeMap<(i32, i32, i32), Cache>,
    area_cache_order: VecDeque<(i32, i32, i32)>,
    portal_caches: BTreeMap<(i32, i32), Cache>,
    portal_cache_order: VecDeque<(i32, i32)>,
}

/// The owned half of a [`Router`]: everything except the borrowed
/// [`Aas`]. An owner that holds both the world and the router (the
/// botlib instance facade) keeps this between calls and reborrows
/// with [`Router::with_state`], so caches and disabled areas
/// persist without a self-referential struct.
pub struct RouterState {
    reversed: Vec<Vec<RevLink>>,
    area_travel_times: Vec<Vec<Vec<u16>>>,
    portal_max_travel_times: Vec<i32>,
    contents_travel_flags: Vec<i32>,
    disabled: Vec<bool>,
    area_caches: BTreeMap<(i32, i32, i32), Cache>,
    area_cache_order: VecDeque<(i32, i32, i32)>,
    portal_caches: BTreeMap<(i32, i32), Cache>,
    portal_cache_order: VecDeque<(i32, i32)>,
}

impl RouterState {
    /// Fresh routing state for `aas` (`AAS_InitRouting`).
    pub fn new(aas: &Aas) -> RouterState {
        Router::new(aas).into_state()
    }
}

impl<'a> Router<'a> {
    /// `AAS_InitRouting` minus the route-cache file and
    /// reachability-area tracing.
    pub fn new(aas: &'a Aas) -> Router<'a> {
        let numareas = aas.areas.len();
        // AAS_CreateReversedReachability: areas ascending, at most
        // 128 reachabilities each, links prepended per destination.
        let mut reversed: Vec<Vec<RevLink>> = alloc::vec![Vec::new(); numareas];
        for areanum in 1..numareas {
            let Some(settings) = aas.area_settings.get(areanum) else {
                continue;
            };
            for n in 0..settings.numreachableareas.min(128) {
                let linknum = settings.firstreachablearea + n;
                let Some(reach) = aas.reachability(linknum) else {
                    continue;
                };
                if let Ok(dest) = usize::try_from(reach.areanum)
                    && let Some(links) = reversed.get_mut(dest)
                {
                    links.insert(
                        0,
                        RevLink {
                            areanum: areanum as i32,
                            linknum,
                        },
                    );
                }
            }
        }
        // AAS_CalculateAreaTravelTimes.
        let mut area_travel_times: Vec<Vec<Vec<u16>>> = Vec::with_capacity(numareas);
        for (areanum, revlinks) in reversed.iter().enumerate() {
            let mut per_reach = Vec::new();
            if let Some(settings) = aas.area_settings.get(areanum) {
                // Cap at reachabilities actually present; a corrupt
                // count must not force a huge allocation.
                let available = usize::try_from(settings.firstreachablearea)
                    .ok()
                    .map_or(0, |first| aas.reachability.len().saturating_sub(first));
                let count = settings
                    .numreachableareas
                    .clamp(0, available.min(i32::MAX as usize) as i32);
                for l in 0..count {
                    let start = aas
                        .reachability(settings.firstreachablearea + l)
                        .map_or([0.0; 3], |reach| reach.start);
                    per_reach.push(
                        revlinks
                            .iter()
                            .map(|link| {
                                let end = aas
                                    .reachability(link.linknum)
                                    .map_or([0.0; 3], |reach| reach.end);
                                area_travel_time(aas, areanum as i32, end, start)
                            })
                            .collect(),
                    );
                }
            }
            area_travel_times.push(per_reach);
        }
        // AAS_InitPortalMaxTravelTimes.
        let portal_max_travel_times = aas
            .portals
            .iter()
            .map(|portal| {
                let mut maxt = 0i32;
                if let Ok(areanum) = usize::try_from(portal.areanum)
                    && let Some(per_reach) = area_travel_times.get(areanum)
                {
                    for times in per_reach {
                        for &time in times {
                            maxt = maxt.max(i32::from(time));
                        }
                    }
                }
                maxt
            })
            .collect();
        Router {
            aas,
            reversed,
            area_travel_times,
            portal_max_travel_times,
            contents_travel_flags: (0..numareas)
                .map(|areanum| area_contents_travel_flags(aas, areanum as i32))
                .collect(),
            disabled: (0..numareas)
                .map(|areanum| {
                    aas.area_settings
                        .get(areanum)
                        .is_some_and(|settings| settings.areaflags & AREA_DISABLED != 0)
                })
                .collect(),
            area_caches: BTreeMap::new(),
            area_cache_order: VecDeque::new(),
            portal_caches: BTreeMap::new(),
            portal_cache_order: VecDeque::new(),
        }
    }

    pub fn aas(&self) -> &'a Aas {
        self.aas
    }

    /// Reborrow `aas` with previously extracted state. The state
    /// must come from a router over the same world; a state built
    /// for another map answers for that map's geometry.
    pub fn with_state(aas: &'a Aas, state: RouterState) -> Router<'a> {
        Router {
            aas,
            reversed: state.reversed,
            area_travel_times: state.area_travel_times,
            portal_max_travel_times: state.portal_max_travel_times,
            contents_travel_flags: state.contents_travel_flags,
            disabled: state.disabled,
            area_caches: state.area_caches,
            area_cache_order: state.area_cache_order,
            portal_caches: state.portal_caches,
            portal_cache_order: state.portal_cache_order,
        }
    }

    /// Extract the owned state, dropping the world borrow.
    pub fn into_state(self) -> RouterState {
        RouterState {
            reversed: self.reversed,
            area_travel_times: self.area_travel_times,
            portal_max_travel_times: self.portal_max_travel_times,
            contents_travel_flags: self.contents_travel_flags,
            disabled: self.disabled,
            area_caches: self.area_caches,
            area_cache_order: self.area_cache_order,
            portal_caches: self.portal_caches,
            portal_cache_order: self.portal_cache_order,
        }
    }

    /// `AAS_PortalMaxTravelTime` values, by portal number.
    pub fn portal_max_travel_time(&self, portalnum: i32) -> i32 {
        usize::try_from(portalnum)
            .ok()
            .and_then(|i| self.portal_max_travel_times.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// `AAS_EnableRoutingArea`: `None` queries, `Some` sets.
    /// Returns whether the area was enabled before the call
    /// (false for out-of-range areas). A change drops the caches
    /// C would drop (all of them here; recompute is exact).
    pub fn enable_routing_area(&mut self, areanum: i32, enable: Option<bool>) -> bool {
        if areanum <= 0 || areanum as usize >= self.aas.areas.len() {
            return false;
        }
        let was_disabled = self.disabled[areanum as usize];
        if let Some(enable) = enable {
            self.disabled[areanum as usize] = !enable;
            if was_disabled == enable {
                self.area_caches.clear();
                self.area_cache_order.clear();
                self.portal_caches.clear();
                self.portal_cache_order.clear();
            }
        }
        !was_disabled
    }

    /// Number of areas in the cluster for `areanum`, resolving
    /// portal areas to their index in `cluster`
    /// (`AAS_ClusterAreaNum`). -1 when unresolvable.
    fn cluster_area_num(&self, cluster: i32, areanum: i32) -> i32 {
        let Some(settings) = self.aas.settings(areanum) else {
            return -1;
        };
        if settings.cluster > 0 {
            return settings.clusterareanum;
        }
        if settings.cluster == 0 {
            return -1;
        }
        let Some(portal) = self.aas.portal(-settings.cluster) else {
            return -1;
        };
        let side = usize::from(portal.frontcluster != cluster);
        portal.clusterareanum[side]
    }
}

impl Router<'_> {
    /// `AAS_UpdateAreaRoutingCache`: backwards FIFO relaxation
    /// from `areanum` inside `cluster`.
    fn compute_area_cache(&self, cluster: i32, areanum: i32, travelflags: i32) -> Cache {
        let Some(cluster_rec) = self.aas.cluster(cluster) else {
            return Cache::default();
        };
        let numreachabilityareas = cluster_rec.numreachabilityareas;
        if numreachabilityareas <= 0
            || numreachabilityareas as usize > self.aas.areas.len() + self.aas.portals.len()
        {
            return Cache::default();
        }
        let size = numreachabilityareas as usize;
        let mut cache = Cache {
            traveltimes: alloc::vec![0; size],
            reachabilities: alloc::vec![0; size],
        };
        let start_slot = self.cluster_area_num(cluster, areanum);
        if start_slot < 0 || start_slot >= numreachabilityareas {
            return cache;
        }
        let badtravelflags = !travelflags;
        // Per-slot update state, C's `aasworld.areaupdate` array:
        // (areanum, tmptraveltime, intra-area times source). The
        // source is `None` for the goal (all zero) or
        // `(area, outgoing reachability index)` into
        // `area_travel_times`.
        #[derive(Clone, Copy)]
        struct Update {
            areanum: i32,
            tmptraveltime: u16,
            times_from: Option<(i32, i32)>,
        }
        let mut updates: Vec<Option<Update>> = alloc::vec![None; size];
        let mut in_list = alloc::vec![false; size];
        let mut queue: VecDeque<usize> = VecDeque::new();
        cache.traveltimes[start_slot as usize] = 1;
        updates[start_slot as usize] = Some(Update {
            areanum,
            tmptraveltime: 1,
            times_from: None,
        });
        in_list[start_slot as usize] = true;
        queue.push_back(start_slot as usize);
        while let Some(slot) = queue.pop_front() {
            in_list[slot] = false;
            let Some(cur) = updates[slot] else {
                continue;
            };
            let Some(revlinks) = usize::try_from(cur.areanum)
                .ok()
                .and_then(|i| self.reversed.get(i))
            else {
                continue;
            };
            for (i, revlink) in revlinks.iter().enumerate() {
                let Some(reach) = self.aas.reachability(revlink.linknum) else {
                    continue;
                };
                if travel_flag_for_type(reach.traveltype) & badtravelflags != 0 {
                    continue;
                }
                // The area entered by this reachability.
                if usize::try_from(reach.areanum)
                    .ok()
                    .and_then(|dest| self.disabled.get(dest))
                    .copied()
                    .unwrap_or(true)
                {
                    continue;
                }
                if usize::try_from(reach.areanum)
                    .ok()
                    .and_then(|dest| self.contents_travel_flags.get(dest))
                    .copied()
                    .unwrap_or(0)
                    & badtravelflags
                    != 0
                {
                    continue;
                }
                let nextareanum = revlink.areanum;
                let Some(next_settings) = self.aas.settings(nextareanum) else {
                    continue;
                };
                if next_settings.cluster > 0 && next_settings.cluster != cluster {
                    continue;
                }
                let next_slot = self.cluster_area_num(cluster, nextareanum);
                if next_slot < 0 || next_slot >= numreachabilityareas {
                    continue;
                }
                let intra = match cur.times_from {
                    None => 0,
                    Some((area, rel)) => usize::try_from(area)
                        .ok()
                        .and_then(|a| self.area_travel_times.get(a))
                        .and_then(|per_reach| per_reach.get(rel as usize))
                        .and_then(|times| times.get(i))
                        .copied()
                        .unwrap_or(0),
                };
                let t = cur
                    .tmptraveltime
                    .wrapping_add(intra)
                    .wrapping_add(reach.traveltime);
                let next_slot = next_slot as usize;
                if cache.traveltimes[next_slot] == 0 || cache.traveltimes[next_slot] > t {
                    cache.traveltimes[next_slot] = t;
                    let rel = revlink.linknum - next_settings.firstreachablearea;
                    cache.reachabilities[next_slot] = rel as u8;
                    updates[next_slot] = Some(Update {
                        areanum: nextareanum,
                        tmptraveltime: t,
                        times_from: Some((nextareanum, rel)),
                    });
                    if !in_list[next_slot] {
                        in_list[next_slot] = true;
                        queue.push_back(next_slot);
                    }
                }
            }
        }
        cache
    }

    fn ensure_area_cache(&mut self, cluster: i32, areanum: i32, travelflags: i32) {
        let key = (cluster, areanum, travelflags);
        if self.area_caches.contains_key(&key) {
            self.area_cache_order.retain(|k| *k != key);
            self.area_cache_order.push_back(key);
            return;
        }
        let cache = self.compute_area_cache(cluster, areanum, travelflags);
        self.area_caches.insert(key, cache);
        self.area_cache_order.push_back(key);
        while self.area_caches.len() > MAX_CACHES {
            if let Some(oldest) = self.area_cache_order.pop_front() {
                self.area_caches.remove(&oldest);
            } else {
                break;
            }
        }
    }

    /// `(traveltime, reachability index)` from an area cache slot,
    /// computing the cache if needed.
    fn area_cache_entry(
        &mut self,
        cluster: i32,
        areanum: i32,
        travelflags: i32,
        slot: i32,
    ) -> (u16, u8) {
        self.ensure_area_cache(cluster, areanum, travelflags);
        self.area_caches
            .get(&(cluster, areanum, travelflags))
            .and_then(|cache| {
                let slot = usize::try_from(slot).ok()?;
                Some((
                    cache.traveltimes.get(slot).copied().unwrap_or(0),
                    cache.reachabilities.get(slot).copied().unwrap_or(0),
                ))
            })
            .unwrap_or((0, 0))
    }

    /// `AAS_UpdatePortalRoutingCache`: backwards FIFO relaxation
    /// over cluster portals from `areanum`.
    fn compute_portal_cache(&mut self, cluster: i32, areanum: i32, travelflags: i32) -> Cache {
        let numportals = self.aas.portals.len();
        let mut cache = Cache {
            traveltimes: alloc::vec![0; numportals],
            reachabilities: alloc::vec![0; numportals],
        };
        #[derive(Clone, Copy)]
        struct Update {
            cluster: i32,
            areanum: i32,
            tmptraveltime: u16,
        }
        // Slots are portal numbers; the start update is slot
        // `numportals`, as in C's `portalupdate` array.
        let mut updates: Vec<Option<Update>> = alloc::vec![None; numportals + 1];
        let mut in_list = alloc::vec![false; numportals + 1];
        let mut queue: VecDeque<usize> = VecDeque::new();
        if let Some(settings) = self.aas.settings(areanum)
            && settings.cluster < 0
            && let Some(time) = cache.traveltimes.get_mut((-settings.cluster) as usize)
        {
            *time = 1;
        }
        updates[numportals] = Some(Update {
            cluster,
            areanum,
            tmptraveltime: 1,
        });
        in_list[numportals] = true;
        queue.push_back(numportals);
        while let Some(slot) = queue.pop_front() {
            in_list[slot] = false;
            let Some(cur) = updates[slot] else {
                continue;
            };
            let Some(cluster_rec) = self.aas.cluster(cur.cluster).copied() else {
                continue;
            };
            for &portalnum in self.aas.cluster_portals(cur.cluster) {
                let Some(portal) = self.aas.portal(portalnum).copied() else {
                    continue;
                };
                if portal.areanum == cur.areanum {
                    continue;
                }
                let portal_slot = self.cluster_area_num(cur.cluster, portal.areanum);
                if portal_slot < 0 || portal_slot >= cluster_rec.numreachabilityareas {
                    continue;
                }
                let (area_time, _) =
                    self.area_cache_entry(cur.cluster, cur.areanum, travelflags, portal_slot);
                if area_time == 0 {
                    continue;
                }
                let t = area_time.wrapping_add(cur.tmptraveltime);
                let Some(cached) = usize::try_from(portalnum)
                    .ok()
                    .and_then(|i| cache.traveltimes.get_mut(i))
                else {
                    continue;
                };
                if *cached == 0 || *cached > t {
                    *cached = t;
                    let next_cluster = if portal.frontcluster == cur.cluster {
                        portal.backcluster
                    } else {
                        portal.frontcluster
                    };
                    let next_slot = portalnum as usize;
                    updates[next_slot] = Some(Update {
                        cluster: next_cluster,
                        areanum: portal.areanum,
                        tmptraveltime: t
                            .wrapping_add(self.portal_max_travel_time(portalnum) as u16),
                    });
                    if !in_list[next_slot] {
                        in_list[next_slot] = true;
                        queue.push_back(next_slot);
                    }
                }
            }
        }
        cache
    }

    fn ensure_portal_cache(&mut self, cluster: i32, areanum: i32, travelflags: i32) {
        // C looks portal caches up by area and flags only; the
        // cluster is whatever the first requester passed.
        let key = (areanum, travelflags);
        if self.portal_caches.contains_key(&key) {
            self.portal_cache_order.retain(|k| *k != key);
            self.portal_cache_order.push_back(key);
            return;
        }
        let cache = self.compute_portal_cache(cluster, areanum, travelflags);
        self.portal_caches.insert(key, cache);
        self.portal_cache_order.push_back(key);
        while self.portal_caches.len() > MAX_CACHES {
            if let Some(oldest) = self.portal_cache_order.pop_front() {
                self.portal_caches.remove(&oldest);
            } else {
                break;
            }
        }
    }

    fn portal_cache_entry(
        &mut self,
        cluster: i32,
        areanum: i32,
        travelflags: i32,
        portalnum: i32,
    ) -> (u16, u8) {
        self.ensure_portal_cache(cluster, areanum, travelflags);
        self.portal_caches
            .get(&(areanum, travelflags))
            .and_then(|cache| {
                let slot = usize::try_from(portalnum).ok()?;
                Some((
                    cache.traveltimes.get(slot).copied().unwrap_or(0),
                    cache.reachabilities.get(slot).copied().unwrap_or(0),
                ))
            })
            .unwrap_or((0, 0))
    }

    /// `AAS_AreaRouteToGoalArea`: travel time and first
    /// reachability from `areanum` to `goalareanum` under
    /// `travelflags`, optionally charging travel from `origin`
    /// inside the start area. `None` is C's `qfalse`, with the
    /// documented quirks where C returns `qtrue` anyway.
    pub fn route_to_goal_area(
        &mut self,
        areanum: i32,
        origin: Option<Vec3>,
        goalareanum: i32,
        travelflags: i32,
    ) -> Option<Route> {
        if areanum == goalareanum {
            return Some(Route {
                travel_time: 1,
                reach_num: 0,
            });
        }
        if areanum <= 0 || areanum as usize >= self.aas.areas.len() {
            return None;
        }
        if goalareanum <= 0 || goalareanum as usize >= self.aas.areas.len() {
            return None;
        }
        let settings = self.aas.settings(areanum)?;
        let goal_settings = self.aas.settings(goalareanum)?;
        if settings.numreachableareas == 0 || goal_settings.numreachableareas == 0 {
            return None;
        }
        let mut travelflags = travelflags;
        if area_do_not_enter(self.aas, areanum) || area_do_not_enter(self.aas, goalareanum) {
            travelflags |= TFL_DONOTENTER;
        }
        let mut clusternum = settings.cluster;
        let mut goalclusternum = goal_settings.cluster;
        // A portal endpoint counts as part of the other endpoint's
        // cluster when it borders it.
        if clusternum < 0
            && goalclusternum > 0
            && let Some(portal) = self.aas.portal(-clusternum)
            && (portal.frontcluster == goalclusternum || portal.backcluster == goalclusternum)
        {
            clusternum = goalclusternum;
        } else if clusternum > 0
            && goalclusternum < 0
            && let Some(portal) = self.aas.portal(-goalclusternum)
            && (portal.frontcluster == clusternum || portal.backcluster == clusternum)
        {
            goalclusternum = clusternum;
        }
        if clusternum > 0 && goalclusternum > 0 && clusternum == goalclusternum {
            let slot = self.cluster_area_num(clusternum, areanum);
            let cluster = self.aas.cluster(clusternum)?;
            if slot < 0 || slot >= cluster.numreachabilityareas {
                return None;
            }
            let (traveltime, rel) =
                self.area_cache_entry(clusternum, goalareanum, travelflags, slot);
            if traveltime != 0 {
                let reach_num = settings.firstreachablearea + i32::from(rel);
                let mut travel_time = i32::from(traveltime);
                if let Some(origin) = origin {
                    let start = self
                        .aas
                        .reachability(reach_num)
                        .map_or([0.0; 3], |reach| reach.start);
                    travel_time += i32::from(area_travel_time(self.aas, areanum, origin, start));
                }
                return Some(Route {
                    travel_time,
                    reach_num,
                });
            }
            // Unreachable inside the cluster: fall through to the
            // portal route, as C does.
        }
        clusternum = settings.cluster;
        goalclusternum = goal_settings.cluster;
        if goalclusternum < 0 {
            // Assume the goal portal is part of its front cluster.
            goalclusternum = self.aas.portal(-goalclusternum)?.frontcluster;
        }
        self.ensure_portal_cache(goalclusternum, goalareanum, travelflags);
        if clusternum < 0 {
            let (traveltime, rel) =
                self.portal_cache_entry(goalclusternum, goalareanum, travelflags, -clusternum);
            return Some(Route {
                travel_time: i32::from(traveltime),
                reach_num: settings.firstreachablearea + i32::from(rel),
            });
        }
        let cluster = self.aas.cluster(clusternum).copied().unwrap_or_default();
        let mut besttime: u16 = 0;
        let mut bestreachnum: i32 = -1;
        for &portalnum in self.aas.cluster_portals(clusternum) {
            let (portal_time, _) =
                self.portal_cache_entry(goalclusternum, goalareanum, travelflags, portalnum);
            if portal_time == 0 {
                continue;
            }
            let Some(portal) = self.aas.portal(portalnum).copied() else {
                continue;
            };
            let slot = self.cluster_area_num(clusternum, areanum);
            if slot < 0 || slot >= cluster.numreachabilityareas {
                continue;
            }
            let (area_time, rel) =
                self.area_cache_entry(clusternum, portal.areanum, travelflags, slot);
            if area_time == 0 {
                continue;
            }
            let mut t = portal_time
                .wrapping_add(area_time)
                .wrapping_add(self.portal_max_travel_time(portalnum) as u16);
            let mut reachnum = 0;
            if let Some(origin) = origin {
                reachnum = settings.firstreachablearea + i32::from(rel);
                let start = self
                    .aas
                    .reachability(reachnum)
                    .map_or([0.0; 3], |reach| reach.start);
                t = t.wrapping_add(area_travel_time(self.aas, areanum, origin, start));
            }
            if besttime == 0 || t < besttime {
                bestreachnum = reachnum;
                besttime = t;
            }
        }
        if bestreachnum < 0 {
            return None;
        }
        Some(Route {
            travel_time: i32::from(besttime),
            reach_num: bestreachnum,
        })
    }

    /// `AAS_AreaTravelTimeToGoalArea`: 0 when unreachable.
    pub fn travel_time_to_goal_area(
        &mut self,
        areanum: i32,
        origin: Option<Vec3>,
        goalareanum: i32,
        travelflags: i32,
    ) -> i32 {
        self.route_to_goal_area(areanum, origin, goalareanum, travelflags)
            .map_or(0, |route| route.travel_time)
    }

    /// `AAS_AreaReachabilityToGoalArea`: 0 when unreachable.
    pub fn reachability_to_goal_area(
        &mut self,
        areanum: i32,
        origin: Option<Vec3>,
        goalareanum: i32,
        travelflags: i32,
    ) -> i32 {
        self.route_to_goal_area(areanum, origin, goalareanum, travelflags)
            .map_or(0, |route| route.reach_num)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aas::{
        AREA_GROUNDED, AREA_LIQUID, AREACONTENTS_NOTTEAM2, AREACONTENTS_WATER, Area, AreaSettings,
        Cluster, PRESENCE_CROUCH, PRESENCE_NORMAL, Portal, TRAVEL_ELEVATOR, TRAVEL_FUNCBOB,
        TRAVEL_ROCKETJUMP, TRAVEL_WALK, TRAVELFLAG_NOTTEAM1, TRAVELFLAG_NOTTEAM2,
    };
    use alloc::vec;

    fn settings(
        contents: i32,
        areaflags: i32,
        presencetype: i32,
        cluster: i32,
        clusterareanum: i32,
        numreachableareas: i32,
        firstreachablearea: i32,
    ) -> AreaSettings {
        AreaSettings {
            contents,
            areaflags,
            presencetype,
            cluster,
            clusterareanum,
            numreachableareas,
            firstreachablearea,
        }
    }

    fn reach(
        areanum: i32,
        start: Vec3,
        end: Vec3,
        traveltype: i32,
        traveltime: u16,
    ) -> Reachability {
        Reachability {
            areanum,
            facenum: 0,
            edgenum: 0,
            start,
            end,
            traveltype,
            traveltime,
        }
    }

    fn world(
        area_settings: Vec<AreaSettings>,
        reachability: Vec<Reachability>,
        portals: Vec<Portal>,
        portal_index: Vec<i32>,
        clusters: Vec<Cluster>,
    ) -> Aas {
        Aas {
            areas: (0..area_settings.len())
                .map(|areanum| Area {
                    areanum: areanum as i32,
                    ..Area::default()
                })
                .collect(),
            area_settings,
            reachability,
            portals,
            portal_index,
            clusters,
            ..Aas::default()
        }
    }

    /// One cluster, areas 1-2-3 in a chain plus filtered direct
    /// 1->3 reachabilities. Area 3 is water.
    fn single_cluster() -> Aas {
        world(
            vec![
                AreaSettings::default(),
                settings(0, AREA_GROUNDED, PRESENCE_NORMAL, 1, 0, 3, 1),
                settings(0, AREA_GROUNDED, PRESENCE_NORMAL, 1, 1, 2, 4),
                settings(
                    AREACONTENTS_WATER,
                    AREA_GROUNDED | AREA_LIQUID,
                    PRESENCE_NORMAL,
                    1,
                    2,
                    1,
                    6,
                ),
            ],
            vec![
                Reachability::default(),
                reach(2, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0], TRAVEL_WALK, 100),
                reach(
                    3,
                    [0.0, 0.0, 0.0],
                    [200.0, 0.0, 0.0],
                    TRAVEL_WALK | TRAVELFLAG_NOTTEAM1,
                    20,
                ),
                reach(3, [0.0, 0.0, 0.0], [200.0, 0.0, 0.0], TRAVEL_ROCKETJUMP, 10),
                reach(1, [10.0, 0.0, 0.0], [0.0, 0.0, 0.0], TRAVEL_WALK, 100),
                reach(3, [40.0, 0.0, 0.0], [200.0, 0.0, 0.0], TRAVEL_WALK, 50),
                reach(2, [200.0, 0.0, 0.0], [40.0, 0.0, 0.0], TRAVEL_WALK, 50),
            ],
            vec![Portal::default()],
            vec![],
            vec![
                Cluster::default(),
                Cluster {
                    numareas: 3,
                    numreachabilityareas: 3,
                    numportals: 0,
                    firstportal: 0,
                },
            ],
        )
    }

    /// Three clusters in a chain: 1 -portal2- 3 -portal5- 4.
    fn three_clusters() -> Aas {
        let plain = |cluster, clusterareanum, num, first| {
            settings(
                0,
                AREA_GROUNDED,
                PRESENCE_NORMAL,
                cluster,
                clusterareanum,
                num,
                first,
            )
        };
        world(
            vec![
                AreaSettings::default(),
                plain(1, 0, 1, 1),
                plain(-1, 0, 2, 2),
                plain(2, 0, 2, 4),
                plain(3, 0, 1, 6),
                plain(-2, 0, 2, 7),
            ],
            vec![
                Reachability::default(),
                reach(2, [-30.0, 0.0, 0.0], [0.0, 0.0, 0.0], TRAVEL_WALK, 10),
                reach(3, [30.0, 0.0, 0.0], [60.0, 0.0, 0.0], TRAVEL_WALK, 10),
                reach(1, [0.0, 0.0, 0.0], [-30.0, 0.0, 0.0], TRAVEL_WALK, 10),
                reach(2, [90.0, 0.0, 0.0], [60.0, 0.0, 0.0], TRAVEL_WALK, 10),
                reach(5, [90.0, 0.0, 0.0], [120.0, 0.0, 0.0], TRAVEL_WALK, 10),
                reach(5, [180.0, 0.0, 0.0], [150.0, 0.0, 0.0], TRAVEL_WALK, 10),
                reach(4, [150.0, 0.0, 0.0], [180.0, 0.0, 0.0], TRAVEL_WALK, 10),
                reach(3, [120.0, 0.0, 0.0], [90.0, 0.0, 0.0], TRAVEL_WALK, 10),
            ],
            vec![
                Portal::default(),
                Portal {
                    areanum: 2,
                    frontcluster: 1,
                    backcluster: 2,
                    clusterareanum: [1, 1],
                },
                Portal {
                    areanum: 5,
                    frontcluster: 2,
                    backcluster: 3,
                    clusterareanum: [2, 1],
                },
            ],
            vec![1, 1, 2, 2],
            vec![
                Cluster::default(),
                Cluster {
                    numareas: 2,
                    numreachabilityareas: 2,
                    numportals: 1,
                    firstportal: 0,
                },
                Cluster {
                    numareas: 3,
                    numreachabilityareas: 3,
                    numportals: 2,
                    firstportal: 1,
                },
                Cluster {
                    numareas: 2,
                    numreachabilityareas: 2,
                    numportals: 1,
                    firstportal: 3,
                },
            ],
        )
    }

    #[test]
    fn route_travel_flags_and_area_time() {
        assert_eq!(travel_flag_for_type(TRAVEL_WALK), TFL_WALK);
        assert_eq!(
            travel_flag_for_type(TRAVEL_WALK | TRAVELFLAG_NOTTEAM1),
            TFL_WALK | TFL_NOTTEAM1
        );
        assert_eq!(
            travel_flag_for_type(TRAVEL_WALK | TRAVELFLAG_NOTTEAM2),
            TFL_WALK | TFL_NOTTEAM2
        );
        assert_eq!(travel_flag_for_type(0), TFL_INVALID);
        assert_eq!(travel_flag_for_type(20), TFL_INVALID);
        // Out-of-range type drops the team bits, as in C.
        assert_eq!(travel_flag_for_type(99 | TRAVELFLAG_NOTTEAM1), TFL_INVALID);
        assert_eq!(TFL_DEFAULT & TFL_ROCKETJUMP, 0);
        assert_eq!(TFL_DEFAULT & TFL_WATER, TFL_WATER);

        let aas = single_cluster();
        assert_eq!(area_contents_travel_flags(&aas, 1), TFL_AIR);
        assert_eq!(area_contents_travel_flags(&aas, 3), TFL_WATER);
        assert_eq!(area_contents_travel_flags(&aas, 99), 0);
        // Walk: 30 * 0.33 = 9.9 -> 9. Swim: 30 * 1 = 30.
        assert_eq!(area_travel_time(&aas, 1, [0.0; 3], [30.0, 0.0, 0.0]), 9);
        assert_eq!(area_travel_time(&aas, 3, [0.0; 3], [30.0, 0.0, 0.0]), 30);
        assert_eq!(area_travel_time(&aas, 1, [0.0; 3], [0.0; 3]), 1);
        // Crouch-only area: 30 * 1.3 = 39.
        let mut crouch = single_cluster();
        crouch.area_settings[1].presencetype = PRESENCE_CROUCH;
        assert!(area_crouch(&crouch, 1));
        assert_eq!(area_travel_time(&crouch, 1, [0.0; 3], [30.0, 0.0, 0.0]), 39);
        // Unsigned-short wrap: 300000 * 0.33 = 99000 -> 33464.
        assert_eq!(
            area_travel_time(&aas, 1, [0.0; 3], [300_000.0, 0.0, 0.0]),
            33_464
        );
    }

    #[test]
    fn route_single_cluster_exact() {
        let aas = single_cluster();
        let mut router = Router::new(&aas);
        // 1 + 100 (1->2) + 9 (inside area 2, x 10..40) + 50 (2->3).
        assert_eq!(
            router.route_to_goal_area(1, None, 3, TFL_DEFAULT),
            Some(Route {
                travel_time: 160,
                reach_num: 1
            })
        );
        // Origin adds 30 * 0.33 = 9 inside area 1.
        assert_eq!(
            router.route_to_goal_area(1, Some([-30.0, 0.0, 0.0]), 3, TFL_DEFAULT),
            Some(Route {
                travel_time: 169,
                reach_num: 1
            })
        );
        // Reverse: 1 + 50 + 9 + 100; origin in swim area 3 adds 30.
        assert_eq!(
            router.route_to_goal_area(3, None, 1, TFL_DEFAULT),
            Some(Route {
                travel_time: 160,
                reach_num: 6
            })
        );
        assert_eq!(
            router.route_to_goal_area(3, Some([230.0, 0.0, 0.0]), 1, TFL_DEFAULT),
            Some(Route {
                travel_time: 190,
                reach_num: 6
            })
        );
        assert_eq!(
            router.travel_time_to_goal_area(1, None, 2, TFL_DEFAULT),
            101
        );
        assert_eq!(router.reachability_to_goal_area(1, None, 2, TFL_DEFAULT), 1);
        // Team and rocket-jump filtering of the direct links.
        assert_eq!(
            router.route_to_goal_area(1, None, 3, TFL_DEFAULT | TFL_NOTTEAM1),
            Some(Route {
                travel_time: 21,
                reach_num: 2
            })
        );
        assert_eq!(
            router.route_to_goal_area(1, None, 3, TFL_DEFAULT | TFL_ROCKETJUMP),
            Some(Route {
                travel_time: 11,
                reach_num: 3
            })
        );
        // Without TFL_WATER the goal area's contents filter it out.
        assert_eq!(
            router.route_to_goal_area(1, None, 3, TFL_DEFAULT & !TFL_WATER),
            None
        );
        assert_eq!(router.travel_time_to_goal_area(1, None, 3, TFL_AIR), 0);
        // Quirks: same area, invalid areas, goal without reachability.
        assert_eq!(
            router.route_to_goal_area(2, None, 2, 0),
            Some(Route {
                travel_time: 1,
                reach_num: 0
            })
        );
        assert_eq!(router.route_to_goal_area(0, None, 2, TFL_DEFAULT), None);
        assert_eq!(router.route_to_goal_area(1, None, 99, TFL_DEFAULT), None);
        let mut no_goal_reach = single_cluster();
        no_goal_reach.area_settings[3].numreachableareas = 0;
        let mut router = Router::new(&no_goal_reach);
        assert_eq!(router.route_to_goal_area(1, None, 3, TFL_DEFAULT), None);
    }

    #[test]
    fn route_disabled_donotenter_notteam() {
        let aas = single_cluster();
        let mut router = Router::new(&aas);
        assert!(router.enable_routing_area(2, None));
        assert!(router.enable_routing_area(2, Some(false)));
        assert!(!router.enable_routing_area(2, None));
        assert_eq!(router.route_to_goal_area(1, None, 3, TFL_DEFAULT), None);
        assert_eq!(
            router.route_to_goal_area(1, None, 3, TFL_DEFAULT | TFL_NOTTEAM1),
            Some(Route {
                travel_time: 21,
                reach_num: 2
            })
        );
        assert!(!router.enable_routing_area(2, Some(true)));
        assert_eq!(
            router.travel_time_to_goal_area(1, None, 3, TFL_DEFAULT),
            160
        );
        assert!(!router.enable_routing_area(99, Some(false)));

        // Donotenter intermediate area is filtered...
        let mut aas = single_cluster();
        aas.area_settings[2].contents = AREACONTENTS_DONOTENTER;
        let mut router = Router::new(&aas);
        assert_eq!(router.route_to_goal_area(1, None, 3, TFL_DEFAULT), None);
        // ...but a donotenter goal auto-adds TFL_DONOTENTER.
        assert_eq!(
            router.travel_time_to_goal_area(1, None, 2, TFL_DEFAULT),
            101
        );

        // Notteam contents on the entered area.
        let mut aas = single_cluster();
        aas.area_settings[3].contents = AREACONTENTS_WATER | AREACONTENTS_NOTTEAM2;
        let mut router = Router::new(&aas);
        assert_eq!(router.route_to_goal_area(1, None, 3, TFL_DEFAULT), None);
        assert_eq!(
            router.travel_time_to_goal_area(1, None, 3, TFL_DEFAULT | TFL_NOTTEAM2),
            160
        );
    }

    #[test]
    fn route_multi_cluster_portals_exact() {
        let aas = three_clusters();
        let mut router = Router::new(&aas);
        assert_eq!(router.portal_max_travel_time(1), 19);
        assert_eq!(router.portal_max_travel_time(2), 9);
        // 1->3 across one portal: portal cache 12 + area cache 11
        // + portal max 19 = 42; no origin, so reach_num is 0.
        assert_eq!(
            router.route_to_goal_area(1, None, 3, TFL_DEFAULT),
            Some(Route {
                travel_time: 42,
                reach_num: 0
            })
        );
        assert_eq!(
            router.route_to_goal_area(1, Some([-60.0, 0.0, 0.0]), 3, TFL_DEFAULT),
            Some(Route {
                travel_time: 51,
                reach_num: 1
            })
        );
        // Portal start bordering the goal cluster routes inside it.
        assert_eq!(
            router.route_to_goal_area(2, None, 3, TFL_DEFAULT),
            Some(Route {
                travel_time: 11,
                reach_num: 2
            })
        );
        assert_eq!(
            router.route_to_goal_area(2, Some([0.0, 0.0, 0.0]), 3, TFL_DEFAULT),
            Some(Route {
                travel_time: 20,
                reach_num: 2
            })
        );
        // 1->4 across two portals: 51 + 11 + 19 = 81.
        assert_eq!(
            router.route_to_goal_area(1, None, 4, TFL_DEFAULT),
            Some(Route {
                travel_time: 81,
                reach_num: 0
            })
        );
        assert_eq!(
            router.route_to_goal_area(1, Some([-60.0, 0.0, 0.0]), 4, TFL_DEFAULT),
            Some(Route {
                travel_time: 90,
                reach_num: 1
            })
        );
        // Portal start, goal outside both adjacent clusters: the
        // portal cache value and firstreachablearea + 0.
        assert_eq!(
            router.route_to_goal_area(2, None, 4, TFL_DEFAULT),
            Some(Route {
                travel_time: 51,
                reach_num: 2
            })
        );
        // ...succeeding even when unreachable under the flags.
        assert_eq!(
            router.route_to_goal_area(2, None, 4, TFL_AIR),
            Some(Route {
                travel_time: 0,
                reach_num: 2
            })
        );
        assert_eq!(router.route_to_goal_area(1, None, 4, TFL_AIR), None);
    }

    #[test]
    fn route_reachability_iteration() {
        let mut aas = single_cluster();
        aas.reachability[3].traveltype = TRAVEL_ELEVATOR;
        aas.reachability[3].facenum = 7;
        aas.reachability[5].traveltype = TRAVEL_FUNCBOB;
        aas.reachability[5].facenum = 0x0001_0007;
        assert_eq!(next_area_reachability(&aas, 1, 0), 1);
        assert_eq!(next_area_reachability(&aas, 1, 1), 2);
        assert_eq!(next_area_reachability(&aas, 1, 3), 0);
        assert_eq!(next_area_reachability(&aas, 0, 0), 0);
        assert_eq!(next_area_reachability(&aas, 1, 99), 0);
        assert_eq!(reachability_from_num(&aas, 1).areanum, 2);
        assert_eq!(reachability_from_num(&aas, 99), Reachability::default());
        assert_eq!(next_model_reachability(&aas, 0, 7), 3);
        assert_eq!(next_model_reachability(&aas, 3, 7), 5);
        assert_eq!(next_model_reachability(&aas, 5, 7), 0);
        assert!(!bridge_walkable(1));
        assert!(!area_visible(1, 2));
    }
}
