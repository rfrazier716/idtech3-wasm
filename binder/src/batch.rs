//! Surface batching, called by `engine/code/renderergl2/tr_surface.c`
//! (RB_SurfaceVertsAndIndexes, RB_AddQuadStampExt, RB_SurfacePolychain,
//! RB_SurfaceMesh, RB_SurfaceGrid, and the beams: RB_SurfaceRailCore,
//! RB_SurfaceLightningBolt, RB_SurfaceRailRings).
use render::material::compile::VertexNeeds;
use render::{
    Batch, CurveView, MeshVertex, PolyVertex, Quad, Ribbon, Rings, SurfaceVertex, lines_kept,
};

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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BATCH_GATHER);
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BATCH_STAMP);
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BATCH_FAN);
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BATCH_MESH);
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

/// The error a patch whose bounding ball is `center`, `radius` may show to
/// `view`.
///
/// # Safety
/// `view` and `center` are readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_patch_allowed(
    view: *const CurveView,
    center: *const [f32; 3],
    radius: f32,
) -> f32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PATCH_ALLOWED);
    let (view, center) = unsafe { (&*view, *center) };
    view.allowed_error(center, radius)
}

/// Writes into `keep` the lines of a patch, of the `count` whose errors are
/// `errors`, that a view tolerating `allowed` keeps; returns how many.
///
/// # Safety
/// `errors` has `count` readable entries and `keep` room for `count`, and at
/// least 2 (a patch of one line keeps it twice).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_patch_keep(
    errors: *const f32,
    count: i32,
    allowed: f32,
    keep: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_PATCH_KEEP);
    let n = count.max(0) as usize;
    let errors = unsafe { read(errors, n) };
    let keep = unsafe { core::slice::from_raw_parts_mut(keep, n.max(2)) };
    let mut kept = 0;
    for (slot, line) in keep.iter_mut().zip(lines_kept(errors, allowed)) {
        *slot = line as i32;
        kept += 1;
    }
    kept
}

/// Appends at vertex `first` the crossings of the kept `rows` (`row_count`)
/// and `columns` (`column_count`) of a patch grid (`verts`, `width` by
/// `height`) with the attributes in `attribs`, and two triangles per cell;
/// returns how many indexes were written.
///
/// # Safety
/// `tail` points at a `BatchTail` whose vertex columns have
/// `row_count * column_count` writable entries and `indexes`
/// `6 * (row_count - 1) * (column_count - 1)`; `verts` has `width * height`
/// readable entries; `columns` and `rows` have their counts of readable
/// entries, each within the grid; nothing overlaps.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_batch_grid(
    tail: *const BatchTail,
    first: i32,
    attribs: u32,
    verts: *const SurfaceVertex,
    width: i32,
    height: i32,
    columns: *const i32,
    column_count: i32,
    rows: *const i32,
    row_count: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BATCH_GRID);
    const MAX_GRID: usize = 65;
    let (w, h) = (width.max(0) as usize, height.max(0) as usize);
    let across = (column_count.max(0) as usize).min(MAX_GRID + 1);
    let down = (row_count.max(0) as usize).min(MAX_GRID + 1);
    let lines = |p: *const i32, n: usize| {
        let mut out = [0usize; MAX_GRID + 1];
        for (o, &l) in out.iter_mut().zip(unsafe { read(p, n) }) {
            *o = l.max(0) as usize;
        }
        out
    };
    let (columns, rows) = (lines(columns, across), lines(rows, down));
    let cells = down.saturating_sub(1) * across.saturating_sub(1);
    let t = unsafe { &*tail };
    let mut batch = unsafe { tail_batch(t, first, down * across, 6 * cells) };
    let verts = unsafe { read(verts, w * h) };
    batch.grid(
        VertexNeeds::from_bits(attribs),
        verts,
        w,
        &columns[..across],
        &rows[..down],
    ) as i32
}

/// Writes into `out` the `strands` ribbons (1 for a rail core, 4 for a
/// lightning bolt, at most 4) of a beam from `start` to `end` seen from
/// `eye`, each turned 45 degrees further round the beam.
///
/// # Safety
/// `start`, `end` and `eye` are readable; `out` has room for `strands`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_beam(
    start: *const [f32; 3],
    end: *const [f32; 3],
    eye: *const [f32; 3],
    strands: i32,
    out: *mut Ribbon,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BEAM);
    let n = strands.clamp(0, 4) as usize;
    let ribbon = unsafe { Ribbon::facing(*start, *end, *eye) };
    let out = unsafe { core::slice::from_raw_parts_mut(out, n) };
    for (slot, strand) in out.iter_mut().zip(ribbon.strands()) {
        *slot = strand;
    }
}

/// Appends `ribbon`, `width` units either side of its line, at vertex
/// `first`, colored by the red, green and blue of `rgba`.
///
/// # Safety
/// `tail` points at a `BatchTail` whose xyz, st and color columns have 4
/// writable entries and `indexes` 6 (the other columns may be null);
/// `ribbon` and `rgba` are readable; nothing overlaps.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_batch_ribbon(
    tail: *const BatchTail,
    first: i32,
    ribbon: *const Ribbon,
    width: f32,
    rgba: *const [u8; 4],
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BATCH_RIBBON);
    let (t, ribbon, [r, g, b, _]) = unsafe { (&*tail, &*ribbon, *rgba) };
    unsafe { tail_batch(t, first, 4, 6) }.ribbon(ribbon, width, [r, g, b]);
}

/// Writes into `out` the discs of a rail shot from `start` to `end`, one
/// per `spacing` units, `width` across.
///
/// # Safety
/// `start` and `end` are readable, `out` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_rings(
    start: *const [f32; 3],
    end: *const [f32; 3],
    spacing: f32,
    width: i32,
    out: *mut Rings,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_RINGS);
    unsafe { *out = Rings::along(*start, *end, spacing, width) };
}

/// Appends the next disc of `rings` at vertex `first`, colored by the red,
/// green and blue of `rgba`, and moves `rings` one step on.
///
/// # Safety
/// As for `idt3_rs_batch_ribbon`; `rings` is readable and writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_batch_ring(
    tail: *const BatchTail,
    first: i32,
    rings: *mut Rings,
    rgba: *const [u8; 4],
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_BATCH_RING);
    let (t, rings, [r, g, b, _]) = unsafe { (&*tail, &mut *rings, *rgba) };
    unsafe { tail_batch(t, first, 4, 6) }.ring(rings, [r, g, b]);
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
