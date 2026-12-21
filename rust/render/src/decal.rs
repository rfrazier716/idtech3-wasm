//! Where impact marks go: a polygon is projected onto the world, and the
//! guest gets the pieces of the surfaces it covers.
//!
//! The order of the pieces is part of the result, because guests ask for a
//! limited number: front to back through the map's tree, and within a leaf
//! in the order of the file.
use alloc::vec::Vec;
use core::mem::swap;
use core::ops::Range;

use formats::bsp::{self, Bsp, Lump, Span};

use crate::vector::{Vec3, cross, dot, minus, plus, roughly_unit, times, unit};

/// Corners of a projected polygon that have an effect. A piece with nearly
/// as many is dropped.
const CORNERS: usize = 64;
/// Surfaces that one polygon can mark.
const SURFACES: usize = 64;
/// What counts as on a plane when a piece is cut.
const THICKNESS: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub dist: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Front = 0,
    Back = 1,
}

impl Plane {
    fn height(&self, point: Vec3) -> f32 {
        dot(point, self.normal) - self.dist
    }

    /// The side that all of the box is on, if it is on one.
    #[inline(never)] // for size
    fn side_of(&self, area: &Area) -> Option<Side> {
        let (front, back) = match self.normal.iter().position(|&n| n == 1.0) {
            // A box that only touches the plane is on one side of it ...
            Some(axis) if self.dist <= area.mins[axis] => (true, false),
            Some(axis) => (self.dist < area.maxs[axis], true),
            // ... unless the plane is at an angle.
            None => {
                let reach = |near: &Vec3, far: &Vec3| {
                    let corner = [0, 1, 2].map(|i| {
                        if self.normal[i] < 0.0 {
                            near[i]
                        } else {
                            far[i]
                        }
                    });
                    dot(self.normal, corner)
                };
                (
                    reach(&area.mins, &area.maxs) >= self.dist,
                    reach(&area.maxs, &area.mins) < self.dist,
                )
            }
        };
        match (front, back) {
            (true, false) => Some(Side::Front),
            (false, true) => Some(Side::Back),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Flat(Plane),
    /// A curved patch, two triangles for each of its cells.
    Curved,
    /// Triangles in any arrangement. Marked only on request.
    Mesh,
}

struct Surface {
    shape: Shape,
    /// In [`MarkedWorld::triangles`].
    triangles: Range<usize>,
}

struct Node {
    plane: Plane,
    /// Front and back. Negative: leaf `-1 - child`.
    children: [i32; 2],
}

/// A map of which no marks can be computed.
#[derive(Debug, PartialEq)]
pub enum Unusable {
    File(bsp::Error),
    /// Something refers to an entry that this part does not have.
    NoSuch(Lump),
}

impl From<bsp::Error> for Unusable {
    fn from(error: bsp::Error) -> Self {
        Self::File(error)
    }
}

/// The surfaces of a map that take marks, and the tree to find them.
pub struct MarkedWorld {
    nodes: Vec<Node>,
    leaves: Vec<Range<usize>>,
    /// Surface numbers, leaf by leaf.
    leaf_surfaces: Vec<u32>,
    /// By number. `None` takes no marks.
    surfaces: Vec<Option<Surface>>,
    triangles: Vec<[Vec3; 3]>,

    // Of the last projection, kept so that the next one need not allocate.
    pending: Vec<i32>,
    covered: Vec<u32>,
    cutter: Cutter,
    pieces: Pieces,
}

impl MarkedWorld {
    /// No surface takes marks until it is [added](Self::add).
    pub fn new(map: &Bsp) -> Result<Self, Unusable> {
        let planes = map.records::<bsp::Plane>(Lump::Planes)?;
        let nodes = map.records::<bsp::Node>(Lump::Nodes)?;
        let leaves = map.records::<bsp::Leaf>(Lump::Leaves)?;
        let leaf_surfaces = map.records::<i32>(Lump::LeafSurfaces)?;
        let surfaces = map.records::<bsp::Surface>(Lump::Surfaces)?.len();

        let child = |child: i32| match child {
            0.. if (child as usize) < nodes.len() => Ok(child),
            ..0 if (!child as usize) < leaves.len() => Ok(child),
            0.. => Err(Unusable::NoSuch(Lump::Nodes)),
            ..0 => Err(Unusable::NoSuch(Lump::Leaves)),
        };
        let range = |(first, count): Span| {
            let range = first as usize..(first as usize).checked_add(count as usize)?;
            (first >= 0 && count >= 0 && range.end <= leaf_surfaces.len()).then_some(range)
        };
        let mut world = Self {
            nodes: Vec::with_capacity(nodes.len()),
            leaves: Vec::with_capacity(leaves.len()),
            leaf_surfaces: leaf_surfaces.iter().map(|number| number as u32).collect(),
            surfaces: (0..surfaces).map(|_| None).collect(),
            triangles: Vec::new(),
            pending: Vec::new(),
            covered: Vec::new(),
            cutter: Cutter::default(),
            pieces: Pieces::default(),
        };
        for node in nodes.iter() {
            let plane = usize::try_from(node.plane)
                .ok()
                .and_then(|at| planes.get(at));
            let bsp::Plane { normal, dist } = plane.ok_or(Unusable::NoSuch(Lump::Planes))?;
            let children = [child(node.children[0])?, child(node.children[1])?];
            world.nodes.push(Node {
                plane: Plane { normal, dist },
                children,
            });
        }
        for leaf in leaves.iter() {
            world
                .leaves
                .push(range(leaf.surfaces).ok_or(Unusable::NoSuch(Lump::LeafSurfaces))?);
        }
        Ok(world)
    }

    /// Lets a surface take marks. Unknown numbers are ignored.
    pub fn add(&mut self, number: usize, shape: Shape, triangles: impl Iterator<Item = [Vec3; 3]>) {
        if let Some(surface) = self.surfaces.get_mut(number) {
            let first = self.triangles.len();
            self.triangles.extend(triangles);
            *surface = Some(Surface {
                shape,
                triangles: first..self.triangles.len(),
            });
        }
    }

    /// The parts of surfaces that the projection covers, until the next call.
    /// `meshes`: also those of [`Shape::Mesh`].
    pub fn project(&mut self, projection: &Projection, meshes: bool, room: Room) -> &Pieces {
        self.pieces.points.clear();
        self.pieces.ends.clear();
        if room.pieces > 0 {
            self.find_covered(projection);
            self.cut_covered(projection, meshes, room);
        }
        &self.pieces
    }

    /// Lists the first [`SURFACES`] surfaces near the projection. Meshes
    /// count, even if they are not wanted.
    fn find_covered(&mut self, projection: &Projection) {
        self.covered.clear();
        self.pending.clear();
        if !self.leaves.is_empty() {
            self.pending
                .push(if self.nodes.is_empty() { -1 } else { 0 });
        }
        while let Some(mut at) = self.pending.pop() {
            while let Ok(node) = usize::try_from(at) {
                let Node { plane, children } = &self.nodes[node];
                let side = plane.side_of(&projection.area);
                if side.is_none() {
                    self.pending.push(children[Side::Back as usize]);
                }
                at = children[side.unwrap_or(Side::Front) as usize];
            }
            for &number in &self.leaf_surfaces[self.leaves[!at as usize].clone()] {
                if self.covered.len() == SURFACES {
                    return;
                }
                // A surface is listed in every leaf it reaches into.
                if let Some(Some(surface)) = self.surfaces.get(number as usize)
                    && !self.covered.contains(&number)
                    && projection.may_mark(&surface.shape)
                {
                    self.covered.push(number);
                }
            }
        }
    }

    fn cut_covered(&mut self, projection: &Projection, meshes: bool, room: Room) {
        let Self {
            covered,
            surfaces,
            triangles,
            cutter,
            pieces,
            ..
        } = self;
        for surface in covered
            .iter()
            .filter_map(|&number| surfaces[number as usize].as_ref())
        {
            if surface.shape == Shape::Mesh && !meshes {
                continue;
            }
            for (i, corners) in triangles[surface.triangles.clone()].iter().enumerate() {
                if surface.shape == Shape::Curved && !projection.hits_curve(corners, i % 2 == 1) {
                    continue;
                }
                let piece = cutter.cut(corners, projection.planes());
                // A smaller piece may still fit after one that does not.
                if piece.is_empty() || pieces.points.len() + piece.len() > room.points {
                    continue;
                }
                pieces.points.extend_from_slice(piece);
                pieces.ends.push(pieces.points.len());
                if pieces.ends.len() == room.pieces {
                    return;
                }
            }
        }
    }
}

struct Area {
    mins: Vec3,
    maxs: Vec3,
}

/// A polygon on its way: the space it sweeps, closed on all sides.
pub struct Projection {
    direction: Vec3,
    area: Area,
    planes: [Plane; CORNERS + 2],
    count: usize,
}

impl Projection {
    /// `None` without any points.
    pub fn new(polygon: &[Vec3], path: Vec3) -> Option<Self> {
        let first = *polygon.first()?;
        let direction = unit(path);

        // Starts 20 units early, to find the leaves in front of a surface.
        // All points count here. The area begins empty, inside out.
        let mut area = Area {
            mins: [99_999.0; 3],
            maxs: [-99_999.0; 3],
        };
        for &point in polygon {
            for reached in [
                point,
                plus(point, path),
                plus(point, times(direction, -20.0)),
            ] {
                for (i, at) in reached.into_iter().enumerate() {
                    area.mins[i] = if at < area.mins[i] { at } else { area.mins[i] };
                    area.maxs[i] = if at > area.maxs[i] { at } else { area.maxs[i] };
                }
            }
        }

        let corners = &polygon[..polygon.len().min(CORNERS)];
        let through = |normal: Vec3, point: Vec3| Plane {
            normal,
            dist: dot(normal, point),
        };
        let mut planes = [Plane {
            normal: [0.0; 3],
            dist: 0.0,
        }; CORNERS + 2];
        for (i, &corner) in corners.iter().enumerate() {
            let edge = minus(corners[(i + 1) % corners.len()], corner);
            // Not simply -path: far from the origin, rounding shows.
            let back = minus(corner, plus(corner, path));
            planes[i] = through(roughly_unit(cross(edge, back)), corner);
        }
        // From 20 units before the polygon to 32 units behind it, no matter
        // how long the path is.
        let mut near = through(direction, first);
        let mut far = through(direction.map(|d| -d), first);
        near.dist -= 32.0;
        far.dist -= 20.0;
        planes[corners.len()] = near;
        planes[corners.len() + 1] = far;
        Some(Self {
            direction,
            area,
            planes,
            count: corners.len() + 2,
        })
    }

    fn planes(&self) -> &[Plane] {
        &self.planes[..self.count]
    }

    fn may_mark(&self, shape: &Shape) -> bool {
        match shape {
            // Goes through the area, and faces the polygon
            Shape::Flat(plane) => {
                // Negated on purpose: NaN counts as facing, as in C.
                #[allow(clippy::neg_cmp_op_on_partial_ord)]
                let facing = !(dot(plane.normal, self.direction) > -0.5);
                plane.side_of(&self.area).is_none() && facing
            }
            Shape::Curved | Shape::Mesh => true,
        }
    }

    /// Whether a triangle of a curve faces the polygon. The second one of a
    /// cell may be turned away a little further.
    fn hits_curve(&self, &[a, b, c]: &[Vec3; 3], second: bool) -> bool {
        let normal = roughly_unit(cross(minus(a, b), minus(c, b)));
        f64::from(dot(normal, self.direction)) < if second { -0.05 } else { -0.1 }
    }
}

/// How much the guest can take.
#[derive(Clone, Copy)]
pub struct Room {
    pub points: usize,
    pub pieces: usize,
}

/// Convex polygons, one after the other.
#[derive(Default)]
pub struct Pieces {
    points: Vec<Vec3>,
    /// Where each piece ends in `points`.
    ends: Vec<usize>,
}

impl Pieces {
    pub fn points(&self) -> &[Vec3] {
        &self.points
    }

    /// Positions in [`Self::points`].
    pub fn ranges(&self) -> impl Iterator<Item = Range<usize>> {
        let starts = core::iter::once(0).chain(self.ends.iter().copied());
        starts.zip(&self.ends).map(|(start, &end)| start..end)
    }
}

/// Cuts polygons.
#[derive(Default)]
struct Cutter {
    piece: Vec<Vec3>,
    rest: Vec<Vec3>,
}

impl Cutter {
    /// What is in front of all planes. Nothing, if it gets too many corners.
    fn cut(&mut self, polygon: &[Vec3], planes: &[Plane]) -> &[Vec3] {
        self.piece.clear();
        self.piece.extend_from_slice(polygon);
        for plane in planes {
            self.rest.clear();
            if self.piece.len() < CORNERS - 2 {
                self.keep_front(plane);
            }
            swap(&mut self.piece, &mut self.rest);
            if self.piece.is_empty() {
                break;
            }
        }
        &self.piece
    }

    /// Puts what is in front of the plane into `rest`.
    fn keep_front(&mut self, plane: &Plane) {
        let side = |height: f32| match height {
            _ if height > THICKNESS => Some(Side::Front),
            _ if height < -THICKNESS => Some(Side::Back),
            _ => None,
        };
        // Lying on the plane is not enough.
        if !self
            .piece
            .iter()
            .any(|&point| plane.height(point) > THICKNESS)
        {
            return;
        }
        let first = self.piece[0];
        let (mut from, mut here) = (first, plane.height(first));
        for to in self.piece[1..].iter().copied().chain([first]) {
            let next = plane.height(to);
            if side(here) != Some(Side::Back) {
                self.rest.push(from);
            }
            if let (Some(a), Some(b)) = (side(here), side(next))
                && a != b
            {
                let part = here / (here - next);
                self.rest.push(plus(from, times(minus(to, from), part)));
            }
            (from, here) = (to, next);
        }
    }
}
