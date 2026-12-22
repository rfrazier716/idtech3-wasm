//! Surface batching, called by `engine/code/renderergl2/tr_surface.c`
//! (RB_SurfaceVertsAndIndexes).
use render::material::compile::VertexNeeds;
use render::{Batch, SurfaceVertex};

/// Where the draw batch's free tail starts, one pointer per column, each
/// already offset to the batch's current vertex (or index) count.
#[repr(C)]
pub struct BatchTail {
    indexes: *mut u16,
    xyz: *mut [f32; 4],
    normal: *mut [i16; 4],
    tangent: *mut [i16; 4],
    st: *mut [f32; 2],
    lightmap: *mut [f32; 2],
    color: *mut [u16; 4],
    lightdir: *mut [i16; 4],
}

/// Appends a stored surface to the batch: `index_count` indexes rebased by
/// `first`, and of `count` vertices the attributes in `attribs` (`ATTR_*`).
///
/// # Safety
/// `tail` points at a `BatchTail` whose `indexes` has `index_count` writable
/// entries and whose vertex columns have `count` writable entries each;
/// `verts` has `count` readable surface vertices and `indexes` `index_count`
/// readable entries; nothing overlaps.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_batch_gather(
    tail: *const BatchTail,
    first: i32,
    attribs: u32,
    verts: *const SurfaceVertex,
    count: i32,
    indexes: *const u16,
    index_count: i32,
) {
    let n = count.max(0) as usize;
    let m = index_count.max(0) as usize;
    let t = unsafe { &*tail };
    // An empty column may come with a dangling pointer: do not touch it.
    unsafe fn column<'a, T>(p: *mut T, len: usize) -> &'a mut [T] {
        if len == 0 || p.is_null() {
            &mut []
        } else {
            unsafe { core::slice::from_raw_parts_mut(p, len) }
        }
    }
    unsafe fn read<'a, T>(p: *const T, len: usize) -> &'a [T] {
        if len == 0 || p.is_null() {
            &[]
        } else {
            unsafe { core::slice::from_raw_parts(p, len) }
        }
    }
    let mut batch = unsafe {
        Batch {
            first: first as u32,
            indexes: column(t.indexes, m),
            positions: column(t.xyz, n),
            normals: column(t.normal, n),
            tangents: column(t.tangent, n),
            st: column(t.st, n),
            lightmap: column(t.lightmap, n),
            colors: column(t.color, n),
            light_directions: column(t.lightdir, n),
        }
    };
    let (verts, indexes) = unsafe { (read(verts, n), read(indexes, m)) };
    batch.gather(VertexNeeds::from_bits(attribs), verts, indexes);
}
