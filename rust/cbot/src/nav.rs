//! AAS-graph-lite: a five-lump `.aas` parser and Dijkstra routing.
//!
//! Only the lumps routing needs are read: planes, areas, area
//! settings, reachabilities, and nodes (`aasfile.h` lump indices
//! 2, 7, 8, 9, 10). Version 5 files scramble the header after the
//! ident and version (`AAS_DData` in `be_aas_file.c`: byte `i` XOR
//! `i * 119`); the lumps themselves are plain little-endian. Every
//! offset, count, and reference is bounds-checked before use: the
//! bytes come from a map pack a server pointed the client at, and a
//! hostile or truncated file must degrade to steering fallback,
//! never panic.
//!
//! The BSP checksum in the header is reported, not gated on: a
//! mismatch is a warning the host prints, because the recorded
//! checksum discrepancy for the harness maps is still unexplained
//! and botlib's own hard gate would refuse maps the instrument can
//! demonstrably route on. Missing, unreadable, or invalid AAS
//! returns `None` and slice 1 steering takes over.
use alloc::collections::BinaryHeap;
use alloc::vec::Vec;
use core::cmp::Reverse;

/// Travel types (`aasfile.h`). Only the low 24 bits are the type;
/// the high byte carries team flags.
pub mod travel {
    pub const INVALID: i32 = 1;
    pub const WALK: i32 = 2;
    pub const CROUCH: i32 = 3;
    pub const BARRIER_JUMP: i32 = 4;
    pub const JUMP: i32 = 5;
    pub const LADDER: i32 = 6;
    pub const WALK_OFF_LEDGE: i32 = 7;
    pub const SWIM: i32 = 8;
    pub const WATER_JUMP: i32 = 9;
    pub const TELEPORT: i32 = 10;
    pub const ELEVATOR: i32 = 11;
    pub const ROCKET_JUMP: i32 = 12;
    pub const BFG_JUMP: i32 = 13;
    pub const GRAPPLE: i32 = 14;
    pub const DOUBLE_JUMP: i32 = 15;
    pub const RAMP_JUMP: i32 = 16;
    pub const STRAFE_JUMP: i32 = 17;
    pub const JUMP_PAD: i32 = 18;
    pub const FUNC_BOB: i32 = 19;
}

/// Area contents bits routing reads (`aasfile.h`).
pub mod area_contents {
    pub const WATER: i32 = 1;
    pub const LAVA: i32 = 2;
    pub const SLIME: i32 = 4;
    pub const TELEPORTER: i32 = 64;
    pub const JUMP_PAD: i32 = 128;
    pub const DO_NOT_ENTER: i32 = 256;
}

const AAS_IDENT: i32 =
    (('S' as i32) << 24) | (('A' as i32) << 16) | (('A' as i32) << 8) | 'E' as i32;
const HEADER_LEN: usize = 124; // ident, version, checksum, 14 lumps
const LUMP_PLANES: usize = 2;
const LUMP_AREAS: usize = 7;
const LUMP_AREA_SETTINGS: usize = 8;
const LUMP_REACHABILITY: usize = 9;
const LUMP_NODES: usize = 10;
// Record sizes from aasfile.h: plane 3f+f+i, area 3i+9f,
// settings 7i, reachability 3i+6f+i+u16+pad, node 3i.
const PLANE_LEN: usize = 20;
const AREA_LEN: usize = 48;
const SETTINGS_LEN: usize = 28;
const REACH_LEN: usize = 44;
const NODE_LEN: usize = 12;
// Sanity caps: the largest harness map has ~3.9k areas and ~16k
// nodes. Caps keep a hostile header from forcing huge allocations;
// a real map beyond them falls back to steering.
const MAX_PLANES: usize = 1 << 18;
const MAX_AREAS: usize = 1 << 16;
const MAX_REACH: usize = 1 << 18;
const MAX_NODES: usize = 1 << 18;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub center: [f32; 3],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AreaSettings {
    pub contents: i32,
    pub flags: i32,
    pub presence: i32,
    pub num_reachable: i32,
    pub first_reachable: i32,
}

/// One reachability: travel from the owning area to `area` by
/// moving from `start` to `end` in the manner `travel` names.
/// `time` is the file's travel time in centiseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reach {
    pub area: i32,
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub travel: i32,
    pub time: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Node {
    plane: i32,
    children: [i32; 2],
}

/// What kind of map goal an entity-lump entry makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalKind {
    /// An item, by stock item-table index (the snapshot's
    /// `model_index` for items).
    Item(i32),
    /// A deathmatch spawn point: a tour waypoint.
    Spawn,
    /// A bot-roam or trigger-target point: a tour waypoint.
    Roam,
}

/// A goal extracted from the BSP entity lump, with nominal respawn
/// memory for items. `available_at` is server time; the bot sets it
/// when it arrives at an item, so it does not camp a taken pickup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapGoal {
    pub origin: [f32; 3],
    pub kind: GoalKind,
    pub respawn_ms: i32,
    pub available_at: i32,
}

/// A parsed navigation graph plus entity-lump goals. Area numbers
/// are 1-based as in the file; index 0 is the dummy solid area.
#[derive(Clone, Debug, PartialEq)]
pub struct Nav {
    planes: Vec<[f32; 4]>,
    areas: Vec<Area>,
    settings: Vec<AreaSettings>,
    reach: Vec<Reach>,
    nodes: Vec<Node>,
    pub goals: Vec<MapGoal>,
    /// BSP checksum from the AAS header, unscrambled.
    pub bsp_checksum: i32,
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    // Deterministic sqrt via Newton, as in the crate root.
    let value = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if value <= 0.0 {
        return 0.0;
    }
    let mut guess = f32::from_bits((value.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..4 {
        guess = 0.5 * (guess + value / guess);
    }
    guess
}

fn i32_at(bytes: &[u8], offset: usize) -> Option<i32> {
    let raw = bytes.get(offset..offset + 4)?;
    Some(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn f32_at(bytes: &[u8], offset: usize) -> Option<f32> {
    i32_at(bytes, offset).map(|bits| f32::from_bits(bits as u32))
}

fn vec3_at(bytes: &[u8], offset: usize) -> Option<[f32; 3]> {
    Some([
        f32_at(bytes, offset)?,
        f32_at(bytes, offset + 4)?,
        f32_at(bytes, offset + 8)?,
    ])
}

fn finite(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite() && c.abs() < 1.0e7)
}

/// One lump's byte range, validated against the file.
fn lump<'a>(
    bytes: &'a [u8],
    header: &[u8],
    index: usize,
    record: usize,
    cap: usize,
) -> Option<&'a [u8]> {
    // Header after ident/version: checksum, then 14 (ofs, len).
    let at = 4 + index * 8;
    let offset = i32_at(header, at)?;
    let length = i32_at(header, at + 4)?;
    if offset < 0 || length < 0 {
        return None;
    }
    let (offset, length) = (offset as usize, length as usize);
    if length % record != 0 || length / record > cap {
        return None;
    }
    bytes.get(offset..offset.checked_add(length)?)
}

impl Nav {
    /// Parses AAS bytes plus the BSP entity lump. `None` on any
    /// structural problem; the caller falls back to steering.
    pub fn parse(aas: &[u8], entity_lump: &[u8]) -> Option<Nav> {
        if aas.len() < HEADER_LEN || i32_at(aas, 0)? != AAS_IDENT {
            return None;
        }
        let version = i32_at(aas, 4)?;
        if version != 4 && version != 5 {
            return None;
        }
        // Version 5 scrambles everything after ident+version.
        let mut header = [0u8; HEADER_LEN - 8];
        header.copy_from_slice(&aas[8..HEADER_LEN]);
        if version == 5 {
            for (i, byte) in header.iter_mut().enumerate() {
                *byte ^= (i as u8).wrapping_mul(119);
            }
        }
        let bsp_checksum = i32_at(&header, 0)?;

        let plane_bytes = lump(aas, &header, LUMP_PLANES, PLANE_LEN, MAX_PLANES)?;
        let area_bytes = lump(aas, &header, LUMP_AREAS, AREA_LEN, MAX_AREAS)?;
        let settings_bytes = lump(aas, &header, LUMP_AREA_SETTINGS, SETTINGS_LEN, MAX_AREAS)?;
        let reach_bytes = lump(aas, &header, LUMP_REACHABILITY, REACH_LEN, MAX_REACH)?;
        let node_bytes = lump(aas, &header, LUMP_NODES, NODE_LEN, MAX_NODES)?;

        let num_areas = area_bytes.len() / AREA_LEN;
        if num_areas < 2 || settings_bytes.len() / SETTINGS_LEN != num_areas {
            return None;
        }

        let mut planes = Vec::with_capacity(plane_bytes.len() / PLANE_LEN);
        for record in plane_bytes.as_chunks::<PLANE_LEN>().0 {
            let normal = vec3_at(record, 0)?;
            let dist = f32_at(record, 12)?;
            if !finite(normal) || !dist.is_finite() {
                return None;
            }
            planes.push([normal[0], normal[1], normal[2], dist]);
        }

        let mut areas = Vec::with_capacity(num_areas);
        for record in area_bytes.as_chunks::<AREA_LEN>().0 {
            let area = Area {
                mins: vec3_at(record, 12)?,
                maxs: vec3_at(record, 24)?,
                center: vec3_at(record, 36)?,
            };
            if !finite(area.mins) || !finite(area.maxs) || !finite(area.center) {
                return None;
            }
            areas.push(area);
        }

        let mut reach = Vec::with_capacity(reach_bytes.len() / REACH_LEN);
        for record in reach_bytes.as_chunks::<REACH_LEN>().0 {
            let entry = Reach {
                area: i32_at(record, 0)?,
                start: vec3_at(record, 12)?,
                end: vec3_at(record, 24)?,
                travel: i32_at(record, 36)? & 0x00ff_ffff,
                time: u16::from_le_bytes([record[40], record[41]]),
            };
            if !finite(entry.start) || !finite(entry.end) {
                return None;
            }
            reach.push(entry);
        }

        let mut settings = Vec::with_capacity(num_areas);
        for record in settings_bytes.as_chunks::<SETTINGS_LEN>().0 {
            let entry = AreaSettings {
                contents: i32_at(record, 0)?,
                flags: i32_at(record, 4)?,
                presence: i32_at(record, 8)?,
                num_reachable: i32_at(record, 20)?,
                first_reachable: i32_at(record, 24)?,
            };
            // The reachable slice must lie inside the reachability
            // lump; index 0 is the dummy entry files carry.
            let (first, count) = (entry.first_reachable, entry.num_reachable);
            if count < 0 || first < 0 || first as usize + count as usize > reach.len() {
                return None;
            }
            settings.push(entry);
        }
        // Reachability targets must name real areas. The dummy at
        // index 0 is exempt; nothing routes through it.
        for entry in reach.iter().skip(1) {
            if entry.area <= 0 || entry.area as usize >= num_areas {
                return None;
            }
        }

        let mut nodes = Vec::with_capacity(node_bytes.len() / NODE_LEN);
        for record in node_bytes.as_chunks::<NODE_LEN>().0 {
            let node = Node {
                plane: i32_at(record, 0)?,
                children: [i32_at(record, 4)?, i32_at(record, 8)?],
            };
            nodes.push(node);
        }
        if nodes.len() < 2 {
            return None;
        }
        for node in nodes.iter().skip(1) {
            if node.plane < 0 || node.plane as usize >= planes.len() {
                return None;
            }
            for child in node.children {
                let ok = if child > 0 {
                    (child as usize) < nodes.len()
                } else {
                    (-child as usize) < num_areas
                };
                if !ok {
                    return None;
                }
            }
        }

        Some(Nav {
            planes,
            areas,
            settings,
            reach,
            nodes,
            goals: parse_entity_goals(entity_lump),
            bsp_checksum,
        })
    }

    pub fn area_count(&self) -> usize {
        self.areas.len()
    }

    pub fn area(&self, area: i32) -> Option<&Area> {
        self.areas.get(area as usize)
    }

    pub fn settings(&self, area: i32) -> Option<&AreaSettings> {
        self.settings.get(area as usize)
    }

    /// The area containing `point`, 0 for solid/outside. Walks the
    /// node tree from node 1, as `AAS_PointAreaNum` does; the step
    /// cap keeps a cyclic hostile tree from looping forever.
    pub fn point_area(&self, point: [f32; 3]) -> i32 {
        let mut node_num = 1i32;
        let mut steps = 0usize;
        while node_num > 0 {
            steps += 1;
            if steps > self.nodes.len() + 1 {
                return 0;
            }
            let Some(node) = self.nodes.get(node_num as usize) else {
                return 0;
            };
            let Some(plane) = self.planes.get(node.plane as usize) else {
                return 0;
            };
            let dist = point[0] * plane[0] + point[1] * plane[1] + point[2] * plane[2] - plane[3];
            node_num = if dist > 0.0 {
                node.children[0]
            } else {
                node.children[1]
            };
        }
        -node_num
    }

    pub fn has_reachability(&self, area: i32) -> bool {
        self.settings(area)
            .is_some_and(|settings| settings.num_reachable > 0)
    }

    /// The reachable area at or near `point`. Most AAS areas are
    /// convex subdivisions with no outgoing reachabilities; only
    /// grounded/swim areas route. Botlib's fuzzy lookup probes a
    /// small grid around the point for an area that routes
    /// (`BotFuzzyPointReachabilityArea`); this does the same with
    /// point samples instead of area traces. Falls back to the
    /// raw point area, then 0.
    pub fn fuzzy_area(&self, point: [f32; 3]) -> i32 {
        let raw = self.point_area(point);
        if self.has_reachability(raw) {
            return raw;
        }
        let mut best = 0i32;
        let mut best_dist = f32::MAX;
        for dz in [0.0f32, 12.0, -12.0, 24.0] {
            for dx in [0.0f32, 8.0, -8.0, 16.0, -16.0] {
                for dy in [0.0f32, 8.0, -8.0, 16.0, -16.0] {
                    if dx == 0.0 && dy == 0.0 && dz == 0.0 {
                        continue;
                    }
                    let area = self.point_area([point[0] + dx, point[1] + dy, point[2] + dz]);
                    if self.has_reachability(area) {
                        let dist = dx * dx + dy * dy + dz * dz;
                        if dist < best_dist {
                            best_dist = dist;
                            best = area;
                        }
                    }
                }
            }
            if best != 0 {
                return best;
            }
        }
        raw
    }

    /// Whether routing may use this reachability. Rocket/BFG/
    /// grapple travel is excluded: the instrument does not spend
    /// health or ammunition to navigate. Invalid and unknown types
    /// are excluded; everything else has a steering behavior.
    pub fn travel_allowed(travel: i32) -> bool {
        matches!(
            travel,
            travel::WALK
                | travel::CROUCH
                | travel::BARRIER_JUMP
                | travel::JUMP
                | travel::LADDER
                | travel::WALK_OFF_LEDGE
                | travel::SWIM
                | travel::WATER_JUMP
                | travel::TELEPORT
                | travel::ELEVATOR
                | travel::DOUBLE_JUMP
                | travel::RAMP_JUMP
                | travel::STRAFE_JUMP
                | travel::JUMP_PAD
                | travel::FUNC_BOB
        )
    }

    /// Routing cost of one reachability in world units: the
    /// walk across the owning area to the crossing plus the
    /// crossing itself, plus a penalty for travel that is slow,
    /// risky, or easy to fumble. The file's travel time alone is
    /// nearly constant per crossing and would route through
    /// arbitrary detours.
    fn reach_cost(&self, from_area: i32, entry: &Reach) -> u32 {
        let center = self.area(from_area).map_or(entry.start, |area| area.center);
        let walk = dist(center, entry.start) + dist(entry.start, entry.end);
        let penalty = match entry.travel {
            travel::CROUCH => 160,
            travel::SWIM => 220,
            travel::BARRIER_JUMP | travel::JUMP | travel::WATER_JUMP => 30,
            travel::DOUBLE_JUMP | travel::RAMP_JUMP | travel::STRAFE_JUMP => 140,
            travel::WALK_OFF_LEDGE => 30,
            travel::TELEPORT | travel::JUMP_PAD => 0,
            travel::LADDER | travel::ELEVATOR | travel::FUNC_BOB => 120,
            _ => 0,
        };
        walk as u32 + u32::from(entry.time) + penalty
    }

    /// Dijkstra from `from` over allowed reachabilities. Returns
    /// (cost, parent reachability index) per area; cost is
    /// `u32::MAX` for unreachable. Areas flagged do-not-enter or
    /// filled with lava/slime are not routed through, except the
    /// start area itself (the bot may already be standing there).
    pub fn route_from(&self, from: i32) -> (Vec<u32>, Vec<i32>) {
        let count = self.areas.len();
        let mut cost = alloc::vec![u32::MAX; count];
        let mut parent = alloc::vec![-1i32; count];
        if from <= 0 || from as usize >= count {
            return (cost, parent);
        }
        let mut heap = BinaryHeap::new();
        cost[from as usize] = 0;
        heap.push(Reverse((0u32, from)));
        while let Some(Reverse((here_cost, area))) = heap.pop() {
            if here_cost != cost[area as usize] {
                continue;
            }
            let Some(settings) = self.settings(area) else {
                continue;
            };
            let first = settings.first_reachable as usize;
            let end = first + settings.num_reachable as usize;
            for index in first..end {
                let Some(entry) = self.reach.get(index) else {
                    continue;
                };
                if !Self::travel_allowed(entry.travel) {
                    continue;
                }
                let target = entry.area;
                if target != from
                    && let Some(target_settings) = self.settings(target)
                {
                    let contents = target_settings.contents;
                    if contents & area_contents::DO_NOT_ENTER != 0
                        || contents & (area_contents::LAVA | area_contents::SLIME) != 0
                    {
                        continue;
                    }
                }
                let next = here_cost.saturating_add(self.reach_cost(area, entry));
                if next < cost[target as usize] {
                    cost[target as usize] = next;
                    parent[target as usize] = index as i32;
                    heap.push(Reverse((next, target)));
                }
            }
        }
        (cost, parent)
    }

    /// The reachability steps from `from` to `to` given a
    /// [`Nav::route_from`] parent map, in travel order. Empty when
    /// `to` is `from` or unreachable.
    pub fn route_steps(&self, parent: &[i32], from: i32, to: i32) -> Vec<Reach> {
        let mut steps = Vec::new();
        let mut area = to;
        let mut guard = 0usize;
        while area != from && area > 0 {
            guard += 1;
            if guard > self.areas.len() + 1 {
                return Vec::new();
            }
            let Some(&index) = parent.get(area as usize) else {
                return Vec::new();
            };
            if index < 0 {
                return Vec::new();
            }
            let Some(entry) = self.reach.get(index as usize) else {
                return Vec::new();
            };
            steps.push(*entry);
            // Parents record reachability indices; the owning
            // area of that reachability is the previous area.
            area = self.reach_owner(index as usize);
            if area <= 0 {
                return Vec::new();
            }
        }
        steps.reverse();
        steps
    }

    fn reach_owner(&self, index: usize) -> i32 {
        // Settings slices partition the reachability lump in area
        // order, so a binary search over first_reachable finds the
        // owner. Areas with no reachabilities share the next
        // area's first index; the search takes the last area whose
        // slice contains the index.
        let mut lo = 1usize;
        let mut hi = self.settings.len();
        let mut owner = 0i32;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let settings = &self.settings[mid];
            let first = settings.first_reachable as usize;
            let end = first + settings.num_reachable as usize;
            if index < first {
                hi = mid;
            } else if index >= end {
                lo = mid + 1;
            } else {
                owner = mid as i32;
                break;
            }
        }
        owner
    }
}

/// Classname to (goal kind, nominal respawn ms). Item indices are
/// the stock item-table order the snapshot carries. Respawn times
/// are the stock nominal values: weapons/ammo/health/armor cycle
/// fast, megahealth and powerups slowly. Memory only needs the
/// right order of magnitude to avoid camping a taken item.
fn classname_goal(classname: &[u8]) -> Option<(GoalKind, i32)> {
    use GoalKind::Item;
    Some(match classname {
        b"item_armor_shard" => (Item(1), 25_000),
        b"item_armor_combat" => (Item(2), 25_000),
        b"item_armor_body" => (Item(3), 25_000),
        b"item_health_small" => (Item(4), 25_000),
        b"item_health" => (Item(5), 25_000),
        b"item_health_large" => (Item(6), 25_000),
        b"item_health_mega" => (Item(7), 120_000),
        b"weapon_gauntlet" => (Item(8), 5_000),
        b"weapon_shotgun" => (Item(9), 5_000),
        b"weapon_machinegun" => (Item(10), 5_000),
        b"weapon_grenadelauncher" => (Item(11), 5_000),
        b"weapon_rocketlauncher" => (Item(12), 5_000),
        b"weapon_lightning" => (Item(13), 5_000),
        b"weapon_railgun" => (Item(14), 5_000),
        b"weapon_plasmagun" => (Item(15), 5_000),
        b"weapon_bfg" => (Item(16), 5_000),
        b"ammo_shells" => (Item(18), 40_000),
        b"ammo_bullets" => (Item(19), 40_000),
        b"ammo_grenades" => (Item(20), 40_000),
        b"ammo_cells" => (Item(21), 40_000),
        b"ammo_lightning" => (Item(22), 40_000),
        b"ammo_rockets" => (Item(23), 40_000),
        b"ammo_slugs" => (Item(24), 40_000),
        b"ammo_bfg" => (Item(25), 40_000),
        b"item_quad" => (Item(28), 120_000),
        b"item_enviro" => (Item(29), 60_000),
        b"item_haste" => (Item(30), 120_000),
        b"item_invis" => (Item(31), 120_000),
        b"item_regen" => (Item(32), 120_000),
        b"item_flight" => (Item(33), 60_000),
        b"info_player_deathmatch" => (GoalKind::Spawn, 0),
        b"item_botroam" | b"misc_teleporter_dest" | b"target_position" | b"domination_point" => {
            (GoalKind::Roam, 0)
        }
        _ => return None,
    })
}

/// Extracts goals from BSP entity text: `{ "classname" "..."
/// "origin" "x y z" ... }` blocks. Tolerant by design: unknown
/// keys, missing origins, and malformed numbers skip the entity,
/// never the whole lump.
pub fn parse_entity_goals(entity_lump: &[u8]) -> Vec<MapGoal> {
    let mut goals = Vec::new();
    let mut index = 0usize;
    while index < entity_lump.len() {
        if entity_lump[index] != b'{' {
            index += 1;
            continue;
        }
        // One entity block, no nesting in BSP entity text.
        let start = index;
        while index < entity_lump.len() && entity_lump[index] != b'}' {
            index += 1;
        }
        let block = &entity_lump[start..index.min(entity_lump.len())];
        index += 1;
        if let Some(goal) = parse_entity_block(block) {
            goals.push(goal);
        }
        if goals.len() >= 1024 {
            break;
        }
    }
    goals
}

fn parse_entity_block(block: &[u8]) -> Option<MapGoal> {
    let mut classname: Option<&[u8]> = None;
    let mut origin: Option<[f32; 3]> = None;
    let mut rest = block;
    while let Some((key, after_key)) = next_quoted(rest) {
        let Some((value, after_value)) = next_quoted(after_key) else {
            break;
        };
        rest = after_value;
        match key {
            b"classname" => classname = Some(value),
            b"origin" => origin = parse_origin(value),
            _ => {}
        }
    }
    let (kind, respawn_ms) = classname_goal(classname?)?;
    Some(MapGoal {
        origin: origin?,
        kind,
        respawn_ms,
        available_at: 0,
    })
}

/// The next `"..."` string in `bytes`, and the remainder after it.
fn next_quoted(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let open = bytes.iter().position(|&b| b == b'"')?;
    let after = &bytes[open + 1..];
    let close = after.iter().position(|&b| b == b'"')?;
    Some((&after[..close], &after[close + 1..]))
}

fn parse_origin(value: &[u8]) -> Option<[f32; 3]> {
    let mut parts = [0.0f32; 3];
    let mut count = 0usize;
    for token in value.split(|&b| b == b' ' || b == b'\t') {
        if token.is_empty() {
            continue;
        }
        if count >= 3 {
            return None;
        }
        parts[count] = parse_f32(token)?;
        count += 1;
    }
    if count == 3 && finite(parts) {
        Some(parts)
    } else {
        None
    }
}

/// Small decimal parser for entity origins: optional sign, digits,
/// optional fraction. No exponent in map entity text.
fn parse_f32(token: &[u8]) -> Option<f32> {
    let mut index = 0usize;
    let mut sign = 1.0f32;
    if token.first() == Some(&b'-') {
        sign = -1.0;
        index = 1;
    } else if token.first() == Some(&b'+') {
        index = 1;
    }
    let mut value = 0.0f32;
    let mut digits = 0usize;
    while index < token.len() && token[index].is_ascii_digit() {
        value = value * 10.0 + f32::from(token[index] - b'0');
        index += 1;
        digits += 1;
    }
    if index < token.len() && token[index] == b'.' {
        index += 1;
        let mut place = 0.1f32;
        while index < token.len() && token[index].is_ascii_digit() {
            value += f32::from(token[index] - b'0') * place;
            place *= 0.1;
            index += 1;
            digits += 1;
        }
    }
    if digits == 0 || index != token.len() {
        return None;
    }
    Some(sign * value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn push_i32(out: &mut Vec<u8>, value: i32) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn push_f32(out: &mut Vec<u8>, value: f32) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn push_vec3(out: &mut Vec<u8>, value: [f32; 3]) {
        for component in value {
            push_f32(out, component);
        }
    }

    /// Synthetic AAS: areas 1|2|3 split by x=100 and x=200 planes,
    /// area 4 reachable only by rocket jump. No game assets.
    fn fixture(version: i32) -> Vec<u8> {
        let mut planes = Vec::new();
        for dist in [100.0f32, 200.0] {
            push_vec3(&mut planes, [1.0, 0.0, 0.0]);
            push_f32(&mut planes, dist);
            push_i32(&mut planes, 0);
        }
        let mut areas = Vec::new();
        for area in 0..5 {
            push_i32(&mut areas, area);
            push_i32(&mut areas, 0);
            push_i32(&mut areas, 0);
            let center = [area as f32 * 100.0, 0.0, 0.0];
            push_vec3(&mut areas, [center[0] - 50.0, -50.0, -50.0]);
            push_vec3(&mut areas, [center[0] + 50.0, 50.0, 50.0]);
            push_vec3(&mut areas, center);
        }
        // (num_reachable, first_reachable) per area.
        let slices = [(0, 1), (1, 1), (3, 2), (1, 5), (0, 6)];
        let mut settings = Vec::new();
        for (num, first) in slices {
            push_i32(&mut settings, 0); // contents
            push_i32(&mut settings, 1); // grounded
            push_i32(&mut settings, 6); // presence normal|crouch
            push_i32(&mut settings, 0);
            push_i32(&mut settings, 0);
            push_i32(&mut settings, num);
            push_i32(&mut settings, first);
        }
        let mut reach = Vec::new();
        // Dummy at index 0, then 1->2 walk, 2->1 walk, 2->3 jump,
        // 2->4 rocket jump, 3->2 walk.
        let entries = [
            (0, travel::INVALID),
            (2, travel::WALK),
            (1, travel::WALK),
            (3, travel::JUMP),
            (4, travel::ROCKET_JUMP),
            (2, travel::WALK),
        ];
        for (area, travel_type) in entries {
            push_i32(&mut reach, area);
            push_i32(&mut reach, 0);
            push_i32(&mut reach, 0);
            push_vec3(&mut reach, [0.0; 3]);
            push_vec3(&mut reach, [100.0, 0.0, 0.0]);
            push_i32(&mut reach, travel_type);
            reach.extend_from_slice(&100u16.to_le_bytes());
            reach.extend_from_slice(&[0, 0]);
        }
        let mut nodes = Vec::new();
        for (plane, children) in [(0, [0, 0]), (0, [2, -1]), (1, [-3, -2])] {
            push_i32(&mut nodes, plane);
            push_i32(&mut nodes, children[0]);
            push_i32(&mut nodes, children[1]);
        }

        let lumps: [(usize, &Vec<u8>); 5] = [
            (LUMP_PLANES, &planes),
            (LUMP_AREAS, &areas),
            (LUMP_AREA_SETTINGS, &settings),
            (LUMP_REACHABILITY, &reach),
            (LUMP_NODES, &nodes),
        ];
        let mut out = vec![0u8; HEADER_LEN];
        let mut header = Vec::new();
        push_i32(&mut header, 12345); // bsp checksum
        let mut offset = HEADER_LEN;
        let mut table = [(0i32, 0i32); 14];
        for (index, lump) in &lumps {
            table[*index] = (offset as i32, lump.len() as i32);
            offset += lump.len();
        }
        for (ofs, len) in table {
            push_i32(&mut header, ofs);
            push_i32(&mut header, len);
        }
        if version == 5 {
            for (i, byte) in header.iter_mut().enumerate() {
                *byte ^= (i as u8).wrapping_mul(119);
            }
        }
        out[0..4].copy_from_slice(&AAS_IDENT.to_le_bytes());
        out[4..8].copy_from_slice(&version.to_le_bytes());
        out[8..HEADER_LEN].copy_from_slice(&header);
        for (_, lump) in &lumps {
            out.extend_from_slice(lump);
        }
        out
    }

    const ENTITIES: &[u8] = b"{ \"classname\" \"worldspawn\" } \
        { \"classname\" \"weapon_rocketlauncher\" \"origin\" \"250 0 24\" } \
        { \"classname\" \"info_player_deathmatch\" \"origin\" \"50 -10 24\" } \
        { \"classname\" \"item_botroam\" \"origin\" \"150 20 24\" } \
        { \"classname\" \"misc_teleporter_dest\" \"origin\" \"-50 0 24\" } \
        { \"classname\" \"item_health_mega\" \"origin\" \"bogus\" } \
        { \"classname\" \"trigger_teleport\" \"target\" \"t1\" }";

    #[test]
    fn parses_valid_graph_and_routes() {
        let nav = Nav::parse(&fixture(5), ENTITIES).expect("valid fixture");
        assert_eq!(nav.area_count(), 5);
        assert_eq!(nav.bsp_checksum, 12345);
        assert_eq!(nav.point_area([50.0, 0.0, 0.0]), 1);
        assert_eq!(nav.point_area([150.0, 0.0, 0.0]), 2);
        assert_eq!(nav.point_area([250.0, 0.0, 0.0]), 3);
        let (cost, parent) = nav.route_from(1);
        assert!(cost[3] < u32::MAX, "area 3 reachable by walk+jump");
        let steps = nav.route_steps(&parent, 1, 3);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].travel, travel::WALK);
        assert_eq!(steps[1].travel, travel::JUMP);
        // Rocket-jump-only area is filtered out.
        assert_eq!(cost[4], u32::MAX);
        assert!(nav.route_steps(&parent, 1, 4).is_empty());
        assert_eq!(nav.fuzzy_area([50.0, 0.0, 0.0]), 1);
    }

    #[test]
    fn version4_header_is_not_scrambled() {
        let nav = Nav::parse(&fixture(4), b"").expect("v4 fixture");
        assert_eq!(nav.bsp_checksum, 12345);
        assert_eq!(nav.point_area([150.0, 0.0, 0.0]), 2);
        // A v5 file read as v4 (and vice versa) must not parse as
        // the same graph: the scramble is load-bearing.
        let mut wrong = fixture(5);
        wrong[4..8].copy_from_slice(&4i32.to_le_bytes());
        assert!(Nav::parse(&wrong, b"").is_none());
    }

    #[test]
    fn rejects_truncated_and_hostile_files() {
        let good = fixture(5);
        assert!(Nav::parse(&good[..60], b"").is_none(), "short header");
        assert!(
            Nav::parse(&good[..good.len() - 8], b"").is_none(),
            "truncated lump"
        );
        assert!(Nav::parse(b"", b"").is_none());
        assert!(Nav::parse(&[0xff; 512], b"").is_none(), "bad ident");

        // Impossible lump length in the header.
        let mut hostile = fixture(4);
        let planes_len_at = 8 + 4 + LUMP_PLANES * 8 + 4;
        hostile[planes_len_at..planes_len_at + 4].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(Nav::parse(&hostile, b"").is_none(), "impossible count");

        // Negative offset.
        let mut hostile = fixture(4);
        let areas_ofs_at = 8 + 4 + LUMP_AREAS * 8;
        hostile[areas_ofs_at..areas_ofs_at + 4].copy_from_slice(&(-16i32).to_le_bytes());
        assert!(Nav::parse(&hostile, b"").is_none(), "negative offset");
    }

    #[test]
    fn rejects_bad_references() {
        // Node child naming a nonexistent area. Nodes lump is last.
        let mut bad = fixture(4);
        let node_child_at = bad.len() - NODE_LEN + 4;
        bad[node_child_at..node_child_at + 4].copy_from_slice(&(-99i32).to_le_bytes());
        assert!(Nav::parse(&bad, b"").is_none(), "bad node child");

        // Reachability target naming a nonexistent area: first real
        // reachability record sits after planes+areas+settings.
        let mut bad = fixture(4);
        let reach_at = HEADER_LEN + 2 * PLANE_LEN + 5 * AREA_LEN + 5 * SETTINGS_LEN;
        let target_at = reach_at + REACH_LEN;
        bad[target_at..target_at + 4].copy_from_slice(&99i32.to_le_bytes());
        assert!(Nav::parse(&bad, b"").is_none(), "bad reach target");

        // Settings slice running past the reachability lump.
        let mut bad = fixture(4);
        let settings_at = HEADER_LEN + 2 * PLANE_LEN + 5 * AREA_LEN;
        let num_at = settings_at + SETTINGS_LEN + 20;
        bad[num_at..num_at + 4].copy_from_slice(&500i32.to_le_bytes());
        assert!(Nav::parse(&bad, b"").is_none(), "bad settings slice");
    }

    #[test]
    fn entity_goals_extract_items_spawns_and_roam() {
        let goals = parse_entity_goals(ENTITIES);
        assert_eq!(goals.len(), 4, "{goals:?}");
        assert_eq!(goals[0].kind, GoalKind::Item(12));
        assert_eq!(goals[0].origin, [250.0, 0.0, 24.0]);
        assert_eq!(goals[0].respawn_ms, 5_000);
        assert_eq!(goals[1].kind, GoalKind::Spawn);
        assert_eq!(goals[2].kind, GoalKind::Roam);
        assert_eq!(goals[3].kind, GoalKind::Roam);
        // Malformed origin and origin-less trigger were skipped.
        assert!(parse_entity_goals(b"not entities at all").is_empty());
        assert!(parse_entity_goals(b"").is_empty());
    }

    #[test]
    fn unreachable_goal_has_no_route() {
        let nav = Nav::parse(&fixture(5), b"").expect("fixture");
        let (cost, _) = nav.route_from(3);
        assert_eq!(cost[4], u32::MAX);
        assert!(cost[1] < u32::MAX, "walk back is allowed");
        // From a non-routing area there is no route at all.
        let (cost, _) = nav.route_from(4);
        assert_eq!(cost[1], u32::MAX);
    }
}
