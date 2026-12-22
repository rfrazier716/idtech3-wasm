//! Surface batching: how a stored surface (a world face, a triangle soup) joins
//! the draw batch. Its index list is rebased onto the vertices already in the
//! batch, and of its vertices only the attributes the material reads are
//! written; the rest of the batch is left as it was, stale values included.
//!
//! Generated geometry joins the same way: a flat quad facing the viewer
//! (sprites, autosprite faces, the sky box face) and a polygon from game code
//! (impact marks, particles), fanned into triangles.
//!
//! Indexes are 16-bit, as in the renderer's batch: rebasing wraps.

use crate::material::compile::VertexNeeds;

/// One vertex as stored on a world surface (the layout of the renderer's
/// surface vertex, so stored surfaces can be read in place).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct SurfaceVertex {
    pub position: [f32; 3],
    pub st: [f32; 2],
    pub lightmap: [f32; 2],
    pub normal: [i16; 4],
    pub tangent: [i16; 4],
    pub light_direction: [i16; 4],
    pub color: [u16; 4],
}

impl VertexNeeds {
    /// Reads the renderer's vertex attribute bits (`ATTR_*`): position 0,
    /// texcoord 1, lightcoord 2, tangent 3, normal 4, color 5, light
    /// direction 7. Other bits are not about stored vertices and are ignored.
    pub fn from_bits(bits: u32) -> Self {
        let has = |n: u32| bits & (1 << n) != 0;
        Self {
            position: has(0),
            texcoord: has(1),
            lightcoord: has(2),
            tangent: has(3),
            normal: has(4),
            color: has(5),
            light_direction: has(7),
        }
    }
}

/// The free tail of the draw batch: room for the surface's indexes and
/// vertices, starting where the batch's current contents end.
pub struct Batch<'a> {
    /// How many vertices the batch already holds (the rebase offset).
    pub first: u32,
    pub indexes: &'a mut [u16],
    /// Four floats per position; the fourth is never written.
    pub positions: &'a mut [[f32; 4]],
    pub normals: &'a mut [[i16; 4]],
    pub tangents: &'a mut [[i16; 4]],
    pub st: &'a mut [[f32; 2]],
    pub lightmap: &'a mut [[f32; 2]],
    pub colors: &'a mut [[u16; 4]],
    pub light_directions: &'a mut [[i16; 4]],
}

impl Batch<'_> {
    /// Adds a surface: its `indexes` rebased by `first` (wrapping at 16
    /// bits), and of each of its `vertices` the attributes in `needs`.
    /// Writes only as far as the surface reaches, and never past the tail.
    pub fn gather(&mut self, needs: VertexNeeds, vertices: &[SurfaceVertex], indexes: &[u16]) {
        self.rebased(indexes);
        self.copy_vertices(needs, vertices.iter());
    }

    /// Writes, of each vertex in `vertices` in turn, the attributes in
    /// `needs` (position without its fourth float); other columns and the
    /// slots past the last vertex keep what they held.
    pub(crate) fn copy_vertices<'v>(
        &mut self,
        needs: VertexNeeds,
        vertices: impl Iterator<Item = &'v SurfaceVertex> + Clone,
    ) {
        fn fill<'v, T>(
            wanted: bool,
            into: &mut [T],
            vertices: impl Iterator<Item = &'v SurfaceVertex>,
            attribute: impl Fn(&SurfaceVertex) -> T,
        ) {
            if wanted {
                for (slot, v) in into.iter_mut().zip(vertices) {
                    *slot = attribute(v);
                }
            }
        }
        if needs.position {
            for (p, v) in self.positions.iter_mut().zip(vertices.clone()) {
                p[..3].copy_from_slice(&v.position);
            }
        }
        fill(needs.normal, self.normals, vertices.clone(), |v| v.normal);
        fill(needs.tangent, self.tangents, vertices.clone(), |v| {
            v.tangent
        });
        fill(needs.texcoord, self.st, vertices.clone(), |v| v.st);
        fill(needs.lightcoord, self.lightmap, vertices.clone(), |v| {
            v.lightmap
        });
        fill(needs.color, self.colors, vertices.clone(), |v| v.color);
        fill(
            needs.light_direction,
            self.light_directions,
            vertices,
            |v| v.light_direction,
        );
    }
}

/// A flat quad built on the fly (a sprite, an autosprite face, the sky box
/// face, a debug text glyph): its centre, two half-extents, one color for all
/// four corners, the picture rectangle it shows, and the direction the viewer
/// looks in (the quad's normal faces back at the viewer).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Quad {
    pub origin: [f32; 3],
    pub left: [f32; 3],
    pub up: [f32; 3],
    /// Unit range; packed to 16 bits per channel.
    pub color: [f32; 4],
    /// Picture coordinates of the `+left +up` corner and of the opposite one.
    pub st: [[f32; 2]; 2],
    pub facing: [f32; 3],
}

/// One corner of a polygon handed over by game code (an impact mark, a
/// particle): position, picture coordinates and a byte color.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct PolyVertex {
    pub position: [f32; 3],
    pub st: [f32; 2],
    pub modulate: [u8; 4],
}

impl Batch<'_> {
    /// Adds a quad as two triangles sharing its `-left +up`/`+left -up`
    /// diagonal. Writes position (not the fourth float), normal, both picture
    /// coordinate columns (lightmap coordinates repeat the picture ones),
    /// color and six indexes; tangent and light direction keep stale values.
    pub fn stamp(&mut self, quad: &Quad) {
        // Corners go round from +left+up; each is (origin ± left) ± up, in
        // that order, so the rounding is the renderer's.
        const SIDES: [(f32, f32); 4] = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)];
        const TRIANGLES: [u16; 6] = [0, 1, 3, 3, 1, 2];
        let [[s1, t1], [s2, t2]] = quad.st;
        let pictures = [[s1, t1], [s2, t1], [s2, t2], [s1, t2]];
        let f = quad.facing;
        let normal = [
            crate::deform::pack(-f[0]),
            crate::deform::pack(-f[1]),
            crate::deform::pack(-f[2]),
            0,
        ];
        let color = quad.color.map(unit_to_u16);
        self.rebased(&TRIANGLES);
        for (corner, &(l, u)) in SIDES.iter().enumerate() {
            if let Some(p) = self.positions.get_mut(corner) {
                for axis in 0..3 {
                    p[axis] = (quad.origin[axis] + l * quad.left[axis]) + u * quad.up[axis];
                }
            }
        }
        let corners = Columns(&pictures);
        corners.fill(true, self.normals, |_| normal);
        corners.fill(true, self.st, |&st| st);
        corners.fill(true, self.lightmap, |&st| st);
        corners.fill(true, self.colors, |_| color);
    }

    /// Adds a convex polygon as a triangle fan around its first corner.
    /// Writes position (not the fourth float), picture coordinates and color
    /// (each byte scaled to 16 bits) for every corner, and three indexes per
    /// triangle: a polygon of fewer than three corners still writes its
    /// corners but no triangle. Other columns keep stale values.
    pub fn fan(&mut self, corners: &[PolyVertex]) {
        let triangles = corners.len().saturating_sub(2) as u16;
        let fan = (0..triangles).flat_map(|i| [0, i + 1, i + 2]);
        for (out, i) in self.indexes.iter_mut().zip(fan) {
            *out = (self.first as u16).wrapping_add(i);
        }
        for (p, c) in self.positions.iter_mut().zip(corners) {
            p[..3].copy_from_slice(&c.position);
        }
        let columns = Columns(corners);
        columns.fill(true, self.st, |c| c.st);
        columns.fill(true, self.colors, |c| {
            c.modulate.map(|b| u16::from(b) * 257)
        });
    }

    fn rebased(&mut self, indexes: &[u16]) {
        // Only the low 16 bits of the offset survive the wrap.
        let first = self.first as u16;
        for (out, &i) in self.indexes.iter_mut().zip(indexes) {
            *out = first.wrapping_add(i);
        }
    }
}

/// One vertex of a model surface in one animation frame (the layout of the
/// renderer's model vertex, read in place).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct MeshVertex {
    pub position: [f32; 3],
    pub normal: [i16; 4],
    pub tangent: [i16; 4],
}

impl Batch<'_> {
    /// Adds a model surface for one entity: the vertices of frame `new`, or
    /// when `old` is given, blended towards it by `backlerp` (0 is `new`).
    /// Writes position (not the fourth float), normal and tangent, the
    /// picture coordinates `st`, and `indexes` rebased by `first`; lightmap
    /// coordinates, color and light direction keep stale values. Blended
    /// normals lose their fourth component (0), blended tangents keep the
    /// new frame's (the handedness); every blended short truncates toward
    /// zero.
    pub fn mesh(
        &mut self,
        new: &[MeshVertex],
        old: Option<&[MeshVertex]>,
        backlerp: f32,
        st: &[[f32; 2]],
        indexes: &[u16],
    ) {
        self.rebased(indexes);
        let keep = 1.0 - backlerp;
        let mix = |a: i16, b: i16| (f32::from(a) * keep + f32::from(b) * backlerp) as i16;
        let columns = self
            .positions
            .iter_mut()
            .zip(self.normals.iter_mut())
            .zip(self.tangents.iter_mut());
        for (i, ((p, n), t)) in columns.enumerate() {
            let Some(a) = new.get(i) else { break };
            match old.and_then(|o| o.get(i)) {
                None => {
                    p[..3].copy_from_slice(&a.position);
                    *n = a.normal;
                    *t = a.tangent;
                }
                Some(b) => {
                    for axis in 0..3 {
                        p[axis] = a.position[axis] * keep + b.position[axis] * backlerp;
                    }
                    *n = [
                        mix(a.normal[0], b.normal[0]),
                        mix(a.normal[1], b.normal[1]),
                        mix(a.normal[2], b.normal[2]),
                        0,
                    ];
                    *t = [
                        mix(a.tangent[0], b.tangent[0]),
                        mix(a.tangent[1], b.tangent[1]),
                        mix(a.tangent[2], b.tangent[2]),
                        a.tangent[3],
                    ];
                }
            }
        }
        for (slot, &c) in self.st.iter_mut().zip(st) {
            *slot = c;
        }
    }
}

/// A unit color channel to 16 bits, rounded half up. Meant for 0..=1; out of
/// range the conversion saturates at 32 bits and keeps the low 16, as the
/// Wasm product's C conversion does.
fn unit_to_u16(c: f32) -> u16 {
    (c * 65535.0 + 0.5) as u32 as u16
}

/// A run of vertices read one attribute at a time, as the batch stores
/// them.
struct Columns<'v, V>(&'v [V]);

impl<V> Columns<'_, V> {
    fn fill<T>(&self, wanted: bool, into: &mut [T], attribute: impl Fn(&V) -> T) {
        if wanted {
            for (slot, v) in into.iter_mut().zip(self.0) {
                *slot = attribute(v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(seed: i16) -> SurfaceVertex {
        let f = f32::from(seed);
        SurfaceVertex {
            position: [f, f + 1.0, f + 2.0],
            st: [f * 0.5, -f],
            lightmap: [f * 0.25, f * 2.0],
            normal: [seed, -seed, 7, 1],
            tangent: [1, seed, 3, -1],
            light_direction: [seed, 0, -seed, 0],
            color: [seed as u16, 2, 3, 65535],
        }
    }

    struct Tail {
        indexes: [u16; 6],
        positions: [[f32; 4]; 3],
        normals: [[i16; 4]; 3],
        tangents: [[i16; 4]; 3],
        st: [[f32; 2]; 3],
        lightmap: [[f32; 2]; 3],
        colors: [[u16; 4]; 3],
        light_directions: [[i16; 4]; 3],
    }

    impl Tail {
        fn stale() -> Self {
            Self {
                indexes: [9; 6],
                positions: [[-9.0; 4]; 3],
                normals: [[-9; 4]; 3],
                tangents: [[-9; 4]; 3],
                st: [[-9.0; 2]; 3],
                lightmap: [[-9.0; 2]; 3],
                colors: [[9; 4]; 3],
                light_directions: [[-9; 4]; 3],
            }
        }

        fn batch(&mut self, first: u32) -> Batch<'_> {
            Batch {
                first,
                indexes: &mut self.indexes,
                positions: &mut self.positions,
                normals: &mut self.normals,
                tangents: &mut self.tangents,
                st: &mut self.st,
                lightmap: &mut self.lightmap,
                colors: &mut self.colors,
                light_directions: &mut self.light_directions,
            }
        }
    }

    #[test]
    fn indexes_wrap_at_sixteen_bits() {
        let mut c = Tail::stale();
        c.batch(65534)
            .gather(VertexNeeds::default(), &[], &[0, 1, 2, 3]);
        assert_eq!(c.indexes, [65534, 65535, 0, 1, 9, 9]);
    }

    #[test]
    fn only_needed_attributes_written_and_w_kept() {
        let mut c = Tail::stale();
        let verts = [vertex(1), vertex(2)];
        c.batch(0)
            .gather(VertexNeeds::from_bits(1 | 1 << 4), &verts, &[0, 1, 1]);
        assert_eq!(c.positions[0], [1.0, 2.0, 3.0, -9.0]);
        assert_eq!(c.positions[2], [-9.0; 4]);
        assert_eq!(c.normals[1], [2, -2, 7, 1]);
        assert_eq!(c.tangents[0], [-9; 4]);
        assert_eq!(c.colors[0], [9; 4]);
        assert_eq!(c.indexes, [0, 1, 1, 9, 9, 9]);
    }

    #[test]
    fn quad_corners_go_round_and_face_the_viewer() {
        let mut c = Tail::stale();
        let mut t = Tail::stale();
        let mut four = [[-9.0f32; 4]; 4];
        let mut normals = [[-9i16; 4]; 4];
        let mut st = [[-9.0f32; 2]; 4];
        let mut lightmap = [[-9.0f32; 2]; 4];
        let mut colors = [[9u16; 4]; 4];
        let mut b = c.batch(65534);
        b.positions = &mut four;
        b.normals = &mut normals;
        b.st = &mut st;
        b.lightmap = &mut lightmap;
        b.colors = &mut colors;
        b.tangents = &mut t.tangents;
        b.stamp(&Quad {
            origin: [10.0, 0.0, 0.0],
            left: [0.0, 2.0, 0.0],
            up: [0.0, 0.0, 3.0],
            color: [1.0, 0.0, 0.5, 1.0],
            st: [[0.0, 0.25], [1.0, 0.75]],
            facing: [1.0, 0.0, 0.0],
        });
        assert_eq!(c.indexes, [65534, 65535, 1, 1, 65535, 0]);
        assert_eq!(four[0], [10.0, 2.0, 3.0, -9.0]);
        assert_eq!(four[2], [10.0, -2.0, -3.0, -9.0]);
        assert_eq!(normals[3], [-32767, 0, 0, 0]);
        assert_eq!(st[1], [1.0, 0.25]);
        assert_eq!(lightmap[3], [0.0, 0.75]);
        assert_eq!(colors[0], [65535, 0, 32768, 65535]);
        assert_eq!(t.tangents[0], [-9; 4]);
    }

    #[test]
    fn short_polygon_writes_corners_but_no_triangle() {
        let mut c = Tail::stale();
        let corner = PolyVertex {
            position: [1.0, 2.0, 3.0],
            st: [0.5, 0.5],
            modulate: [255, 1, 0, 128],
        };
        c.batch(7).fan(&[corner, corner]);
        assert_eq!(c.indexes, [9; 6]);
        assert_eq!(c.positions[1], [1.0, 2.0, 3.0, -9.0]);
        assert_eq!(c.colors[1], [65535, 257, 0, 32896]);
        assert_eq!(c.normals[0], [-9; 4]);
        let mut c = Tail::stale();
        c.batch(65535).fan(&[corner, corner, corner, corner]);
        assert_eq!(c.indexes, [65535, 0, 1, 65535, 1, 2]);
    }

    #[test]
    fn paint_and_bone_bits_are_not_vertex_needs() {
        let needs = VertexNeeds::from_bits(1 << 6 | 1 << 8 | 1 << 9 | 1 << 10);
        assert_eq!(needs, VertexNeeds::default());
        let all = VertexNeeds::from_bits(0xbf);
        assert!(all.position && all.texcoord && all.lightcoord && all.tangent);
        assert!(all.normal && all.color && all.light_direction);
    }
}
