//! Where an entity sits in a view, called by `tr_main.c` (`R_RotateForEntity`).
use render::Entity;

/// Fills the three results from the entity and the view.
///
/// # Safety
/// `origin` has 3 readable floats, `axes` 9, `world_to_eye` 16, `eye` 3;
/// `to_eye` and `to_world` have room for 16 floats and `viewer` for 3.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_entity_seat(
    origin: *const f32,
    axes: *const f32,
    scaled: i32,
    world_to_eye: *const f32,
    eye: *const f32,
    to_eye: *mut f32,
    to_world: *mut f32,
    viewer: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_ENTITY_SEAT);
    let entity = Entity {
        origin: unsafe { *origin.cast::<[f32; 3]>() },
        axes: unsafe { *axes.cast::<[[f32; 3]; 3]>() },
        scaled: scaled != 0,
    };
    let seat = entity.seen_from(unsafe { &*world_to_eye.cast::<[f32; 16]>() }, unsafe {
        *eye.cast::<[f32; 3]>()
    });
    unsafe {
        *to_eye.cast::<[f32; 16]>() = seat.to_eye;
        *to_world.cast::<[f32; 16]>() = seat.to_world;
        *viewer.cast::<[f32; 3]>() = seat.viewer;
    }
}
