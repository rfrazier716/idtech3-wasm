//! Curved patch collision meshes: facet construction, bevel generation,
//! swept/position collision tests, and debug polygon extraction.
use alloc::vec;
use alloc::vec::Vec;
use core::array::from_fn;
use core::ops::Range;

use crate::grid::{Grid, GridError};
use crate::polygon::{MAP_EXTENT, Plane, Polygon};
use crate::vector::{Bounds, Vec3};

const PLANE_LIMIT: usize = 4096;
const FACET_LIMIT: usize = 1024;
const BORDER_LIMIT: usize = 26;

const NORMAL_EPSILON: f64 = 0.0001;
const DIST_EPSILON: f64 = 0.02;
const TRI_EPSILON: f64 = 0.1;
pub(crate) const CLIP_EPSILON: f64 = 0.125;

/// Non-fatal anomalies observed while generating patch collision meshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Oddity {
    UnresolvableGridPlane,
    MixedBorderSides,
    TooManyBevels,
    DuplicateBevel,
    InvalidBevel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchError {
    Grid(GridError),
    TooManyPlanes,
    TooManyFacets,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PatchPlane {
    pub(crate) plane: Plane,
    pub(crate) sign_mask: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Border {
    pub(crate) plane: usize,
    pub(crate) inward: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Facet {
    pub(crate) surface: usize,
    pub(crate) borders: Range<usize>,
}

/// Precomputed bevelled facet collision mesh for one Bezier patch surface.
#[derive(Clone, Debug)]
pub(crate) struct PatchMesh {
    pub(crate) bounds: Bounds,
    pub(crate) planes: Vec<PatchPlane>,
    pub(crate) facets: Vec<Facet>,
    pub(crate) borders: Vec<Border>,
}

pub(crate) struct BuiltPatch {
    pub(crate) mesh: PatchMesh,
    pub(crate) oddities: Vec<Oddity>,
    pub(crate) first_mixed_quad: Option<[Vec3; 4]>,
}

/// Polygon emitted by [`PatchMesh::debug_polygons`] for `CM_DrawDebugSurface`.
#[derive(Clone, Debug)]
pub struct DebugPoly {
    pub color: i32,
    pub points: Vec<Vec3>,
}

pub struct DebugSurface {
    pub polygons: Vec<DebugPoly>,
    pub chopped_warnings: usize,
}

/// Local builder state (replaces C's file-scope `planes[]`/`facets[]` globals).
struct MeshBuilder {
    planes: Vec<PatchPlane>,
    facets: Vec<Facet>,
    borders: Vec<Border>,
    oddities: Vec<Oddity>,
    first_mixed_quad: Option<[Vec3; 4]>,
}

struct DraftFacet {
    surface: Option<usize>,
    borders: Vec<DraftBorder>,
}

#[derive(Clone, Copy)]
struct DraftBorder {
    plane: Option<usize>,
    inward: bool,
}

enum TrianglePair {
    Quad,
    Upper,
    Lower,
}

enum Side {
    Front,
    Back,
    On,
}

impl PatchMesh {
    /// Builds a patch collision mesh from row-major control points.
    pub(crate) fn build(
        width: i32,
        height: i32,
        points: &[Vec3],
    ) -> Result<BuiltPatch, PatchError> {
        let grid = Grid::from_control_points(width, height, points).map_err(PatchError::Grid)?;
        let raw_bounds = grid.bounds().unwrap_or(Bounds {
            mins: Vec3::ZERO,
            maxs: Vec3::ZERO,
        });

        let mut builder = MeshBuilder {
            planes: Vec::new(),
            facets: Vec::new(),
            borders: Vec::new(),
            oddities: Vec::new(),
            first_mixed_quad: None,
        };
        builder.build_from_grid(&grid)?;

        Ok(BuiltPatch {
            mesh: Self {
                bounds: raw_bounds.grown(1.0),
                planes: builder.planes,
                facets: builder.facets,
                borders: builder.borders,
            },
            oddities: builder.oddities,
            first_mixed_quad: builder.first_mixed_quad,
        })
    }

    pub(crate) fn facet_borders(&self, facet: &Facet) -> &[Border] {
        &self.borders[facet.borders.clone()]
    }

    /// Generates visualization polygons around every facet of this patch,
    /// highlighting `hit_facet` in color 4 and others in color 1, plus the
    /// recorded mixed-border debug quad in color 2.
    pub(crate) fn debug_surface(
        &self,
        hit_facet: usize,
        debug_size: f32,
        block_quad: [Vec3; 4],
    ) -> DebugSurface {
        let mins = Vec3([-15.0, -15.0, -28.0]);
        let maxs = Vec3([15.0, 15.0, 28.0]);
        let mut polygons = Vec::new();
        let mut chopped_warnings = 0;

        for (fi, facet) in self.facets.iter().enumerate() {
            let borders = self.facet_borders(facet);
            let total = borders.len() + 1;
            for k in 0..total {
                let (planenum, inward) = if k < borders.len() {
                    (borders[k].plane, borders[k].inward)
                } else {
                    (facet.surface, false)
                };

                let mut plane = self.planes[planenum].plane;
                if inward {
                    plane = plane.flipped();
                }
                plane.dist += debug_size;
                let corner = Vec3(from_fn(|n| {
                    if plane.normal[n] > 0.0 {
                        maxs[n]
                    } else {
                        mins[n]
                    }
                }));
                let neg_normal = -plane.normal;
                plane.dist =
                    (f64::from(plane.dist) + f64::from(corner.dot(neg_normal)).abs()) as f32;

                let mut poly = Some(Polygon::covering(&plane));
                for j in 0..total {
                    let Some(current) = poly else { break };
                    let (cur_plane, cur_inward) = if j < borders.len() {
                        (borders[j].plane, borders[j].inward)
                    } else {
                        (facet.surface, false)
                    };
                    if cur_plane == planenum {
                        poly = Some(current);
                        continue;
                    }
                    let mut clip = self.planes[cur_plane].plane;
                    if !cur_inward {
                        clip = clip.flipped();
                    }
                    clip.dist -= debug_size;
                    let c = Vec3(from_fn(|n| {
                        if clip.normal[n] > 0.0 {
                            maxs[n]
                        } else {
                            mins[n]
                        }
                    }));
                    let neg = -clip.normal;
                    clip.dist = (f64::from(clip.dist) - f64::from(c.dot(neg)).abs()) as f32;
                    poly = current.in_front_of(&clip);
                }

                if let Some(w) = poly {
                    polygons.push(DebugPoly {
                        color: if fi == hit_facet { 4 } else { 1 },
                        points: w.points,
                    });
                } else {
                    chopped_warnings += 1;
                }
            }
        }

        polygons.push(DebugPoly {
            color: 2,
            points: vec![block_quad[0], block_quad[1], block_quad[2]],
        });
        polygons.push(DebugPoly {
            color: 2,
            points: vec![block_quad[2], block_quad[3], block_quad[0]],
        });

        DebugSurface {
            polygons,
            chopped_warnings,
        }
    }
}

impl MeshBuilder {
    fn build_from_grid(&mut self, grid: &Grid) -> Result<(), PatchError> {
        let cells_w = grid.width().saturating_sub(1);
        let cells_h = grid.height().saturating_sub(1);
        let mut cell_planes = vec![[None::<usize>; 2]; cells_w * cells_h];
        let at = |i: usize, j: usize| i * cells_h + j;

        for i in 0..cells_w {
            for j in 0..cells_h {
                let p00 = grid.point(i, j);
                let p10 = grid.point(i + 1, j);
                let p11 = grid.point(i + 1, j + 1);
                let p01 = grid.point(i, j + 1);

                cell_planes[at(i, j)][0] = self.intern_triangle_plane(p00, p10, p11)?;
                cell_planes[at(i, j)][1] = self.intern_triangle_plane(p11, p01, p00)?;
            }
        }

        for i in 0..cells_w {
            for j in 0..cells_h {
                let pair = cell_planes[at(i, j)];

                let mut top = if j > 0 {
                    cell_planes[at(i, j - 1)][1]
                } else if grid.wrap_height {
                    cell_planes[at(i, cells_h - 1)][1]
                } else {
                    None
                };
                let top_no_adjust = top == pair[0];
                if top.is_none() || top_no_adjust {
                    top = self.edge_plane(grid, &cell_planes, cells_h, i, j, 0)?;
                }

                let mut bottom = if j + 1 < cells_h {
                    cell_planes[at(i, j + 1)][0]
                } else if grid.wrap_height {
                    cell_planes[at(i, 0)][0]
                } else {
                    None
                };
                let bottom_no_adjust = bottom == pair[1];
                if bottom.is_none() || bottom_no_adjust {
                    bottom = self.edge_plane(grid, &cell_planes, cells_h, i, j, 2)?;
                }

                let mut left = if i > 0 {
                    cell_planes[at(i - 1, j)][0]
                } else if grid.wrap_width {
                    cell_planes[at(cells_w - 1, j)][0]
                } else {
                    None
                };
                let left_no_adjust = left == pair[1];
                if left.is_none() || left_no_adjust {
                    left = self.edge_plane(grid, &cell_planes, cells_h, i, j, 3)?;
                }

                let mut right = if i + 1 < cells_w {
                    cell_planes[at(i + 1, j)][1]
                } else if grid.wrap_width {
                    cell_planes[at(0, j)][1]
                } else {
                    None
                };
                let right_no_adjust = right == pair[0];
                if right.is_none() || right_no_adjust {
                    right = self.edge_plane(grid, &cell_planes, cells_h, i, j, 1)?;
                }

                if self.facets.len() == FACET_LIMIT {
                    return Err(PatchError::TooManyFacets);
                }

                if pair[0] == pair[1] {
                    if pair[0].is_none() {
                        continue;
                    }
                    let draft = self.orient_borders(
                        DraftFacet {
                            surface: pair[0],
                            borders: vec![
                                DraftBorder {
                                    plane: top,
                                    inward: false,
                                },
                                DraftBorder {
                                    plane: right,
                                    inward: false,
                                },
                                DraftBorder {
                                    plane: bottom,
                                    inward: false,
                                },
                                DraftBorder {
                                    plane: left,
                                    inward: false,
                                },
                            ],
                        },
                        grid,
                        i,
                        j,
                        TrianglePair::Quad,
                    );
                    self.finish_facet(draft)?;
                } else {
                    let diag0 = match pair[1].or(bottom) {
                        Some(p) => Some(p),
                        None => self.edge_plane(grid, &cell_planes, cells_h, i, j, 4)?,
                    };
                    let draft0 = self.orient_borders(
                        DraftFacet {
                            surface: pair[0],
                            borders: vec![
                                DraftBorder {
                                    plane: top,
                                    inward: false,
                                },
                                DraftBorder {
                                    plane: right,
                                    inward: false,
                                },
                                DraftBorder {
                                    plane: diag0,
                                    inward: false,
                                },
                            ],
                        },
                        grid,
                        i,
                        j,
                        TrianglePair::Upper,
                    );
                    self.finish_facet(draft0)?;

                    if self.facets.len() == FACET_LIMIT {
                        return Err(PatchError::TooManyFacets);
                    }
                    let diag1 = match pair[0].or(top) {
                        Some(p) => Some(p),
                        None => self.edge_plane(grid, &cell_planes, cells_h, i, j, 5)?,
                    };
                    let draft1 = self.orient_borders(
                        DraftFacet {
                            surface: pair[1],
                            borders: vec![
                                DraftBorder {
                                    plane: bottom,
                                    inward: false,
                                },
                                DraftBorder {
                                    plane: left,
                                    inward: false,
                                },
                                DraftBorder {
                                    plane: diag1,
                                    inward: false,
                                },
                            ],
                        },
                        grid,
                        i,
                        j,
                        TrianglePair::Lower,
                    );
                    self.finish_facet(draft1)?;
                }
            }
        }

        Ok(())
    }

    fn resolve_cell_plane(
        &mut self,
        cell_planes: &[[Option<usize>; 2]],
        cells_h: usize,
        i: usize,
        j: usize,
        tri: usize,
    ) -> Option<usize> {
        let pair = cell_planes[i * cells_h + j];
        if let Some(p) = pair[tri].or(pair[1 - tri]) {
            return Some(p);
        }
        self.oddities.push(Oddity::UnresolvableGridPlane);
        None
    }

    fn edge_plane(
        &mut self,
        grid: &Grid,
        cell_planes: &[[Option<usize>; 2]],
        cells_h: usize,
        i: usize,
        j: usize,
        edge: usize,
    ) -> Result<Option<usize>, PatchError> {
        let (p1, p2, tri, swap) = match edge {
            0 => (grid.point(i, j), grid.point(i + 1, j), 0, false),
            1 => (grid.point(i + 1, j), grid.point(i + 1, j + 1), 0, false),
            2 => (grid.point(i, j + 1), grid.point(i + 1, j + 1), 1, true),
            3 => (grid.point(i, j), grid.point(i, j + 1), 1, true),
            4 => (grid.point(i + 1, j + 1), grid.point(i, j), 0, false),
            5 => (grid.point(i, j), grid.point(i + 1, j + 1), 1, false),
            _ => unreachable!(),
        };
        let Some(base) = self.resolve_cell_plane(cell_planes, cells_h, i, j, tri) else {
            return Ok(None);
        };
        let lifted = p1.along(self.planes[base].plane.normal, 4.0);
        if swap {
            self.intern_triangle_plane(p2, p1, lifted)
        } else {
            self.intern_triangle_plane(p1, p2, lifted)
        }
    }

    fn intern_triangle_plane(
        &mut self,
        p1: Vec3,
        p2: Vec3,
        p3: Vec3,
    ) -> Result<Option<usize>, PatchError> {
        let Some(plane) = Plane::through(p1, p2, p3) else {
            return Ok(None);
        };
        for (idx, existing) in self.planes.iter().enumerate() {
            if plane.normal.dot(existing.plane.normal) < 0.0 {
                continue;
            }
            let fits = [p1, p2, p3].iter().all(|&pt| {
                let d = f64::from(existing.plane.distance(pt));
                !(d < -TRI_EPSILON || d > TRI_EPSILON)
            });
            if fits {
                return Ok(Some(idx));
            }
        }
        if self.planes.len() == PLANE_LIMIT {
            return Err(PatchError::TooManyPlanes);
        }
        let idx = self.planes.len();
        self.planes.push(PatchPlane {
            plane,
            sign_mask: plane.normal.sign_mask(),
        });
        Ok(Some(idx))
    }

    fn intern_matching_plane(&mut self, plane: Plane) -> Result<(usize, bool), PatchError> {
        for (idx, existing) in self.planes.iter().enumerate() {
            if let Some(flipped) = planes_close(&existing.plane, &plane) {
                return Ok((idx, flipped));
            }
        }
        if self.planes.len() == PLANE_LIMIT {
            return Err(PatchError::TooManyPlanes);
        }
        let idx = self.planes.len();
        self.planes.push(PatchPlane {
            plane,
            sign_mask: plane.normal.sign_mask(),
        });
        Ok((idx, false))
    }

    fn classify_point(&self, point: Vec3, plane_idx: Option<usize>) -> Side {
        let Some(idx) = plane_idx else {
            return Side::On;
        };
        let d = f64::from(self.planes[idx].plane.distance(point));
        if d > TRI_EPSILON {
            Side::Front
        } else if d < -TRI_EPSILON {
            Side::Back
        } else {
            Side::On
        }
    }

    fn orient_borders(
        &mut self,
        mut draft: DraftFacet,
        grid: &Grid,
        i: usize,
        j: usize,
        which: TrianglePair,
    ) -> DraftFacet {
        let p00 = grid.point(i, j);
        let p10 = grid.point(i + 1, j);
        let p11 = grid.point(i + 1, j + 1);
        let p01 = grid.point(i, j + 1);
        let (corners, count) = match which {
            TrianglePair::Quad => ([p00, p10, p11, p01], 4),
            TrianglePair::Upper => ([p00, p10, p11, Vec3::ZERO], 3),
            TrianglePair::Lower => ([p11, p01, p00, Vec3::ZERO], 3),
        };

        for border in &mut draft.borders {
            let mut front = 0usize;
            let mut back = 0usize;
            for &pt in &corners[..count] {
                match self.classify_point(pt, border.plane) {
                    Side::Front => front += 1,
                    Side::Back => back += 1,
                    Side::On => {}
                }
            }
            if front > 0 && back == 0 {
                border.inward = true;
            } else if back > 0 && front == 0 {
                border.inward = false;
            } else if front == 0 && back == 0 {
                border.plane = None;
            } else {
                self.oddities.push(Oddity::MixedBorderSides);
                border.inward = false;
                if self.first_mixed_quad.is_none() {
                    self.first_mixed_quad = Some([p00, p10, p11, p01]);
                }
            }
        }
        draft
    }

    fn validate_draft(&self, draft: &DraftFacet) -> bool {
        let Some(surface) = draft.surface else {
            return false;
        };
        let mut poly = Some(Polygon::covering(&self.planes[surface].plane));
        for border in &draft.borders {
            let Some(current) = poly else {
                return false;
            };
            let Some(plane_idx) = border.plane else {
                return false;
            };
            let mut plane = self.planes[plane_idx].plane;
            if !border.inward {
                plane = plane.flipped();
            }
            poly = current.in_front_of(&plane);
        }
        let Some(final_poly) = poly else {
            return false;
        };
        let Some(bounds) = final_poly.bounds() else {
            return false;
        };
        for axis in 0..3 {
            if bounds.maxs[axis] - bounds.mins[axis] > MAP_EXTENT
                || bounds.mins[axis] >= MAP_EXTENT
                || bounds.maxs[axis] <= -MAP_EXTENT
            {
                return false;
            }
        }
        true
    }

    fn finish_facet(&mut self, draft: DraftFacet) -> Result<(), PatchError> {
        if !self.validate_draft(&draft) {
            return Ok(());
        }
        let surface = draft.surface.expect("validated facet has surface");
        let mut borders: Vec<Border> = draft
            .borders
            .into_iter()
            .map(|b| Border {
                plane: b.plane.expect("validated facet border has plane"),
                inward: b.inward,
            })
            .collect();

        self.append_bevels(surface, &mut borders)?;

        let start = self.borders.len();
        self.borders.extend(borders);
        self.facets.push(Facet {
            surface,
            borders: start..self.borders.len(),
        });
        Ok(())
    }

    fn append_bevels(
        &mut self,
        surface: usize,
        borders: &mut Vec<Border>,
    ) -> Result<(), PatchError> {
        let mut poly = Some(Polygon::covering(&self.planes[surface].plane));
        for border in borders.iter() {
            let Some(current) = poly else { break };
            if border.plane == surface {
                poly = Some(current);
                continue;
            }
            let mut plane = self.planes[border.plane].plane;
            if !border.inward {
                plane = plane.flipped();
            }
            poly = current.in_front_of(&plane);
        }
        let Some(winding) = poly else {
            return Ok(());
        };
        let Some(bounds) = winding.bounds() else {
            return Ok(());
        };

        // Six axial bevels.
        for axis in 0..3 {
            for dir in [-1.0_f32, 1.0_f32] {
                let candidate = Plane {
                    normal: Vec3::unit(axis, dir),
                    dist: if dir == 1.0 {
                        bounds.maxs[axis]
                    } else {
                        -bounds.mins[axis]
                    },
                };
                if self.plane_present(surface, borders, &candidate) {
                    continue;
                }
                if borders.len() >= BORDER_LIMIT {
                    self.oddities.push(Oddity::TooManyBevels);
                    continue;
                }
                let (plane_idx, flipped) = self.intern_matching_plane(candidate)?;
                borders.push(Border {
                    plane: plane_idx,
                    inward: flipped,
                });
            }
        }

        // Slanted bevels along non-axial polygon edges.
        let count = winding.points.len();
        for j in 0..count {
            let next = (j + 1) % count;
            let (mut edge, edge_len) = (winding.points[j] - winding.points[next]).normalized();
            if f64::from(edge_len) < 0.5 {
                continue;
            }
            edge = snap_cardinal(edge);
            if edge.0.iter().any(|&c| c == -1.0 || c == 1.0) {
                continue;
            }

            for axis in 0..3 {
                for dir in [-1.0_f32, 1.0_f32] {
                    let (normal, len) = edge.cross(Vec3::unit(axis, dir)).normalized();
                    if f64::from(len) < 0.5 {
                        continue;
                    }
                    let candidate = Plane {
                        normal,
                        dist: winding.points[j].dot(normal),
                    };
                    if winding
                        .points
                        .iter()
                        .any(|&p| f64::from(candidate.distance(p)) > TRI_EPSILON)
                    {
                        continue;
                    }
                    if self.plane_present(surface, borders, &candidate) {
                        continue;
                    }
                    if borders.len() >= BORDER_LIMIT {
                        self.oddities.push(Oddity::TooManyBevels);
                        continue;
                    }
                    let (plane_idx, flipped) = self.intern_matching_plane(candidate)?;
                    if borders.iter().any(|b| b.plane == plane_idx) {
                        self.oddities.push(Oddity::DuplicateBevel);
                    }
                    let check_plane = if flipped {
                        self.planes[plane_idx].plane
                    } else {
                        self.planes[plane_idx].plane.flipped()
                    };
                    if winding.clone().in_front_of(&check_plane).is_none() {
                        self.oddities.push(Oddity::InvalidBevel);
                        continue;
                    }
                    borders.push(Border {
                        plane: plane_idx,
                        inward: flipped,
                    });
                }
            }
        }

        // Opposite back-side plane (always placed last; ignored during sweeps).
        if borders.len() >= BORDER_LIMIT {
            self.oddities.push(Oddity::TooManyBevels);
            return Ok(());
        }
        borders.push(Border {
            plane: surface,
            inward: true,
        });
        Ok(())
    }

    fn plane_present(&self, surface: usize, borders: &[Border], candidate: &Plane) -> bool {
        if planes_close(&self.planes[surface].plane, candidate).is_some() {
            return true;
        }
        borders
            .iter()
            .any(|b| planes_close(&self.planes[b.plane].plane, candidate).is_some())
    }
}

fn planes_close(stored: &Plane, candidate: &Plane) -> Option<bool> {
    if plane_within(stored, candidate) {
        return Some(false);
    }
    if plane_within(stored, &candidate.flipped()) {
        return Some(true);
    }
    None
}

fn plane_within(a: &Plane, b: &Plane) -> bool {
    (0..3).all(|i| f64::from(a.normal[i] - b.normal[i]).abs() < NORMAL_EPSILON)
        && f64::from(a.dist - b.dist).abs() < DIST_EPSILON
}

fn snap_cardinal(v: Vec3) -> Vec3 {
    for axis in 0..3 {
        if (f64::from(v[axis]) - 1.0).abs() < NORMAL_EPSILON {
            return Vec3::unit(axis, 1.0);
        }
        if (f64::from(v[axis]) + 1.0).abs() < NORMAL_EPSILON {
            return Vec3::unit(axis, -1.0);
        }
    }
    v
}
