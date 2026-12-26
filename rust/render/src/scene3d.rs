//! 3D scene submission, view setup, visibility selection, portal/mirror views,
//! surface batching, CPU deformations, sky/clouds/sun, dynamic lights, and fog.

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use crate::beam::{Ribbon, Rings};
use crate::cull::{Cull, Frame as CullFrame, Frustum, Pose};
use crate::curve::{CurveView, lines_kept};
use crate::decal::Plane;
use crate::deform::{self, Clock, FlatShadow, Wiggle};
use crate::detail::{Detail, Lens};
use crate::device::{CullState, Device, PipelineState, StreamVertex, identity_mat4, mul_mat4};
use crate::fog::{Extent, Fog, FogSpot, FogVectors, fog_holding};
use crate::frustum::{Opening, bounding_planes};
use crate::gpu::{BlendFactor, ClearMask, DepthFunc, Gpu};
use crate::host::{Host, LogLevel};
use crate::lettering::Lettering;
use crate::level::{Level, SURF_NODLIGHT, SURF_SKY, WorldGeometry};
use crate::light::{Lamp, Light, Placement as LightPlacement, lamps_near_box};
use crate::material::catalog::Handle as MaterialHandle;
use crate::material::compile::{DrawPath, FogPass, LightSource, Pass, PassProgram, TextureRef};
use crate::material::{Alpha, Color, Deform as MatDeform, FogFade, Mapping, Shine, Wave, sort};
use crate::models::ModelKind;
use crate::motion::Wave as MotionWave;
use crate::order::draw_order;
use crate::placement::{Camera, Entity as PlacedEntity, Seat};
use crate::portal::{self, Beacon, Flat, Stance, carried, look_through};
use crate::programs::{
    AGEN_PORTAL, AGEN_SPECULAR, ATEST_GT_0, CGEN_LIGHTING_DIFFUSE, GenericKey, LitKey,
    TCGEN_LIGHTMAP,
};
use crate::projection::{PortalPlane, Reach, far_clip, set_depth, set_sides};
use crate::renderer::Renderer;
use crate::sky::{CloudBatch, SKY_GRID, SkyPoint, SkyReach, cloud_coords};
use crate::sprite::{Billboard, Viewer};
use crate::vector::{Vec3, cross, dot, minus, plus, times, unit};
use crate::world::{self, Drawn as WorldDrawn, Glow, Purpose, Switches, View as WorldView};

pub const REFENTITYNUM_WORLD: u32 = 1023;
pub const RDF_NOWORLDMODEL: i32 = 0x0001;
pub const RDF_HYPERSPACE: i32 = 0x0004;
pub const RDF_NOFOG: i32 = 0x0008;

pub const RT_MODEL: i32 = 0;
pub const RT_POLY: i32 = 1;
pub const RT_SPRITE: i32 = 2;
pub const RT_BEAM: i32 = 3;
pub const RT_RAIL_CORE: i32 = 4;
pub const RT_RAIL_RINGS: i32 = 5;
pub const RT_LIGHTNING: i32 = 6;
pub const RT_PORTALSURFACE: i32 = 7;

pub const RF_MINLIGHT: i32 = 0x0001;
pub const RF_THIRD_PERSON: i32 = 0x0002;
pub const RF_FIRST_PERSON: i32 = 0x0004;
pub const RF_DEPTHHACK: i32 = 0x0008;
pub const RF_CROSSHAIR: i32 = 0x0010;
pub const RF_NOSHADOW: i32 = 0x0040;
pub const RF_LIGHTING_ORIGIN: i32 = 0x0080;
pub const RF_SHADOW_PLANE: i32 = 0x0100;
pub const RF_WRAP_FRAMES: i32 = 0x0200;

const BATCH_VERT_LIMIT: usize = 4000;
const BATCH_INDEX_LIMIT: usize = 24_000;
const SKY_TEXORDER: [usize; 6] = [0, 2, 1, 3, 4, 5];

/// Scene camera and frame parameters matching Q3's `refdef_t`.
#[derive(Clone, Debug)]
pub struct SceneDef {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub vieworg: Vec3,
    pub viewaxis: [Vec3; 3],
    pub time: i32,
    pub rdflags: i32,
    pub areamask: [u8; 32],
    pub text: [[u8; 32]; 8],
}

/// One entity submitted to the current scene (mirrors `refEntity_t`).
#[derive(Clone, Copy, Debug)]
pub struct SceneEntity {
    pub re_type: i32,
    pub renderfx: i32,
    pub h_model: i32,
    pub lighting_origin: Vec3,
    pub shadow_plane: f32,
    pub axis: [Vec3; 3],
    pub non_normalized_axes: bool,
    pub origin: Vec3,
    pub frame: i32,
    pub old_origin: Vec3,
    pub old_frame: i32,
    pub backlerp: f32,
    pub skin_num: i32,
    pub custom_skin: i32,
    pub custom_shader: i32,
    pub shader_rgba: [u8; 4],
    pub shader_tex_coord: [f32; 2],
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
    pub mirrored: bool,
}

/// One vertex of a scene polygon (`polyVert_t`).
#[derive(Clone, Copy, Debug)]
pub struct ScenePolyVert {
    pub xyz: Vec3,
    pub st: [f32; 2],
    pub modulate: [u8; 4],
}

/// One discrete polygon submitted with `RE_AddPolyToScene`.
#[derive(Clone, Debug)]
pub struct ScenePoly {
    pub shader: MaterialHandle,
    pub fog_index: usize,
    pub verts: Vec<ScenePolyVert>,
}

/// One dynamic light submitted to the scene.
#[derive(Clone, Copy, Debug)]
pub struct SceneLight {
    pub origin: Vec3,
    pub color: Vec3,
    pub radius: f32,
    pub additive: bool,
}

/// Per-frame scene staging buffers owned by [`Renderer`].
#[derive(Default)]
pub struct SceneBuffer {
    pub entities: Vec<SceneEntity>,
    pub polys: Vec<ScenePoly>,
    pub lights: Vec<SceneLight>,
    pub last_areamask: [u8; 32],
    pub has_areamask: bool,
}

impl SceneBuffer {
    pub fn clear(&mut self) {
        self.entities.clear();
        self.polys.clear();
        self.lights.clear();
    }
}

/// Derived parameters for a single 3D view (primary or portal/mirror).
#[derive(Clone, Copy, Debug)]
pub struct ViewParms {
    pub viewport_x: i32,
    pub viewport_y: i32,
    pub viewport_w: i32,
    pub viewport_h: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub origin: Vec3,
    pub axis: [Vec3; 3],
    pub pvs_origin: Vec3,
    pub world_to_eye: [f32; 16],
    pub projection: [f32; 16],
    pub frustum: [Plane; 5],
    pub far_plane: bool,
    pub z_far: f32,
    pub is_portal: bool,
    pub is_mirror: bool,
    pub portal_plane: Option<Flat>,
    pub no_viewmodel: bool,
}

#[derive(Clone, Copy, Debug)]
enum DrawSource {
    WorldSurface(usize),
    Poly(usize),
    BrushSurface(usize),
    Md3Surface {
        model: usize,
        lod: usize,
        surf: usize,
    },
    MdrSurface {
        model: usize,
        lod: usize,
        surf: usize,
    },
    IqmSurface {
        model: usize,
        surf: usize,
    },
    Sprite,
    RailCore,
    RailRings,
    Lightning,
}

#[derive(Clone, Copy, Debug)]
struct EntityViewState {
    seat: Seat,
    light: Light,
    model_light_dir: Vec3,
    frame: usize,
    old_frame: usize,
}

#[derive(Clone, Copy, Debug)]
struct DrawItem {
    sort: u32,
    shader: MaterialHandle,
    entity_num: u32,
    fog_num: usize,
    dlight_bits: u32,
    source: DrawSource,
}

/// Active entity transform & lighting context during draw-list playback.
#[derive(Clone, Copy, Debug)]
struct DrawEntityCtx {
    entity_num: u32,
    origin: Vec3,
    axes: [Vec3; 3],
    to_world: [f32; 16],
    to_eye: [f32; 16],
    local_view_origin: Vec3,
    mirrored: bool,
    scaled_axis0: Option<Vec3>,
    shader_rgba: [u8; 4],
    shader_tex_coord: [f32; 2],
    ambient_light: Vec3,
    directed_light: Vec3,
    light_dir: Vec3,
    model_light_dir: Vec3,
    shader_time_base: f64,
    depth_hack: bool,
    frame: usize,
    old_frame: usize,
    backlerp: f32,
}

impl DrawEntityCtx {
    fn world(view: &ViewParms, float_time: f64) -> Self {
        Self {
            entity_num: REFENTITYNUM_WORLD,
            origin: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            to_world: identity_mat4(),
            to_eye: view.world_to_eye,
            local_view_origin: view.origin,
            mirrored: false,
            scaled_axis0: None,
            shader_rgba: [255, 255, 255, 255],
            shader_tex_coord: [0.0, 0.0],
            ambient_light: [0.0; 3],
            directed_light: [0.0; 3],
            light_dir: [0.0, 0.0, 1.0],
            model_light_dir: [0.0, 0.0, 1.0],
            shader_time_base: float_time,
            depth_hack: false,
            frame: 0,
            old_frame: 0,
            backlerp: 0.0,
        }
    }

    fn for_entity(
        entity_num: u32,
        ent: &SceneEntity,
        state: Option<&EntityViewState>,
        stale: Option<&(Light, Vec3)>,
        view: &ViewParms,
        float_time: f64,
    ) -> Self {
        let is_model = ent.re_type == RT_MODEL;
        let (origin, axes, to_world, to_eye, local_view_origin, mirrored, scaled_axis0) =
            if is_model {
                let seat = state.map(|s| s.seat).unwrap_or_else(|| {
                    PlacedEntity {
                        origin: ent.origin,
                        axes: ent.axis,
                        scaled: ent.non_normalized_axes,
                    }
                    .seen_from(&view.world_to_eye, view.origin)
                });
                (
                    ent.origin,
                    ent.axis,
                    seat.to_world,
                    seat.to_eye,
                    seat.viewer,
                    ent.mirrored,
                    ent.non_normalized_axes.then_some(ent.axis[0]),
                )
            } else {
                (
                    [0.0; 3],
                    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    identity_mat4(),
                    view.world_to_eye,
                    view.origin,
                    false,
                    None,
                )
            };
        let (ambient_light, directed_light, light_dir, model_light_dir, frame, old_frame) =
            if let Some(s) = state {
                (
                    s.light.ambient,
                    s.light.directed,
                    s.light.toward,
                    s.model_light_dir,
                    s.frame,
                    s.old_frame,
                )
            } else if let Some((light, model_light_dir)) = stale {
                (
                    light.ambient,
                    light.directed,
                    light.toward,
                    *model_light_dir,
                    0,
                    0,
                )
            } else {
                ([0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3], 0, 0)
            };
        Self {
            entity_num,
            origin,
            axes,
            to_world,
            to_eye,
            local_view_origin,
            mirrored,
            scaled_axis0,
            shader_rgba: ent.shader_rgba,
            shader_tex_coord: ent.shader_tex_coord,
            ambient_light,
            directed_light,
            light_dir,
            model_light_dir,
            shader_time_base: float_time - f64::from(ent.shader_time),
            depth_hack: (ent.renderfx & RF_DEPTHHACK) != 0,
            frame,
            old_frame,
            backlerp: ent.backlerp,
        }
    }
}

/// Reusable scratch arrays for drawing one batched shader group.
#[derive(Default)]
struct SurfaceBatch {
    verts: Vec<StreamVertex>,
    indices: Vec<u16>,
    dlight_bits: u32,
}

impl SurfaceBatch {
    fn clear(&mut self) {
        self.verts.clear();
        self.indices.clear();
        self.dlight_bits = 0;
    }

    fn is_empty(&self) -> bool {
        self.verts.is_empty() || self.indices.is_empty()
    }
}

/// Entry point called from `Renderer::render_scene`.
pub(crate) fn render_scene<G: Gpu>(
    renderer: &mut Renderer<G>,
    scene: &SceneDef,
    host: &mut impl Host,
) {
    if scene.width <= 0 || scene.height <= 0 {
        return;
    }

    let areas_changed = if scene.rdflags & RDF_NOWORLDMODEL == 0 {
        let changed =
            !renderer.scene.has_areamask || renderer.scene.last_areamask != scene.areamask;
        renderer.scene.last_areamask = scene.areamask;
        renderer.scene.has_areamask = true;
        changed
    } else {
        false
    };

    let active_lights: Vec<SceneLight> =
        if renderer.config.dynamic_light && !renderer.config.vertex_light {
            renderer.scene.lights.clone()
        } else {
            Vec::new()
        };

    let view = ViewParms {
        viewport_x: scene.x,
        viewport_y: renderer.config.vid_height - (scene.y + scene.height),
        viewport_w: scene.width,
        viewport_h: scene.height,
        fov_x: scene.fov_x,
        fov_y: scene.fov_y,
        origin: scene.vieworg,
        axis: scene.viewaxis,
        pvs_origin: scene.vieworg,
        world_to_eye: identity_mat4(),
        projection: identity_mat4(),
        frustum: [Plane {
            normal: [0.0; 3],
            dist: 0.0,
        }; 5],
        far_plane: false,
        z_far: 0.0,
        is_portal: false,
        is_mirror: false,
        portal_plane: None,
        no_viewmodel: false,
    };

    render_view(renderer, scene, view, areas_changed, &active_lights, host);
}

fn render_view<G: Gpu>(
    renderer: &mut Renderer<G>,
    scene: &SceneDef,
    mut view: ViewParms,
    areas_changed: bool,
    lights: &[SceneLight],
    host: &mut impl Host,
) {
    if view.viewport_w <= 0 || view.viewport_h <= 0 {
        return;
    }

    // 1. Camera matrix and initial projection sides + frustum.
    view.world_to_eye = Camera {
        origin: view.origin,
        axes: view.axis,
    }
    .world_to_eye();

    let z_proj = renderer.config.zproj.max(0.1);
    let y_max = (f64::from(z_proj)
        * host.tan(f64::from(view.fov_y) * core::f64::consts::PI / 360.0)) as f32;
    let x_max = (f64::from(z_proj)
        * host.tan(f64::from(view.fov_x) * core::f64::consts::PI / 360.0)) as f32;

    set_sides(
        &mut view.projection,
        Reach {
            x_max,
            y_max,
            z_proj,
            stereo: 0.0,
        },
    );
    let (side_planes, far_opt) = bounding_planes(
        view.origin,
        view.axis,
        Opening {
            x_min: -x_max,
            x_max,
            y_max,
            z_proj,
        },
        view.z_far,
        0.0,
    );
    for (i, p) in side_planes.iter().enumerate() {
        view.frustum[i] = Plane {
            normal: p.normal,
            dist: p.dist,
        };
    }
    if let Some(far) = far_opt {
        view.frustum[4] = Plane {
            normal: far.normal,
            dist: far.dist,
        };
        view.far_plane = true;
    } else {
        view.far_plane = false;
    }

    // 2. Collect visible world surfaces + discrete polys.
    let mut draw_items = Vec::new();
    let mut vis_bounds = [[99_999.0f32; 3], [-99_999.0f32; 3]];
    let mut beyond_world_surfs: Vec<u32> = Vec::new();
    let allow_fog = (scene.rdflags & RDF_NOFOG) == 0;

    let glows: Vec<Glow> = lights
        .iter()
        .map(|l| Glow {
            at: l.origin,
            radius: l.radius,
        })
        .collect();
    let switches = Switches {
        no_cull: renderer.config.no_cull,
        no_curves: renderer.config.no_curves,
        face_cull: renderer.config.face_plane_cull,
        lock_pvs: renderer.config.lock_pvs,
        show_cluster: false,
        show_cluster_changed: false,
    };

    if (scene.rdflags & RDF_NOWORLDMODEL) == 0
        && renderer.config.draw_world
        && let Some(level) = renderer.level.as_mut()
    {
        let world_view = WorldView {
            pvs_origin: view.pvs_origin,
            eye: view.origin,
            forward: view.axis[0],
            frustum: view.frustum,
            far_plane: view.far_plane,
            orthographic: false,
            purpose: Purpose::Picture,
            closed_areas: scene.areamask,
            areas_changed,
            glows: &glows,
            shades: &[],
        };
        let sel = level
            .visibility
            .select(&mut level.sightlines, &world_view, &switches);
        vis_bounds = sel.bounds;
        beyond_world_surfs.extend_from_slice(level.sightlines.beyond());

        for d in level.sightlines.drawn() {
            let idx = d.surface as usize;
            let surf = &level.surfaces[idx];
            if matches!(surf.geometry, WorldGeometry::Skip | WorldGeometry::Flare) {
                continue;
            }
            let shader = renderer.catalog.effective(surf.shader);
            let sorted_idx = renderer.catalog.entry(shader).sorted_index as u32;
            let fog_num = if allow_fog { surf.fog_index } else { 0 };
            let dlight_flag = u32::from(d.glows != 0);
            let sort_key = pack_sort_key(sorted_idx, REFENTITYNUM_WORLD, fog_num, dlight_flag);
            draw_items.push(DrawItem {
                sort: sort_key,
                shader,
                entity_num: REFENTITYNUM_WORLD,
                fog_num,
                dlight_bits: d.glows,
                source: DrawSource::WorldSurface(idx),
            });
        }
    }

    // Scene polygons.
    for (i, poly) in renderer.scene.polys.iter().enumerate() {
        let shader = renderer.catalog.effective(poly.shader);
        let sorted_idx = renderer.catalog.entry(shader).sorted_index as u32;
        let fog_num = if allow_fog { poly.fog_index } else { 0 };
        let sort_key = pack_sort_key(sorted_idx, REFENTITYNUM_WORLD, fog_num, 0);
        draw_items.push(DrawItem {
            sort: sort_key,
            shader,
            entity_num: REFENTITYNUM_WORLD,
            fog_num,
            dlight_bits: 0,
            source: DrawSource::Poly(i),
        });
    }

    // 3. Far clip + Z projection (including oblique near plane for portals).
    let z_near = renderer.config.znear.max(0.001);
    view.z_far = if (scene.rdflags & RDF_NOWORLDMODEL) != 0 {
        2048.0
    } else if vis_bounds[0][0] < vis_bounds[1][0] {
        let computed = far_clip(vis_bounds, view.origin, |sq| {
            host.sqrt(f64::from(sq)) as f32
        });
        computed.max(z_near * 2.0)
    } else {
        2048.0
    };

    let portal_plane = if view.is_portal {
        view.portal_plane.map(|p| PortalPlane {
            normal: p.normal,
            dist: p.dist,
            axis: view.axis,
            origin: view.origin,
        })
    } else {
        None
    };
    set_depth(&mut view.projection, z_near, view.z_far, portal_plane);

    // 3b. Entities (models, doors, sprites, beams) — after set_depth so Detail::level
    // has the finalized projection matrix.
    let mut entity_states: Vec<Option<EntityViewState>> = vec![None; renderer.scene.entities.len()];
    if renderer.config.draw_entities {
        add_entity_surfaces(
            renderer,
            scene,
            &view,
            allow_fog,
            lights,
            &glows,
            &switches,
            &beyond_world_surfs,
            &mut entity_states,
            &mut draw_items,
            host,
        );
    }

    for (idx, state) in entity_states.iter().enumerate() {
        if let Some(state) = state {
            if renderer.slot_lighting.len() <= idx {
                renderer.slot_lighting.resize(
                    idx + 1,
                    (
                        Light {
                            ambient: [0.0; 3],
                            directed: [0.0; 3],
                            toward: [0.0; 3],
                        },
                        [0.0; 3],
                    ),
                );
            }
            renderer.slot_lighting[idx] = (state.light, state.model_light_dir);
        }
    }

    // 4. Sort draw list stably by packed key.
    draw_order(&mut draw_items, |item| item.sort);

    // 5. Render portal/mirror sub-views before drawing this view.
    if !view.is_portal && !renderer.config.no_portals && !renderer.config.fastsky {
        for item in &draw_items {
            let mat_sort = renderer.catalog.entry(item.shader).material.sort;
            if mat_sort > sort::PORTAL {
                break;
            }
            if render_portal_for_item(renderer, scene, &view, *item, lights, host) {
                if renderer.config.portal_only {
                    return;
                }
                break;
            }
        }
    }

    // 6. Begin drawing this view.
    renderer.leave_2d();
    renderer.device.set_viewport_and_scissor(
        view.viewport_x,
        view.viewport_y,
        view.viewport_w,
        view.viewport_h,
    );
    renderer.device.set_projection(view.projection);
    renderer.device.set_modelview(view.world_to_eye);
    renderer.device.set_depth_range(0.0, 1.0);
    renderer.device.apply_state(PipelineState::OPAQUE);

    let clear_color = renderer.config.fastsky && (scene.rdflags & RDF_NOWORLDMODEL) == 0;
    renderer.device.clear(
        clear_color.then_some([0.0, 0.0, 0.0, 1.0]),
        ClearMask {
            color: clear_color,
            depth: true,
            stencil: false,
        },
    );

    if (scene.rdflags & RDF_HYPERSPACE) != 0 {
        let c = (scene.time & 255) as f32 / 255.0;
        renderer.device.clear(
            Some([c, c, c, 1.0]),
            ClearMask {
                color: true,
                depth: false,
                stencil: false,
            },
        );
        return;
    }

    // 7. Execute draw list with dynamic batching.
    let float_time = f64::from(scene.time) * 0.001;
    let mut entity_ctx = DrawEntityCtx::world(&view, float_time);
    let mut cur_depth_hack = false;
    let mut batch = SurfaceBatch::default();
    let mut cur_key: Option<(MaterialHandle, u32, usize, bool)> = None;
    let mut sky_rendered = false;

    for item in &draw_items {
        let can_merge = renderer.catalog.entry(item.shader).material.mergeable
            && matches!(
                item.source,
                DrawSource::Sprite
                    | DrawSource::RailCore
                    | DrawSource::RailRings
                    | DrawSource::Lightning
                    | DrawSource::Poly(_)
            );
        let next_depth_hack = item.entity_num != REFENTITYNUM_WORLD
            && (renderer.scene.entities[item.entity_num as usize].renderfx & RF_DEPTHHACK) != 0;
        let next_key = (
            item.shader,
            item.entity_num,
            item.fog_num,
            item.dlight_bits != 0,
        );
        let key_changed = match cur_key {
            None => true,
            Some((prev_shader, prev_ent, prev_fog, prev_dl)) => {
                prev_shader != next_key.0
                    || prev_fog != next_key.2
                    || prev_dl != next_key.3
                    || next_depth_hack != cur_depth_hack
                    || (prev_ent != next_key.1 && !can_merge)
            }
        };

        if key_changed {
            if let Some((shader, _ent, fog_num, _)) = cur_key
                && !batch.is_empty()
            {
                draw_surface_batch(
                    renderer,
                    scene,
                    &view,
                    &entity_ctx,
                    shader,
                    fog_num,
                    &mut batch,
                    lights,
                    &mut sky_rendered,
                    host,
                );
            }
            batch.clear();
            cur_key = Some(next_key);
        }

        if item.entity_num != entity_ctx.entity_num {
            entity_ctx = if item.entity_num == REFENTITYNUM_WORLD {
                DrawEntityCtx::world(&view, float_time)
            } else {
                let idx = item.entity_num as usize;
                let ent = &renderer.scene.entities[idx];
                DrawEntityCtx::for_entity(
                    item.entity_num,
                    ent,
                    entity_states[idx].as_ref(),
                    renderer.slot_lighting.get(idx),
                    &view,
                    float_time,
                )
            };
            renderer.device.set_modelview(entity_ctx.to_eye);
            if entity_ctx.depth_hack != cur_depth_hack {
                if entity_ctx.depth_hack {
                    renderer.device.set_depth_range(0.0, 0.3);
                } else {
                    renderer.device.set_depth_range(0.0, 1.0);
                }
                cur_depth_hack = entity_ctx.depth_hack;
            }
        }

        // Check if this surface would overflow the current batch; flush if needed.
        let (est_v, est_i) = estimate_surface_size(renderer, item.entity_num, item.source);
        if !batch.is_empty()
            && (batch.verts.len() + est_v > BATCH_VERT_LIMIT
                || batch.indices.len() + est_i > BATCH_INDEX_LIMIT)
        {
            if let Some((shader, _ent, fog_num, _)) = cur_key {
                draw_surface_batch(
                    renderer,
                    scene,
                    &view,
                    &entity_ctx,
                    shader,
                    fog_num,
                    &mut batch,
                    lights,
                    &mut sky_rendered,
                    host,
                );
            }
            batch.clear();
        }

        append_surface_to_batch(
            renderer,
            &view,
            &entity_ctx,
            item.source,
            item.dlight_bits,
            &mut batch,
            host,
        );
    }

    if let Some((shader, _ent, fog_num, _)) = cur_key
        && !batch.is_empty()
    {
        draw_surface_batch(
            renderer,
            scene,
            &view,
            &entity_ctx,
            shader,
            fog_num,
            &mut batch,
            lights,
            &mut sky_rendered,
            host,
        );
    }

    // 8. Draw sun sprite if sky was drawn and r_drawSun is active.
    if renderer.config.draw_sun && sky_rendered {
        draw_sun(renderer, &view, float_time, host);
    }

    renderer.device.set_modelview(view.world_to_eye);
    renderer.device.set_depth_range(0.0, 1.0);
}

fn pack_sort_key(sorted_idx: u32, entity_num: u32, fog_num: usize, dlighted: u32) -> u32 {
    ((sorted_idx & 0x3fff) << 17)
        | ((entity_num & 0x3ff) << 7)
        | (((fog_num as u32) & 0x1f) << 2)
        | (dlighted & 1)
}

#[allow(clippy::too_many_arguments)]
fn add_entity_surfaces<G: Gpu>(
    renderer: &Renderer<G>,
    scene: &SceneDef,
    view: &ViewParms,
    allow_fog: bool,
    lights: &[SceneLight],
    glows: &[Glow],
    switches: &Switches,
    beyond_world_surfs: &[u32],
    entity_states: &mut [Option<EntityViewState>],
    draw_items: &mut Vec<DrawItem>,
    host: &mut impl Host,
) {
    let frustum_planes = if view.far_plane {
        &view.frustum[..5]
    } else {
        &view.frustum[..4]
    };
    let frustum = Frustum {
        planes: frustum_planes,
        no_cull: renderer.config.no_cull,
    };
    let lens = Lens {
        eye: view.origin,
        forward: view.axis[0],
        projection: view.projection,
    };
    let detail = Detail {
        scale: renderer.config.lod_scale,
        bias: renderer.config.lod_bias,
    };
    let mut door_drawn: Vec<WorldDrawn> = Vec::new();
    let mut bmodel_seen: Vec<u32> = Vec::new();

    for (idx, ent) in renderer.scene.entities.iter().enumerate() {
        let entity_num = idx as u32;
        if (ent.renderfx & RF_FIRST_PERSON) != 0 && view.no_viewmodel {
            continue;
        }
        let personal_model = (ent.renderfx & RF_THIRD_PERSON) != 0 && !view.is_portal;

        match ent.re_type {
            RT_PORTALSURFACE | RT_BEAM => {
                // RT_PORTALSURFACE is a camera beacon; RT_BEAM is a no-op matching C WebGL2.
            }
            RT_SPRITE | RT_RAIL_CORE | RT_RAIL_RINGS | RT_LIGHTNING => {
                if personal_model {
                    continue;
                }
                let (raw_shader, _) = renderer.catalog.checked_handle(ent.custom_shader);
                let shader = renderer.catalog.effective(raw_shader);
                let sorted_idx = renderer.catalog.entry(shader).sorted_index as u32;
                let fog_num = if !allow_fog
                    || (scene.rdflags & RDF_NOWORLDMODEL) != 0
                    || (ent.renderfx & RF_CROSSHAIR) != 0
                {
                    0
                } else {
                    fog_for_ball(renderer.level.as_ref(), ent.origin, ent.radius)
                };
                let source = match ent.re_type {
                    RT_SPRITE => DrawSource::Sprite,
                    RT_RAIL_CORE => DrawSource::RailCore,
                    RT_RAIL_RINGS => DrawSource::RailRings,
                    _ => DrawSource::Lightning,
                };
                draw_items.push(DrawItem {
                    sort: pack_sort_key(sorted_idx, entity_num, fog_num, 0),
                    shader,
                    entity_num,
                    fog_num,
                    dlight_bits: 0,
                    source,
                });
            }
            RT_MODEL => {
                let seat = PlacedEntity {
                    origin: ent.origin,
                    axes: ent.axis,
                    scaled: ent.non_normalized_axes,
                }
                .seen_from(&view.world_to_eye, view.origin);
                let pose = Pose {
                    origin: ent.origin,
                    axis: ent.axis,
                };
                let model_entry = renderer.models.get(ent.h_model);
                let model_idx = ent.h_model.max(0) as usize;

                match &model_entry.kind {
                    ModelKind::Bad => {
                        // C WebGL2's RB_SurfaceAxis is a commented-out no-op.
                    }
                    ModelKind::Brush(bidx) => {
                        let Some(level) = renderer.level.as_ref() else {
                            continue;
                        };
                        let Some(bmodel) = level.bmodels.get(*bidx) else {
                            continue;
                        };
                        if frustum.local_box(&pose, bmodel.bounds) == Cull::Out {
                            continue;
                        }
                        let (light, model_light_dir) =
                            setup_entity_lighting(renderer, scene, ent, lights);
                        entity_states[idx] = Some(EntityViewState {
                            seat,
                            light,
                            model_light_dir,
                            frame: 0,
                            old_frame: 0,
                        });

                        let place = LightPlacement {
                            origin: ent.origin,
                            axis: ent.axis,
                        };
                        let door_dlight_mask = lamps_near_box(
                            bmodel.bounds,
                            lights.iter().map(|l| (place.local(l.origin), l.radius)),
                        );

                        let mut candidates = Vec::with_capacity(bmodel.num_surfaces);
                        for i in 0..bmodel.num_surfaces {
                            let sidx = (bmodel.first_surface + i) as u32;
                            if !beyond_world_surfs.contains(&sidx) && !bmodel_seen.contains(&sidx) {
                                bmodel_seen.push(sidx);
                                candidates.push(sidx);
                            }
                        }

                        let world_view = WorldView {
                            pvs_origin: view.pvs_origin,
                            eye: seat.viewer,
                            forward: view.axis[0],
                            frustum: view.frustum,
                            far_plane: view.far_plane,
                            orthographic: false,
                            purpose: Purpose::Picture,
                            closed_areas: scene.areamask,
                            areas_changed: false,
                            glows,
                            shades: &[],
                        };
                        let door = world::Placement {
                            origin: ent.origin,
                            axis: ent.axis,
                            eye: seat.viewer,
                        };
                        level.visibility.select_door(
                            &candidates,
                            &door,
                            &world_view,
                            switches,
                            door_dlight_mask != 0,
                            &mut door_drawn,
                        );

                        for d in &door_drawn {
                            let sidx = d.surface as usize;
                            let surf = &level.surfaces[sidx];
                            if matches!(surf.geometry, WorldGeometry::Skip | WorldGeometry::Flare) {
                                continue;
                            }
                            let shader = renderer.catalog.effective(surf.shader);
                            let sorted_idx = renderer.catalog.entry(shader).sorted_index as u32;
                            let fog_num = if allow_fog { surf.fog_index } else { 0 };
                            let dl_bits = if door_dlight_mask != 0 {
                                surface_dlights_local(surf, door_dlight_mask, lights, &place)
                            } else {
                                0
                            };
                            let dl_flag = u32::from(dl_bits != 0);
                            draw_items.push(DrawItem {
                                sort: pack_sort_key(sorted_idx, entity_num, fog_num, dl_flag),
                                shader,
                                entity_num,
                                fog_num,
                                dlight_bits: dl_bits,
                                source: DrawSource::BrushSurface(sidx),
                            });
                        }
                    }
                    ModelKind::Md3 { lods, .. } => {
                        let Some(lod0) = lods.first() else {
                            continue;
                        };
                        let num_frames = lod0.frames.len() as i32;
                        if num_frames <= 0 {
                            continue;
                        }
                        let (frame, old_frame) =
                            resolve_entity_frames(ent, num_frames, &model_entry.name, host);
                        let lod = detail.level(
                            lods.len() as i32,
                            &lens,
                            lod0.frames[frame].bounds,
                            ent.origin,
                        ) as usize;
                        let lod_model = &lods[lod.min(lods.len() - 1)];
                        let f_new = &lod_model.frames[frame.min(lod_model.frames.len() - 1)];
                        let f_old = &lod_model.frames[old_frame.min(lod_model.frames.len() - 1)];
                        let cull = frustum.model(
                            &pose,
                            &CullFrame {
                                bounds: f_new.bounds,
                                center: f_new.local_origin,
                                radius: f_new.radius,
                            },
                            &CullFrame {
                                bounds: f_old.bounds,
                                center: f_old.local_origin,
                                radius: f_old.radius,
                            },
                            frame == old_frame,
                            ent.non_normalized_axes,
                        );
                        // The viewer's own model is not drawn, but under
                        // `cg_shadows` 2 and 3 it is lit, and under 3 it
                        // casts its flat shadow.
                        if cull == Cull::Out || (personal_model && renderer.config.shadows <= 1) {
                            continue;
                        }
                        let (light, model_light_dir) =
                            setup_entity_lighting(renderer, scene, ent, lights);
                        entity_states[idx] = Some(EntityViewState {
                            seat,
                            light,
                            model_light_dir,
                            frame,
                            old_frame,
                        });
                        let fog_num = if allow_fog && (scene.rdflags & RDF_NOWORLDMODEL) == 0 {
                            fog_for_ball(
                                renderer.level.as_ref(),
                                plus(ent.origin, f_new.local_origin),
                                f_new.radius,
                            )
                        } else {
                            0
                        };

                        for (si, surf) in lod_model.surfaces.iter().enumerate() {
                            let raw_shader = resolve_model_surface_shader(
                                renderer,
                                ent,
                                &surf.name,
                                &surf.shaders,
                            );
                            let shader = renderer.catalog.effective(raw_shader);
                            push_model_surface(
                                renderer,
                                ent,
                                entity_num,
                                shader,
                                fog_num,
                                personal_model,
                                DrawSource::Md3Surface {
                                    model: model_idx,
                                    lod,
                                    surf: si,
                                },
                                draw_items,
                            );
                        }
                    }
                    ModelKind::Mdr { data, .. } => {
                        let num_frames = data.frames.len() as i32;
                        if num_frames <= 0 || data.lods.is_empty() {
                            continue;
                        }
                        let (frame, old_frame) =
                            resolve_entity_frames(ent, num_frames, &model_entry.name, host);
                        let f_new = &data.frames[frame];
                        let f_old = &data.frames[old_frame];
                        let cull = frustum.model(
                            &pose,
                            &CullFrame {
                                bounds: f_new.bounds,
                                center: f_new.local_origin,
                                radius: f_new.radius,
                            },
                            &CullFrame {
                                bounds: f_old.bounds,
                                center: f_old.local_origin,
                                radius: f_old.radius,
                            },
                            frame == old_frame,
                            ent.non_normalized_axes,
                        );
                        // The viewer's own model is not drawn, but under
                        // `cg_shadows` 2 and 3 it is lit, and under 3 it
                        // casts its flat shadow.
                        if cull == Cull::Out || (personal_model && renderer.config.shadows <= 1) {
                            continue;
                        }
                        let lod =
                            detail.level(data.lods.len() as i32, &lens, f_new.bounds, ent.origin)
                                as usize;
                        let lod = lod.min(data.lods.len() - 1);
                        let (light, model_light_dir) =
                            setup_entity_lighting(renderer, scene, ent, lights);
                        entity_states[idx] = Some(EntityViewState {
                            seat,
                            light,
                            model_light_dir,
                            frame,
                            old_frame,
                        });
                        let fog_num = if allow_fog && (scene.rdflags & RDF_NOWORLDMODEL) == 0 {
                            fog_for_ball(
                                renderer.level.as_ref(),
                                plus(ent.origin, f_new.local_origin),
                                f_new.radius,
                            )
                        } else {
                            0
                        };

                        for (si, surf) in data.lods[lod].iter().enumerate() {
                            let fallback = [surf.shader];
                            let raw_shader =
                                resolve_model_surface_shader(renderer, ent, &surf.name, &fallback);
                            let shader = renderer.catalog.effective(raw_shader);
                            push_model_surface(
                                renderer,
                                ent,
                                entity_num,
                                shader,
                                fog_num,
                                personal_model,
                                DrawSource::MdrSurface {
                                    model: model_idx,
                                    lod,
                                    surf: si,
                                },
                                draw_items,
                            );
                        }
                    }
                    ModelKind::Iqm(iqm) => {
                        let (frame, old_frame) = if iqm.data.num_frames > 0 {
                            resolve_entity_frames(
                                ent,
                                iqm.data.num_frames as i32,
                                &model_entry.name,
                                host,
                            )
                        } else {
                            (0, 0)
                        };
                        let b_new = iqm.bounds(frame);
                        let b_old = iqm.bounds(old_frame);
                        let make_frame = |b: [Vec3; 2]| {
                            let diag = minus(b[1], b[0]);
                            let center = plus(b[0], times(diag, 0.5));
                            let radius = 0.5 * (host.sqrt(f64::from(dot(diag, diag))) as f32);
                            CullFrame {
                                bounds: b,
                                center,
                                radius,
                            }
                        };
                        let cull = frustum.model(
                            &pose,
                            &make_frame(b_new),
                            &make_frame(b_old),
                            frame == old_frame,
                            ent.non_normalized_axes,
                        );
                        // The viewer's own model is not drawn, but under
                        // `cg_shadows` 2 and 3 it is lit, and under 3 it
                        // casts its flat shadow.
                        if cull == Cull::Out || (personal_model && renderer.config.shadows <= 1) {
                            continue;
                        }
                        let (light, model_light_dir) =
                            setup_entity_lighting(renderer, scene, ent, lights);
                        entity_states[idx] = Some(EntityViewState {
                            seat,
                            light,
                            model_light_dir,
                            frame,
                            old_frame,
                        });
                        let fog_num = if allow_fog && (scene.rdflags & RDF_NOWORLDMODEL) == 0 {
                            if let Some(level) = renderer.level.as_ref()
                                && level.fogs.len() > 1
                            {
                                let extent = Extent::ball_around(ent.origin, b_new, |sq| {
                                    host.sqrt(f64::from(sq)) as f32
                                });
                                fog_holding(level.fogs[1..].iter().map(|f| f.bounds), &extent)
                            } else {
                                0
                            }
                        } else {
                            0
                        };

                        for (si, sname) in iqm.surface_names.iter().enumerate() {
                            let fallback = [iqm.surface_shaders[si]];
                            let raw_shader =
                                resolve_model_surface_shader(renderer, ent, sname, &fallback);
                            let shader = renderer.catalog.effective(raw_shader);
                            push_model_surface(
                                renderer,
                                ent,
                                entity_num,
                                shader,
                                fog_num,
                                personal_model,
                                DrawSource::IqmSurface {
                                    model: model_idx,
                                    surf: si,
                                },
                                draw_items,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// One surface of a model into the draw list: the surface itself, unless the
/// model is the viewer's own, and before it, under `cg_shadows 3`, its flat
/// shadow (models marked `RF_SHADOW_PLANE`, opaque, outside fog).
/// `cg_shadows 2` asks for stencil shadows, which the C WebGL2 build never
/// draws (`RB_ShadowTessEnd` is compiled out), so nothing is added for it.
#[allow(clippy::too_many_arguments)]
fn push_model_surface<G: Gpu>(
    renderer: &Renderer<G>,
    ent: &SceneEntity,
    entity_num: u32,
    shader: MaterialHandle,
    fog_num: usize,
    personal_model: bool,
    source: DrawSource,
    draw_items: &mut Vec<DrawItem>,
) {
    let entry = renderer.catalog.entry(shader);
    if renderer.config.shadows == 3
        && fog_num == 0
        && (ent.renderfx & RF_SHADOW_PLANE) != 0
        && entry.material.sort == sort::OPAQUE
    {
        let flat = renderer
            .catalog
            .effective(renderer.catalog.builtins().projection_shadow);
        let sorted_idx = renderer.catalog.entry(flat).sorted_index as u32;
        draw_items.push(DrawItem {
            sort: pack_sort_key(sorted_idx, entity_num, 0, 0),
            shader: flat,
            entity_num,
            fog_num: 0,
            dlight_bits: 0,
            source,
        });
    }
    if !personal_model {
        draw_items.push(DrawItem {
            sort: pack_sort_key(entry.sorted_index as u32, entity_num, fog_num, 0),
            shader,
            entity_num,
            fog_num,
            dlight_bits: 0,
            source,
        });
    }
}

fn resolve_entity_frames(
    ent: &SceneEntity,
    num_frames: i32,
    model_name: &str,
    host: &mut impl Host,
) -> (usize, usize) {
    let mut frame = ent.frame;
    let mut old_frame = ent.old_frame;
    if (ent.renderfx & RF_WRAP_FRAMES) != 0 {
        frame %= num_frames;
        old_frame %= num_frames;
    }
    if frame >= num_frames || frame < 0 || old_frame >= num_frames || old_frame < 0 {
        host.log(
            LogLevel::Developer,
            &format!("R_AddMD3Surfaces: no such frame {old_frame} to {frame} for '{model_name}'\n"),
        );
        return (0, 0);
    }
    (frame as usize, old_frame as usize)
}

fn resolve_model_surface_shader<G: Gpu>(
    renderer: &Renderer<G>,
    ent: &SceneEntity,
    surf_name: &[u8],
    default_shaders: &[MaterialHandle],
) -> MaterialHandle {
    if ent.custom_shader != 0 {
        renderer.catalog.checked_handle(ent.custom_shader).0
    } else if ent.custom_skin > 0 && (ent.custom_skin as usize) < renderer.skins.len() {
        renderer.skins.lookup_surface(ent.custom_skin, surf_name)
    } else if default_shaders.is_empty() {
        MaterialHandle::DEFAULT
    } else {
        let idx = if ent.skin_num >= 0 {
            (ent.skin_num as usize) % default_shaders.len()
        } else {
            0
        };
        default_shaders[idx]
    }
}

fn setup_entity_lighting<G: Gpu>(
    renderer: &Renderer<G>,
    scene: &SceneDef,
    ent: &SceneEntity,
    lights: &[SceneLight],
) -> (Light, Vec3) {
    let light_origin = if (ent.renderfx & RF_LIGHTING_ORIGIN) != 0 {
        ent.lighting_origin
    } else {
        ent.origin
    };

    let base = if (scene.rdflags & RDF_NOWORLDMODEL) == 0
        && let Some(grid) = renderer.level.as_ref().and_then(|l| l.light_grid.as_ref())
    {
        let mut l = grid.at(light_origin);
        l.ambient = times(l.ambient, renderer.config.ambient_scale);
        l.directed = times(l.directed, renderer.config.directed_scale);
        l
    } else {
        let level_val = renderer.identity_light() * 150.0;
        let sun_dir = renderer
            .level
            .as_ref()
            .map_or([0.45, 0.3, 0.9], |l| l.sun_direction);
        Light {
            ambient: [level_val; 3],
            directed: [level_val; 3],
            toward: sun_dir,
        }
    };

    let least = renderer.identity_light() * 32.0;
    let lit = base.with_lamps(
        least,
        light_origin,
        lights.iter().map(|dl| Lamp {
            at: dl.origin,
            color: dl.color,
            radius: dl.radius,
        }),
    );
    let model_light_dir = [
        dot(lit.toward, ent.axis[0]),
        dot(lit.toward, ent.axis[1]),
        dot(lit.toward, ent.axis[2]),
    ];
    (lit, model_light_dir)
}

fn fog_for_ball(level: Option<&Level>, center: Vec3, radius: f32) -> usize {
    let Some(level) = level else {
        return 0;
    };
    if level.fogs.len() <= 1 {
        return 0;
    }
    fog_holding(
        level.fogs[1..].iter().map(|f| f.bounds),
        &Extent::Ball { center, radius },
    )
}

fn surface_dlights_local(
    surf: &crate::level::WorldSurface,
    mut mask: u32,
    lights: &[SceneLight],
    place: &LightPlacement,
) -> u32 {
    for (i, dl) in lights.iter().enumerate().take(32) {
        if mask & (1u32 << i) == 0 {
            continue;
        }
        let local = place.local(dl.origin);
        if let Some(plane) = surf.cull_plane {
            let d = dot(local, plane.normal) - plane.dist;
            if d < -dl.radius || d > dl.radius {
                mask &= !(1u32 << i);
                continue;
            }
        }
        let [mins, maxs] = surf.bounds;
        if (0..3).any(|k| local[k] - dl.radius > maxs[k] || local[k] + dl.radius < mins[k]) {
            mask &= !(1u32 << i);
        }
    }
    mask
}

fn render_portal_for_item<G: Gpu>(
    renderer: &mut Renderer<G>,
    scene: &SceneDef,
    view: &ViewParms,
    item: DrawItem,
    lights: &[SceneLight],
    host: &mut impl Host,
) -> bool {
    let Some(pg) = portal_surface_geometry(renderer, view, item) else {
        return false;
    };

    let beacons: Vec<Beacon> = renderer
        .scene
        .entities
        .iter()
        .filter(|e| e.re_type == RT_PORTALSURFACE)
        .map(|e| Beacon {
            origin: e.origin,
            far_origin: e.old_origin,
            axes: e.axis,
            spins: e.old_frame,
            speed: e.frame,
            turn: e.skin_num,
        })
        .collect();

    let first_flat = Flat {
        normal: pg.orig_plane.normal,
        dist: pg.orig_plane.dist,
    };
    let moved_flat = Flat {
        normal: pg.moved_plane.normal,
        dist: pg.moved_plane.dist,
    };
    let trig = |rad: f64| (host.sin(rad), host.cos(rad));
    let through = look_through(first_flat, moved_flat, beacons, scene.time, &trig);
    if !through.found {
        return false;
    }

    let portal_range = renderer.catalog.entry(item.shader).material.portal_range;
    if surface_is_offscreen(
        view,
        &pg.model_to_eye,
        &pg.verts,
        &pg.indices,
        through.mirror,
        portal_range,
    ) {
        return false;
    }

    let eye_stance = Stance {
        origin: view.origin,
        axes: view.axis,
    };
    let (new_stance, portal_plane) = carried(eye_stance, through.surface, through.camera);

    let sub_view = ViewParms {
        viewport_x: view.viewport_x,
        viewport_y: view.viewport_y,
        viewport_w: view.viewport_w,
        viewport_h: view.viewport_h,
        fov_x: view.fov_x,
        fov_y: view.fov_y,
        origin: new_stance.origin,
        axis: new_stance.axes,
        pvs_origin: through.sees_from.unwrap_or(new_stance.origin),
        world_to_eye: identity_mat4(),
        projection: identity_mat4(),
        frustum: [Plane {
            normal: [0.0; 3],
            dist: 0.0,
        }; 5],
        far_plane: false,
        z_far: 0.0,
        is_portal: true,
        is_mirror: through.mirror,
        portal_plane: Some(portal_plane),
        no_viewmodel: true,
    };

    render_view(renderer, scene, sub_view, false, lights, host);
    true
}

struct PortalGeom {
    orig_plane: Plane,
    moved_plane: Plane,
    verts: Vec<StreamVertex>,
    indices: Vec<u16>,
    model_to_eye: [f32; 16],
}

fn portal_surface_geometry<G: Gpu>(
    renderer: &Renderer<G>,
    view: &ViewParms,
    item: DrawItem,
) -> Option<PortalGeom> {
    let (orig_plane, verts, indices) = match item.source {
        DrawSource::WorldSurface(idx) | DrawSource::BrushSurface(idx) => {
            let level = renderer.level.as_ref()?;
            let surf = level.surfaces.get(idx)?;
            let WorldGeometry::Mesh { verts, indices } = &surf.geometry else {
                return None;
            };
            if verts.len() < 3 || indices.len() < 3 {
                return None;
            }
            let plane = surf.cull_plane.unwrap_or_else(|| {
                plane_from_points(
                    verts[indices[0] as usize].xyz,
                    verts[indices[1] as usize].xyz,
                    verts[indices[2] as usize].xyz,
                )
            });
            (plane, verts.clone(), indices.clone())
        }
        DrawSource::Poly(idx) => {
            let poly = renderer.scene.polys.get(idx)?;
            if poly.verts.len() < 3 {
                return None;
            }
            let plane = plane_from_points(poly.verts[0].xyz, poly.verts[1].xyz, poly.verts[2].xyz);
            let verts: Vec<StreamVertex> = poly
                .verts
                .iter()
                .map(|v| StreamVertex {
                    xyz: v.xyz,
                    st: v.st,
                    normal: plane.normal,
                    color: v.modulate.map(|b| f32::from(b) / 255.0),
                    ..StreamVertex::default()
                })
                .collect();
            let mut indices = Vec::with_capacity((poly.verts.len() - 2) * 3);
            for i in 0..poly.verts.len() - 2 {
                indices.push(0);
                indices.push((i + 1) as u16);
                indices.push((i + 2) as u16);
            }
            (plane, verts, indices)
        }
        _ => return None,
    };

    if item.entity_num != REFENTITYNUM_WORLD
        && let Some(ent) = renderer.scene.entities.get(item.entity_num as usize)
    {
        let seat = PlacedEntity {
            origin: ent.origin,
            axes: ent.axis,
            scaled: ent.non_normalized_axes,
        }
        .seen_from(&view.world_to_eye, view.origin);
        let a = &ent.axis;
        let n = orig_plane.normal;
        let rot_n = [
            n[0] * a[0][0] + n[1] * a[1][0] + n[2] * a[2][0],
            n[0] * a[0][1] + n[1] * a[1][1] + n[2] * a[2][1],
            n[0] * a[0][2] + n[1] * a[1][2] + n[2] * a[2][2],
        ];
        let moved = Plane {
            normal: rot_n,
            dist: orig_plane.dist + dot(ent.origin, rot_n),
        };
        Some(PortalGeom {
            orig_plane,
            moved_plane: moved,
            verts,
            indices,
            model_to_eye: seat.to_eye,
        })
    } else {
        Some(PortalGeom {
            orig_plane,
            moved_plane: orig_plane,
            verts,
            indices,
            model_to_eye: view.world_to_eye,
        })
    }
}

fn plane_from_points(a: Vec3, b: Vec3, c: Vec3) -> Plane {
    let normal = unit(cross(minus(c, b), minus(a, b)));
    let dist = dot(a, normal);
    Plane { normal, dist }
}

fn surface_is_offscreen(
    view: &ViewParms,
    model_to_eye: &[f32; 16],
    verts: &[StreamVertex],
    indices: &[u16],
    is_mirror: bool,
    portal_range: f32,
) -> bool {
    let mvp = mul_mat4(&view.projection, model_to_eye);
    let mut point_and = u32::MAX;

    for v in verts {
        let clip = transform_clip(&mvp, v.xyz);
        let mut flags = 0u32;
        for j in 0..3 {
            if clip[j] >= clip[3] {
                flags |= 1 << (j * 2);
            } else if clip[j] <= -clip[3] {
                flags |= 1 << (j * 2 + 1);
            }
        }
        point_and &= flags;
    }
    if point_and != 0 {
        return true;
    }

    let mut shortest = 1.0e8f32;
    let mut front_tris = 0usize;
    for tri in indices.as_chunks::<3>().0 {
        let v = &verts[tri[0] as usize];
        let to_v = minus(v.xyz, view.origin);
        let len_sq = dot(to_v, to_v);
        if len_sq < shortest {
            shortest = len_sq;
        }
        if dot(to_v, v.normal) < 0.0 {
            front_tris += 1;
        }
    }
    if front_tris == 0 {
        return true;
    }
    if is_mirror {
        return false;
    }
    portal_range > 0.0 && shortest > portal_range * portal_range
}

fn transform_clip(mvp: &[f32; 16], p: Vec3) -> [f32; 4] {
    [
        mvp[0] * p[0] + mvp[4] * p[1] + mvp[8] * p[2] + mvp[12],
        mvp[1] * p[0] + mvp[5] * p[1] + mvp[9] * p[2] + mvp[13],
        mvp[2] * p[0] + mvp[6] * p[1] + mvp[10] * p[2] + mvp[14],
        mvp[3] * p[0] + mvp[7] * p[1] + mvp[11] * p[2] + mvp[15],
    ]
}

fn estimate_surface_size<G: Gpu>(
    renderer: &Renderer<G>,
    entity_num: u32,
    source: DrawSource,
) -> (usize, usize) {
    match source {
        DrawSource::WorldSurface(idx) | DrawSource::BrushSurface(idx) => {
            let Some(surf) = renderer.level.as_ref().and_then(|l| l.surfaces.get(idx)) else {
                return (0, 0);
            };
            match &surf.geometry {
                WorldGeometry::Mesh { verts, indices } => (verts.len(), indices.len()),
                WorldGeometry::Patch { width, height, .. } => (
                    width * height,
                    width.saturating_sub(1) * height.saturating_sub(1) * 6,
                ),
                WorldGeometry::Skip | WorldGeometry::Flare => (0, 0),
            }
        }
        DrawSource::Poly(idx) => {
            let Some(poly) = renderer.scene.polys.get(idx) else {
                return (0, 0);
            };
            (poly.verts.len(), poly.verts.len().saturating_sub(2) * 3)
        }
        DrawSource::Md3Surface { model, lod, surf } => {
            let Some(entry) = renderer.models.get_index(model) else {
                return (0, 0);
            };
            let ModelKind::Md3 { lods, .. } = &entry.kind else {
                return (0, 0);
            };
            let Some(s) = lods.get(lod).and_then(|l| l.surfaces.get(surf)) else {
                return (0, 0);
            };
            (s.num_verts, s.indices.len())
        }
        DrawSource::MdrSurface { model, lod, surf } => {
            let Some(entry) = renderer.models.get_index(model) else {
                return (0, 0);
            };
            let ModelKind::Mdr { data, .. } = &entry.kind else {
                return (0, 0);
            };
            let Some(s) = data.lods.get(lod).and_then(|l| l.get(surf)) else {
                return (0, 0);
            };
            (s.verts.len(), s.indices.len())
        }
        DrawSource::IqmSurface { model, surf } => {
            let Some(entry) = renderer.models.get_index(model) else {
                return (0, 0);
            };
            let ModelKind::Iqm(iqm) = &entry.kind else {
                return (0, 0);
            };
            let Some(s) = iqm.data.surfaces.get(surf) else {
                return (0, 0);
            };
            (s.num_vertexes, s.num_triangles * 3)
        }
        DrawSource::Sprite | DrawSource::RailCore => (4, 6),
        DrawSource::Lightning => (16, 24),
        DrawSource::RailRings => {
            let Some(ent) = renderer.scene.entities.get(entity_num as usize) else {
                return (4, 6);
            };
            let rings = Rings::along(
                ent.old_origin,
                ent.origin,
                renderer.config.rail_segment_length,
                renderer.config.rail_width as i32,
            );
            let n = rings.left.max(1) as usize;
            (n * 4, n * 6)
        }
    }
}

fn append_surface_to_batch<G: Gpu>(
    renderer: &Renderer<G>,
    view: &ViewParms,
    entity_ctx: &DrawEntityCtx,
    source: DrawSource,
    dlight_bits: u32,
    batch: &mut SurfaceBatch,
    host: &impl Host,
) {
    batch.dlight_bits |= dlight_bits;
    match source {
        DrawSource::WorldSurface(idx) | DrawSource::BrushSurface(idx) => {
            let Some(surf) = renderer.level.as_ref().and_then(|l| l.surfaces.get(idx)) else {
                return;
            };
            match &surf.geometry {
                WorldGeometry::Mesh { verts, indices } => {
                    let base = batch.verts.len() as u16;
                    batch.verts.extend_from_slice(verts);
                    batch
                        .indices
                        .extend(indices.iter().map(|&i| base.wrapping_add(i)));
                }
                WorldGeometry::Patch {
                    width,
                    verts,
                    width_lod_error,
                    height_lod_error,
                    lod_origin,
                    lod_radius,
                    ..
                } => {
                    let curve_view = CurveView {
                        axis: entity_ctx.axes,
                        origin: entity_ctx.origin,
                        eye: view.origin,
                        forward: view.axis[0],
                        tolerance: renderer.config.lod_curve_error,
                    };
                    let err = curve_view.allowed_error(*lod_origin, *lod_radius);
                    let cols: Vec<usize> = lines_kept(width_lod_error, err).collect();
                    let rows: Vec<usize> = lines_kept(height_lod_error, err).collect();
                    let across = cols.len();
                    let base = batch.verts.len() as u16;
                    for &r in &rows {
                        for &c in &cols {
                            batch.verts.push(verts[r * *width + c]);
                        }
                    }
                    for r in 0..rows.len().saturating_sub(1) {
                        for c in 0..across.saturating_sub(1) {
                            let corner = base.wrapping_add((r * across + c) as u16);
                            let right = corner.wrapping_add(1);
                            let below = corner.wrapping_add(across as u16);
                            batch.indices.extend_from_slice(&[
                                corner,
                                below,
                                right,
                                right,
                                below,
                                below.wrapping_add(1),
                            ]);
                        }
                    }
                }
                WorldGeometry::Skip | WorldGeometry::Flare => {}
            }
        }
        DrawSource::Poly(idx) => {
            let Some(poly) = renderer.scene.polys.get(idx) else {
                return;
            };
            if poly.verts.len() < 3 {
                return;
            }
            let base = batch.verts.len() as u16;
            for v in &poly.verts {
                batch.verts.push(StreamVertex {
                    xyz: v.xyz,
                    st: v.st,
                    lightmap: v.st,
                    normal: [0.0, 0.0, 1.0],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    lightdir: [0.0, 0.0, 1.0],
                    color: v.modulate.map(|b| f32::from(b) / 255.0),
                });
            }
            for i in 0..poly.verts.len() - 2 {
                batch.indices.push(base);
                batch.indices.push(base + (i as u16) + 1);
                batch.indices.push(base + (i as u16) + 2);
            }
        }
        DrawSource::Md3Surface { model, lod, surf } => {
            let Some(entry) = renderer.models.get_index(model) else {
                return;
            };
            let ModelKind::Md3 { lods, .. } = &entry.kind else {
                return;
            };
            let Some(s) = lods.get(lod).and_then(|l| l.surfaces.get(surf)) else {
                return;
            };
            let base = batch.verts.len() as u16;
            let backlerp = if entity_ctx.old_frame == entity_ctx.frame {
                0.0
            } else {
                entity_ctx.backlerp
            };
            let new_base = entity_ctx.frame * s.num_verts;
            if backlerp == 0.0 {
                for j in 0..s.num_verts {
                    let n = s.normal[new_base + j];
                    batch.verts.push(StreamVertex {
                        xyz: s.xyz[new_base + j],
                        st: s.sts[j],
                        lightmap: s.sts[j],
                        normal: n,
                        tangent: s.tangent[new_base + j],
                        lightdir: n,
                        color: [1.0; 4],
                    });
                }
            } else {
                let front = 1.0 - backlerp;
                let old_base = entity_ctx.old_frame * s.num_verts;
                for j in 0..s.num_verts {
                    let p0 = s.xyz[new_base + j];
                    let p1 = s.xyz[old_base + j];
                    let n0 = s.normal[new_base + j];
                    let n1 = s.normal[old_base + j];
                    let t0 = s.tangent[new_base + j];
                    let t1 = s.tangent[old_base + j];
                    let n = plus(times(n0, front), times(n1, backlerp));
                    batch.verts.push(StreamVertex {
                        xyz: plus(times(p0, front), times(p1, backlerp)),
                        st: s.sts[j],
                        lightmap: s.sts[j],
                        normal: n,
                        tangent: [
                            t0[0] * front + t1[0] * backlerp,
                            t0[1] * front + t1[1] * backlerp,
                            t0[2] * front + t1[2] * backlerp,
                            t0[3],
                        ],
                        lightdir: n,
                        color: [1.0; 4],
                    });
                }
            }
            batch
                .indices
                .extend(s.indices.iter().map(|&i| base.wrapping_add(i)));
        }
        DrawSource::MdrSurface { model, lod, surf } => {
            let Some(entry) = renderer.models.get_index(model) else {
                return;
            };
            let ModelKind::Mdr { data, .. } = &entry.kind else {
                return;
            };
            let Some(s) = data.lods.get(lod).and_then(|l| l.get(surf)) else {
                return;
            };
            let f_new = &data.frames[entity_ctx.frame];
            let f_old = &data.frames[entity_ctx.old_frame];
            let backlerp = if entity_ctx.old_frame == entity_ctx.frame {
                0.0
            } else {
                entity_ctx.backlerp
            };
            let front = 1.0 - backlerp;
            let blended: Vec<[[f32; 4]; 3]> = if backlerp == 0.0 {
                f_new.bones.clone()
            } else {
                f_new
                    .bones
                    .iter()
                    .zip(f_old.bones.iter())
                    .map(|(bn, bo)| {
                        core::array::from_fn(|r| {
                            core::array::from_fn(|c| front * bn[r][c] + backlerp * bo[r][c])
                        })
                    })
                    .collect()
            };

            let base = batch.verts.len() as u16;
            for v in &s.verts {
                let mut pos = [0.0f32; 3];
                let mut nrm = [0.0f32; 3];
                for w in &v.weights {
                    let b = &blended[w.bone_index as usize];
                    for r in 0..3 {
                        let row = [b[r][0], b[r][1], b[r][2]];
                        pos[r] += w.weight * (dot(row, w.offset) + b[r][3]);
                        nrm[r] += w.weight * dot(row, v.normal);
                    }
                }
                let n = unit(nrm);
                let tan = portal::perpendicular(n);
                batch.verts.push(StreamVertex {
                    xyz: pos,
                    st: v.st,
                    lightmap: v.st,
                    normal: n,
                    tangent: [tan[0], tan[1], tan[2], 1.0],
                    lightdir: n,
                    color: [1.0; 4],
                });
            }
            batch
                .indices
                .extend(s.indices.iter().map(|&i| base.wrapping_add(i)));
        }
        DrawSource::IqmSurface { model, surf } => {
            let Some(entry) = renderer.models.get_index(model) else {
                return;
            };
            let ModelKind::Iqm(iqm) = &entry.kind else {
                return;
            };
            let backlerp = if entity_ctx.old_frame == entity_ctx.frame {
                0.0
            } else {
                entity_ctx.backlerp
            };
            iqm.append_surface(
                surf,
                entity_ctx.frame,
                entity_ctx.old_frame,
                backlerp,
                host,
                &mut batch.verts,
                &mut batch.indices,
            );
        }
        DrawSource::Sprite => {
            let Some(ent) = renderer.scene.entities.get(entity_ctx.entity_num as usize) else {
                return;
            };
            let viewer = Viewer::new(view.axis, None, view.is_mirror, None);
            let quad = viewer.billboard(
                &Billboard {
                    centre: ent.origin,
                    radius: ent.radius,
                    rotation: ent.rotation,
                    tint: ent.shader_rgba,
                },
                |rad| (host.sin(rad), host.cos(rad)),
            );
            push_quad_stamp(
                batch,
                quad.origin,
                quad.left,
                quad.up,
                quad.color,
                quad.st,
                quad.facing,
            );
        }
        DrawSource::RailCore => {
            let Some(ent) = renderer.scene.entities.get(entity_ctx.entity_num as usize) else {
                return;
            };
            let ribbon = Ribbon::facing(ent.old_origin, ent.origin, view.origin);
            let width = renderer.config.rail_core_width as i32 as f32;
            push_ribbon(batch, &ribbon, width, ent.shader_rgba, view.axis[0]);
        }
        DrawSource::RailRings => {
            let Some(ent) = renderer.scene.entities.get(entity_ctx.entity_num as usize) else {
                return;
            };
            let mut rings = Rings::along(
                ent.old_origin,
                ent.origin,
                renderer.config.rail_segment_length,
                renderer.config.rail_width as i32,
            );
            let full = [
                f32::from(ent.shader_rgba[0]) / 255.0,
                f32::from(ent.shader_rgba[1]) / 255.0,
                f32::from(ent.shader_rgba[2]) / 255.0,
                f32::from(ent.shader_rgba[3]) / 255.0,
            ];
            let picture = [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
            let facing = minus([0.0; 3], view.axis[0]);
            while rings.left > 0 {
                if batch.verts.len() + 4 > BATCH_VERT_LIMIT
                    || batch.indices.len() + 6 > BATCH_INDEX_LIMIT
                {
                    break;
                }
                let base = batch.verts.len() as u16;
                for (corner, uv) in rings.corners.iter().zip(picture.iter()) {
                    batch.verts.push(StreamVertex {
                        xyz: *corner,
                        st: *uv,
                        lightmap: *uv,
                        normal: facing,
                        tangent: [1.0, 0.0, 0.0, 1.0],
                        lightdir: facing,
                        color: full,
                    });
                }
                batch.indices.extend_from_slice(&[
                    base,
                    base + 1,
                    base + 3,
                    base + 3,
                    base + 1,
                    base + 2,
                ]);
                for corner in &mut rings.corners {
                    *corner = plus(*corner, rings.step);
                }
                rings.left -= 1;
            }
        }
        DrawSource::Lightning => {
            let Some(ent) = renderer.scene.entities.get(entity_ctx.entity_num as usize) else {
                return;
            };
            let first = Ribbon::facing(ent.origin, ent.old_origin, view.origin);
            for ribbon in first.strands().take(4) {
                push_ribbon(batch, &ribbon, 8.0, ent.shader_rgba, view.axis[0]);
            }
        }
    }
}

fn push_ribbon(
    batch: &mut SurfaceBatch,
    ribbon: &Ribbon,
    width: f32,
    rgba: [u8; 4],
    view_forward: Vec3,
) {
    let across = |at: Vec3, w: f32| plus(at, times(ribbon.side, w));
    let t = ribbon.length / 256.0;
    let positions = [
        across(ribbon.start, width),
        across(ribbon.start, -width),
        across(ribbon.end, width),
        across(ribbon.end, -width),
    ];
    let uvs = [[0.0, 0.0], [0.0, 1.0], [t, 0.0], [t, 1.0]];
    let full = rgba.map(|c| f32::from(c) / 255.0);
    let dim = [
        ((f32::from(rgba[0]) * 0.25 * 257.0) as u16) as f32 / 65535.0,
        ((f32::from(rgba[1]) * 0.25 * 257.0) as u16) as f32 / 65535.0,
        ((f32::from(rgba[2]) * 0.25 * 257.0) as u16) as f32 / 65535.0,
        full[3],
    ];
    let facing = minus([0.0; 3], view_forward);
    let base = batch.verts.len() as u16;
    for i in 0..4 {
        batch.verts.push(StreamVertex {
            xyz: positions[i],
            st: uvs[i],
            lightmap: uvs[i],
            normal: facing,
            tangent: [1.0, 0.0, 0.0, 1.0],
            lightdir: facing,
            color: if i == 0 { dim } else { full },
        });
    }
    batch
        .indices
        .extend_from_slice(&[base, base + 1, base + 2, base + 2, base + 1, base + 3]);
}

#[allow(clippy::too_many_arguments)]
fn draw_surface_batch<G: Gpu>(
    renderer: &mut Renderer<G>,
    scene: &SceneDef,
    view: &ViewParms,
    entity_ctx: &DrawEntityCtx,
    shader: MaterialHandle,
    fog_num: usize,
    batch: &mut SurfaceBatch,
    lights: &[SceneLight],
    sky_rendered: &mut bool,
    host: &mut impl Host,
) {
    let entry = renderer.catalog.entry(shader);
    let mut shader_time = entity_ctx.shader_time_base - entry.time_offset;
    if entry.material.last_moment != 0.0 && shader_time >= entry.material.last_moment {
        shader_time = entry.material.last_moment;
    }

    if entry.material.draw_path == DrawPath::Sky {
        draw_sky_batch(
            renderer,
            view,
            entity_ctx,
            shader,
            shader_time,
            batch,
            sky_rendered,
            host,
        );
        return;
    }

    // Apply CPU vertex deformations before GPU upload.
    let deforms = entry.material.deforms.clone();
    if !deforms.is_empty() {
        apply_deforms(
            renderer,
            scene,
            view,
            entity_ctx,
            &deforms,
            shader_time,
            batch,
        );
    }

    if batch.is_empty() {
        return;
    }

    draw_generic_batch(
        renderer,
        view,
        entity_ctx,
        shader,
        fog_num,
        shader_time,
        batch,
        lights,
        host,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_sky_batch<G: Gpu>(
    renderer: &mut Renderer<G>,
    view: &ViewParms,
    entity_ctx: &DrawEntityCtx,
    shader: MaterialHandle,
    shader_time: f64,
    batch: &mut SurfaceBatch,
    sky_rendered: &mut bool,
    host: &mut impl Host,
) {
    if renderer.config.fastsky {
        return;
    }

    let positions: Vec<[f32; 4]> = batch
        .verts
        .iter()
        .map(|v| [v.xyz[0], v.xyz[1], v.xyz[2], 1.0])
        .collect();
    let mut reach = SkyReach::default();
    reach.add_batch(view.origin, &positions, &batch.indices);

    let sky = renderer.catalog.entry(shader).material.sky;
    let has_passes = !renderer.catalog.entry(shader).material.passes.is_empty();

    renderer.device.set_depth_range(1.0, 1.0);

    // 1. Outer skybox.
    if let Some(sky_info) = sky {
        if let Some(far_box) = sky_info.far_box
            && far_box[0] != TextureRef::Default
        {
            let sky_mv = mul_mat4(&view.world_to_eye, &translation_mat4(view.origin));
            renderer.device.set_modelview(sky_mv);
            renderer.device.apply_state(PipelineState {
                blend: None,
                depth_test: true,
                depth_write: false,
                depth_func: DepthFunc::LessOrEqual,
                alpha_test: None,
                polygon_offset: false,
            });
            renderer.device.set_cull(CullState::TwoSided);

            let prog = match renderer.device.program_texture_color() {
                Ok(p) => p,
                Err(err) => {
                    host.log(LogLevel::Warning, &format!("renderer: {err}\n"));
                    renderer.device.set_modelview(entity_ctx.to_eye);
                    renderer.device.set_depth_range(0.0, 1.0);
                    return;
                }
            };
            renderer.device.use_program(prog.handle);
            let mvp = *renderer.device.mvp();
            renderer.device.set_uniform_mat4(prog.uniforms.mvp, &mvp);
            renderer
                .device
                .set_uniform_v4(prog.uniforms.color, [1.0, 1.0, 1.0, 1.0]);

            let mut side_verts = Vec::with_capacity(SKY_GRID * SKY_GRID);
            let mut side_indices = Vec::with_capacity((SKY_GRID - 1) * (SKY_GRID - 1) * 6);
            for side in 0..6 {
                let Some(span) = reach.grid(side) else {
                    continue;
                };
                side_verts.clear();
                side_indices.clear();
                let w = (span.s[1] - span.s[0] + 1) as usize;
                let h = (span.t[1] - span.t[0] + 1) as usize;
                for t in span.t[0]..=span.t[1] {
                    for s in span.s[0]..=span.s[1] {
                        let pt = SkyPoint::at(
                            side,
                            s as f32 / 4.0,
                            t as f32 / 4.0,
                            view.z_far,
                            (0.0, 1.0),
                        );
                        side_verts.push(StreamVertex {
                            xyz: pt.xyz,
                            st: pt.st,
                            color: [1.0; 4],
                            ..StreamVertex::default()
                        });
                    }
                }
                for t in 0..h - 1 {
                    for s in 0..w - 1 {
                        let tl = (t * w + s) as u16;
                        let tr = tl + 1;
                        let bl = tl + w as u16;
                        let br = bl + 1;
                        side_indices.extend_from_slice(&[tl, bl, tr, tr, bl, br]);
                    }
                }
                let tex = renderer.textures.resolve(far_box[SKY_TEXORDER[side]]);
                renderer.device.bind_texture_2d(0, tex);
                renderer
                    .device
                    .upload_stream(&side_verts, &side_indices, true);
                renderer.device.draw_stream(side_indices.len());
            }

            renderer.device.set_modelview(entity_ctx.to_eye);
        }

        // 2. Cloud layers.
        if sky_info.cloud_height > 0.0 && has_passes {
            // Quake 3 shares a single cloud-dome table (`s_cloudTexCoords`) set
            // by the last sky shader parsed (`WorldChanges::cloud_height`).
            let cloud_height = renderer
                .catalog
                .world_changes()
                .cloud_height
                .unwrap_or(sky_info.cloud_height);
            let key = cloud_height.to_bits();
            let coords = if let Some(level) = renderer.level.as_mut() {
                *level.sky_clouds.entry(key).or_insert_with(|| {
                    cloud_coords(cloud_height, |x| host.sqrt(x), |x| host.acos(x))
                })
            } else {
                cloud_coords(cloud_height, |x| host.sqrt(x), |x| host.acos(x))
            };

            let mut cloud_pos = vec![[0.0f32; 4]; 5 * SKY_GRID * SKY_GRID];
            let mut cloud_st = vec![[0.0f32; 2]; 5 * SKY_GRID * SKY_GRID];
            let mut cloud_idx = vec![0u16; 5 * (SKY_GRID - 1) * (SKY_GRID - 1) * 6];
            let mut cb = CloudBatch {
                first: 0,
                room: cloud_pos.len() + 1,
                positions: &mut cloud_pos,
                st: &mut cloud_st,
                indexes: &mut cloud_idx,
            };
            if let Ok((nv, ni)) = reach.clouds(&coords, view.origin, view.z_far, true, &mut cb)
                && nv > 0
                && ni > 0
            {
                batch.clear();
                batch.verts.reserve(nv);
                for i in 0..nv {
                    batch.verts.push(StreamVertex {
                        xyz: [cloud_pos[i][0], cloud_pos[i][1], cloud_pos[i][2]],
                        st: cloud_st[i],
                        lightmap: cloud_st[i],
                        normal: [0.0, 0.0, -1.0],
                        color: [1.0; 4],
                        ..StreamVertex::default()
                    });
                }
                batch.indices.extend_from_slice(&cloud_idx[..ni]);
                draw_generic_batch(
                    renderer,
                    view,
                    entity_ctx,
                    shader,
                    0,
                    shader_time,
                    batch,
                    &[],
                    host,
                );
            }
        }
    }

    renderer.device.set_depth_range(0.0, 1.0);
    *sky_rendered = true;
}

fn draw_sun<G: Gpu>(
    renderer: &mut Renderer<G>,
    view: &ViewParms,
    float_time: f64,
    host: &mut impl Host,
) {
    let sun_dir = renderer
        .level
        .as_ref()
        .map_or([0.45, 0.3, 0.9], |l| l.sun_direction);
    let sun_shader = renderer.catalog.effective(renderer.catalog.builtins().sun);
    let sun_mv = mul_mat4(&view.world_to_eye, &translation_mat4(view.origin));

    let dist = (f64::from(view.z_far) / 1.75) as f32;
    let size = dist * 0.1;
    let origin = times(sun_dir, dist);
    let v1 = times(portal::perpendicular(sun_dir), size);
    let v2 = times(cross(sun_dir, portal::perpendicular(sun_dir)), size);

    let mut batch = SurfaceBatch::default();
    push_quad_stamp(
        &mut batch,
        origin,
        v1,
        v2,
        [1.0; 4],
        [[0.0, 0.0], [1.0, 1.0]],
        minus([0.0; 3], view.axis[0]),
    );

    let mut entity_ctx = DrawEntityCtx::world(view, float_time);
    entity_ctx.to_eye = sun_mv;
    renderer.device.set_modelview(sun_mv);
    renderer.device.set_depth_range(1.0, 1.0);
    draw_generic_batch(
        renderer,
        view,
        &entity_ctx,
        sun_shader,
        0,
        float_time - renderer.catalog.entry(sun_shader).time_offset,
        &batch,
        &[],
        host,
    );
    renderer.device.set_depth_range(0.0, 1.0);
    renderer.device.set_modelview(view.world_to_eye);
}

#[allow(clippy::too_many_arguments)]
fn draw_generic_batch<G: Gpu>(
    renderer: &mut Renderer<G>,
    view: &ViewParms,
    entity_ctx: &DrawEntityCtx,
    shader: MaterialHandle,
    fog_num: usize,
    shader_time: f64,
    batch: &SurfaceBatch,
    lights: &[SceneLight],
    host: &mut impl Host,
) {
    let mat = renderer.catalog.entry(shader).material.clone();
    // Only the lit program reads tangent/light direction; batches
    // with no lit pass upload the reduced vertex layout. Fog and
    // dynamic-light passes after the material passes read only
    // position/normal, which the reduced layout carries.
    let reduced = !mat
        .passes
        .iter()
        .any(|pass| matches!(pass.program, PassProgram::Lit(_)));
    renderer
        .device
        .upload_stream(&batch.verts, &batch.indices, reduced);
    let index_count = batch.indices.len();

    let cull = CullState::from_sides(mat.sides, view.is_mirror ^ entity_ctx.mirrored);
    renderer.device.set_cull(cull);

    let fog_data = if fog_num > 0 {
        renderer
            .level
            .as_ref()
            .and_then(|l| l.fogs.get(fog_num).copied())
    } else {
        None
    };
    let fog_vecs: Option<FogVectors> = fog_data.map(|fd| {
        let fog = Fog {
            scale: fd.tc_scale,
            plane: fd.surface,
        };
        fog.vectors(&FogSpot {
            model: entity_ctx.to_eye,
            origin: entity_ctx.origin,
            axes: entity_ctx.axes,
            eye: entity_ctx.local_view_origin,
            view_origin: view.origin,
            view_forward: view.axis[0],
        })
    });

    for pass in &mat.passes {
        draw_pass_3d(
            renderer,
            view,
            entity_ctx,
            pass,
            mat.raised,
            mat.portal_range,
            fog_vecs,
            shader_time,
            index_count,
            host,
        );
        if renderer.config.lightmap_only != 0
            && (pass.diffuse.is_light
                || matches!(
                    &pass.program,
                    PassProgram::Lit(lit) if lit.lightmap.is_some()
                ))
        {
            break;
        }
    }

    // Dynamic lights (`ProjectDlightTexture`).
    if batch.dlight_bits != 0
        && !lights.is_empty()
        && mat.sort <= sort::OPAQUE
        && renderer.config.lightmap_only == 0
        && (mat.surface_flags & (SURF_NODLIGHT | SURF_SKY)) == 0
    {
        draw_dlight_passes(
            renderer,
            entity_ctx,
            batch.dlight_bits,
            lights,
            mat.raised,
            index_count,
            host,
        );
    }

    // Fog overlay pass (`RB_FogPass`).
    if let (Some(fd), Some(fv)) = (fog_data, fog_vecs)
        && mat.fog_pass != FogPass::None
    {
        draw_fog_pass(
            renderer,
            fd.color,
            fv,
            mat.fog_pass,
            mat.raised,
            index_count,
            host,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pass_3d<G: Gpu>(
    renderer: &mut Renderer<G>,
    view: &ViewParms,
    entity_ctx: &DrawEntityCtx,
    pass: &Pass,
    polygon_offset: bool,
    portal_range: f32,
    fog_vecs: Option<FogVectors>,
    shader_time: f64,
    index_count: usize,
    host: &mut impl Host,
) {
    let state = PipelineState::from_pass(
        pass.blend,
        pass.alpha_test,
        pass.equal_depth,
        pass.writes_depth,
        pass.depth_test,
        polygon_offset,
    );
    renderer.device.apply_state(state);

    let (base_color, vert_color) = renderer.compute_pass_colors(
        pass,
        state.is_color_blend(),
        false,
        entity_ctx.shader_rgba,
        shader_time,
    );
    let fog_mask = fog_color_mask(pass.fog_fade);
    let use_fog = fog_vecs.is_some() && pass.fog_fade != FogFade::Nothing;
    let lightmap_mode = renderer.config.lightmap_only;

    match &pass.program {
        PassProgram::Lit(lit) => {
            let show_lm = lightmap_mode != 0 && lit.source == Some(LightSource::Lightmap);
            let fast_light = !(renderer.config.normal_mapping || renderer.config.specular_mapping);

            let mut bits = 0u8;
            if show_lm {
                bits |= LitKey::TC_MOD;
            } else {
                match lit.source {
                    Some(LightSource::Lightmap) => {
                        bits |= LitKey::LIGHTMAP;
                        if renderer.config.deluxe_mapping && !fast_light {
                            bits |= LitKey::DELUXE_MAP;
                        }
                    }
                    Some(LightSource::LightVector) => bits |= LitKey::LIGHT_VECTOR,
                    Some(LightSource::LightVertex) => bits |= LitKey::LIGHT_VERTEX,
                    None => {}
                }
                if lit.source.is_some() {
                    if fast_light {
                        bits |= LitKey::FAST_LIGHT;
                    } else {
                        if renderer.config.normal_mapping {
                            bits |= LitKey::NORMAL_MAP;
                        }
                        if renderer.config.specular_mapping {
                            bits |= LitKey::SPECULAR_MAP;
                        }
                    }
                }
                if lit.uses_texcoords
                    || !pass.diffuse.motions.is_empty()
                    || pass.diffuse.mapping != Mapping::Surface
                {
                    bits |= LitKey::TC_MOD;
                }
            }

            let prog = match renderer.device.program_lit(LitKey(bits)) {
                Ok(p) => p,
                Err(err) => {
                    host.log(LogLevel::Warning, &format!("renderer: {err}\n"));
                    return;
                }
            };
            renderer.device.use_program(prog.handle);

            let mvp = *renderer.device.mvp();
            renderer.device.set_uniform_mat4(prog.uniforms.mvp, &mvp);
            renderer
                .device
                .set_uniform_mat4(prog.uniforms.model, &entity_ctx.to_world);
            renderer
                .device
                .set_uniform_v3(prog.uniforms.view_origin, view.origin);
            renderer.device.set_uniform_v3(
                prog.uniforms.local_view_origin,
                entity_ctx.local_view_origin,
            );
            renderer
                .device
                .set_uniform_v4(prog.uniforms.base_color, base_color);
            renderer
                .device
                .set_uniform_v4(prog.uniforms.vert_color, vert_color);
            renderer
                .device
                .set_uniform_i(prog.uniforms.alpha_test, state.alpha_test_code());

            if lit.source == Some(LightSource::LightVector) {
                renderer.device.set_uniform_v3(
                    prog.uniforms.ambient_light,
                    times(entity_ctx.ambient_light, 1.0 / 255.0),
                );
                renderer.device.set_uniform_v3(
                    prog.uniforms.directed_light,
                    times(entity_ctx.directed_light, 1.0 / 255.0),
                );
                renderer.device.set_uniform_v4(
                    prog.uniforms.light_origin,
                    [
                        entity_ctx.light_dir[0],
                        entity_ctx.light_dir[1],
                        entity_ctx.light_dir[2],
                        0.0,
                    ],
                );
                renderer
                    .device
                    .set_uniform_f(prog.uniforms.light_radius, 0.0);
            }

            if show_lm {
                upload_lightmap_only_tc(&mut renderer.device, &prog.uniforms);
            } else if bits & LitKey::TC_MOD != 0 {
                renderer.upload_tcgen_and_tcmod(
                    &prog.uniforms,
                    &pass.diffuse,
                    shader_time,
                    entity_ctx.shader_tex_coord,
                );
            }

            let white = renderer
                .textures
                .handle_of(renderer.textures.builtins.white);
            let mut enable_tex = [0.0f32; 4];

            if (lightmap_mode == 1 || lightmap_mode == 2)
                && let Some(lm_slot) = lit.lightmap.as_ref()
            {
                let lm = renderer.resolve_slot_texture(lm_slot, shader_time, host);
                renderer.device.bind_texture_2d(0, lm);
                for unit in 1..5 {
                    renderer.device.bind_texture_2d(unit, white);
                }
            } else if lightmap_mode == 3
                && let Some(dm_slot) = lit.deluxemap.as_ref()
            {
                let dm = renderer.resolve_slot_texture(dm_slot, shader_time, host);
                renderer.device.bind_texture_2d(0, dm);
                for unit in 1..5 {
                    renderer.device.bind_texture_2d(unit, white);
                }
            } else {
                let diff = renderer.resolve_slot_texture(&pass.diffuse, shader_time, host);
                renderer.device.bind_texture_2d(0, diff);

                let lm = match &lit.lightmap {
                    Some(slot) => renderer.resolve_slot_texture(slot, shader_time, host),
                    None => white,
                };
                renderer.device.bind_texture_2d(1, lm);

                if lit.source.is_some() && !fast_light {
                    if let Some(slot) = &lit.normal {
                        let t = renderer.resolve_slot_texture(slot, shader_time, host);
                        renderer.device.bind_texture_2d(2, t);
                        enable_tex[0] = 1.0;
                    } else if renderer.config.normal_mapping {
                        renderer.device.bind_texture_2d(2, white);
                    }

                    if let Some(slot) = &lit.deluxemap {
                        let t = renderer.resolve_slot_texture(slot, shader_time, host);
                        renderer.device.bind_texture_2d(3, t);
                        enable_tex[1] = 1.0;
                    } else if renderer.config.deluxe_mapping {
                        renderer.device.bind_texture_2d(3, white);
                    }

                    if let Some(slot) = &lit.specular {
                        let t = renderer.resolve_slot_texture(slot, shader_time, host);
                        renderer.device.bind_texture_2d(4, t);
                        enable_tex[2] = 1.0;
                    } else if renderer.config.specular_mapping {
                        renderer.device.bind_texture_2d(4, white);
                    }
                }
            }

            renderer
                .device
                .set_uniform_v4(prog.uniforms.enable_textures, enable_tex);
            renderer
                .device
                .set_uniform_v4(prog.uniforms.normal_scale, pass.normal_scale);
            let spec_scale = pass.reflectance.map(|s| eval_shine(s, host));
            renderer
                .device
                .set_uniform_v4(prog.uniforms.specular_scale, spec_scale);

            renderer.device.draw_stream(index_count);
        }
        PassProgram::Generic => {
            let show_lm = lightmap_mode != 0;
            let has_tcmod = show_lm
                || !pass.diffuse.motions.is_empty()
                || pass.diffuse.mapping != Mapping::Surface;
            let needs_rgbagen = matches!(pass.color, Color::LitByGrid)
                || matches!(pass.alpha, Alpha::Highlight | Alpha::Portal);
            let key = GenericKey::new(has_tcmod, use_fog, needs_rgbagen);

            let prog = match renderer.device.program_generic(key) {
                Ok(p) => p,
                Err(err) => {
                    host.log(LogLevel::Warning, &format!("renderer: {err}\n"));
                    return;
                }
            };
            renderer.device.use_program(prog.handle);

            let mvp = *renderer.device.mvp();
            renderer.device.set_uniform_mat4(prog.uniforms.mvp, &mvp);
            renderer.device.set_uniform_v3(
                prog.uniforms.local_view_origin,
                entity_ctx.local_view_origin,
            );
            renderer
                .device
                .set_uniform_v4(prog.uniforms.base_color, base_color);
            renderer
                .device
                .set_uniform_v4(prog.uniforms.vert_color, vert_color);
            renderer
                .device
                .set_uniform_i(prog.uniforms.alpha_test, state.alpha_test_code());

            if needs_rgbagen {
                renderer.device.set_uniform_i(
                    prog.uniforms.color_gen,
                    if matches!(pass.color, Color::LitByGrid) {
                        CGEN_LIGHTING_DIFFUSE
                    } else {
                        0
                    },
                );
                renderer.device.set_uniform_i(
                    prog.uniforms.alpha_gen,
                    match pass.alpha {
                        Alpha::Highlight => AGEN_SPECULAR,
                        Alpha::Portal => AGEN_PORTAL,
                        _ => 0,
                    },
                );
                if matches!(pass.color, Color::LitByGrid) {
                    renderer.device.set_uniform_v3(
                        prog.uniforms.ambient_light,
                        times(entity_ctx.ambient_light, 1.0 / 255.0),
                    );
                    renderer.device.set_uniform_v3(
                        prog.uniforms.directed_light,
                        times(entity_ctx.directed_light, 1.0 / 255.0),
                    );
                    renderer
                        .device
                        .set_uniform_v3(prog.uniforms.model_light_dir, entity_ctx.model_light_dir);
                }
                if matches!(pass.alpha, Alpha::Portal) {
                    renderer
                        .device
                        .set_uniform_f(prog.uniforms.portal_range, portal_range);
                }
            }

            if let Some(fv) = fog_vecs
                && use_fog
            {
                upload_fog_uniforms(&mut renderer.device, &prog.uniforms, fv, fog_mask);
            }

            if show_lm {
                upload_lightmap_only_tc(&mut renderer.device, &prog.uniforms);
            } else if has_tcmod {
                renderer.upload_tcgen_and_tcmod(
                    &prog.uniforms,
                    &pass.diffuse,
                    shader_time,
                    entity_ctx.shader_tex_coord,
                );
            }

            let tex = renderer.resolve_slot_texture(&pass.diffuse, shader_time, host);
            renderer.device.bind_texture_2d(0, tex);
            renderer.device.draw_stream(index_count);
        }
    }
}

fn draw_dlight_passes<G: Gpu>(
    renderer: &mut Renderer<G>,
    entity_ctx: &DrawEntityCtx,
    dlight_bits: u32,
    lights: &[SceneLight],
    polygon_offset: bool,
    index_count: usize,
    host: &mut impl Host,
) {
    let prog = match renderer.device.program_dlight() {
        Ok(p) => p,
        Err(err) => {
            host.log(LogLevel::Warning, &format!("renderer: {err}\n"));
            return;
        }
    };
    let dlight_tex = renderer
        .textures
        .handle_of(renderer.textures.builtins.dlight);
    renderer.device.bind_texture_2d(0, dlight_tex);
    renderer.device.use_program(prog.handle);

    let mvp = *renderer.device.mvp();
    renderer.device.set_uniform_mat4(prog.uniforms.mvp, &mvp);
    renderer
        .device
        .set_uniform_i(prog.uniforms.alpha_test, ATEST_GT_0);

    let place = LightPlacement {
        origin: entity_ctx.origin,
        axis: entity_ctx.axes,
    };

    for (i, dl) in lights.iter().enumerate().take(32) {
        if dlight_bits & (1u32 << i) == 0 {
            continue;
        }
        let local_org = if entity_ctx.entity_num == REFENTITYNUM_WORLD {
            dl.origin
        } else {
            place.local(dl.origin)
        };
        let inv_r = 1.0 / dl.radius;
        renderer.device.set_uniform_v4(
            prog.uniforms.color,
            [dl.color[0], dl.color[1], dl.color[2], 1.0],
        );
        renderer.device.set_uniform_v4(
            prog.uniforms.dlight_info,
            [local_org[0], local_org[1], local_org[2], inv_r],
        );

        let blend = if dl.additive {
            (BlendFactor::One, BlendFactor::One)
        } else {
            (BlendFactor::DstColor, BlendFactor::One)
        };
        renderer.device.apply_state(PipelineState {
            blend: Some(blend),
            depth_test: true,
            depth_write: false,
            depth_func: DepthFunc::Equal,
            alpha_test: Some(crate::material::AlphaTest::AboveZero),
            polygon_offset,
        });
        renderer.device.draw_stream(index_count);
    }
}

fn draw_fog_pass<G: Gpu>(
    renderer: &mut Renderer<G>,
    fog_color: [f32; 4],
    fv: FogVectors,
    fog_pass: FogPass,
    polygon_offset: bool,
    index_count: usize,
    host: &mut impl Host,
) {
    let prog = match renderer.device.program_fog_pass() {
        Ok(p) => p,
        Err(err) => {
            host.log(LogLevel::Warning, &format!("renderer: {err}\n"));
            return;
        }
    };
    renderer.device.use_program(prog.handle);
    let mvp = *renderer.device.mvp();
    renderer.device.set_uniform_mat4(prog.uniforms.mvp, &mvp);
    renderer
        .device
        .set_uniform_v4(prog.uniforms.color, fog_color);
    renderer
        .device
        .set_uniform_v4(prog.uniforms.fog_distance, fv.distance);
    renderer
        .device
        .set_uniform_v4(prog.uniforms.fog_depth, fv.depth.unwrap_or([0.0; 4]));
    renderer
        .device
        .set_uniform_f(prog.uniforms.fog_eye_t, fv.eye_t);

    renderer.device.apply_state(PipelineState {
        blend: Some((BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha)),
        depth_test: true,
        depth_write: false,
        depth_func: if fog_pass == FogPass::Equal {
            DepthFunc::Equal
        } else {
            DepthFunc::LessOrEqual
        },
        alpha_test: None,
        polygon_offset,
    });
    renderer.device.draw_stream(index_count);
}

fn apply_deforms<G: Gpu>(
    renderer: &Renderer<G>,
    scene: &SceneDef,
    view: &ViewParms,
    entity_ctx: &DrawEntityCtx,
    deforms: &[MatDeform],
    shader_time: f64,
    batch: &mut SurfaceBatch,
) {
    let clock = Clock {
        shader: shader_time,
        scene_ms: scene.time,
    };

    for &deform in deforms {
        match deform {
            MatDeform::Nothing => {}
            MatDeform::Shadow => {
                let floor = renderer
                    .scene
                    .entities
                    .get(entity_ctx.entity_num as usize)
                    .map_or(0.0, |e| e.shadow_plane);
                let mut pos: Vec<[f32; 3]> = batch.verts.iter().map(|v| v.xyz).collect();
                FlatShadow {
                    axes: entity_ctx.axes,
                    origin: entity_ctx.origin,
                    floor,
                    light: entity_ctx.model_light_dir,
                }
                .press(&mut pos);
                for (v, p) in batch.verts.iter_mut().zip(pos) {
                    v.xyz = p;
                }
            }
            MatDeform::Wave { spread, wave } => {
                let table = wave
                    .shape
                    .and_then(|s| renderer.waves.for_shape(s))
                    .unwrap_or(&renderer.waves.sin);
                let mut pos: Vec<[f32; 4]> = batch
                    .verts
                    .iter()
                    .map(|v| [v.xyz[0], v.xyz[1], v.xyz[2], 1.0])
                    .collect();
                let nrms: Vec<[i16; 4]> = batch.verts.iter().map(|v| pack_norm(v.normal)).collect();
                let sts: Vec<[f32; 2]> = batch.verts.iter().map(|v| v.st).collect();
                deform::Deform::Wave {
                    wave: to_motion_wave(wave),
                    spread,
                }
                .apply(clock, table, &mut pos, &nrms, &sts);
                for (v, p) in batch.verts.iter_mut().zip(pos) {
                    v.xyz = [p[0], p[1], p[2]];
                }
            }
            MatDeform::Bulge {
                width,
                height,
                speed,
            } => {
                let mut pos: Vec<[f32; 4]> = batch
                    .verts
                    .iter()
                    .map(|v| [v.xyz[0], v.xyz[1], v.xyz[2], 1.0])
                    .collect();
                let nrms: Vec<[i16; 4]> = batch.verts.iter().map(|v| pack_norm(v.normal)).collect();
                let sts: Vec<[f32; 2]> = batch.verts.iter().map(|v| v.st).collect();
                deform::Deform::Bulge {
                    width,
                    height,
                    speed,
                }
                .apply(clock, &renderer.waves.sin, &mut pos, &nrms, &sts);
                for (v, p) in batch.verts.iter_mut().zip(pos) {
                    v.xyz = [p[0], p[1], p[2]];
                }
            }
            MatDeform::Move { by, wave } => {
                let table = wave
                    .shape
                    .and_then(|s| renderer.waves.for_shape(s))
                    .unwrap_or(&renderer.waves.sin);
                let mut pos: Vec<[f32; 4]> = batch
                    .verts
                    .iter()
                    .map(|v| [v.xyz[0], v.xyz[1], v.xyz[2], 1.0])
                    .collect();
                deform::Deform::Move {
                    wave: to_motion_wave(wave),
                    vector: by,
                }
                .apply(clock, table, &mut pos, &[], &[]);
                for (v, p) in batch.verts.iter_mut().zip(pos) {
                    v.xyz = [p[0], p[1], p[2]];
                }
            }
            MatDeform::Normals {
                amplitude,
                frequency,
            } => {
                let pos: Vec<[f32; 4]> = batch
                    .verts
                    .iter()
                    .map(|v| [v.xyz[0], v.xyz[1], v.xyz[2], 1.0])
                    .collect();
                let mut nrms: Vec<[i16; 4]> =
                    batch.verts.iter().map(|v| pack_norm(v.normal)).collect();
                Wiggle {
                    amplitude,
                    frequency,
                }
                .apply(&renderer.noise, shader_time, &pos, &mut nrms);
                for (v, n) in batch.verts.iter_mut().zip(nrms) {
                    v.normal = unpack_norm(n);
                }
            }
            MatDeform::Sprite => {
                let viewer = Viewer::new(
                    view.axis,
                    (entity_ctx.entity_num != REFENTITYNUM_WORLD).then_some(entity_ctx.axes),
                    view.is_mirror,
                    entity_ctx.scaled_axis0,
                );
                let pos: Vec<[f32; 4]> = batch
                    .verts
                    .iter()
                    .map(|v| [v.xyz[0], v.xyz[1], v.xyz[2], 1.0])
                    .collect();
                let colors: Vec<[f32; 4]> = batch
                    .verts
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|q| q[0].color)
                    .collect();
                let sprites: Vec<_> = viewer.face_all(&pos).collect();
                let facing = minus([0.0; 3], view.axis[0]);
                batch.verts.clear();
                batch.indices.clear();
                for (sp, col) in sprites.into_iter().zip(colors) {
                    push_quad_stamp(
                        batch,
                        sp.centre,
                        sp.left,
                        sp.up,
                        col,
                        [[0.0, 0.0], [1.0, 1.0]],
                        facing,
                    );
                }
            }
            MatDeform::LongSprite => {
                let viewer = Viewer::new(
                    view.axis,
                    (entity_ctx.entity_num != REFENTITYNUM_WORLD).then_some(entity_ctx.axes),
                    view.is_mirror,
                    entity_ctx.scaled_axis0,
                );
                let mut pos: Vec<[f32; 4]> = batch
                    .verts
                    .iter()
                    .map(|v| [v.xyz[0], v.xyz[1], v.xyz[2], 1.0])
                    .collect();
                viewer.pivot_all(&mut pos, &batch.indices);
                for (v, p) in batch.verts.iter_mut().zip(pos) {
                    v.xyz = [p[0], p[1], p[2]];
                }
            }
            MatDeform::Text(line) => {
                if batch.verts.len() < 4 {
                    continue;
                }
                let raw = &scene.text[usize::from(line).min(7)];
                let len = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                let text = &raw[..len];
                let corners = [
                    batch.verts[0].xyz,
                    batch.verts[1].xyz,
                    batch.verts[2].xyz,
                    batch.verts[3].xyz,
                ];
                let normal = batch.verts[0].normal;
                let row = Lettering::new(&corners, normal, len);
                let facing = minus([0.0; 3], view.axis[0]);
                batch.verts.clear();
                batch.indices.clear();
                for glyph in row.glyphs(text) {
                    push_quad_stamp(
                        batch,
                        glyph.centre,
                        glyph.left,
                        glyph.up,
                        [1.0; 4],
                        glyph.cell,
                        facing,
                    );
                }
            }
        }
    }
}

fn push_quad_stamp(
    batch: &mut SurfaceBatch,
    origin: Vec3,
    left: Vec3,
    up: Vec3,
    color: [f32; 4],
    st: [[f32; 2]; 2],
    normal: Vec3,
) {
    let ndx = batch.verts.len() as u16;
    let [s1, t1] = st[0];
    let [s2, t2] = st[1];
    let corners = [
        (plus(plus(origin, left), up), [s1, t1]),
        (plus(minus(origin, left), up), [s2, t1]),
        (minus(minus(origin, left), up), [s2, t2]),
        (minus(plus(origin, left), up), [s1, t2]),
    ];
    for (xyz, uv) in corners {
        batch.verts.push(StreamVertex {
            xyz,
            st: uv,
            lightmap: uv,
            normal,
            tangent: [1.0, 0.0, 0.0, 1.0],
            lightdir: normal,
            color,
        });
    }
    batch
        .indices
        .extend_from_slice(&[ndx, ndx + 1, ndx + 3, ndx + 3, ndx + 1, ndx + 2]);
}

pub(crate) fn poly_fog_index(level: Option<&Level>, verts: &[ScenePolyVert]) -> usize {
    let Some(level) = level else {
        return 0;
    };
    if level.fogs.len() <= 1 {
        return 0;
    }
    let Some(extent) = Extent::span_of(verts.iter().map(|v| v.xyz)) else {
        return 0;
    };
    fog_holding(level.fogs[1..].iter().map(|f| f.bounds), &extent)
}

pub(crate) fn sample_light_for_point(
    level: Option<&Level>,
    point: Vec3,
    ambient_scale: f32,
    directed_scale: f32,
) -> Option<Light> {
    let grid = level?.light_grid.as_ref()?;
    let mut light = grid.at(point);
    light.ambient = times(light.ambient, ambient_scale);
    light.directed = times(light.directed, directed_scale);
    Some(light)
}

fn upload_fog_uniforms<G: Gpu>(
    device: &mut Device<G>,
    uniforms: &crate::programs::Uniforms,
    fv: FogVectors,
    mask: [f32; 4],
) {
    device.set_uniform_v4(uniforms.fog_distance, fv.distance);
    device.set_uniform_v4(uniforms.fog_depth, fv.depth.unwrap_or([0.0; 4]));
    device.set_uniform_f(uniforms.fog_eye_t, fv.eye_t);
    device.set_uniform_v4(uniforms.fog_color_mask, mask);
}

fn upload_lightmap_only_tc<G: Gpu>(device: &mut Device<G>, uniforms: &crate::programs::Uniforms) {
    let row0 = [1.0f32, 0.0, 0.0, 0.0];
    let row1 = [0.0f32, 1.0, 0.0, 0.0];
    for i in 0..4 {
        device.set_uniform_v4(uniforms.tex_matrix[i * 2], row0);
        device.set_uniform_v4(uniforms.tex_matrix[i * 2 + 1], row1);
    }
    device.set_uniform_i(uniforms.tc_gen, TCGEN_LIGHTMAP);
}

fn fog_color_mask(fade: FogFade) -> [f32; 4] {
    match fade {
        FogFade::Nothing => [0.0, 0.0, 0.0, 0.0],
        FogFade::Color => [1.0, 1.0, 1.0, 0.0],
        FogFade::Alpha => [0.0, 0.0, 0.0, 1.0],
        FogFade::Both => [1.0, 1.0, 1.0, 1.0],
    }
}

fn eval_shine(shine: Shine, host: &impl Host) -> f32 {
    match shine {
        Shine::Plain(v) => v,
        Shine::GlossOfExponent(e) => ((host.log2(f64::from(e) + 2.0) - 1.0) / 12.0) as f32,
        Shine::GlossOfRoughness(r) => (host.log2(1.0 / f64::from(r)) / 3.0) as f32,
        Shine::SmoothnessOfExponent(e) => 1.0 - host.powf(2.0 / (e + 2.0), 0.25),
        Shine::SmoothnessOfGloss(g) => 1.0 - host.powf(2.0, -3.0 * g),
    }
}

fn translation_mat4(t: Vec3) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0,
    ]
}

fn to_motion_wave(w: Wave) -> MotionWave {
    MotionWave {
        base: w.base,
        amplitude: w.amplitude,
        phase: w.phase,
        frequency: w.frequency,
    }
}

fn pack_norm(n: Vec3) -> [i16; 4] {
    [
        (n[0].clamp(-1.0, 1.0) * 32767.0) as i16,
        (n[1].clamp(-1.0, 1.0) * 32767.0) as i16,
        (n[2].clamp(-1.0, 1.0) * 32767.0) as i16,
        0,
    ]
}

fn unpack_norm(n: [i16; 4]) -> Vec3 {
    [
        f32::from(n[0]) / 32767.0,
        f32::from(n[1]) / 32767.0,
        f32::from(n[2]) / 32767.0,
    ]
}
