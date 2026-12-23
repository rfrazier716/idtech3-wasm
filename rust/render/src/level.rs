//! Loaded BSP v46 world data: lightmaps, deluxemaps, fog volumes, planar
//! faces, Bezier patches, triangle soups, visibility tree, light grid, impact
//! mark geometry, and brush submodels.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use formats::bsp::{
    self, Brush, BrushSide, Bsp, DrawVert, FogRecord, FullSurface, LeafInfo, Lump, Model, NodeInfo,
    ShaderInfo,
};
use formats::tokens::{self, Lines, MAX_TOKEN};

use crate::brightness::Brightness;
use crate::decal::{MarkedWorld, Plane, Shape};
use crate::definition::Note;
use crate::device::StreamVertex;
use crate::gpu::Gpu;
use crate::host::{Host, LogLevel, RenderFault, floor_f64};
use crate::library::MaterialLibrary;
use crate::light::{LightGrid, Sample, Spacing};
use crate::material::Sides;
use crate::material::catalog::{Catalog, Handle as MaterialHandle};
use crate::material::compile::{
    AssetFound, AssetQuery, AtlasLayout, FinishSettings, ImageFlags, ImageKind, Lighting,
};
use crate::motion::TABLE_SIZE;
use crate::overbright::Overbright;
use crate::patch::{GRID_MAX, GridVertex, PatchGrid};
use crate::sky::CloudCoords;
use crate::tangent::{VertexFrame, picture_axes};
use crate::textures::{TextureStore, UploadSettings};
use crate::vector::{Vec3, dot, minus, plus, square_root, times, unit};
use crate::world::{self, Fabric, Facing, Leaf, Map, Reach, Sight, Sightlines, Split};

pub const SURF_SKY: u32 = 0x0004;
pub const SURF_NOIMPACT: u32 = 0x0010;
pub const SURF_NODRAW: u32 = 0x0080;
pub const SURF_NOMARKS: u32 = 0x2000;
pub const SURF_NODLIGHT: u32 = 0x20000;
pub const CONTENTS_FOG: u32 = 0x0040;

const LIGHTMAP_SIDE: usize = 128;
const MAX_FACE_POINTS: usize = 64;
const MAX_PATCH_SIDE: usize = 32;

/// One loaded fog volume in the BSP (index 0 is reserved as "no fog").
#[derive(Clone, Copy, Debug)]
pub struct FogVolumeData {
    pub bounds: [Vec3; 2],
    pub color: [f32; 4],
    pub tc_scale: f32,
    pub surface: Option<[f32; 4]>,
}

impl Default for FogVolumeData {
    fn default() -> Self {
        Self {
            bounds: [[0.0; 3]; 2],
            color: [0.0; 4],
            tc_scale: 0.0,
            surface: None,
        }
    }
}

/// Inline brush submodel (`*0` = world, `*1..` = doors/platforms).
#[derive(Clone, Copy, Debug, Default)]
pub struct BrushModel {
    pub bounds: [Vec3; 2],
    pub first_surface: usize,
    pub num_surfaces: usize,
}

/// Geometry of a single BSP surface.
#[derive(Clone, Debug)]
pub enum WorldGeometry {
    Skip,
    Flare,
    Mesh {
        verts: Vec<StreamVertex>,
        indices: Vec<u16>,
    },
    Patch {
        width: usize,
        height: usize,
        verts: Vec<StreamVertex>,
        width_lod_error: Vec<f32>,
        height_lod_error: Vec<f32>,
        lod_origin: Vec3,
        lod_radius: f32,
    },
}

/// One BSP surface prepared for rendering.
#[derive(Clone, Debug)]
pub struct WorldSurface {
    pub shader: MaterialHandle,
    pub fog_index: usize,
    pub cull_plane: Option<Plane>,
    pub bounds: [Vec3; 2],
    pub geometry: WorldGeometry,
}

/// Complete loaded world state.
pub struct Level {
    pub name: String,
    pub base_name: String,
    pub entity_string: Vec<u8>,
    pub entity_cursor: usize,
    pub surfaces: Vec<WorldSurface>,
    pub world_surface_count: usize,
    pub fogs: Vec<FogVolumeData>,
    pub bmodels: Vec<BrushModel>,
    pub visibility: Map,
    pub sightlines: Sightlines,
    pub light_grid: Option<LightGrid>,
    pub marked: Option<MarkedWorld>,
    pub sky_clouds: BTreeMap<u32, CloudCoords>,
    pub sun_direction: Vec3,
}

/// Settings slice needed to load a BSP level.
#[derive(Clone, Copy, Debug)]
pub struct LevelLoadOpts {
    pub overbright_bits: i32,
    pub map_overbright_bits: i32,
    pub merge_lightmaps: bool,
    pub vertex_light: bool,
    pub fullbright: bool,
    pub single_shader: bool,
    pub lightmap_mode: i32,
    pub subdivisions: f32,
    pub max_texture_size: usize,
}

impl Level {
    #[allow(clippy::too_many_arguments)]
    pub fn load_map<G: Gpu, H: Host>(
        name: &str,
        bytes: &[u8],
        external_vis: Option<&[u8]>,
        opts: LevelLoadOpts,
        finish: &FinishSettings,
        in_game_video: bool,
        upload: UploadSettings,
        brightness: &Brightness,
        sin_table: &[f32; TABLE_SIZE],
        scripts: &MaterialLibrary,
        catalog: &mut Catalog,
        textures: &mut TextureStore,
        gpu: &mut G,
        host: &mut H,
    ) -> Result<(Self, AtlasLayout, Vec<Note>), RenderFault> {
        let bsp = Bsp::open(bytes).map_err(|err| match err {
            bsp::Error::Version(v) => RenderFault::drop_error(format!(
                "RE_LoadWorldMap: {name} has wrong version number ({v} should be {})",
                bsp::VERSION
            )),
            _ => RenderFault::drop_error(format!("RE_LoadWorldMap: {name} is corrupt")),
        })?;

        let base_name = map_base_name(name);
        let overbright = Overbright::new(opts.map_overbright_bits - opts.overbright_bits);
        let mut all_notes = Vec::new();

        // 1. Entities lump + worldspawn keys (gridsize, remapshader, vertexremapshader).
        let entity_bytes = bsp.bytes(Lump::Entities).map_err(|_| {
            RenderFault::drop_error(format!("LoadMap: bad entities lump in {name}"))
        })?;
        let mut entity_string = entity_bytes.to_vec();
        if !entity_string.ends_with(&[0]) {
            entity_string.push(0);
        }
        let (grid_size, remaps) = parse_worldspawn(&entity_string, opts.vertex_light, host);

        // 2. Shaders lump.
        let shader_recs: Vec<ShaderInfo> = bsp
            .records::<ShaderInfo>(Lump::Shaders)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: funny lump size in {name}")))?
            .iter()
            .collect();

        // 3. Surfaces + lightmaps + deluxemaps.
        let surface_recs: Vec<FullSurface> = bsp
            .records::<FullSurface>(Lump::Surfaces)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: funny lump size in {name}")))?
            .iter()
            .collect();

        let lightmap_bytes = bsp.bytes(Lump::Lightmaps).unwrap_or(&[]);
        textures.clear_world_maps(gpu);
        let atlas = load_lightmaps(
            lightmap_bytes,
            &surface_recs,
            opts,
            overbright,
            brightness,
            upload,
            textures,
            gpu,
            host,
        );

        // Apply worldspawn remaps after atlas is known.
        for (old_s, new_s) in &remaps {
            let res = catalog.remap(
                old_s.as_bytes(),
                new_s.as_bytes(),
                Some(b"0"),
                scripts,
                finish,
                &atlas,
                |q| {
                    resolve_asset_inline(
                        q,
                        textures,
                        gpu,
                        opts.max_texture_size,
                        brightness,
                        upload,
                        in_game_video,
                        host,
                    )
                },
            );
            if let Ok((notes, _, _)) = res {
                all_notes.extend(notes);
            }
        }

        // 4. Planes, brushes, brush sides, fogs.
        let plane_recs: Vec<bsp::Plane> = bsp
            .records::<bsp::Plane>(Lump::Planes)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: bad planes lump in {name}")))?
            .iter()
            .collect();
        let brush_recs: Vec<Brush> = bsp
            .records::<Brush>(Lump::Brushes)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: bad brushes lump in {name}")))?
            .iter()
            .collect();
        let side_recs: Vec<BrushSide> = bsp
            .records::<BrushSide>(Lump::BrushSides)
            .map_err(|_| {
                RenderFault::drop_error(format!("LoadMap: bad brushsides lump in {name}"))
            })?
            .iter()
            .collect();
        let fog_recs: Vec<FogRecord> = bsp
            .records::<FogRecord>(Lump::Fogs)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: bad fogs lump in {name}")))?
            .iter()
            .collect();

        let mut fogs = Vec::with_capacity(fog_recs.len() + 1);
        fogs.push(FogVolumeData::default());
        for rec in &fog_recs {
            let brush_idx = usize::try_from(rec.brush_num)
                .ok()
                .filter(|&i| i < brush_recs.len())
                .ok_or_else(|| RenderFault::drop_error("fog brushNumber out of range"))?;
            let first_side = usize::try_from(brush_recs[brush_idx].sides.0)
                .ok()
                .filter(|&i| i + 6 <= side_recs.len())
                .ok_or_else(|| RenderFault::drop_error("fog brush sideNumber out of range"))?;

            let plane_dist = |side_off: usize| -> f32 {
                let p = side_recs[first_side + side_off].plane as usize;
                plane_recs.get(p).map_or(0.0, |pl| pl.dist)
            };
            let bounds = [
                [-plane_dist(0), -plane_dist(2), -plane_dist(4)],
                [plane_dist(1), plane_dist(3), plane_dist(5)],
            ];

            let shader_name = cstr_slice(&rec.shader);
            let outcome = catalog
                .find(
                    shader_name,
                    Lighting::None.to_raw(),
                    true,
                    scripts,
                    finish,
                    &atlas,
                    |q| {
                        resolve_asset_inline(
                            q,
                            textures,
                            gpu,
                            opts.max_texture_size,
                            brightness,
                            upload,
                            in_game_video,
                            host,
                        )
                    },
                )
                .map_err(|f| RenderFault::fatal_error(String::from_utf8_lossy(&f.message)))?;
            all_notes.extend(outcome.notes);
            let mat = &catalog.entry(outcome.handle).material;
            // The fog color is kept as bytes, cut (not rounded) from the
            // material's 0..1 values: 0.65 draws as 165/255, not 165.75/255.
            let byte = |c: f32| f32::from((c.clamp(0.0, 1.0) * 255.0) as u8) / 255.0;
            let color = [
                byte(mat.fog.color[0]),
                byte(mat.fog.color[1]),
                byte(mat.fog.color[2]),
                1.0,
            ];
            let depth = if mat.fog.opaque_at < 1.0 {
                1.0
            } else {
                mat.fog.opaque_at
            };
            let tc_scale = 1.0 / (depth * 8.0);
            let surface = if rec.visible_side >= 0 {
                let s_idx = first_side + rec.visible_side as usize;
                side_recs.get(s_idx).and_then(|side| {
                    plane_recs
                        .get(side.plane as usize)
                        .map(|pl| [-pl.normal[0], -pl.normal[1], -pl.normal[2], -pl.dist])
                })
            } else {
                None
            };
            fogs.push(FogVolumeData {
                bounds,
                color,
                tc_scale,
                surface,
            });
        }

        // 5. Vertices & indices.
        let draw_verts: Vec<DrawVert> = bsp
            .records::<DrawVert>(Lump::Vertices)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: bad verts lump in {name}")))?
            .iter()
            .collect();
        let draw_indices: Vec<i32> = bsp
            .records::<i32>(Lump::DrawIndexes)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: bad indexes lump in {name}")))?
            .iter()
            .collect();

        // 6. Submodels (bmodels).
        let model_recs: Vec<Model> = bsp
            .records::<Model>(Lump::Models)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: bad models lump in {name}")))?
            .iter()
            .collect();
        let bmodels: Vec<BrushModel> = model_recs
            .iter()
            .map(|m| BrushModel {
                bounds: [m.mins, m.maxs],
                first_surface: m.surfaces.0.max(0) as usize,
                num_surfaces: m.surfaces.1.max(0) as usize,
            })
            .collect();
        let world_surface_count = bmodels
            .first()
            .map_or(surface_recs.len(), |m| m.num_surfaces)
            .min(surface_recs.len());

        // 7. Parse all BSP surfaces (planar, patches, triangle soups, flares).
        let mut surfaces = Vec::with_capacity(surface_recs.len());
        let mut vis_surfaces = Vec::with_capacity(surface_recs.len());

        for ds in &surface_recs {
            let shader_idx = usize::try_from(ds.shader_num)
                .ok()
                .filter(|&i| i < shader_recs.len())
                .ok_or_else(|| {
                    RenderFault::drop_error(format!(
                        "ShaderForShaderNum: bad num {}",
                        ds.shader_num
                    ))
                })?;
            let shader_info = &shader_recs[shader_idx];
            let surf_flags = shader_info.surface_flags as u32;
            let fog_index = (ds.fog_num + 1).max(0) as usize;
            let fog_index = if fog_index < fogs.len() { fog_index } else { 0 };

            let raw_lm = match ds.surface_type {
                FullSurface::TRIANGLE_SOUP => Lighting::ByVertex.to_raw(),
                _ => ds.lightmap_num,
            };
            let shader = find_world_shader(
                cstr_slice(&shader_info.name),
                raw_lm,
                opts,
                &atlas,
                scripts,
                finish,
                catalog,
                textures,
                gpu,
                in_game_video,
                brightness,
                upload,
                host,
                &mut all_notes,
            )?;

            let sides = catalog.entry(shader).material.sides;
            let facing = match sides {
                Sides::Front => Facing::Front,
                Sides::Back => Facing::Back,
                Sides::Both => Facing::Both,
            };

            if surf_flags & SURF_NODRAW != 0 {
                surfaces.push(WorldSurface {
                    shader,
                    fog_index,
                    cull_plane: None,
                    bounds: [[0.0; 3]; 2],
                    geometry: WorldGeometry::Skip,
                });
                vis_surfaces.push(world::Surface {
                    fabric: Fabric::Other,
                    reach: Reach::default(),
                    facing,
                });
                continue;
            }

            match ds.surface_type {
                FullSurface::PLANAR => {
                    let (ws, vs) = build_planar_surface(
                        ds,
                        shader,
                        fog_index,
                        facing,
                        &draw_verts,
                        &draw_indices,
                        &atlas,
                        overbright,
                        host,
                    )?;
                    surfaces.push(ws);
                    vis_surfaces.push(vs);
                }
                FullSurface::PATCH => {
                    let (ws, vs) = build_patch_surface(
                        ds,
                        shader,
                        fog_index,
                        facing,
                        &draw_verts,
                        &atlas,
                        overbright,
                        opts.subdivisions,
                    )?;
                    surfaces.push(ws);
                    vis_surfaces.push(vs);
                }
                FullSurface::TRIANGLE_SOUP => {
                    let (ws, vs) = build_trisurf(
                        ds,
                        shader,
                        fog_index,
                        facing,
                        &draw_verts,
                        &draw_indices,
                        overbright,
                    )?;
                    surfaces.push(ws);
                    vis_surfaces.push(vs);
                }
                FullSurface::FLARE => {
                    surfaces.push(WorldSurface {
                        shader,
                        fog_index,
                        cull_plane: None,
                        bounds: [[0.0; 3]; 2],
                        geometry: WorldGeometry::Flare,
                    });
                    vis_surfaces.push(world::Surface {
                        fabric: Fabric::Flare,
                        reach: Reach::default(),
                        facing,
                    });
                }
                _ => {
                    surfaces.push(WorldSurface {
                        shader,
                        fog_index,
                        cull_plane: None,
                        bounds: [[0.0; 3]; 2],
                        geometry: WorldGeometry::Skip,
                    });
                    vis_surfaces.push(world::Surface {
                        fabric: Fabric::Other,
                        reach: Reach::default(),
                        facing,
                    });
                }
            }
        }

        // Fix shared LOD errors across adjacent patches so curved seams don't crack.
        fix_shared_patch_lod(&mut surfaces);

        // 8. Nodes, leaves, leaf surfaces, and visibility.
        let node_recs: Vec<NodeInfo> = bsp
            .records::<NodeInfo>(Lump::Nodes)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: bad nodes lump in {name}")))?
            .iter()
            .collect();
        let leaf_recs: Vec<LeafInfo> = bsp
            .records::<LeafInfo>(Lump::Leaves)
            .map_err(|_| RenderFault::drop_error(format!("LoadMap: bad leaves lump in {name}")))?
            .iter()
            .collect();
        let leaf_surfs: Vec<u32> = bsp
            .records::<i32>(Lump::LeafSurfaces)
            .map_err(|_| {
                RenderFault::drop_error(format!("LoadMap: bad leafsurfaces lump in {name}"))
            })?
            .iter()
            .map(|n| n as u32)
            .collect();

        let splits: Vec<Split> = node_recs
            .iter()
            .map(|n| {
                let (normal, dist) = plane_recs
                    .get(n.plane as usize)
                    .map_or(([0.0, 0.0, 1.0], 0.0), |p| (p.normal, p.dist));
                Split {
                    plane: Plane { normal, dist },
                    mins: n.mins.map(|v| v as f32),
                    maxs: n.maxs.map(|v| v as f32),
                    children: n.children,
                }
            })
            .collect();

        let mut max_cluster = 0i32;
        let leaves: Vec<Leaf> = leaf_recs
            .iter()
            .map(|l| {
                if l.cluster >= max_cluster {
                    max_cluster = l.cluster + 1;
                }
                Leaf {
                    mins: l.mins.map(|v| v as f32),
                    maxs: l.maxs.map(|v| v as f32),
                    cluster: l.cluster,
                    area: l.area,
                    first_surface: l.surfaces.0.max(0) as u32,
                    surface_count: l.surfaces.1.max(0) as u32,
                }
            })
            .collect();

        let vis_lump = bsp.bytes(Lump::Visibility).unwrap_or(&[]);
        let (clusters, sight) = if vis_lump.len() >= 8 {
            let num_clusters = i32::from_le_bytes(vis_lump[0..4].try_into().unwrap());
            let row_bytes = i32::from_le_bytes(vis_lump[4..8].try_into().unwrap()).max(0) as usize;
            let rows = match external_vis {
                Some(ext) if ext.len() >= vis_lump.len() - 8 => ext[..vis_lump.len() - 8].to_vec(),
                _ => vis_lump[8..].to_vec(),
            };
            (
                num_clusters.max(max_cluster),
                Some(Sight { row_bytes, rows }),
            )
        } else {
            (max_cluster, None)
        };

        let visibility = Map::new(
            splits,
            leaves,
            leaf_surfs,
            vis_surfaces,
            world_surface_count,
            clusters,
            sight,
        )
        .map_err(|_| RenderFault::drop_error(format!("LoadMap: invalid BSP tree in {name}")))?;
        let sightlines = Sightlines::new(&visibility);

        // 9. Light grid and vertex light directions.
        let light_grid_bytes = bsp.bytes(Lump::LightGrid).unwrap_or(&[]);
        let light_grid = bmodels.first().and_then(|world_bm| {
            build_light_grid(
                light_grid_bytes,
                world_bm.bounds,
                grid_size,
                overbright,
                sin_table,
                host,
            )
        });
        if let Some(ref grid) = light_grid {
            for surf in &mut surfaces {
                match &mut surf.geometry {
                    WorldGeometry::Mesh { verts, .. } | WorldGeometry::Patch { verts, .. } => {
                        for v in verts.iter_mut() {
                            v.lightdir = grid.toward(v.xyz, v.normal);
                        }
                    }
                    WorldGeometry::Skip | WorldGeometry::Flare => {}
                }
            }
        } else {
            for surf in &mut surfaces {
                match &mut surf.geometry {
                    WorldGeometry::Mesh { verts, .. } | WorldGeometry::Patch { verts, .. } => {
                        for v in verts.iter_mut() {
                            v.lightdir = v.normal;
                        }
                    }
                    WorldGeometry::Skip | WorldGeometry::Flare => {}
                }
            }
        }

        // 10. Impact marks acceleration structure (`decal::MarkedWorld`).
        let marked = build_marked_world(&bsp, &surfaces, catalog);

        let sun_direction = match catalog.world_changes().sun {
            Some(sun) => {
                let (around, up) = (f64::from(sun.angles[0]), f64::from(sun.angles[1]));
                let cos_up = host.cos(up);
                unit([
                    (host.cos(around) * cos_up) as f32,
                    (host.sin(around) * cos_up) as f32,
                    host.sin(up) as f32,
                ])
            }
            None => unit([0.45, 0.3, 0.9]),
        };
        let level = Self {
            name: String::from(name),
            base_name,
            entity_string,
            entity_cursor: 0,
            surfaces,
            world_surface_count,
            fogs,
            bmodels,
            visibility,
            sightlines,
            light_grid,
            marked,
            sky_clouds: BTreeMap::new(),
            sun_direction,
        };
        Ok((level, atlas, all_notes))
    }

    pub fn next_entity_token(&mut self) -> Option<Vec<u8>> {
        let mut lines = Lines::start();
        let mut buf = [0u8; MAX_TOKEN];
        let next = tokens::next(
            self.entity_string.as_slice(),
            self.entity_cursor,
            true,
            &mut lines,
            &mut buf,
        );
        match next {
            Some(pos) => {
                self.entity_cursor = pos;
                Some(cstr_slice(&buf).to_vec())
            }
            None => {
                self.entity_cursor = self.entity_string.len();
                None
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn load_lightmaps<G: Gpu, H: Host>(
    lump: &[u8],
    surfaces: &[FullSurface],
    opts: LevelLoadOpts,
    overbright: Overbright,
    brightness: &Brightness,
    upload: UploadSettings,
    textures: &mut TextureStore,
    gpu: &mut G,
    host: &mut H,
) -> AtlasLayout {
    let lm_bytes = LIGHTMAP_SIDE * LIGHTMAP_SIDE * 3;
    let raw_count = lump.len() / lm_bytes;
    if raw_count == 0 {
        return AtlasLayout::default();
    }

    let has_deluxemaps = raw_count > 1
        && surfaces
            .iter()
            .all(|s| s.lightmap_num < 0 || (s.lightmap_num & 1) == 0);
    let num_lms = if has_deluxemaps {
        raw_count >> 1
    } else {
        raw_count
    };

    let flags = ImageFlags::NO_LIGHT_SCALE
        .with(ImageFlags::NO_COMPRESSION)
        .with(ImageFlags::CLAMP);

    let (cols, rows, pages) = if opts.merge_lightmaps {
        let max_per_axis = (opts.max_texture_size / LIGHTMAP_SIDE).max(1) as i32;
        let mut c = 4i32.min(max_per_axis);
        let mut r = 4i32.min(max_per_axis);
        while (c * r) < num_lms as i32 && c < max_per_axis {
            c = (c << 1).min(max_per_axis);
        }
        while (c * r) < num_lms as i32 && r < max_per_axis {
            r = (r << 1).min(max_per_axis);
        }
        let per_page = (c * r) as usize;
        let pages = num_lms.div_ceil(per_page);
        let atlas_w = (c as u32) * LIGHTMAP_SIDE as u32;
        let atlas_h = (r as u32) * LIGHTMAP_SIDE as u32;
        for p in 0..pages {
            let id = textures.create_empty_rgba(
                gpu,
                &format!("_fatlightmap{p}"),
                atlas_w,
                atlas_h,
                ImageKind::ColorAlpha,
                flags,
            );
            textures.lightmaps.push(id);
            if has_deluxemaps {
                let did = textures.create_empty_rgba(
                    gpu,
                    &format!("_fatdeluxemap{p}"),
                    atlas_w,
                    atlas_h,
                    ImageKind::Deluxe,
                    flags,
                );
                textures.deluxemaps.push(did);
            }
        }
        (c, r, pages)
    } else {
        (0, 0, num_lms)
    };

    let per_page = (cols * rows).max(1) as usize;
    let mut rgba = vec![0u8; LIGHTMAP_SIDE * LIGHTMAP_SIDE * 4];
    for i in 0..num_lms {
        let src_idx = if has_deluxemaps { i * 2 } else { i };
        let src = &lump[src_idx * lm_bytes..(src_idx + 1) * lm_bytes];

        for (dst, px) in rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<3>().0)
        {
            if opts.lightmap_mode == 2 {
                let intensity =
                    (0.33 * f32::from(px[0]) + 0.685 * f32::from(px[1]) + 0.063 * f32::from(px[2]))
                        .min(255.0)
                        / 255.0;
                let rgb = hsv_to_rgb(intensity, 1.0, 0.5);
                *dst = [
                    (rgb[0] * 255.0) as u8,
                    (rgb[1] * 255.0) as u8,
                    (rgb[2] * 255.0) as u8,
                    255,
                ];
            } else {
                let shifted = overbright.bytes([px[0], px[1], px[2], 255]);
                *dst = [shifted[0], shifted[1], shifted[2], 255];
            }
        }

        if opts.merge_lightmaps {
            let page = i / per_page;
            let slot = i % per_page;
            let xoff = ((slot % cols as usize) * LIGHTMAP_SIDE) as u32;
            let yoff = ((slot / cols as usize) * LIGHTMAP_SIDE) as u32;
            let tex_id = textures.lightmaps[page];
            textures.upload_sub_rgba(
                gpu,
                tex_id,
                xoff,
                yoff,
                LIGHTMAP_SIDE as u32,
                LIGHTMAP_SIDE as u32,
                &rgba,
            );
        } else {
            let id = textures.create_image(
                gpu,
                opts.max_texture_size,
                &format!("*lightmap{i}"),
                &rgba,
                LIGHTMAP_SIDE as u32,
                LIGHTMAP_SIDE as u32,
                ImageKind::ColorAlpha,
                flags,
                brightness,
                upload,
                host,
            );
            textures.lightmaps.push(id);
        }

        if has_deluxemaps {
            let dsrc = &lump[(i * 2 + 1) * lm_bytes..(i * 2 + 2) * lm_bytes];
            for (dst, px) in rgba
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(dsrc.as_chunks::<3>().0)
            {
                if px[0] == 0 && px[1] == 0 && px[2] == 0 {
                    *dst = [127, 127, 127, 255];
                } else {
                    *dst = [px[0], px[1], px[2], 255];
                }
            }
            if opts.merge_lightmaps {
                let page = i / per_page;
                let slot = i % per_page;
                let xoff = ((slot % cols as usize) * LIGHTMAP_SIDE) as u32;
                let yoff = ((slot / cols as usize) * LIGHTMAP_SIDE) as u32;
                let tex_id = textures.deluxemaps[page];
                textures.upload_sub_rgba(
                    gpu,
                    tex_id,
                    xoff,
                    yoff,
                    LIGHTMAP_SIDE as u32,
                    LIGHTMAP_SIDE as u32,
                    &rgba,
                );
            } else {
                let id = textures.create_image(
                    gpu,
                    opts.max_texture_size,
                    &format!("*deluxemap{i}"),
                    &rgba,
                    LIGHTMAP_SIDE as u32,
                    LIGHTMAP_SIDE as u32,
                    ImageKind::Deluxe,
                    flags,
                    brightness,
                    upload,
                    host,
                );
                textures.deluxemaps.push(id);
            }
        }
    }

    AtlasLayout {
        lightmap_count: pages as u32,
        has_deluxemaps,
        cols,
        rows,
    }
}

fn fat_lightmap(lm: i32, atlas: &AtlasLayout) -> i32 {
    if lm < 0 {
        return lm;
    }
    let idx = if atlas.has_deluxemaps { lm >> 1 } else { lm };
    if atlas.cols > 0 {
        idx / (atlas.cols * atlas.rows)
    } else {
        idx
    }
}

fn fat_pack_uv(uv: [f32; 2], lm: i32, atlas: &AtlasLayout) -> [f32; 2] {
    if lm < 0 || atlas.cols <= 0 {
        return uv;
    }
    let idx = if atlas.has_deluxemaps { lm >> 1 } else { lm };
    let slot = idx % (atlas.cols * atlas.rows);
    let col = slot % atlas.cols;
    let row = slot / atlas.cols;
    [
        (uv[0] + col as f32) / atlas.cols as f32,
        (uv[1] + row as f32) / atlas.rows as f32,
    ]
}

#[allow(clippy::too_many_arguments)]
fn find_world_shader<G: Gpu, H: Host>(
    name: &[u8],
    mut raw_lm: i32,
    opts: LevelLoadOpts,
    atlas: &AtlasLayout,
    scripts: &MaterialLibrary,
    finish: &FinishSettings,
    catalog: &mut Catalog,
    textures: &mut TextureStore,
    gpu: &mut G,
    in_game_video: bool,
    brightness: &Brightness,
    upload: UploadSettings,
    host: &mut H,
    notes_out: &mut Vec<Note>,
) -> Result<MaterialHandle, RenderFault> {
    if opts.vertex_light {
        raw_lm = Lighting::ByVertex.to_raw();
    }
    if opts.fullbright {
        raw_lm = Lighting::WhiteImage.to_raw();
    }
    let fat_lm = fat_lightmap(raw_lm, atlas);
    let outcome = catalog
        .find_with_atlas(name, fat_lm, true, raw_lm, scripts, finish, atlas, |q| {
            resolve_asset_inline(
                q,
                textures,
                gpu,
                opts.max_texture_size,
                brightness,
                upload,
                in_game_video,
                host,
            )
        })
        .map_err(|f| RenderFault::fatal_error(String::from_utf8_lossy(&f.message)))?;
    notes_out.extend(outcome.notes);
    let handle = if catalog.entry(outcome.handle).defaulted {
        MaterialHandle::DEFAULT
    } else {
        outcome.handle
    };
    if opts.single_shader && catalog.entry(handle).material.sky.is_none() {
        return Ok(MaterialHandle::DEFAULT);
    }
    Ok(handle)
}

#[allow(clippy::too_many_arguments)]
fn resolve_asset_inline<G: Gpu, H: Host>(
    query: AssetQuery<'_>,
    textures: &mut TextureStore,
    gpu: &mut G,
    max_tex: usize,
    brightness: &Brightness,
    upload: UploadSettings,
    in_game_video: bool,
    host: &mut H,
) -> Option<AssetFound> {
    match query {
        AssetQuery::Image { name, kind, flags } => {
            let path = core::str::from_utf8(name).ok()?;
            let meta =
                textures.find_or_load(gpu, max_tex, path, kind, flags, brightness, upload, host)?;
            Some(AssetFound::Image(meta))
        }
        AssetQuery::Video { name } => {
            if !in_game_video {
                return None;
            }
            let path = core::str::from_utf8(name).ok()?;
            let handle = host.play_cinematic(path);
            if handle < 0 {
                None
            } else {
                Some(AssetFound::Video(handle as u32))
            }
        }
    }
}

fn convert_vert(
    d: &DrawVert,
    real_lm: i32,
    atlas: &AtlasLayout,
    overbright: Overbright,
) -> StreamVertex {
    let color = overbright.floats([
        f32::from(d.color[0]),
        f32::from(d.color[1]),
        f32::from(d.color[2]),
        f32::from(d.color[3]) / 255.0,
    ]);
    StreamVertex {
        xyz: d.xyz,
        st: d.st,
        lightmap: fat_pack_uv(d.lightmap, real_lm, atlas),
        normal: d.normal,
        tangent: [1.0, 0.0, 0.0, 1.0],
        lightdir: d.normal,
        color,
    }
}

fn compute_mesh_tangents(verts: &mut [StreamVertex], indices: &[u16]) {
    let mut s_acc = vec![[0.0f32; 3]; verts.len()];
    let mut t_acc = vec![[0.0f32; 3]; verts.len()];
    for tri in indices.as_chunks::<3>().0 {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let (s, t) = picture_axes(
            [verts[i0].xyz, verts[i1].xyz, verts[i2].xyz],
            [verts[i0].st, verts[i1].st, verts[i2].st],
        );
        for i in [i0, i1, i2] {
            s_acc[i] = plus(s_acc[i], s);
            t_acc[i] = plus(t_acc[i], t);
        }
    }
    for (i, v) in verts.iter_mut().enumerate() {
        let frame = VertexFrame::at(v.normal, s_acc[i], t_acc[i]);
        v.tangent = [
            frame.tangent[0],
            frame.tangent[1],
            frame.tangent[2],
            frame.handedness,
        ];
    }
}

#[allow(clippy::too_many_arguments)]
fn build_planar_surface(
    ds: &FullSurface,
    mut shader: MaterialHandle,
    fog_index: usize,
    facing: Facing,
    draw_verts: &[DrawVert],
    draw_indices: &[i32],
    atlas: &AtlasLayout,
    overbright: Overbright,
    host: &mut impl Host,
) -> Result<(WorldSurface, world::Surface), RenderFault> {
    let mut num_verts = ds.num_verts.max(0) as usize;
    if num_verts > MAX_FACE_POINTS {
        host.log(
            LogLevel::Warning,
            &format!("WARNING: MAX_FACE_POINTS exceeded: {num_verts}\n"),
        );
        num_verts = MAX_FACE_POINTS;
        shader = MaterialHandle::DEFAULT;
    }
    let first_vert = ds.first_vert.max(0) as usize;
    let src_verts = draw_verts
        .get(first_vert..first_vert + num_verts)
        .ok_or_else(|| RenderFault::drop_error("Bad vertex range in face surface"))?;

    let mut bounds = [[f32::MAX; 3], [f32::MIN; 3]];
    let mut verts = Vec::with_capacity(num_verts);
    for dv in src_verts {
        let sv = convert_vert(dv, ds.lightmap_num, atlas, overbright);
        bounds = expand_bounds(bounds, sv.xyz);
        verts.push(sv);
    }

    let first_idx = ds.first_index.max(0) as usize;
    let num_idx = ds.num_indexes.max(0) as usize;
    let src_idx = draw_indices
        .get(first_idx..first_idx + num_idx)
        .ok_or_else(|| RenderFault::drop_error("Bad index range in face surface"))?;

    let mut indices = Vec::with_capacity(num_idx);
    for tri in src_idx.as_chunks::<3>().0 {
        let (a, b, c) = (tri[0], tri[1], tri[2]);
        if a < 0
            || b < 0
            || c < 0
            || a as usize >= num_verts
            || b as usize >= num_verts
            || c as usize >= num_verts
        {
            return Err(RenderFault::drop_error("Bad index in face surface"));
        }
        if a == b || b == c || a == c {
            continue;
        }
        indices.push(a as u16);
        indices.push(b as u16);
        indices.push(c as u16);
    }

    compute_mesh_tangents(&mut verts, &indices);

    let normal = ds.lightmap_vecs[2];
    let dist = verts.first().map_or(0.0, |v| dot(v.xyz, normal));
    let plane = Plane { normal, dist };

    Ok((
        WorldSurface {
            shader,
            fog_index,
            cull_plane: Some(plane),
            bounds,
            geometry: WorldGeometry::Mesh { verts, indices },
        },
        world::Surface {
            fabric: Fabric::Face,
            reach: Reach {
                plane: Some(plane),
                bounds: Some(bounds),
                ball: None,
            },
            facing,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_patch_surface(
    ds: &FullSurface,
    shader: MaterialHandle,
    fog_index: usize,
    facing: Facing,
    draw_verts: &[DrawVert],
    atlas: &AtlasLayout,
    overbright: Overbright,
    subdivisions: f32,
) -> Result<(WorldSurface, world::Surface), RenderFault> {
    let pw = ds.patch_width;
    let ph = ds.patch_height;
    if pw < 3 || pw as usize > MAX_PATCH_SIDE || ph < 3 || ph as usize > MAX_PATCH_SIDE {
        return Err(RenderFault::drop_error("ParseMesh: bad size"));
    }
    let (pw, ph) = (pw as usize, ph as usize);
    let first_vert = ds.first_vert.max(0) as usize;
    let src = draw_verts
        .get(first_vert..first_vert + pw * ph)
        .ok_or_else(|| RenderFault::drop_error("ParseMesh: bad vertex range"))?;

    let control: Vec<GridVertex> = src
        .iter()
        .map(|dv| {
            let sv = convert_vert(dv, ds.lightmap_num, atlas, overbright);
            GridVertex {
                xyz: sv.xyz,
                st: sv.st,
                lightmap: sv.lightmap,
                normal: pack_i16_normal(sv.normal),
                tangent: [0; 4],
                lightdir: [0; 4],
                color: sv.color.map(|c| (c.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16),
            }
        })
        .collect();

    let grid = PatchGrid::subdivide(&control, pw, subdivisions);
    let width = grid.width();
    let height = grid.height();
    let mut bounds = [[f32::MAX; 3], [f32::MIN; 3]];
    let mut verts = Vec::with_capacity(width * height);
    for row in &grid.rows {
        for gv in row {
            bounds = expand_bounds(bounds, gv.xyz);
            verts.push(StreamVertex {
                xyz: gv.xyz,
                st: gv.st,
                lightmap: gv.lightmap,
                normal: unpack_i16_normal(gv.normal),
                tangent: [1.0, 0.0, 0.0, 1.0],
                lightdir: unpack_i16_normal(gv.normal),
                color: gv.color.map(|c| f32::from(c) / 65535.0),
            });
        }
    }

    // Compute tangents across full-resolution patch cells.
    let mut full_indices = Vec::with_capacity((width - 1) * (height - 1) * 6);
    for r in 0..height - 1 {
        for c in 0..width - 1 {
            let tl = (r * width + c) as u16;
            let tr = tl + 1;
            let bl = tl + width as u16;
            let br = bl + 1;
            full_indices.extend_from_slice(&[tl, bl, tr, tr, bl, br]);
        }
    }
    compute_mesh_tangents(&mut verts, &full_indices);

    let center = times(plus(bounds[0], bounds[1]), 0.5);
    let delta = minus(bounds[0], center);
    let radius = square_root(dot(delta, delta));

    let lod_min = ds.lightmap_vecs[0];
    let lod_max = ds.lightmap_vecs[1];
    let lod_origin = times(plus(lod_min, lod_max), 0.5);
    let lod_delta = minus(lod_min, lod_origin);
    let lod_radius = square_root(dot(lod_delta, lod_delta));

    let mut width_lod_error = grid.errors[0][..width.min(GRID_MAX)].to_vec();
    let mut height_lod_error = grid.errors[1][..height.min(GRID_MAX)].to_vec();
    if let Some(first) = width_lod_error.first_mut() {
        *first = 99999.0;
    }
    if let Some(last) = width_lod_error.last_mut() {
        *last = 99999.0;
    }
    if let Some(first) = height_lod_error.first_mut() {
        *first = 99999.0;
    }
    if let Some(last) = height_lod_error.last_mut() {
        *last = 99999.0;
    }

    Ok((
        WorldSurface {
            shader,
            fog_index,
            cull_plane: None,
            bounds,
            geometry: WorldGeometry::Patch {
                width,
                height,
                verts,
                width_lod_error,
                height_lod_error,
                lod_origin,
                lod_radius,
            },
        },
        world::Surface {
            fabric: Fabric::Curve,
            reach: Reach {
                plane: None,
                bounds: Some(bounds),
                ball: Some((center, radius)),
            },
            facing,
        },
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_trisurf(
    ds: &FullSurface,
    shader: MaterialHandle,
    fog_index: usize,
    facing: Facing,
    draw_verts: &[DrawVert],
    draw_indices: &[i32],
    overbright: Overbright,
) -> Result<(WorldSurface, world::Surface), RenderFault> {
    let first_vert = ds.first_vert.max(0) as usize;
    let num_verts = ds.num_verts.max(0) as usize;
    let src_verts = draw_verts
        .get(first_vert..first_vert + num_verts)
        .ok_or_else(|| RenderFault::drop_error("Bad vertex range in trisurf"))?;

    let mut bounds = [[f32::MAX; 3], [f32::MIN; 3]];
    let mut verts = Vec::with_capacity(num_verts);
    let no_atlas = AtlasLayout::default();
    for dv in src_verts {
        let sv = convert_vert(dv, -1, &no_atlas, overbright);
        bounds = expand_bounds(bounds, sv.xyz);
        verts.push(sv);
    }

    let first_idx = ds.first_index.max(0) as usize;
    let num_idx = ds.num_indexes.max(0) as usize;
    let src_idx = draw_indices
        .get(first_idx..first_idx + num_idx)
        .ok_or_else(|| RenderFault::drop_error("Bad index range in trisurf"))?;

    let mut indices = Vec::with_capacity(num_idx);
    for tri in src_idx.as_chunks::<3>().0 {
        let (a, b, c) = (tri[0], tri[1], tri[2]);
        if a < 0
            || b < 0
            || c < 0
            || a as usize >= num_verts
            || b as usize >= num_verts
            || c as usize >= num_verts
        {
            return Err(RenderFault::drop_error("Bad index in trisurf"));
        }
        if a == b || b == c || a == c {
            continue;
        }
        indices.push(a as u16);
        indices.push(b as u16);
        indices.push(c as u16);
    }

    compute_mesh_tangents(&mut verts, &indices);

    Ok((
        WorldSurface {
            shader,
            fog_index,
            cull_plane: None,
            bounds,
            geometry: WorldGeometry::Mesh { verts, indices },
        },
        world::Surface {
            fabric: Fabric::Soup,
            reach: Reach {
                plane: None,
                bounds: Some(bounds),
                ball: None,
            },
            facing,
        },
    ))
}

/// Synchronize LOD errors on border vertices shared by adjacent patch surfaces.
fn fix_shared_patch_lod(surfaces: &mut [WorldSurface]) {
    let patch_indices: Vec<usize> = surfaces
        .iter()
        .enumerate()
        .filter_map(|(i, s)| matches!(s.geometry, WorldGeometry::Patch { .. }).then_some(i))
        .collect();

    for a_pos in 0..patch_indices.len() {
        let ia = patch_indices[a_pos];
        for &ib in &patch_indices[a_pos + 1..] {
            if !boxes_touch(&surfaces[ia].bounds, &surfaces[ib].bounds, 1.0) {
                continue;
            }
            let (left, right) = surfaces.split_at_mut(ib);
            let (
                WorldGeometry::Patch {
                    width: wa,
                    height: ha,
                    verts: va,
                    width_lod_error: w_err_a,
                    height_lod_error: h_err_a,
                    ..
                },
                WorldGeometry::Patch {
                    width: wb,
                    height: hb,
                    verts: vb,
                    width_lod_error: w_err_b,
                    height_lod_error: h_err_b,
                    ..
                },
            ) = (&mut left[ia].geometry, &mut right[0].geometry)
            else {
                continue;
            };

            let (wa, ha, wb, hb) = (*wa, *ha, *wb, *hb);
            // Compare interior border columns/rows and equalize to the max error.
            for row_a in [0, ha - 1] {
                for ca in 1..wa.saturating_sub(1) {
                    let pa = va[row_a * wa + ca].xyz;
                    for row_b in [0, hb - 1] {
                        for cb in 1..wb.saturating_sub(1) {
                            if close_xyz(pa, vb[row_b * wb + cb].xyz) {
                                let m = w_err_a[ca].max(w_err_b[cb]);
                                w_err_a[ca] = m;
                                w_err_b[cb] = m;
                            }
                        }
                    }
                    for col_b in [0, wb - 1] {
                        for rb in 1..hb.saturating_sub(1) {
                            if close_xyz(pa, vb[rb * wb + col_b].xyz) {
                                let m = w_err_a[ca].max(h_err_b[rb]);
                                w_err_a[ca] = m;
                                h_err_b[rb] = m;
                            }
                        }
                    }
                }
            }
            for col_a in [0, wa - 1] {
                for ra in 1..ha.saturating_sub(1) {
                    let pa = va[ra * wa + col_a].xyz;
                    for row_b in [0, hb - 1] {
                        for cb in 1..wb.saturating_sub(1) {
                            if close_xyz(pa, vb[row_b * wb + cb].xyz) {
                                let m = h_err_a[ra].max(w_err_b[cb]);
                                h_err_a[ra] = m;
                                w_err_b[cb] = m;
                            }
                        }
                    }
                    for col_b in [0, wb - 1] {
                        for rb in 1..hb.saturating_sub(1) {
                            if close_xyz(pa, vb[rb * wb + col_b].xyz) {
                                let m = h_err_a[ra].max(h_err_b[rb]);
                                h_err_a[ra] = m;
                                h_err_b[rb] = m;
                            }
                        }
                    }
                }
            }
        }
    }
}

fn boxes_touch(a: &[Vec3; 2], b: &[Vec3; 2], pad: f32) -> bool {
    (0..3).all(|k| a[0][k] <= b[1][k] + pad && b[0][k] <= a[1][k] + pad)
}

fn close_xyz(a: Vec3, b: Vec3) -> bool {
    (a[0] - b[0]).abs() < 0.1 && (a[1] - b[1]).abs() < 0.1 && (a[2] - b[2]).abs() < 0.1
}

fn build_light_grid(
    lump: &[u8],
    world_bounds: [Vec3; 2],
    grid_size: Vec3,
    overbright: Overbright,
    sin_table: &[f32; TABLE_SIZE],
    host: &mut impl Host,
) -> Option<LightGrid> {
    if lump.is_empty() {
        return None;
    }
    let mut origin = [0.0f32; 3];
    let mut count = [0u32; 3];
    let mut inv_size = [0.0f32; 3];
    for i in 0..3 {
        let s = f64::from(grid_size[i]);
        inv_size[i] = 1.0 / grid_size[i];
        let o = s * ceil_f64(f64::from(world_bounds[0][i]) / s);
        let m = s * floor_f64(f64::from(world_bounds[1][i]) / s);
        origin[i] = o as f32;
        count[i] = (((m - o) / s) as i32 + 1).max(0) as u32;
    }
    let total = (count[0] as usize)
        .checked_mul(count[1] as usize)?
        .checked_mul(count[2] as usize)?;
    if lump.len() != total * 8 {
        host.log(LogLevel::Warning, "WARNING: light grid mismatch\n");
        return None;
    }

    let mut samples = Vec::with_capacity(total);
    for raw in lump.as_chunks::<8>().0 {
        let amb = overbright.bytes([raw[0], raw[1], raw[2], 255]);
        let dir = overbright.bytes([raw[3], raw[4], raw[5], 255]);
        samples.push(Sample {
            ambient: [u16::from(amb[0]), u16::from(amb[1]), u16::from(amb[2])],
            directed: [u16::from(dir[0]), u16::from(dir[1]), u16::from(dir[2])],
            angles: [raw[6], raw[7]],
        });
    }
    let sines: [f32; 256] = core::array::from_fn(|i| sin_table[i * (TABLE_SIZE / 256)]);
    LightGrid::new(
        Spacing {
            origin,
            cells_per_unit: inv_size,
            count,
        },
        samples.into_boxed_slice(),
        1.0,
        sines,
    )
}

fn build_marked_world(
    bsp: &Bsp<'_>,
    surfaces: &[WorldSurface],
    catalog: &Catalog,
) -> Option<MarkedWorld> {
    let mut marked = MarkedWorld::new(bsp).ok()?;
    for (idx, surf) in surfaces.iter().enumerate() {
        let mat = &catalog.entry(surf.shader).material;
        if mat.surface_flags & (SURF_NOIMPACT | SURF_NOMARKS) != 0
            || mat.content_flags & CONTENTS_FOG != 0
        {
            continue;
        }
        match &surf.geometry {
            WorldGeometry::Mesh { verts, indices } => {
                let shape = match surf.cull_plane {
                    Some(plane) => Shape::Flat(plane),
                    None => Shape::Mesh,
                };
                let tris = indices.as_chunks::<3>().0.iter().map(|t| {
                    [
                        verts[t[0] as usize].xyz,
                        verts[t[1] as usize].xyz,
                        verts[t[2] as usize].xyz,
                    ]
                });
                marked.add(idx, shape, tris);
            }
            WorldGeometry::Patch {
                width,
                height,
                verts,
                ..
            } => {
                let w = *width;
                let tris = (0..height.saturating_sub(1)).flat_map(move |r| {
                    (0..w.saturating_sub(1)).flat_map(move |c| {
                        let tl = verts[r * w + c].xyz;
                        let tr = verts[r * w + c + 1].xyz;
                        let bl = verts[(r + 1) * w + c].xyz;
                        let br = verts[(r + 1) * w + c + 1].xyz;
                        [[tl, bl, tr], [tr, bl, br]]
                    })
                });
                marked.add(idx, Shape::Curved, tris);
            }
            WorldGeometry::Skip | WorldGeometry::Flare => {}
        }
    }
    Some(marked)
}

fn parse_worldspawn(
    entities: &[u8],
    vertex_light: bool,
    host: &mut impl Host,
) -> (Vec3, Vec<(String, String)>) {
    let mut grid_size = [64.0f32, 64.0, 128.0];
    let mut remaps = Vec::new();
    let mut lines = Lines::start();
    let mut buf = [0u8; MAX_TOKEN];

    let Some(mut cursor) = tokens::next(entities, 0, true, &mut lines, &mut buf) else {
        return (grid_size, remaps);
    };
    if cstr_slice(&buf) != b"{" {
        return (grid_size, remaps);
    }

    while let Some(after_key) = tokens::next(entities, cursor, true, &mut lines, &mut buf) {
        let key_owned = String::from_utf8_lossy(cstr_slice(&buf)).into_owned();
        if key_owned.is_empty() || key_owned == "}" {
            break;
        }
        let Some(after_val) = tokens::next(entities, after_key, true, &mut lines, &mut buf) else {
            break;
        };
        let val_owned = String::from_utf8_lossy(cstr_slice(&buf)).into_owned();
        if val_owned.is_empty() || val_owned == "}" {
            break;
        }
        cursor = after_val;

        let key = key_owned.as_str();
        let val = val_owned.as_str();

        if key.starts_with("vertexremapshader") {
            if let Some((a, b)) = val.split_once(';') {
                if vertex_light {
                    remaps.push((String::from(a), String::from(b)));
                }
            } else {
                host.log(
                    LogLevel::Warning,
                    &format!("WARNING: no semi colon in vertexshaderremap '{val}'\n"),
                );
                break;
            }
        } else if key.starts_with("remapshader") {
            if let Some((a, b)) = val.split_once(';') {
                remaps.push((String::from(a), String::from(b)));
            } else {
                host.log(
                    LogLevel::Warning,
                    &format!("WARNING: no semi colon in shaderremap '{val}'\n"),
                );
                break;
            }
        } else if key.eq_ignore_ascii_case("gridsize") {
            let mut parts = val.split_whitespace().filter_map(|s| s.parse::<f32>().ok());
            if let (Some(x), Some(y), Some(z)) = (parts.next(), parts.next(), parts.next())
                && x > 0.0
                && y > 0.0
                && z > 0.0
            {
                grid_size = [x, y, z];
            }
        }
    }
    (grid_size, remaps)
}

fn cstr_slice(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..end]
}

fn map_base_name(path: &str) -> String {
    let tail = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = tail.rfind('.').map_or(tail, |d| &tail[..d]);
    String::from(stem)
}

fn expand_bounds(mut bounds: [Vec3; 2], p: Vec3) -> [Vec3; 2] {
    for k in 0..3 {
        if p[k] < bounds[0][k] {
            bounds[0][k] = p[k];
        }
        if p[k] > bounds[1][k] {
            bounds[1][k] = p[k];
        }
    }
    bounds
}

fn pack_i16_normal(n: Vec3) -> [i16; 4] {
    [
        (n[0].clamp(-1.0, 1.0) * 32767.0) as i16,
        (n[1].clamp(-1.0, 1.0) * 32767.0) as i16,
        (n[2].clamp(-1.0, 1.0) * 32767.0) as i16,
        0,
    ]
}

fn unpack_i16_normal(n: [i16; 4]) -> Vec3 {
    [
        f32::from(n[0]) / 32767.0,
        f32::from(n[1]) / 32767.0,
        f32::from(n[2]) / 32767.0,
    ]
}

fn ceil_f64(x: f64) -> f64 {
    -floor_f64(-x)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h5 = h * 5.0;
    let i = floor_f64(f64::from(h5)) as i32;
    let f = h5 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match i {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}
