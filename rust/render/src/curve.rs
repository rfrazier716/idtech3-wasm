//! Curved surfaces (patches) at a distance: a patch is stored finely
//! subdivided as a grid of vertices, and each interior line of the grid
//! carries the error its removal would make. A view keeps only the lines whose
//! error it can tolerate at the patch's distance (the outer lines always stay),
//! so far patches draw with fewer triangles. The kept grid joins the draw batch
//! as strips of two triangles per cell.

use crate::batch::{Batch, SurfaceVertex};
use crate::material::compile::VertexNeeds;

/// Where a patch is seen from: the pose of the body holding it and the viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct CurveView {
    /// The body's axes (rows) and origin in world space.
    pub axis: [[f32; 3]; 3],
    pub origin: [f32; 3],
    /// The viewer's position and the direction it looks in.
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    /// The tolerated error at distance 1 (`r_lodCurveError`); below zero no
    /// interior line is tolerated away.
    pub tolerance: f32,
}

impl CurveView {
    /// The error a patch whose bounding ball is `center` (in the body's space)
    /// and `radius` may show: the tolerance over the depth of the ball's near
    /// side along the view direction, a depth never below 1.
    pub fn allowed_error(&self, center: [f32; 3], radius: f32) -> f32 {
        if self.tolerance < 0.0 {
            return 0.0;
        }
        // Summed in the renderer's order, so the rounding is its own.
        let world: [f32; 3] = core::array::from_fn(|k| {
            center[0] * self.axis[0][k]
                + center[1] * self.axis[1][k]
                + center[2] * self.axis[2][k]
                + self.origin[k]
        });
        let rel: [f32; 3] = core::array::from_fn(|k| world[k] - self.eye[k]);
        let depth = rel[0] * self.forward[0] + rel[1] * self.forward[1] + rel[2] * self.forward[2];
        let mut d = depth.abs() - radius;
        // Not `max`: a depth that is not a number stays one.
        if d < 1.0 {
            d = 1.0;
        }
        self.tolerance / d
    }
}

/// The lines (columns or rows) of a patch a view keeps, in order: the first
/// and the last always, and each interior line whose `errors` entry is at
/// most `allowed` (an error that is not a number is never tolerated). There
/// is one entry in `errors` per line; a patch of one line keeps it twice.
pub fn lines_kept(errors: &[f32], allowed: f32) -> impl Iterator<Item = usize> + '_ {
    let last = errors.len().saturating_sub(1);
    let interior = errors
        .iter()
        .enumerate()
        .take(last)
        .skip(1)
        .filter(move |&(_, &e)| e <= allowed)
        .map(|(i, _)| i);
    core::iter::once(0)
        .chain(interior)
        .chain(core::iter::once(last))
}

impl Batch<'_> {
    /// Adds the part of a patch's grid (`vertices`, `width` to a row) where the
    /// kept `rows` cross the kept `columns`: one vertex per crossing, row by
    /// row, with the attributes in `needs`, and two triangles per cell between
    /// neighbouring crossings, wound to read as strips. Indexes wrap at 16
    /// bits. Returns how many indexes were written.
    pub fn grid(
        &mut self,
        needs: VertexNeeds,
        vertices: &[SurfaceVertex],
        width: usize,
        columns: &[usize],
        rows: &[usize],
    ) -> usize {
        let across = columns.len();
        let cells = rows.len().saturating_sub(1) * across.saturating_sub(1);
        let first = self.first;
        let triangles = (0..cells).flat_map(|cell| {
            let (row, col) = (cell / (across - 1), cell % (across - 1));
            // Corner above-left of the cell, and the ones right of and below it.
            let corner = first + (row * across + col) as u32;
            let (right, below) = (corner + 1, corner + across as u32);
            [corner, below, right, right, below, below + 1]
        });
        let mut written = 0;
        for (slot, i) in self.indexes.iter_mut().zip(triangles) {
            *slot = i as u16;
            written += 1;
        }
        let picked = rows
            .iter()
            .flat_map(|&r| columns.iter().map(move |&c| &vertices[r * width + c]));
        self.copy_vertices(needs, picked);
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn outer_lines_always_kept() {
        let errors = [9.0, 0.5, 2.0, f32::NAN, 1.0, 9.0];
        let kept: Vec<_> = lines_kept(&errors, 1.0).collect();
        assert_eq!(kept, [0, 1, 4, 5]);
        assert_eq!(lines_kept(&[3.0], 0.0).collect::<Vec<_>>(), [0, 0]);
        assert_eq!(lines_kept(&[3.0; 3], -1.0).collect::<Vec<_>>(), [0, 2]);
    }

    #[test]
    fn near_patches_tolerate_the_full_error() {
        let view = CurveView {
            axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            forward: [1.0, 0.0, 0.0],
            tolerance: 250.0,
            ..CurveView::default()
        };
        assert_eq!(view.allowed_error([-100.0, 5.0, 0.0], 10.0), 250.0 / 90.0);
        assert_eq!(view.allowed_error([3.0, 0.0, 0.0], 10.0), 250.0);
        let refuse = CurveView {
            tolerance: -1.0,
            ..view
        };
        assert_eq!(refuse.allowed_error([500.0, 0.0, 0.0], 0.0), 0.0);
    }

    #[test]
    fn cells_become_strip_triangles() {
        let verts: Vec<SurfaceVertex> = (0..9)
            .map(|i| SurfaceVertex {
                position: [i as f32, 0.0, 0.0],
                ..Default::default()
            })
            .collect();
        let mut indexes = [7u16; 13];
        let mut positions = [[-1.0f32; 4]; 7];
        let mut batch = Batch {
            first: 65533,
            indexes: &mut indexes,
            positions: &mut positions,
            normals: &mut [],
            tangents: &mut [],
            st: &mut [],
            lightmap: &mut [],
            colors: &mut [],
            light_directions: &mut [],
        };
        let needs = VertexNeeds::from_bits(1);
        assert_eq!(batch.grid(needs, &verts, 3, &[0, 2], &[0, 1, 2]), 12);
        assert_eq!(indexes[..6], [65533, 65535, 65534, 65534, 65535, 0]);
        assert_eq!(indexes[6..], [65535, 1, 0, 0, 1, 2, 7]);
        let xs: Vec<f32> = positions.iter().map(|p| p[0]).collect();
        assert_eq!(xs, [0.0, 2.0, 3.0, 5.0, 6.0, 8.0, -1.0]);
        assert_eq!(positions[0][3], -1.0);
    }
}
