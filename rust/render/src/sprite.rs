//! Sprites: surfaces made of independent quads that turn toward the viewer
//! every frame (`deformVertexes autosprite`), or pivot about their long axis
//! until they face the viewer as much as they can (`deformVertexes
//! autosprite2`, beams and flames).
//!
//! Quads come as the renderer batches them: four positions of four floats each
//! (the last float is never touched), and for pivoting the six triangle corners
//! that draw the quad. Arithmetic keeps the precision of the C it answers to.

use crate::batch::Quad;
use crate::vector::{Vec3, cross, dot, minus, plus, square_root, times};

/// The viewer as a sprite batch sees it, in the batch's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewer {
    pub forward: Vec3,
    pub left: Vec3,
    pub up: Vec3,
    /// Seen in a mirror: a facing sprite's left is turned around.
    pub mirrored: bool,
    /// For an entity drawn with axes that are not of length one: what a facing
    /// sprite's size is multiplied by (the inverse length of the entity's first
    /// axis, or zero when that axis has no length).
    pub shrink: Option<f32>,
}

/// One quad turned toward the viewer: its centre and its half extents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sprite {
    pub centre: Vec3,
    pub left: Vec3,
    pub up: Vec3,
}

/// The six edges of a quad, by corner.
const EDGES: [(usize, usize); 6] = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];

impl Viewer {
    /// `view` are the viewer's forward, left and up directions in the world.
    /// `entity` is the orientation of the entity the batch belongs to, `None`
    /// for the world itself. `stretched` is the entity's first axis when its
    /// axes are not of length one.
    pub fn new(
        view: [Vec3; 3],
        entity: Option<[Vec3; 3]>,
        mirrored: bool,
        stretched: Option<Vec3>,
    ) -> Self {
        let local = |direction: Vec3| match entity {
            Some(axes) => axes.map(|axis| dot(direction, axis)),
            None => direction,
        };
        let shrink = stretched.map(|axis| {
            let length = square_root(dot(axis, axis));
            if length == 0.0 { 0.0 } else { 1.0 / length }
        });
        Viewer {
            forward: local(view[0]),
            left: local(view[1]),
            up: local(view[2]),
            mirrored,
            shrink,
        }
    }

    /// The quad `corners` rebuilt as a square facing the viewer, about the
    /// average of its corners and as wide as its first corner is far from it.
    pub fn face(&self, corners: &[[f32; 4]; 4]) -> Sprite {
        let centre: Vec3 = core::array::from_fn(|k| {
            0.25 * (corners[0][k] + corners[1][k] + corners[2][k] + corners[3][k])
        });
        let first = [corners[0][0], corners[0][1], corners[0][2]];
        let reach = minus(first, centre);
        let radius = square_root(dot(reach, reach)) * 0.707;
        let mut left = times(self.left, radius);
        let mut up = times(self.up, radius);
        if self.mirrored {
            // Subtracted from zero, so a zero stays positive.
            left = minus([0.0; 3], left);
        }
        if let Some(shrink) = self.shrink {
            left = times(left, shrink);
            up = times(up, shrink);
        }
        Sprite { centre, left, up }
    }

    /// Every whole quad of `positions` rebuilt as a facing square.
    pub fn face_all<'a>(&'a self, positions: &'a [[f32; 4]]) -> impl Iterator<Item = Sprite> + 'a {
        positions
            .as_chunks::<4>()
            .0
            .iter()
            .map(|quad| self.face(quad))
    }

    /// Turns the quad `corners` about the line through the middles of its two
    /// shortest edges, so that it is as broad as it can be toward the viewer.
    /// `corner_ids` are the batch numbers of the four corners and `triangles`
    /// the six corners that draw the quad: an edge drawn in its own order
    /// keeps its side, one never drawn so is flipped.
    pub fn pivot(&self, corners: &mut [[f32; 4]; 4], first_id: u32, triangles: &[u16; 6]) {
        let at = |c: &[[f32; 4]; 4], i: usize| [c[i][0], c[i][1], c[i][2]];
        let mut shortest = [(0usize, 999_999.0f32); 2];
        for (edge, &(a, b)) in EDGES.iter().enumerate() {
            let along = minus(at(corners, a), at(corners, b));
            let length = dot(along, along);
            if length < shortest[0].1 {
                shortest[1] = shortest[0];
                shortest[0] = (edge, length);
            } else if length < shortest[1].1 {
                shortest[1] = (edge, length);
            }
        }
        let middles = shortest.map(|(edge, _)| {
            let (a, b) = EDGES[edge];
            times(plus(at(corners, a), at(corners, b)), 0.5)
        });
        let across = length_one(cross(minus(middles[1], middles[0]), self.forward));
        for ((edge, length), middle) in shortest.into_iter().zip(middles) {
            let (a, b) = EDGES[edge];
            let drawn = triangles.windows(2).any(|pair| {
                u32::from(pair[0]) == first_id + a as u32
                    && u32::from(pair[1]) == first_id + b as u32
            });
            let half = 0.5 * square_root(length);
            let half = if drawn { -half } else { half };
            for (corner, side) in [(a, half), (b, -half)] {
                let moved = plus(middle, times(across, side));
                corners[corner][..3].copy_from_slice(&moved);
            }
        }
    }

    /// Pivots every whole quad of `positions`; `indexes` holds six triangle
    /// corners per quad.
    pub fn pivot_all(&self, positions: &mut [[f32; 4]], indexes: &[u16]) {
        let quads = positions.as_chunks_mut::<4>().0.iter_mut();
        let triangles = indexes.as_chunks::<6>().0;
        for (n, (quad, corners)) in quads.zip(triangles).enumerate() {
            self.pivot(quad, 4 * n as u32, corners);
        }
    }
}

/// A sprite entity (an explosion puff, a smoke ball, a flash): a square of
/// half width `radius` about `centre` that always faces the viewer, turned
/// `rotation` degrees in the view plane, tinted by a byte color.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Billboard {
    pub centre: Vec3,
    pub radius: f32,
    pub rotation: f32,
    pub tint: [u8; 4],
}

impl Viewer {
    /// The quad `billboard` becomes for this viewer: the whole picture,
    /// one color. `sine_cosine` answers for an angle in radians (the
    /// platform's double precision functions, so the corners round as the
    /// renderer's do); it is not asked for an unturned sprite.
    pub fn billboard(
        &self,
        billboard: &Billboard,
        sine_cosine: impl Fn(f64) -> (f64, f64),
    ) -> Quad {
        let radius = billboard.radius;
        let (mut left, up) = if billboard.rotation == 0.0 {
            (times(self.left, radius), times(self.up, radius))
        } else {
            // Radians are rounded to single precision before the turn, and
            // so are its sine and cosine.
            let angle = (core::f64::consts::PI * f64::from(billboard.rotation) / 180.0) as f32;
            let (s, c) = sine_cosine(f64::from(angle));
            let (s, c) = (s as f32, c as f32);
            (
                plus(times(self.left, c * radius), times(self.up, -s * radius)),
                plus(times(self.up, c * radius), times(self.left, s * radius)),
            )
        };
        if self.mirrored {
            // Subtracted from zero, so a zero stays positive.
            left = minus([0.0; 3], left);
        }
        Quad {
            origin: billboard.centre,
            left,
            up,
            color: billboard.tint.map(|b| f32::from(b) * (1.0 / 255.0)),
            st: [[0.0, 0.0], [1.0, 1.0]],
            facing: self.forward,
        }
    }
}

/// Length one; a direction of no length is left as it is (signed zeros too).
fn length_one(direction: Vec3) -> Vec3 {
    let squared = dot(direction, direction);
    if squared == 0.0 {
        direction
    } else {
        times(direction, 1.0 / square_root(squared))
    }
}
