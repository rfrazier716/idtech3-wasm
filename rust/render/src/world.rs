//! Which surfaces of the map a view draws.
//!
//! A view stands in one cluster of the map. The map compiler recorded which
//! clusters can be seen from each one, and the game closes areas behind
//! doors. What is left is cut down to the view's pyramid, then surface by
//! surface: faces turned away, boxes and balls outside the pyramid. Each kept
//! surface also learns which dynamic lights and player shadows can reach it.
//!
//! The answer for one cluster is remembered for the next views, five clusters
//! at a time, the way the game always did. It shows when the set is frozen with
//! `r_lockpvs` and in what `r_showcluster` prints.

use alloc::vec;
use alloc::vec::Vec;

use crate::decal::Plane;
use crate::vector::{Vec3, dot, minus};

/// Clusters a map remembers at once.
const REMEMBERED: usize = 5;
/// At most this many dynamic lights reach the map; each is one bit.
pub const MOST_LAMPS: usize = 32;
/// At most this many player shadows reach the map.
pub const MOST_SHADOWS: usize = 16;
/// Surfaces need this much room on the wrong side before they count as
/// facing away: rounding in the compiler and the card leaves gaps otherwise.
const FACING_SLACK: f32 = 8.0;
/// What the visible bounds start at, before any leaf is seen. A view that
/// sees no leaf reports these.
const UNSEEN: f32 = 99999.0;

/// How a surface may be thrown out early.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reach {
    /// The plane of a flat face. Decides alone: a face is never tested by
    /// box or ball for the view, only for lights.
    pub plane: Option<Plane>,
    pub bounds: Option<[Vec3; 2]>,
    pub ball: Option<(Vec3, f32)>,
}

impl Reach {
    fn is_everywhere(&self) -> bool {
        self.plane.is_none() && self.bounds.is_none() && self.ball.is_none()
    }
}

/// The sides of a face its material draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    Front,
    Back,
    Both,
}

/// What a surface is made of. Only faces, curves and triangle soups carry
/// light bits to drawing; anything else is drawn unlit by dynamic lights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fabric {
    Face,
    Curve,
    Soup,
    Flare,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub fabric: Fabric,
    pub reach: Reach,
    pub facing: Facing,
}

/// A split of space, as the map file stores it: a child below zero is leaf
/// `-1 - child`.
#[derive(Clone, Copy, Debug)]
pub struct Split {
    pub plane: Plane,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub children: [i32; 2],
}

#[derive(Clone, Debug)]
pub struct Leaf {
    pub mins: Vec3,
    pub maxs: Vec3,
    /// Negative outside the map.
    pub cluster: i32,
    pub area: i32,
    /// Into the map's list of leaf surfaces.
    pub first_surface: u32,
    pub surface_count: u32,
}

/// Which clusters see which, one row of bits per cluster.
#[derive(Clone, Debug)]
pub struct Sight {
    pub row_bytes: usize,
    pub rows: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    Split(u32),
    Leaf(u32),
}

/// Something that is not a map: a child or a leaf surface points nowhere.
#[derive(Debug, PartialEq, Eq)]
pub struct Broken;

/// The parts of a map that decide what is visible.
pub struct Map {
    splits: Vec<Split>,
    leaves: Vec<Leaf>,
    /// The parent split of each leaf, for marking upwards.
    leaf_parents: Vec<Option<u32>>,
    split_parents: Vec<Option<u32>>,
    leaf_surfaces: Vec<u32>,
    surfaces: Vec<Surface>,
    /// Only the first this many surfaces belong to the world itself; the rest
    /// are doors and platforms, drawn as entities.
    world_surfaces: usize,
    clusters: i32,
    sight: Option<Sight>,
}

impl Map {
    pub fn new(
        splits: Vec<Split>,
        leaves: Vec<Leaf>,
        leaf_surfaces: Vec<u32>,
        surfaces: Vec<Surface>,
        world_surfaces: usize,
        clusters: i32,
        sight: Option<Sight>,
    ) -> Result<Self, Broken> {
        let node = |child: i32| -> Result<Node, Broken> {
            if child >= 0 {
                let i = child as u32;
                if (i as usize) < splits.len() {
                    Ok(Node::Split(i))
                } else {
                    Err(Broken)
                }
            } else {
                let i = (-1 - child) as u32;
                if (i as usize) < leaves.len() {
                    Ok(Node::Leaf(i))
                } else {
                    Err(Broken)
                }
            }
        };
        for split in &splits {
            for &child in &split.children {
                node(child)?;
            }
        }
        for leaf in &leaves {
            let end = leaf.first_surface as u64 + leaf.surface_count as u64;
            if end > leaf_surfaces.len() as u64 {
                return Err(Broken);
            }
        }
        if splits.is_empty() && leaves.is_empty() {
            return Err(Broken);
        }
        let world_surfaces = world_surfaces.min(surfaces.len());
        let mut map = Map {
            leaf_parents: vec![None; leaves.len()],
            split_parents: vec![None; splits.len()],
            splits,
            leaves,
            leaf_surfaces,
            surfaces,
            world_surfaces,
            clusters,
            sight,
        };
        // Parents as found walking down from the root; the last walk to reach
        // a node decides, and nodes the root does not reach have none.
        if !map.splits.is_empty() {
            let mut stack = vec![0u32];
            let mut steps = 0usize;
            let limit = 4 * (map.splits.len() + map.leaves.len()) + 4;
            while let Some(at) = stack.pop() {
                steps += 1;
                if steps > limit {
                    return Err(Broken); // not a tree
                }
                for &child in map.splits[at as usize].children.iter().rev() {
                    match map.child(child) {
                        Node::Split(s) => {
                            map.split_parents[s as usize] = Some(at);
                            stack.push(s);
                        }
                        Node::Leaf(l) => map.leaf_parents[l as usize] = Some(at),
                    }
                }
            }
        }
        Ok(map)
    }

    fn root(&self) -> Node {
        if self.splits.is_empty() {
            Node::Leaf(0)
        } else {
            Node::Split(0)
        }
    }

    fn leaf_at(&self, point: Vec3) -> &Leaf {
        let mut node = self.root();
        loop {
            match node {
                Node::Leaf(l) => return &self.leaves[l as usize],
                Node::Split(s) => {
                    let split = &self.splits[s as usize];
                    let side = dot(point, split.plane.normal) - split.plane.dist;
                    // Negated on purpose: NaN takes the back child, as in C.
                    #[allow(clippy::neg_cmp_op_on_partial_ord)]
                    let back = !(side > 0.0);
                    node = self.child(split.children[usize::from(back)]);
                }
            }
        }
    }

    fn child(&self, child: i32) -> Node {
        if child >= 0 {
            Node::Split(child as u32)
        } else {
            Node::Leaf((-1 - child) as u32)
        }
    }

    /// The row of clusters `cluster` sees, or none if everything counts.
    fn sees(&self, cluster: Option<i32>) -> Option<&[u8]> {
        let cluster = cluster?;
        let sight = self.sight.as_ref()?;
        if cluster < 0 || cluster >= self.clusters {
            return None;
        }
        let start = cluster as usize * sight.row_bytes;
        sight.rows.get(start..start + sight.row_bytes)
    }
}

/// One set of marks: which leaves and splits may be seen from one cluster.
#[derive(Clone)]
struct Marks {
    /// `None` until filled, and after the areas changed.
    cluster: Option<i32>,
    splits: Vec<bool>,
    leaves: Vec<bool>,
}

/// What a map remembers between views. Starts with nothing remembered and
/// every set of marks full: frozen before the first view, everything shows.
pub struct Sightlines {
    sets: [Marks; REMEMBERED],
    current: usize,
    /// Per surface, the light and shadow bits of this view, if it is seen.
    seen: Vec<Option<[u32; 2]>>,
    /// The answer of the last view, kept so that views allocate nothing.
    drawn: Vec<Drawn>,
    beyond: Vec<u32>,
}

impl Sightlines {
    /// The surfaces the last view draws, in the order of the map.
    pub fn drawn(&self) -> &[Drawn] {
        &self.drawn
    }

    /// Surfaces past the world's own that leaves of the last view list.
    /// Doors and platforms skip them when drawn in the same view.
    pub fn beyond(&self) -> &[u32] {
        &self.beyond
    }
}

impl Sightlines {
    pub fn new(map: &Map) -> Self {
        let full = Marks {
            cluster: None,
            splits: vec![true; map.splits.len()],
            leaves: vec![true; map.leaves.len()],
        };
        Sightlines {
            sets: core::array::from_fn(|_| full.clone()),
            current: 0,
            seen: vec![None; map.surfaces.len()],
            drawn: Vec::new(),
            beyond: Vec::new(),
        }
    }
}

/// A dynamic light.
#[derive(Clone, Copy, Debug)]
pub struct Glow {
    pub at: Vec3,
    pub radius: f32,
}

/// A shadow cast by a player: the light that casts it, the ball the shadow
/// falls in, and the plane behind which it cannot fall.
#[derive(Clone, Copy, Debug)]
pub struct Shade {
    pub light: Vec3,
    pub light_radius: f32,
    pub around: Vec3,
    pub around_radius: f32,
    pub behind: Plane,
}

/// Where a door or platform stands: its surfaces are in its own space.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub origin: Vec3,
    pub axis: [Vec3; 3],
    /// The eye in the door's space.
    pub eye: Vec3,
}

impl Placement {
    fn in_world(&self, v: Vec3) -> Vec3 {
        let a = &self.axis;
        core::array::from_fn(|i| v[0] * a[0][i] + v[1] * a[1][i] + v[2] * a[2][i] + self.origin[i])
    }

    /// The box around the eight corners of a box in the door's space.
    fn world_bounds(&self, b: [Vec3; 2]) -> [Vec3; 2] {
        let mut out = [[UNSEEN; 3], [-UNSEEN; 3]];
        for j in 0..8 {
            let w = self.in_world([b[j & 1][0], b[(j >> 1) & 1][1], b[(j >> 2) & 1][2]]);
            for i in 0..3 {
                out[0][i] = out[0][i].min(w[i]);
                out[1][i] = out[1][i].max(w[i]);
            }
        }
        out
    }
}

/// What the view is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// The picture seen, or a portal or mirror in it.
    Picture,
    /// Depth from a dynamic light: back faces, lights but no shadows.
    LampShadow,
    /// Depth for a shadow: back faces, no visibility, no lights.
    Depth,
}

pub struct View<'a> {
    /// Where visibility is decided; behind a portal not where the eye is.
    pub pvs_origin: Vec3,
    pub eye: Vec3,
    pub forward: Vec3,
    /// Left, right, bottom, top, then far if `far_plane`.
    pub frustum: [Plane; 5],
    pub far_plane: bool,
    pub orthographic: bool,
    pub purpose: Purpose,
    /// A bit per area, set where a door is closed.
    pub closed_areas: [u8; 32],
    pub areas_changed: bool,
    pub glows: &'a [Glow],
    pub shades: &'a [Shade],
}

/// Console settings that change the answer.
#[derive(Clone, Copy, Debug)]
pub struct Switches {
    pub no_cull: bool,
    pub no_curves: bool,
    pub face_cull: bool,
    pub lock_pvs: bool,
    pub show_cluster: bool,
    /// `r_showcluster` was changed since the marks were last made.
    pub show_cluster_changed: bool,
}

/// Printed with `r_showcluster`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClusterNote {
    /// The view went back to a cluster still remembered.
    Back { cluster: i32, area: i32, set: usize },
    /// The view entered a cluster and marked it.
    Entered { cluster: i32, area: i32 },
}

#[repr(C)] // handed to C as it is
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drawn {
    pub surface: u32,
    /// Lights and shadows that may reach it; zero unless face, curve or soup.
    pub glows: u32,
    pub shades: u32,
}

/// What a view found besides its surfaces, which are in `Sightlines::drawn`.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    /// Leaves seen, as boxes: mins then maxs.
    pub bounds: [Vec3; 2],
    /// Lights that reach no seen leaf, as bits.
    pub dark_glows: u32,
    /// Lights and shadows taken into account, after the limits.
    pub glows_used: usize,
    pub shades_used: usize,
    /// For `r_speeds`.
    pub leaves_seen: u32,
    pub lit_surfaces: u32,
    pub unlit_surfaces: u32,
    pub note: Option<ClusterNote>,
    /// New marks were made, so the change of `r_showcluster` is taken in.
    pub show_cluster_taken: bool,
}

/// Which side of a plane a box is on: bit 1 something in front, bit 2
/// something behind.
pub(crate) fn box_side(plane: &Plane, mins: Vec3, maxs: Vec3) -> u8 {
    let (mut far, mut near) = (0.0f32, 0.0f32);
    for i in 0..3 {
        let n = plane.normal[i];
        let (towards, away) = if n < 0.0 {
            (mins[i], maxs[i])
        } else {
            (maxs[i], mins[i])
        };
        far += n * towards;
        near += n * away;
    }
    u8::from(far >= plane.dist) | (u8::from(near < plane.dist) << 1)
}

const BEHIND: u8 = 2;
const IN_FRONT: u8 = 1;

fn balls_touch(a: Vec3, ra: f32, b: Vec3, rb: f32) -> bool {
    let sum = ra + rb;
    let d = minus(a, b);
    dot(d, d) <= sum * sum
}

fn boxes_apart(at: Vec3, radius: f32, bounds: &[Vec3; 2]) -> bool {
    (0..3).any(|i| at[i] - radius > bounds[1][i] || at[i] + radius < bounds[0][i])
}

struct Walk<'a> {
    map: &'a Map,
    view: &'a View<'a>,
    marks: Option<&'a Marks>,
    no_cull: bool,
    glows: &'a [Glow],
    shades: &'a [Shade],
    seen: &'a mut Vec<Option<[u32; 2]>>,
    bounds: [Vec3; 2],
    leaves_seen: u32,
}

impl Walk<'_> {
    fn split_marked(&self, s: u32) -> bool {
        self.marks.is_none_or(|m| m.splits[s as usize])
    }

    fn leaf_marked(&self, l: u32) -> bool {
        self.marks.is_none_or(|m| m.leaves[l as usize])
    }

    fn visit(&mut self, mut node: Node, mut planes: u32, mut glows: u32, mut shades: u32) {
        loop {
            let (marked, mins, maxs) = match node {
                Node::Split(s) => {
                    let split = &self.map.splits[s as usize];
                    (self.split_marked(s), split.mins, split.maxs)
                }
                Node::Leaf(l) => {
                    let leaf = &self.map.leaves[l as usize];
                    (self.leaf_marked(l), leaf.mins, leaf.maxs)
                }
            };
            if !marked {
                return;
            }
            if !self.no_cull {
                for (i, plane) in self.view.frustum.iter().enumerate() {
                    if planes & (1 << i) == 0 {
                        continue;
                    }
                    match box_side(plane, mins, maxs) {
                        BEHIND => return,
                        IN_FRONT => planes &= !(1 << i),
                        _ => {}
                    }
                }
            }
            let s = match node {
                Node::Leaf(l) => return self.leaf(l, glows, shades),
                Node::Split(s) => s,
            };
            let split = &self.map.splits[s as usize];
            let (mut front, mut back) = ([0u32; 2], [0u32; 2]);
            for (bits, i, at, radius) in self
                .glows
                .iter()
                .enumerate()
                .filter(|&(i, _)| glows & (1 << i) != 0)
                .map(|(i, g)| (0, i, g.at, g.radius))
                .chain(
                    self.shades
                        .iter()
                        .enumerate()
                        .filter(|&(i, _)| shades & (1 << i) != 0)
                        .map(|(i, s)| (1, i, s.light, s.light_radius)),
                )
            {
                let side = dot(at, split.plane.normal) - split.plane.dist;
                if side > -radius {
                    front[bits] |= 1 << i;
                }
                if side < radius {
                    back[bits] |= 1 << i;
                }
            }
            self.visit(
                self.map.child(split.children[0]),
                planes,
                front[0],
                front[1],
            );
            node = self.map.child(split.children[1]);
            (glows, shades) = (back[0], back[1]);
        }
    }

    fn leaf(&mut self, l: u32, glows: u32, shades: u32) {
        let leaf = &self.map.leaves[l as usize];
        self.leaves_seen += 1;
        for i in 0..3 {
            if leaf.mins[i] < self.bounds[0][i] {
                self.bounds[0][i] = leaf.mins[i];
            }
            if leaf.maxs[i] > self.bounds[1][i] {
                self.bounds[1][i] = leaf.maxs[i];
            }
        }
        let first = leaf.first_surface as usize;
        let list = &self.map.leaf_surfaces[first..first + leaf.surface_count as usize];
        for &surface in list {
            if let Some(seen) = self.seen.get_mut(surface as usize) {
                let bits = seen.get_or_insert([0, 0]);
                bits[0] |= glows;
                bits[1] |= shades;
            }
        }
    }
}

impl Map {
    /// The surfaces `view` draws, in the order of the map, into
    /// `lines.drawn()`. `lines` must have been made for this map.
    pub fn select(&self, lines: &mut Sightlines, view: &View, switches: &Switches) -> Selection {
        let mut selection = Selection::default();
        if view.purpose != Purpose::Depth {
            self.mark(lines, view, switches, &mut selection);
        }
        let glows = &view.glows[..view.glows.len().min(MOST_LAMPS)];
        let shades = &view.shades[..view.shades.len().min(MOST_SHADOWS)];
        selection.glows_used = glows.len();
        selection.shades_used = shades.len();
        let all = |n: usize| if n >= 32 { u32::MAX } else { (1u32 << n) - 1 };
        let (glow_bits, shade_bits) = match view.purpose {
            Purpose::Depth => (0, 0),
            Purpose::LampShadow => (all(glows.len()), 0),
            Purpose::Picture => (all(glows.len()), all(shades.len())),
        };
        let planes = if view.far_plane { 31 } else { 15 };

        let Sightlines {
            sets,
            current,
            seen,
            drawn,
            beyond,
        } = lines;
        drawn.clear();
        beyond.clear();
        seen.iter_mut().for_each(|s| *s = None);
        let mut walk = Walk {
            map: self,
            view,
            marks: (view.purpose != Purpose::Depth).then(|| &sets[*current]),
            no_cull: switches.no_cull,
            glows,
            shades,
            seen,
            bounds: [[UNSEEN; 3], [-UNSEEN; 3]],
            leaves_seen: 0,
        };
        walk.visit(self.root(), planes, glow_bits, shade_bits);
        selection.bounds = walk.bounds;
        selection.leaves_seen = walk.leaves_seen;

        let mut reached = 0u32;
        for (i, bits) in seen.iter().take(self.world_surfaces).enumerate() {
            let Some([glow_bits, shade_bits]) = *bits else {
                continue;
            };
            let surface = &self.surfaces[i];
            if self.facing_away(surface, view, switches, None) {
                reached |= glow_bits;
                continue;
            }
            let glows = lit_by(surface, glows, glow_bits);
            let shades = shaded_by(surface, shades, shade_bits);
            if glows != 0 {
                selection.lit_surfaces += 1;
            } else {
                selection.unlit_surfaces += 1;
            }
            drawn.push(Drawn {
                surface: i as u32,
                glows,
                shades,
            });
            reached |= glow_bits;
        }
        selection.dark_glows = !reached;
        beyond.extend(
            seen.iter()
                .enumerate()
                .skip(self.world_surfaces)
                .filter(|(_, s)| s.is_some())
                .map(|(i, _)| i as u32),
        );
        selection
    }

    /// Thrown out before lighting: turned away or outside the pyramid.
    fn facing_away(
        &self,
        surface: &Surface,
        view: &View,
        switches: &Switches,
        door: Option<&Placement>,
    ) -> bool {
        let reach = &surface.reach;
        if switches.no_cull || reach.is_everywhere() {
            return false;
        }
        if switches.no_curves && surface.fabric == Fabric::Curve {
            return true;
        }
        if let Some(plane) = reach.plane {
            if !switches.face_cull || surface.facing == Facing::Both {
                return false;
            }
            // Shadow depth is drawn from the back faces.
            let front = (surface.facing == Facing::Front) == (view.purpose == Purpose::Picture);
            if view.orthographic {
                let d = dot(view.forward, plane.normal);
                return if front { d > 0.0 } else { d < 0.0 };
            }
            let eye = door.map_or(view.eye, |p| p.eye);
            let d = dot(eye, plane.normal);
            return if front {
                d < plane.dist - FACING_SLACK
            } else {
                d > plane.dist + FACING_SLACK
            };
        }
        let planes = &view.frustum[..if view.far_plane { 5 } else { 4 }];
        if let Some((center, radius)) = reach.ball {
            let center = door.map_or(center, |p| p.in_world(center));
            if planes
                .iter()
                .any(|p| dot(center, p.normal) - p.dist < -radius)
            {
                return true;
            }
        }
        if let Some(mut bounds) = reach.bounds {
            if let Some(p) = door {
                bounds = p.world_bounds(bounds);
            }
            if planes
                .iter()
                .any(|p| box_side(p, bounds[0], bounds[1]) == BEHIND)
            {
                return true;
            }
        }
        false
    }

    /// Which of the given surfaces of a door or platform are drawn, and with
    /// which lights. `surfaces` are numbers past the map's own surfaces, in
    /// the order to draw; the caller has dropped those already drawn in the
    /// view. Only the first light is asked about, and only when `lit`: the
    /// game checks doors against one bit, and never against shadows.
    pub fn select_door(
        &self,
        surfaces: &[u32],
        door: &Placement,
        view: &View,
        switches: &Switches,
        lit: bool,
        out: &mut Vec<Drawn>,
    ) {
        out.clear();
        for &i in surfaces {
            let Some(surface) = self.surfaces.get(i as usize) else {
                continue;
            };
            if self.facing_away(surface, view, switches, Some(door)) {
                continue;
            }
            let glows = lit_by(surface, view.glows, u32::from(lit));
            out.push(Drawn {
                surface: i,
                glows: u32::from(glows != 0),
                shades: 0,
            });
        }
    }

    fn mark(
        &self,
        lines: &mut Sightlines,
        view: &View,
        switches: &Switches,
        selection: &mut Selection,
    ) {
        if switches.lock_pvs {
            return;
        }
        let here = self.leaf_at(view.pvs_origin);
        let cluster = here.cluster;
        if view.areas_changed || switches.show_cluster_changed {
            for set in &mut lines.sets {
                set.cluster = None;
            }
        } else if let Some(set) = lines.sets.iter().position(|s| s.cluster == Some(cluster)) {
            if switches.show_cluster && lines.sets[set].cluster != lines.sets[lines.current].cluster
            {
                selection.note = Some(ClusterNote::Back {
                    cluster,
                    area: here.area,
                    set,
                });
            }
            lines.current = set;
            return;
        }
        lines.current = (lines.current + 1) % REMEMBERED;
        selection.show_cluster_taken = true;
        if switches.show_cluster {
            selection.note = Some(ClusterNote::Entered {
                cluster,
                area: here.area,
            });
        }
        let sees = self.sees(Some(cluster));
        let set = &mut lines.sets[lines.current];
        set.cluster = Some(cluster);
        set.splits.iter_mut().for_each(|m| *m = false);
        set.leaves.iter_mut().for_each(|m| *m = false);
        for (l, leaf) in self.leaves.iter().enumerate() {
            let c = leaf.cluster;
            if c < 0 || c >= self.clusters {
                continue;
            }
            if sees.is_some_and(|row| {
                row.get(c as usize >> 3)
                    .is_none_or(|b| b & (1 << (c & 7)) == 0)
            }) {
                continue;
            }
            let area = leaf.area as usize;
            if view
                .closed_areas
                .get(area >> 3)
                .is_some_and(|b| b & (1 << (area & 7)) != 0)
            {
                continue;
            }
            if set.leaves[l] {
                continue;
            }
            set.leaves[l] = true;
            let mut up = self.leaf_parents[l];
            while let Some(s) = up {
                if set.splits[s as usize] {
                    break;
                }
                set.splits[s as usize] = true;
                up = self.split_parents[s as usize];
            }
        }
    }
}

/// The lights that may reach a drawn surface.
fn lit_by(surface: &Surface, glows: &[Glow], mut bits: u32) -> u32 {
    let reach = &surface.reach;
    for (i, g) in glows.iter().enumerate() {
        if bits & (1 << i) == 0 {
            continue;
        }
        let off_plane = reach.plane.is_some_and(|p| {
            let d = dot(g.at, p.normal) - p.dist;
            d < -g.radius || d > g.radius
        });
        let off_box = !off_plane
            && reach
                .bounds
                .is_some_and(|b| boxes_apart(g.at, g.radius, &b));
        let off_ball = !off_plane
            && !off_box
            && reach
                .ball
                .is_some_and(|(c, r)| !balls_touch(g.at, g.radius, c, r));
        if off_plane || off_box || off_ball {
            bits &= !(1 << i);
        }
    }
    if carries_bits(surface) { bits } else { 0 }
}

/// The player shadows that may fall on a drawn surface.
fn shaded_by(surface: &Surface, shades: &[Shade], mut bits: u32) -> u32 {
    let reach = &surface.reach;
    for (i, s) in shades.iter().enumerate() {
        if bits & (1 << i) == 0 {
            continue;
        }
        let off_plane = reach.plane.is_some_and(|p| {
            let d = dot(s.light, p.normal) - p.dist;
            d < -s.light_radius || d > s.light_radius
        });
        let off_box = !off_plane
            && reach.bounds.is_some_and(|b| {
                boxes_apart(s.light, s.light_radius, &b)
                    || box_side(&s.behind, b[0], b[1]) == BEHIND
            });
        let off_ball = !off_plane
            && !off_box
            && reach.ball.is_some_and(|(c, r)| {
                !balls_touch(s.around, s.around_radius, c, r)
                    || dot(c, s.behind.normal) - s.behind.dist < -r
            });
        if off_plane || off_box || off_ball {
            bits &= !(1 << i);
        }
    }
    if carries_bits(surface) { bits } else { 0 }
}

fn carries_bits(surface: &Surface) -> bool {
    matches!(surface.fabric, Fabric::Face | Fabric::Curve | Fabric::Soup)
}
