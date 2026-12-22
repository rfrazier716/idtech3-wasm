//! Quadratic Bezier patch grid subdivision and cleanup.
use alloc::vec;
use alloc::vec::Vec;
use core::array::from_fn;

use crate::vector::{Bounds, Vec3};

const SUBDIVIDE_LIMIT: f32 = 16.0;
const WRAP_EPSILON: f64 = 0.1;
const COINCIDENT_EPSILON: f64 = 0.1;
pub(crate) const GRID_LIMIT: usize = 129;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridError {
    TooSmall { width: i32, height: i32 },
    EvenSize,
    TooLarge,
}

/// A subdivided control grid stored column-major: `columns[col][row]`.
pub(crate) struct Grid {
    columns: Vec<Vec<Vec3>>,
    pub(crate) wrap_width: bool,
    pub(crate) wrap_height: bool,
}

impl Grid {
    /// Builds and refines the collision grid from row-major control points
    /// (`points[row * width + col]`), matching Q3's quadratic curve subdivision.
    pub(crate) fn from_control_points(
        width: i32,
        height: i32,
        points: &[Vec3],
    ) -> Result<Self, GridError> {
        if width <= 2 || height <= 2 {
            return Err(GridError::TooSmall { width, height });
        }
        if (width & 1) == 0 || (height & 1) == 0 {
            return Err(GridError::EvenSize);
        }
        let (w, h) = (width as usize, height as usize);
        if w > GRID_LIMIT || h > GRID_LIMIT {
            return Err(GridError::TooLarge);
        }

        let mut columns = Vec::with_capacity(w);
        for col in 0..w {
            let mut column = Vec::with_capacity(h);
            for row in 0..h {
                column.push(points[row * w + col]);
            }
            columns.push(column);
        }

        let mut grid = Self {
            columns,
            wrap_width: false,
            wrap_height: false,
        };
        grid.refine_columns();
        grid.transpose();
        grid.refine_columns();
        Ok(grid)
    }

    pub(crate) fn width(&self) -> usize {
        self.columns.len()
    }

    pub(crate) fn height(&self) -> usize {
        self.columns.first().map_or(0, Vec::len)
    }

    pub(crate) fn point(&self, col: usize, row: usize) -> Vec3 {
        self.columns[col][row]
    }

    pub(crate) fn bounds(&self) -> Option<Bounds> {
        Bounds::around(self.columns.iter().flat_map(|col| col.iter().copied()))
    }

    fn refine_columns(&mut self) {
        self.wrap_width = self.columns_wrap();
        self.subdivide_columns();
        self.drop_duplicate_columns();
    }

    fn columns_wrap(&self) -> bool {
        let last = self.columns.len() - 1;
        let rows = self.height();
        for row in 0..rows {
            if !within_epsilon(self.columns[0][row], self.columns[last][row], WRAP_EPSILON) {
                return false;
            }
        }
        true
    }

    fn subdivide_columns(&mut self) {
        let rows = self.height();
        let mut col = 0;
        while col + 2 < self.columns.len() {
            let needs_split = (0..rows).any(|row| {
                curve_deviation_exceeds(
                    self.columns[col][row],
                    self.columns[col + 1][row],
                    self.columns[col + 2][row],
                )
            });

            if !needs_split {
                self.columns.remove(col + 1);
                col += 1;
                continue;
            }

            // Guard against degenerate curves exceeding the legacy 129-column grid cap.
            if self.columns.len() + 2 > GRID_LIMIT {
                col += 2;
                continue;
            }

            let mut left = Vec::with_capacity(rows);
            let mut center = Vec::with_capacity(rows);
            let mut right = Vec::with_capacity(rows);
            for row in 0..rows {
                let (p1, p2, p3) = split_quadratic(
                    self.columns[col][row],
                    self.columns[col + 1][row],
                    self.columns[col + 2][row],
                );
                left.push(p1);
                center.push(p2);
                right.push(p3);
            }

            self.columns[col + 1] = left;
            self.columns.splice(col + 2..col + 2, [center, right]);
            // Re-examine `col` with the newly subdivided segment.
        }
    }

    fn drop_duplicate_columns(&mut self) {
        let rows = self.height();
        let mut col = 0;
        while col + 1 < self.columns.len() {
            let identical = (0..rows).all(|row| {
                within_epsilon(
                    self.columns[col][row],
                    self.columns[col + 1][row],
                    COINCIDENT_EPSILON,
                )
            });
            if identical {
                self.columns.remove(col + 1);
            } else {
                col += 1;
            }
        }
    }

    fn transpose(&mut self) {
        let old_w = self.width();
        let old_h = self.height();
        let mut next = vec![Vec::with_capacity(old_w); old_h];
        for column in &self.columns {
            for (row, &value) in column.iter().enumerate().take(old_h) {
                next[row].push(value);
            }
        }
        self.columns = next;
        core::mem::swap(&mut self.wrap_width, &mut self.wrap_height);
    }
}

fn within_epsilon(a: Vec3, b: Vec3, eps: f64) -> bool {
    (0..3).all(|axis| {
        let d = f64::from(a[axis] - b[axis]);
        !(d < -eps || d > eps)
    })
}

fn curve_deviation_exceeds(a: Vec3, b: Vec3, c: Vec3) -> bool {
    let linear_mid = Vec3(from_fn(|i| (0.5 * f64::from(a[i] + c[i])) as f32));
    let curve_mid = Vec3(from_fn(|i| {
        let ab = 0.5 * f64::from(a[i] + b[i]);
        let bc = 0.5 * f64::from(b[i] + c[i]);
        (0.5 * (ab + bc)) as f32
    }));
    (curve_mid - linear_mid).length() >= SUBDIVIDE_LIMIT
}

fn split_quadratic(a: Vec3, b: Vec3, c: Vec3) -> (Vec3, Vec3, Vec3) {
    let left = Vec3(from_fn(|i| (0.5 * f64::from(a[i] + b[i])) as f32));
    let right = Vec3(from_fn(|i| (0.5 * f64::from(b[i] + c[i])) as f32));
    let mid = Vec3(from_fn(|i| (0.5 * f64::from(left[i] + right[i])) as f32));
    (left, mid, right)
}
