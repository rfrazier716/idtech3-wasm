//! Surface batching: how a stored surface (a world face, a triangle soup) joins
//! the draw batch. Its index list is rebased onto the vertices already in the
//! batch, and of its vertices only the attributes the material reads are
//! written; the rest of the batch is left as it was, stale values included.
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
        // Only the low 16 bits of the offset survive the wrap.
        let first = self.first as u16;
        for (out, &i) in self.indexes.iter_mut().zip(indexes) {
            *out = first.wrapping_add(i);
        }
        if needs.position {
            for (p, v) in self.positions.iter_mut().zip(vertices) {
                p[..3].copy_from_slice(&v.position);
            }
        }
        let columns = Columns(vertices);
        columns.fill(needs.normal, self.normals, |v| v.normal);
        columns.fill(needs.tangent, self.tangents, |v| v.tangent);
        columns.fill(needs.texcoord, self.st, |v| v.st);
        columns.fill(needs.lightcoord, self.lightmap, |v| v.lightmap);
        columns.fill(needs.color, self.colors, |v| v.color);
        columns.fill(needs.light_direction, self.light_directions, |v| {
            v.light_direction
        });
    }
}

/// The surface's vertices read one attribute at a time, as the batch stores
/// them.
struct Columns<'v>(&'v [SurfaceVertex]);

impl Columns<'_> {
    fn fill<T>(&self, wanted: bool, into: &mut [T], attribute: impl Fn(&SurfaceVertex) -> T) {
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
    fn paint_and_bone_bits_are_not_vertex_needs() {
        let needs = VertexNeeds::from_bits(1 << 6 | 1 << 8 | 1 << 9 | 1 << 10);
        assert_eq!(needs, VertexNeeds::default());
        let all = VertexNeeds::from_bits(0xbf);
        assert!(all.position && all.texcoord && all.lightcoord && all.tangent);
        assert!(all.normal && all.color && all.light_direction);
    }
}
