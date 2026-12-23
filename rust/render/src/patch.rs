//! Curved patches of a map, cut into grids on load. A patch arrives as a
//! rectangle of control points (odd sides, three by three or more, every
//! second point off the curve). Columns are added where a curve bends more
//! than the allowed error, then every point is moved onto its curve, columns
//! and rows that lie on a line are dropped, and each vertex gets the normal
//! of the faces around it.
//!
//! Each interior line carries the error its removal would make (or 999: it
//! lies on a line). Those numbers are written at the place the line had when
//! it was measured, not shifted when columns are added later: drawing reads
//! them that way, so that is kept.

use alloc::vec::Vec;

use crate::vector::{Vec3, cross, dot, minus, plus, times, unit, unit_and_length};

/// The largest side of a grid.
pub const GRID_MAX: usize = 65;

/// Error mark of a line that lies on a line.
const STRAIGHT: f32 = 999.0;

/// One vertex of a patch, as the map stores it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct GridVertex {
    pub xyz: [f32; 3],
    pub st: [f32; 2],
    pub lightmap: [f32; 2],
    pub normal: [i16; 4],
    pub tangent: [i16; 4],
    pub lightdir: [i16; 4],
    pub color: [u16; 4],
}

impl GridVertex {
    /// Half way between two vertices. Only position, picture, light map and
    /// colour are blended; normal, tangent and light direction come out zero
    /// (the normal and tangent are made again later, the light direction is
    /// not: a quirk of the renderer).
    fn between(&self, other: &Self) -> Self {
        let half = |a: f32, b: f32| 0.5 * (a + b);
        Self {
            xyz: core::array::from_fn(|k| half(self.xyz[k], other.xyz[k])),
            st: core::array::from_fn(|k| half(self.st[k], other.st[k])),
            lightmap: core::array::from_fn(|k| half(self.lightmap[k], other.lightmap[k])),
            color: core::array::from_fn(|k| {
                ((u32::from(self.color[k]) + u32::from(other.color[k])) >> 1) as u16
            }),
            ..Self::default()
        }
    }

    /// Moves this vertex (a control point off the curve) onto the curve
    /// through its neighbours `a` and `b`; other fields stay.
    fn onto_curve(&mut self, a: &Self, b: &Self) {
        let on = self.between(a).between(&self.between(b));
        self.xyz = on.xyz;
        self.st = on.st;
        self.lightmap = on.lightmap;
        self.color = on.color;
    }
}

/// A patch cut into a grid: rows of vertices, and the errors of its lines
/// (`errors[0]` across the width, `errors[1]` down the height).
#[derive(Clone, Debug, PartialEq)]
pub struct PatchGrid {
    pub rows: Vec<Vec<GridVertex>>,
    pub errors: [[f32; GRID_MAX]; 2],
}

impl PatchGrid {
    pub fn width(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }

    pub fn height(&self) -> usize {
        self.rows.len()
    }

    /// Cuts the control points (`width` per row) into a grid whose curves
    /// stray at most `tolerance` (`r_subdivisions`) from their lines.
    /// Sides must be odd and at least 3.
    pub fn subdivide(points: &[GridVertex], width: usize, tolerance: f32) -> Self {
        let mut rows: Vec<Vec<GridVertex>> = points.chunks(width).map(<[_]>::to_vec).collect();
        let mut errors = [[0.0; GRID_MAX]; 2];
        for table in &mut errors {
            refine_columns(&mut rows, table, tolerance);
            rows = transposed(&rows);
        }
        // Onto the curves: down the columns first, then along the rows.
        for j in (1..rows.len()).step_by(2) {
            let (above, below) = (rows[j - 1].clone(), rows[j + 1].clone());
            for (i, vertex) in rows[j].iter_mut().enumerate() {
                vertex.onto_curve(&below[i], &above[i]);
            }
        }
        for row in &mut rows {
            for j in (1..row.len()).step_by(2) {
                let (a, b) = (row[j - 1], row[j + 1]);
                row[j].onto_curve(&b, &a);
            }
        }
        let mut grid = Self { rows, errors };
        grid.straighten();
        grid.normals();
        grid
    }

    /// Drops columns and rows that lie on a line. A line right after a
    /// dropped one is not looked at (it moved into the place just checked).
    fn straighten(&mut self) {
        let mut i = 1;
        while i + 1 < self.width() {
            if self.errors[0][i] == STRAIGHT {
                let width = self.width();
                self.errors[0].copy_within(i + 1..width, i);
                self.rows.iter_mut().for_each(|row| {
                    row.remove(i);
                });
            }
            i += 1;
        }
        let mut i = 1;
        while i + 1 < self.height() {
            if self.errors[1][i] == STRAIGHT {
                let height = self.height();
                self.errors[1].copy_within(i + 1..height, i);
                self.rows.remove(i);
            }
            i += 1;
        }
        // Longer strips: lay the grid on its side when it is taller than wide,
        // mirrored so the faces keep their winding.
        let (width, height) = (self.width(), self.height());
        if height > width {
            let [across, down] = self.errors;
            self.errors[1][..width].copy_from_slice(&across[..width]);
            for (i, e) in self.errors[0][..height].iter_mut().enumerate() {
                *e = down[height - 1 - i];
            }
            self.rows = transposed(&self.rows);
            self.rows.iter_mut().for_each(|row| row.reverse());
        }
    }

    /// Writes the normal of every vertex.
    pub fn normals(&mut self) {
        mesh_normals(&mut self.rows);
    }
}

/// Adds columns until every curve across the rows bends at most `tolerance`,
/// writing the error of each measured line into `errors`.
fn refine_columns(rows: &mut [Vec<GridVertex>], errors: &mut [f32; GRID_MAX], tolerance: f32) {
    let mut done_in_a_row = 0;
    let mut j = 0;
    loop {
        let width = rows[0].len();
        let bend = square_root_of_max(rows.iter().map(|row| off_line(&row[j..j + 3])));
        let mut next = j + 2;
        if bend < 0.1 {
            errors[j + 1] = STRAIGHT;
            done_in_a_row += 1;
            if done_in_a_row >= width {
                return;
            }
        } else if width + 2 > GRID_MAX {
            errors[j + 1] = 1.0 / bend;
            return;
        } else if bend <= tolerance {
            errors[j + 1] = 1.0 / bend;
            done_in_a_row += 1;
            if done_in_a_row >= width {
                return;
            }
        } else {
            errors[j + 2] = 1.0 / bend;
            done_in_a_row = 0;
            for row in rows.iter_mut() {
                let (a, peak, b) = (row[j], row[j + 1], row[j + 2]);
                let before = a.between(&peak);
                let after = peak.between(&b);
                let middle = before.between(&after);
                row.splice(j + 1..j + 2, [before, middle, after]);
            }
            // The new halves are looked at on the next round.
            next += 2;
        }
        j = next % (rows[0].len() - 1);
    }
}

/// The largest of the squared distances, rooted.
fn square_root_of_max(squares: impl Iterator<Item = f32>) -> f32 {
    crate::vector::square_root(squares.fold(0.0, |most, d| if d > most { d } else { most }))
}

/// How far (squared) the middle of the curve through three control points
/// lies off the line between its ends.
fn off_line(points: &[GridVertex]) -> f32 {
    let (a, peak, b) = (points[0].xyz, points[1].xyz, points[2].xyz);
    let middle: Vec3 = core::array::from_fn(|k| (a[k] + peak[k] * 2.0 + b[k]) * 0.25);
    let middle = minus(middle, a);
    let along = unit(minus(b, a));
    let away = minus(middle, times(along, dot(middle, along)));
    dot(away, away)
}

fn transposed(rows: &[Vec<GridVertex>]) -> Vec<Vec<GridVertex>> {
    (0..rows[0].len())
        .map(|i| rows.iter().map(|row| row[i]).collect())
        .collect()
}

/// The eight neighbours around a vertex, as (column, row) steps, in turning order.
const AROUND: [(isize, isize); 8] = [
    (0, 1),
    (1, 1),
    (1, 0),
    (1, -1),
    (0, -1),
    (-1, -1),
    (-1, 0),
    (-1, 1),
];

/// Writes each vertex's normal: the sum of the faces' normals between
/// neighbouring directions (the first neighbour not on top of the vertex,
/// up to three steps away), packed to 16 bits. A patch whose first and last
/// columns (or rows) meet wraps around.
pub fn mesh_normals(rows: &mut [Vec<GridVertex>]) {
    let height = rows.len();
    let width = rows[0].len();
    // Not-a-number distances meet and have a length, as in the renderer.
    let meets = |a: Vec3, b: Vec3| {
        dot(minus(a, b), minus(a, b)).partial_cmp(&1.0) != Some(core::cmp::Ordering::Greater)
    };
    let long = |length: f32| length.partial_cmp(&0.001) != Some(core::cmp::Ordering::Less);
    let wrap_width = rows.iter().all(|row| meets(row[0].xyz, row[width - 1].xyz));
    let wrap_height = (0..width).all(|i| meets(rows[0][i].xyz, rows[height - 1][i].xyz));
    let wrap = |at: isize, size: usize, wraps: bool| -> Option<usize> {
        let size = size as isize;
        let at = match wraps {
            true if at < 0 => size - 1 + at,
            true if at >= size => 1 + at - size,
            _ => at,
        };
        (0..size).contains(&at).then_some(at as usize)
    };

    let mut normals = Vec::with_capacity(width * height);
    for (y, row) in rows.iter().enumerate() {
        for (x, vertex) in row.iter().enumerate() {
            let toward = AROUND.map(|(dx, dy)| {
                for step in 1..=3 {
                    let column = wrap(x as isize + dx * step, width, wrap_width)?;
                    let line = wrap(y as isize + dy * step, height, wrap_height)?;
                    let (direction, length) =
                        unit_and_length(minus(rows[line][column].xyz, vertex.xyz));
                    if long(length) {
                        return Some(direction);
                    }
                }
                None
            });
            let sum = (0..8).fold([0.0; 3], |sum, k| match (toward[k], toward[(k + 1) & 7]) {
                (Some(here), Some(next)) => match unit_and_length(cross(next, here)) {
                    (face, length) if long(length) => plus(face, sum),
                    _ => sum,
                },
                _ => sum,
            });
            normals.push(pack(unit(sum)));
        }
    }
    for (vertex, normal) in rows.iter_mut().flatten().zip(normals) {
        vertex.normal = normal;
    }
}

/// A unit direction in 16 bits a component, rounded away from zero.
fn pack(v: Vec3) -> [i16; 4] {
    let one = |c: f32| (c * 32767.0 + if c > 0.0 { 0.5 } else { -0.5 }) as i32 as i16;
    [one(v[0]), one(v[1]), one(v[2]), 0]
}
