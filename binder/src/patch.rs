//! Curved patches cut into grids on map load, called by `tr_curve.c`
//! (`R_SubdividePatchToGrid`, and the normals of `R_GridInsertColumn`/`Row`).
use render::{GRID_MAX, GridVertex, PatchGrid, mesh_normals};

/// The renderer's `srfVert_t` is a `GridVertex`; its grids are
/// `GRID_MAX` by `GRID_MAX` (`MAX_GRID_SIZE`).
const _: () = assert!(core::mem::size_of::<GridVertex>() == 60);
type CGrid = [[GridVertex; GRID_MAX]; GRID_MAX];

/// Cuts `width` x `height` control points into a grid, writes it into `ctrl`
/// (rows of `GRID_MAX`), the line errors into `errors` (two rows of
/// `GRID_MAX`), and its sides into `out_width`, `out_height`.
///
/// # Safety
/// `points` has `width * height` vertices; `ctrl` and `errors` have room for
/// the full grid and two error rows; the outs can be written. Sides are odd
/// and at least 3, at most 32.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn idt3_rs_patch_grid(
    width: i32,
    height: i32,
    points: *const GridVertex,
    tolerance: f32,
    ctrl: *mut CGrid,
    errors: *mut [[f32; GRID_MAX]; 2],
    out_width: *mut i32,
    out_height: *mut i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PATCH_GRID);
    let (width, height) = (width as usize, height as usize);
    let points = unsafe { core::slice::from_raw_parts(points, width * height) };
    let grid = PatchGrid::subdivide(points, width, tolerance);
    let ctrl = unsafe { &mut *ctrl };
    for (to, from) in ctrl.iter_mut().zip(&grid.rows) {
        to[..from.len()].copy_from_slice(from);
    }
    unsafe {
        *errors = grid.errors;
        *out_width = grid.width() as i32;
        *out_height = grid.height() as i32;
    }
}

/// Writes the normals of the `width` x `height` grid in `ctrl`.
///
/// # Safety
/// `ctrl` is a full grid (rows of `GRID_MAX`); sides are at least 1, at most
/// `GRID_MAX`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_patch_normals(width: i32, height: i32, ctrl: *mut CGrid) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PATCH_NORMALS);
    let ctrl = unsafe { &mut *ctrl };
    let (width, height) = (width as usize, height as usize);
    let mut rows: alloc::vec::Vec<_> = ctrl[..height]
        .iter()
        .map(|row| row[..width].to_vec())
        .collect();
    mesh_normals(&mut rows);
    for (to, from) in ctrl.iter_mut().zip(&rows) {
        to[..width].copy_from_slice(from);
    }
}
