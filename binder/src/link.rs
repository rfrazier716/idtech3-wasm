//! Entity linking, called by `engine/code/server/sv_world.c`
//! (`SV_LinkEntity`). C keeps the entity's link state and sector filing;
//! Rust works out its prediction size, abs box, and the areas and clusters
//! the box touches in the loaded map, and C stores them.
use server::{Body, Home, KEPT_CLUSTERS, Placement, home, place};

use crate::collision::World;

/// `idt3_sv_body_t`
#[repr(C)]
pub struct CBody {
    brush: i32,
    contents: i32,
    mins: [f32; 3],
    maxs: [f32; 3],
    origin: [f32; 3],
    angles: [f32; 3],
}

/// `idt3_sv_home_t`
#[repr(C)]
pub struct CHome {
    solid: i32,
    absmin: [f32; 3],
    absmax: [f32; 3],
    leaves: i32,
    areas: [i32; 2],
    crowded: i32,
    num_clusters: i32,
    clusters: [i32; KEPT_CLUSTERS],
    last_cluster: i32,
}

/// Fills `out` for the entity `body`; returns the number of leaves its box
/// touches (0: outside the world, and the areas and clusters are empty).
///
/// # Safety
/// `world` came from `idt3_rs_cm_new`; `body` is readable and `out`
/// writable, one struct each.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_link(
    world: *const World,
    body: *const CBody,
    out: *mut CHome,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_LINK);
    let (world, body) = unsafe { (&*world, &*body) };
    let placed: Placement = place(&Body {
        brush: body.brush != 0,
        contents: body.contents,
        mins: body.mins,
        maxs: body.maxs,
        origin: body.origin,
        angles: body.angles,
    });
    let home: Home = home(&world.space, &placed);
    unsafe {
        out.write(CHome {
            solid: placed.solid,
            absmin: placed.absmin,
            absmax: placed.absmax,
            leaves: home.leaves as i32,
            areas: home.areas,
            crowded: home.crowded as i32,
            num_clusters: home.cluster_count as i32,
            clusters: home.clusters,
            last_cluster: home.last_cluster,
        })
    };
    home.leaves as i32
}
