//! Impact marks, called by `engine/code/renderergl2/tr_marks_rust.c`.
//!
//! C hands over a map and the surfaces that take marks once, after loading,
//! and then passes on what the guest asks. Types mirror `tr_marks_rust.h`.
use alloc::boxed::Box;
use core::mem::offset_of;
use core::{ptr, slice};

use formats::bsp::Bsp;
use render::{MarkedWorld, Plane, Projection, Room, Shape, Vec3};

/// `idt3_mark_surface_t`. (`idt3_marks_t` is a [`MarkedWorld`].)
#[repr(C)]
pub struct Surface {
    shape: i32,
    normal: Vec3,
    dist: f32,
    /// Positions, `vertex_size` bytes apart.
    vertices: *const u8,
    vertex_size: u32,
    vertex_count: u32,
    indexes: *const u16,
    index_count: u32,
}

/// `idt3_mark_query_t`
#[repr(C)]
pub struct Query {
    polygon: *const Vec3,
    corners: u32,
    path: Vec3,
    meshes: i32,
    max_points: u32,
    max_pieces: u32,
}

/// `markFragment_t`
#[repr(C)]
pub struct Fragment {
    first_point: i32,
    points: i32,
}

// Asserted in tr_marks_rust.h as well.
const _: () = assert!(size_of::<Surface>() == 40 && offset_of!(Surface, index_count) == 36);
const _: () = assert!(size_of::<Query>() == 32 && offset_of!(Query, max_pieces) == 28);
const _: () = assert!(size_of::<Fragment>() == 8 && align_of::<Fragment>() == 4);

// `IDT3_MARKS_*` in tr_marks_rust.h. Anything else is a mesh.
const FLAT: i32 = 0;
const CURVED: i32 = 1;

/// NULL if the map cannot be used.
///
/// # Safety
/// `map` has `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_marks_new(map: *const u8, length: usize) -> *mut MarkedWorld {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MARKS_NEW);
    let map = unsafe { slice::from_raw_parts(map, length) };
    let world = Bsp::open(map)
        .map_err(Into::into)
        .and_then(|map| MarkedWorld::new(&map));
    world.map_or(ptr::null_mut(), |world| Box::into_raw(Box::new(world)))
}

/// # Safety
/// `marks` is from `idt3_rs_marks_new` and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_marks_free(marks: *mut MarkedWorld) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MARKS_FREE);
    drop(unsafe { Box::from_raw(marks) });
}

/// # Safety
/// `marks` is live, and `surface` describes memory that can be read. Its
/// indexes are below its number of vertices.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_marks_add(
    marks: *mut MarkedWorld,
    number: u32,
    surface: *const Surface,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MARKS_ADD);
    let (marks, surface) = unsafe { (&mut *marks, &*surface) };
    if surface.index_count == 0 {
        return;
    }
    let indexes = unsafe { slice::from_raw_parts(surface.indexes, surface.index_count as usize) };
    let position = |index: u16| {
        assert!(u32::from(index) < surface.vertex_count);
        let offset = usize::from(index) * surface.vertex_size as usize;
        unsafe { surface.vertices.add(offset).cast::<Vec3>().read() }
    };
    let shape = match surface.shape {
        FLAT => Shape::Flat(Plane {
            normal: surface.normal,
            dist: surface.dist,
        }),
        CURVED => Shape::Curved,
        _ => Shape::Mesh,
    };
    let triangles = indexes
        .as_chunks::<3>()
        .0
        .iter()
        .map(|corners| corners.map(position));
    marks.add(number as usize, shape, triangles);
}

/// Writes points and fragments, and returns the number of fragments.
///
/// # Safety
/// `marks` is live. `query` describes memory that can be read. `points` and
/// `fragments` have room for what it allows; they may overlap the polygon or
/// each other, because guests choose them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_marks_project(
    marks: *mut MarkedWorld,
    query: *const Query,
    points: *mut Vec3,
    fragments: *mut Fragment,
) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MARKS_PROJECT);
    let (marks, query) = unsafe { (&mut *marks, &*query) };
    let polygon = unsafe { slice::from_raw_parts(query.polygon, query.corners as usize) };
    let Some(projection) = Projection::new(polygon, query.path) else {
        return 0;
    };
    let room = Room {
        points: query.max_points as usize,
        pieces: query.max_pieces as usize,
    };
    let pieces = marks.project(&projection, query.meshes != 0, room);

    // Nothing borrowed from the guest is in use any more.
    unsafe { points.copy_from(pieces.points().as_ptr(), pieces.points().len()) };
    let mut count = 0;
    for range in pieces.ranges() {
        let fragment = Fragment {
            first_point: range.start as i32,
            points: range.len() as i32,
        };
        unsafe { fragments.add(count).write(fragment) };
        count += 1;
    }
    count as u32
}
