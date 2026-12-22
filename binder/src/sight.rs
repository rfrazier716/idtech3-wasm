//! Which surfaces of the map a view draws, called by
//! `engine/code/renderergl2/tr_world_rust.c`. Types mirror `tr_world_rust.h`.
use alloc::boxed::Box;
use core::{ptr, slice};

use render::world::{
    ClusterNote, Drawn, Fabric, Facing, Glow, Leaf, MOST_LAMPS, MOST_SHADOWS, Map, Placement,
    Purpose, Reach, Shade, Sight, Sightlines, Split, Surface, Switches, View,
};
use render::{Plane, Vec3};

/// `idt3_sight_plane_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CPlane {
    normal: Vec3,
    dist: f32,
}

impl From<CPlane> for Plane {
    fn from(p: CPlane) -> Plane {
        Plane {
            normal: p.normal,
            dist: p.dist,
        }
    }
}

/// `idt3_sight_split_t`
#[repr(C)]
pub struct CSplit {
    plane: CPlane,
    mins: Vec3,
    maxs: Vec3,
    children: [i32; 2],
}

/// `idt3_sight_leaf_t`
#[repr(C)]
pub struct CLeaf {
    mins: Vec3,
    maxs: Vec3,
    cluster: i32,
    area: i32,
    first_surface: i32,
    num_surfaces: i32,
}

/// `idt3_sight_surface_t`
#[repr(C)]
pub struct CSurface {
    fabric: u8,
    reach: u8,
    facing: u8,
    _unused: u8,
    plane: CPlane,
    bounds: [Vec3; 2],
    center: Vec3,
    radius: f32,
}

/// `idt3_sight_layout_t`
#[repr(C)]
pub struct Layout {
    splits: *const CSplit,
    num_splits: u32,
    leaves: *const CLeaf,
    num_leaves: u32,
    leaf_surfaces: *const i32,
    num_leaf_surfaces: u32,
    surfaces: *const CSurface,
    num_surfaces: u32,
    world_surfaces: u32,
    clusters: i32,
    vis: *const u8,
    vis_bytes: u32,
    cluster_bytes: i32,
}

/// `idt3_sight_glow_t`
#[repr(C)]
pub struct CGlow {
    origin: Vec3,
    radius: f32,
}

/// `idt3_sight_shade_t`
#[repr(C)]
pub struct CShade {
    light: Vec3,
    light_radius: f32,
    around: Vec3,
    around_radius: f32,
    behind: CPlane,
}

/// `idt3_sight_view_t`
#[repr(C)]
pub struct CView {
    pvs_origin: Vec3,
    eye: Vec3,
    forward: Vec3,
    frustum: [CPlane; 5],
    closed_areas: [u8; 32],
    purpose: u32,
    flags: u32,
    glows: *const CGlow,
    num_glows: u32,
    shades: *const CShade,
    num_shades: u32,
}

/// `idt3_sight_drawn_t` is a `render::world::Drawn`.
/// `idt3_sight_selection_t`
#[repr(C)]
pub struct CSelection {
    drawn: *const render::world::Drawn,
    num_drawn: u32,
    beyond: *const u32,
    num_beyond: u32,
    bounds: [Vec3; 2],
    dark_glows: u32,
    leaves: u32,
    note: u32,
    note_cluster: i32,
    note_area: i32,
    note_set: i32,
    show_cluster_taken: u32,
}

const _: () = assert!(size_of::<CSplit>() == 48 && size_of::<CLeaf>() == 40);
const _: () = assert!(size_of::<CSurface>() == 60 && size_of::<Layout>() == 52);
const _: () = assert!(size_of::<CShade>() == 48 && size_of::<CView>() == 172);
const _: () = assert!(size_of::<CSelection>() == 68 && size_of::<render::world::Drawn>() == 12);

// tr_world_rust.h
const BOX: u8 = 1;
const BALL: u8 = 2;
const PLANE: u8 = 4;
const FAR_PLANE: u32 = 1 << 0;
const ORTHOGRAPHIC: u32 = 1 << 1;
const AREAS_CHANGED: u32 = 1 << 2;
const NO_CULL: u32 = 1 << 3;
const NO_CURVES: u32 = 1 << 4;
const FACE_CULL: u32 = 1 << 5;
const LOCK_PVS: u32 = 1 << 6;
const SHOW_CLUSTER: u32 = 1 << 7;
const SHOW_CLUSTER_CHANGED: u32 = 1 << 8;

pub struct Sighted {
    map: Map,
    lines: Sightlines,
    /// What the last call for doors and platforms answered.
    doors: alloc::vec::Vec<Drawn>,
}

/// `idt3_sight_door_t`
#[repr(C)]
pub struct CDoor {
    origin: Vec3,
    axis: [Vec3; 3],
    eye: Vec3,
}
const _: () = assert!(size_of::<CDoor>() == 60);

/// # Safety
/// `ptr` points to `len` readable values, or `len` is 0.
unsafe fn items<'a, T>(ptr: *const T, len: u32) -> &'a [T] {
    if len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(ptr, len as usize) }
    }
}

fn surface(s: &CSurface) -> Surface {
    let fabric = match s.fabric {
        0 => Fabric::Face,
        1 => Fabric::Curve,
        2 => Fabric::Soup,
        3 => Fabric::Flare,
        _ => Fabric::Other,
    };
    let facing = match s.facing {
        0 => Facing::Front, // CT_FRONT_SIDED
        1 => Facing::Back,
        _ => Facing::Both,
    };
    let reach = Reach {
        plane: (s.reach & PLANE != 0).then(|| s.plane.into()),
        bounds: (s.reach & BOX != 0).then_some(s.bounds),
        ball: (s.reach & BALL != 0).then_some((s.center, s.radius)),
    };
    Surface {
        fabric,
        reach,
        facing,
    }
}

/// NULL if the tree is broken.
///
/// # Safety
/// `layout` and the arrays it points to can be read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sight_new(layout: *const Layout) -> *mut Sighted {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SIGHT_NEW);
    let l = unsafe { &*layout };
    let splits = unsafe { items(l.splits, l.num_splits) }
        .iter()
        .map(|s| Split {
            plane: s.plane.into(),
            mins: s.mins,
            maxs: s.maxs,
            children: s.children,
        })
        .collect();
    let leaves = unsafe { items(l.leaves, l.num_leaves) }
        .iter()
        .map(|f| Leaf {
            mins: f.mins,
            maxs: f.maxs,
            cluster: f.cluster,
            area: f.area,
            first_surface: f.first_surface as u32,
            surface_count: f.num_surfaces as u32,
        })
        .collect();
    let leaf_surfaces = unsafe { items(l.leaf_surfaces, l.num_leaf_surfaces) }
        .iter()
        .map(|&s| s as u32)
        .collect();
    let surfaces = unsafe { items(l.surfaces, l.num_surfaces) }
        .iter()
        .map(surface)
        .collect();
    let sight = (!l.vis.is_null() && l.cluster_bytes > 0).then(|| Sight {
        row_bytes: l.cluster_bytes as usize,
        rows: unsafe { items(l.vis, l.vis_bytes) }.to_vec(),
    });
    match Map::new(
        splits,
        leaves,
        leaf_surfaces,
        surfaces,
        l.world_surfaces as usize,
        l.clusters,
        sight,
    ) {
        Ok(map) => {
            let lines = Sightlines::new(&map);
            Box::into_raw(Box::new(Sighted {
                map,
                lines,
                doors: alloc::vec::Vec::new(),
            }))
        }
        Err(_) => ptr::null_mut(),
    }
}

/// # Safety
/// `sight` is from `idt3_rs_sight_new` and not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sight_free(sight: *mut Sighted) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SIGHT_FREE);
    drop(unsafe { Box::from_raw(sight) });
}

/// # Safety
/// `sight` is live, `view` and what it points to can be read, `selection`
/// written. The arrays in `selection` live until the next call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sight_select(
    sight: *mut Sighted,
    view: *const CView,
    selection: *mut CSelection,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SIGHT_SELECT);
    let Sighted { map, lines, .. } = unsafe { &mut *sight };
    let v = unsafe { &*view };
    let found = with_view(v, |view, switches| map.select(lines, view, switches));
    let (note, note_cluster, note_area, note_set) = match found.note {
        None => (0, 0, 0, 0),
        Some(ClusterNote::Back { cluster, area, set }) => (1, cluster, area, set as i32),
        Some(ClusterNote::Entered { cluster, area }) => (2, cluster, area, 0),
    };
    unsafe {
        selection.write(CSelection {
            drawn: lines.drawn().as_ptr(),
            num_drawn: lines.drawn().len() as u32,
            beyond: lines.beyond().as_ptr(),
            num_beyond: lines.beyond().len() as u32,
            bounds: found.bounds,
            dark_glows: found.dark_glows,
            leaves: found.leaves_seen,
            note,
            note_cluster,
            note_area,
            note_set,
            show_cluster_taken: found.show_cluster_taken.into(),
        })
    };
}

/// Which of the given surfaces of a door or platform a view draws. Returns
/// how many, listed at `*drawn` until the next call.
///
/// # Safety
/// `sight`, `view`, `door` are live and readable, `surfaces` has `count`
/// numbers, `drawn` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sight_doors(
    sight: *mut Sighted,
    view: *const CView,
    door: *const CDoor,
    surfaces: *const u32,
    count: u32,
    lit: u32,
    drawn: *mut *const Drawn,
) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SIGHT_DOORS);
    let Sighted { map, doors, .. } = unsafe { &mut *sight };
    let d = unsafe { &*door };
    let place = Placement {
        origin: d.origin,
        axis: d.axis,
        eye: d.eye,
    };
    let list = unsafe { items(surfaces, count) };
    with_view(unsafe { &*view }, |view, switches| {
        map.select_door(list, &place, view, switches, lit != 0, doors)
    });
    unsafe { *drawn = doors.as_ptr() };
    doors.len() as u32
}

fn with_view<R>(v: &CView, then: impl FnOnce(&View, &Switches) -> R) -> R {
    let mut glows = [Glow {
        at: [0.0; 3],
        radius: 0.0,
    }; MOST_LAMPS];
    let glow_count = (v.num_glows as usize).min(MOST_LAMPS);
    for (slot, g) in glows
        .iter_mut()
        .zip(unsafe { items(v.glows, glow_count as u32) })
    {
        *slot = Glow {
            at: g.origin,
            radius: g.radius,
        };
    }
    let plane = Plane {
        normal: [0.0; 3],
        dist: 0.0,
    };
    let nothing = Shade {
        light: [0.0; 3],
        light_radius: 0.0,
        around: [0.0; 3],
        around_radius: 0.0,
        behind: plane,
    };
    let mut shades = [nothing; MOST_SHADOWS];
    let shade_count = (v.num_shades as usize).min(MOST_SHADOWS);
    for (slot, s) in shades
        .iter_mut()
        .zip(unsafe { items(v.shades, shade_count as u32) })
    {
        *slot = Shade {
            light: s.light,
            light_radius: s.light_radius,
            around: s.around,
            around_radius: s.around_radius,
            behind: s.behind.into(),
        };
    }
    let purpose = match v.purpose {
        1 => Purpose::LampShadow,
        2 => Purpose::Depth,
        _ => Purpose::Picture,
    };
    let on = |bit: u32| v.flags & bit != 0;
    let view = View {
        pvs_origin: v.pvs_origin,
        eye: v.eye,
        forward: v.forward,
        frustum: v.frustum.map(Plane::from),
        far_plane: on(FAR_PLANE),
        orthographic: on(ORTHOGRAPHIC),
        purpose,
        closed_areas: v.closed_areas,
        areas_changed: on(AREAS_CHANGED),
        glows: &glows[..glow_count],
        shades: &shades[..shade_count],
    };
    let switches = Switches {
        no_cull: on(NO_CULL),
        no_curves: on(NO_CURVES),
        face_cull: on(FACE_CULL),
        lock_pvs: on(LOCK_PVS),
        show_cluster: on(SHOW_CLUSTER),
        show_cluster_changed: on(SHOW_CLUSTER_CHANGED),
    };
    then(&view, &switches)
}
