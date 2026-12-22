//! Surface batching, called by `engine/code/renderergl2/tr_surface.c`
//! (RB_SurfaceVertsAndIndexes, RB_AddQuadStampExt, RB_SurfacePolychain).
use render::material::compile::VertexNeeds;
use render::{Batch, MeshVertex, PolyVertex, Quad, SurfaceVertex};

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
    let mut batch = unsafe { tail_batch(t, first, n, m) };
    let (verts, indexes) = unsafe { (read(verts, n), read(indexes, m)) };
    batch.gather(VertexNeeds::from_bits(attribs), verts, indexes);
}

/// Builds the batch over the free tail: `n` vertices and `m` indexes.
///
/// # Safety
/// As for `idt3_rs_batch_gather`: every column of `t` has `n` (indexes: `m`)
/// writable entries and nothing overlaps.
unsafe fn tail_batch<'a>(t: &BatchTail, first: i32, n: usize, m: usize) -> Batch<'a> {
    // An empty column may come with a dangling pointer: do not touch it.
    unsafe fn column<'a, T>(p: *mut T, len: usize) -> &'a mut [T] {
        if len == 0 || p.is_null() {
            &mut []
        } else {
            unsafe { core::slice::from_raw_parts_mut(p, len) }
        }
    }
    unsafe {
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
    }
}

/// Appends a flat quad to the batch at vertex `first`: four vertices (position,
/// normal, both picture columns, color) and six indexes.
///
/// # Safety
/// `tail` points at a `BatchTail` whose `indexes` has 6 writable entries and
/// whose xyz, normal, st, lightmap and color columns have 4 each (tangent and
/// light direction may be null); `quad` is readable; nothing overlaps.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_batch_stamp(
    tail: *const BatchTail,
    first: i32,
    quad: *const Quad,
) {
    let (t, quad) = unsafe { (&*tail, &*quad) };
    unsafe { tail_batch(t, first, 4, 6) }.stamp(quad);
}

/// Appends a game polygon of `count` corners to the batch at vertex `first`
/// as a fan: `count` vertices (position, picture coordinates, color) and
/// `3 * (count - 2)` indexes when `count` is at least 3.
///
/// # Safety
/// `tail` points at a `BatchTail` whose xyz, st and color columns have
/// `count` writable entries, and `indexes` `3 * (count - 2)` when positive
/// (the other columns may be null); `corners` has `count` readable entries;
/// nothing overlaps.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_batch_fan(
    tail: *const BatchTail,
    first: i32,
    corners: *const PolyVertex,
    count: i32,
) {
    let n = count.max(0) as usize;
    let t = unsafe { &*tail };
    let corners = unsafe { read(corners, n) };
    unsafe { tail_batch(t, first, n, 3 * n.saturating_sub(2)) }.fan(corners);
}

/// Appends a model surface for one entity at vertex `first`: `count`
/// vertices of frame `new` (blended towards `old` by `backlerp` when `old` is
/// not null), their picture coordinates, and `index_count` indexes rebased.
///
/// # Safety
/// `tail` points at a `BatchTail` whose xyz, normal, tangent and st columns
/// have `count` writable entries and `indexes` `index_count` (the other
/// columns may be null); `new`, `old` (when not null) and `st` have `count`
/// readable entries, `indexes` `index_count`; nothing overlaps.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_batch_mesh(
    tail: *const BatchTail,
    first: i32,
    new: *const MeshVertex,
    old: *const MeshVertex,
    backlerp: f32,
    count: i32,
    st: *const [f32; 2],
    indexes: *const u16,
    index_count: i32,
) {
    let n = count.max(0) as usize;
    let m = index_count.max(0) as usize;
    let t = unsafe { &*tail };
    let mut batch = unsafe { tail_batch(t, first, n, m) };
    let old = if old.is_null() {
        None
    } else {
        Some(unsafe { read(old, n) })
    };
    let (new, st, indexes) = unsafe { (read(new, n), read(st, n), read(indexes, m)) };
    batch.mesh(new, old, backlerp, st, indexes);
}

/// `len` readable entries at `p`; an empty run may come with a dangling
/// pointer and is not touched.
///
/// # Safety
/// When `len` is positive and `p` not null, `p` has `len` readable entries.
unsafe fn read<'a, T>(p: *const T, len: usize) -> &'a [T] {
    if len == 0 || p.is_null() {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(p, len) }
    }
}
