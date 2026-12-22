//! Sprite deforms, called by `engine/code/renderergl2/tr_shade_calc.c`
//! (AutospriteDeform, Autosprite2Deform), and by `tr_surface.c`
//! (RB_SurfaceSprite) for sprite entities.
use render::{Billboard, Quad, Vec3, Viewer};

/// # Safety
/// `p` is null or points at `N * 3` readable floats.
unsafe fn axes<const N: usize>(p: *const f32) -> Option<[Vec3; N]> {
    (!p.is_null()).then(|| unsafe { *p.cast::<[Vec3; N]>() })
}

/// # Safety
/// As for [`idt3_rs_autosprite`].
unsafe fn viewer(
    view: *const f32,
    entity: *const f32,
    mirrored: i32,
    stretched: *const f32,
) -> Viewer {
    let view = unsafe { axes::<3>(view) }.unwrap_or_default();
    let entity = unsafe { axes::<3>(entity) };
    let stretched = unsafe { axes::<1>(stretched) }.map(|[axis]| axis);
    Viewer::new(view, entity, mirrored != 0, stretched)
}

/// Rebuilds the whole quads among the first `count` vertices of the batch as
/// squares facing the viewer, writing nine floats per quad to `out` (centre,
/// left, up). Returns the number of quads written.
///
/// # Safety
/// `view` has 9 readable floats (the viewer's axes); `entity` is null for the
/// world or has 9 (the entity's axes); `stretched` is null or has 3 (the
/// entity's first axis, when its axes are not of length one); `xyz` has
/// `4 * count` readable floats and `out` `9 * (count / 4)` writable ones.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_autosprite(
    view: *const f32,
    entity: *const f32,
    mirrored: i32,
    stretched: *const f32,
    count: i32,
    xyz: *const f32,
    out: *mut f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_AUTOSPRITE);
    let n = count.max(0) as usize & !3;
    if n == 0 {
        return 0;
    }
    let viewer = unsafe { viewer(view, entity, mirrored, stretched) };
    let positions = unsafe { core::slice::from_raw_parts(xyz.cast::<[f32; 4]>(), n) };
    let out = unsafe { core::slice::from_raw_parts_mut(out.cast::<[Vec3; 3]>(), n / 4) };
    for (slot, sprite) in out.iter_mut().zip(viewer.face_all(positions)) {
        *slot = [sprite.centre, sprite.left, sprite.up];
    }
    (n / 4) as i32
}

/// Pivots the whole quads among the first `count` vertices of the batch about
/// their long axes toward the viewer, in place.
///
/// # Safety
/// `view` and `entity` as for [`idt3_rs_autosprite`]; `xyz` has `4 * count`
/// writable floats and `indexes` `6 * (count / 4)` readable ones; they do not
/// overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_autosprite2(
    view: *const f32,
    entity: *const f32,
    count: i32,
    xyz: *mut f32,
    indexes: *const u16,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_AUTOSPRITE2);
    let n = count.max(0) as usize & !3;
    if n == 0 {
        return;
    }
    let viewer = unsafe { viewer(view, entity, 0, core::ptr::null()) };
    let positions = unsafe { core::slice::from_raw_parts_mut(xyz.cast::<[f32; 4]>(), n) };
    let indexes = unsafe { core::slice::from_raw_parts(indexes, n / 4 * 6) };
    viewer.pivot_all(positions, indexes);
}

unsafe extern "C" {
    // The platform's (musl in the product), as RB_SurfaceSprite's were.
    pub(crate) safe fn sin(x: f64) -> f64;
    pub(crate) safe fn cos(x: f64) -> f64;
}

/// Writes to `out` the quad a sprite entity becomes for the viewer: centre
/// `origin`, half width `radius`, turned `rotation` degrees, tinted `rgba`.
///
/// # Safety
/// `view` has 9 readable floats (the viewer's axes), `origin` 3, `rgba` 4
/// bytes; `out` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sprite_quad(
    view: *const f32,
    mirrored: i32,
    origin: *const f32,
    radius: f32,
    rotation: f32,
    rgba: *const u8,
    out: *mut Quad,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SPRITE_QUAD);
    let viewer = unsafe { viewer(view, core::ptr::null(), mirrored, core::ptr::null()) };
    let billboard = Billboard {
        centre: unsafe { *origin.cast::<Vec3>() },
        radius,
        rotation,
        tint: unsafe { *rgba.cast::<[u8; 4]>() },
    };
    let quad = viewer.billboard(&billboard, |a| (sin(a), cos(a)));
    unsafe { out.write(quad) };
}
