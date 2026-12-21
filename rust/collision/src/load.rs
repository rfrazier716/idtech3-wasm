//! Loading a collision map from a parsed `.bsp` archive.
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;

use formats::bsp::{self, Bsp, Lump};

use crate::map::{
    Brush, BrushSide, Leaf, MapData, MapPlane, Node, PatchSlot, SUBMODEL_LIMIT, SubModel,
    Visibility,
};
use crate::patch::{Oddity, PatchError, PatchMesh};
use crate::vector::{Bounds, Vec3};

const PATCH_VERT_LIMIT: usize = 1024;
const VIS_HEADER_BYTES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    Format(bsp::Error),
    EmptyLump(Lump),
    TooManySubmodels,
    BadBrushSideShader(i32),
    BadBrushShader(i32),
    BadReference(Lump),
    TooManyPatchVerts,
    Patch(PatchError),
    BadVisibility,
}

impl From<bsp::Error> for LoadError {
    fn from(err: bsp::Error) -> Self {
        Self::Format(err)
    }
}

pub(crate) struct LoadedMap {
    pub(crate) data: MapData,
    pub(crate) oddities: Vec<Oddity>,
    pub(crate) first_mixed_quad: Option<[Vec3; 4]>,
}

pub(crate) fn parse_bsp(bytes: &[u8]) -> Result<LoadedMap, LoadError> {
    let bsp = Bsp::open(bytes)?;

    // 1. Shaders
    let shader_records = bsp.records::<bsp::Shader>(Lump::Shaders)?;
    if shader_records.is_empty() {
        return Err(LoadError::EmptyLump(Lump::Shaders));
    }
    let shaders: Vec<bsp::Shader> = shader_records.iter().collect();

    // 2. Leaves
    let leaf_records = bsp.records::<bsp::Leaf>(Lump::Leaves)?;
    if leaf_records.is_empty() {
        return Err(LoadError::EmptyLump(Lump::Leaves));
    }
    let mut leaves = Vec::with_capacity(leaf_records.len());
    let mut num_clusters = 0usize;
    let mut num_areas = 0usize;
    for raw in leaf_records.iter() {
        if raw.cluster >= 0 && (raw.cluster as usize) >= num_clusters {
            num_clusters = raw.cluster as usize + 1;
        }
        if raw.area >= 0 && (raw.area as usize) >= num_areas {
            num_areas = raw.area as usize + 1;
        }
        let brushes = checked_span(raw.brushes, Lump::Leaves)?;
        let surfaces = checked_span(raw.surfaces, Lump::Leaves)?;
        leaves.push(Leaf {
            cluster: raw.cluster,
            area: raw.area,
            brushes,
            surfaces,
        });
    }

    // 3. Leaf brushes
    let leaf_brush_records = bsp.records::<i32>(Lump::LeafBrushes)?;
    let mut leaf_brushes = Vec::with_capacity(leaf_brush_records.len());
    for idx in leaf_brush_records.iter() {
        let idx = usize::try_from(idx).map_err(|_| LoadError::BadReference(Lump::LeafBrushes))?;
        leaf_brushes.push(idx);
    }

    // 4. Leaf surfaces
    let leaf_surface_records = bsp.records::<i32>(Lump::LeafSurfaces)?;
    let mut leaf_surfaces = Vec::with_capacity(leaf_surface_records.len());
    for idx in leaf_surface_records.iter() {
        let idx = usize::try_from(idx).map_err(|_| LoadError::BadReference(Lump::LeafSurfaces))?;
        leaf_surfaces.push(idx);
    }

    // Validate leaf index spans.
    for leaf in &leaves {
        if leaf.brushes.end > leaf_brushes.len() || leaf.surfaces.end > leaf_surfaces.len() {
            return Err(LoadError::BadReference(Lump::Leaves));
        }
    }

    // 5. Planes
    let plane_records = bsp.records::<bsp::Plane>(Lump::Planes)?;
    if plane_records.is_empty() {
        return Err(LoadError::EmptyLump(Lump::Planes));
    }
    let planes: Vec<MapPlane> = plane_records
        .iter()
        .map(|p| MapPlane::from_raw(Vec3(p.normal), p.dist))
        .collect();

    // 6. Brush sides
    let side_records = bsp.records::<bsp::BrushSide>(Lump::BrushSides)?;
    let mut brush_sides = Vec::with_capacity(side_records.len());
    for raw in side_records.iter() {
        if raw.shader < 0 || (raw.shader as usize) >= shaders.len() {
            return Err(LoadError::BadBrushSideShader(raw.shader));
        }
        let plane = usize::try_from(raw.plane)
            .ok()
            .filter(|&p| p < planes.len())
            .ok_or(LoadError::BadReference(Lump::BrushSides))?;
        brush_sides.push(BrushSide {
            plane,
            surface_flags: shaders[raw.shader as usize].surface_flags,
        });
    }

    // 7. Brushes
    let brush_records = bsp.records::<bsp::Brush>(Lump::Brushes)?;
    let mut brushes = Vec::with_capacity(brush_records.len());
    for raw in brush_records.iter() {
        if raw.shader < 0 || (raw.shader as usize) >= shaders.len() {
            return Err(LoadError::BadBrushShader(raw.shader));
        }
        let sides = checked_span(raw.sides, Lump::Brushes)?;
        if sides.end > brush_sides.len() {
            return Err(LoadError::BadReference(Lump::Brushes));
        }
        let bounds = if sides.len() >= 6 {
            let p = |offset: usize| planes[brush_sides[sides.start + offset].plane].dist;
            Bounds {
                mins: Vec3([-p(0), -p(2), -p(4)]),
                maxs: Vec3([p(1), p(3), p(5)]),
            }
        } else if sides.start + 6 <= brush_sides.len() {
            let p = |offset: usize| planes[brush_sides[sides.start + offset].plane].dist;
            Bounds {
                mins: Vec3([-p(0), -p(2), -p(4)]),
                maxs: Vec3([p(1), p(3), p(5)]),
            }
        } else {
            Bounds::default()
        };
        brushes.push(Brush {
            contents: shaders[raw.shader as usize].contents,
            bounds,
            sides,
        });
    }

    if leaf_brushes.iter().any(|&b| b >= brushes.len()) {
        return Err(LoadError::BadReference(Lump::LeafBrushes));
    }

    // 8. Submodels
    let model_records = bsp.records::<bsp::Model>(Lump::Models)?;
    if model_records.is_empty() {
        return Err(LoadError::EmptyLump(Lump::Models));
    }
    if model_records.len() > SUBMODEL_LIMIT {
        return Err(LoadError::TooManySubmodels);
    }
    let mut submodels = Vec::with_capacity(model_records.len());
    for (idx, raw) in model_records.iter().enumerate() {
        let bounds = Bounds {
            mins: Vec3(raw.mins),
            maxs: Vec3(raw.maxs),
        }
        .grown(1.0);
        if idx == 0 {
            submodels.push(SubModel {
                bounds,
                brushes: 0..0,
                surfaces: 0..0,
            });
            continue;
        }
        let model_brushes = checked_span(raw.brushes, Lump::Models)?;
        let model_surfaces = checked_span(raw.surfaces, Lump::Models)?;
        if model_brushes.end > brushes.len() {
            return Err(LoadError::BadReference(Lump::Models));
        }
        submodels.push(SubModel {
            bounds,
            brushes: model_brushes,
            surfaces: model_surfaces,
        });
    }

    // 9. Nodes
    let node_records = bsp.records::<bsp::Node>(Lump::Nodes)?;
    if node_records.is_empty() {
        return Err(LoadError::EmptyLump(Lump::Nodes));
    }
    let mut nodes = Vec::with_capacity(node_records.len());
    for raw in node_records.iter() {
        let plane = usize::try_from(raw.plane)
            .ok()
            .filter(|&p| p < planes.len())
            .ok_or(LoadError::BadReference(Lump::Nodes))?;
        for child in raw.children {
            if child >= 0 {
                if (child as usize) >= node_records.len() {
                    return Err(LoadError::BadReference(Lump::Nodes));
                }
            } else {
                let leaf_idx = (-1_i64 - i64::from(child)) as usize;
                if leaf_idx >= leaves.len() {
                    return Err(LoadError::BadReference(Lump::Nodes));
                }
            }
        }
        nodes.push(Node {
            plane,
            children: raw.children,
        });
    }

    // 10. Entity string (guaranteed NUL-terminated for C callers)
    let raw_entities = bsp.bytes(Lump::Entities)?;
    let mut entity_text = raw_entities.to_vec();
    if entity_text.last() != Some(&0) {
        entity_text.push(0);
    }

    // 11. Visibility
    let vis_bytes = bsp.bytes(Lump::Visibility)?;
    let visibility = if vis_bytes.is_empty() {
        let row_bytes = (num_clusters + 31) & !31;
        Visibility {
            num_clusters,
            row_bytes,
            vised: false,
            data: vec![0xFF; row_bytes.max(1)],
        }
    } else {
        if vis_bytes.len() < VIS_HEADER_BYTES {
            return Err(LoadError::BadVisibility);
        }
        let vis_clusters = i32::from_le_bytes(vis_bytes[0..4].try_into().unwrap());
        let row_bytes = i32::from_le_bytes(vis_bytes[4..8].try_into().unwrap());
        let (vis_clusters, row_bytes) = usize::try_from(vis_clusters)
            .ok()
            .zip(usize::try_from(row_bytes).ok())
            .ok_or(LoadError::BadVisibility)?;
        let payload = &vis_bytes[VIS_HEADER_BYTES..];
        let needed = vis_clusters
            .checked_mul(row_bytes)
            .ok_or(LoadError::BadVisibility)?;
        if needed > payload.len() {
            return Err(LoadError::BadVisibility);
        }
        let mut data = payload.to_vec();
        if data.is_empty() {
            data.push(0xFF);
        }
        Visibility {
            num_clusters: vis_clusters,
            row_bytes,
            vised: true,
            data,
        }
    };

    // 12. Patches
    let surf_records = bsp.records::<bsp::Surface>(Lump::Surfaces)?;
    let vert_records = bsp.records::<bsp::Vertex>(Lump::Vertices)?;
    let surf_count = surf_records.len();

    if leaf_surfaces.iter().any(|&s| s >= surf_count) {
        return Err(LoadError::BadReference(Lump::LeafSurfaces));
    }
    if submodels
        .iter()
        .skip(1)
        .any(|m| m.surfaces.end > surf_count)
    {
        return Err(LoadError::BadReference(Lump::Models));
    }

    let mut patches = Vec::with_capacity(surf_count);
    let mut oddities = Vec::new();
    let mut first_mixed_quad = None;
    let mut max_patch_planes = 0usize;
    let mut control_points = Vec::new();

    for raw in surf_records.iter() {
        if raw.kind != bsp::Surface::PATCH {
            patches.push(None);
            continue;
        }
        let [w, h] = raw.patch_size;
        let count_i64 = i64::from(w) * i64::from(h);
        if count_i64 > PATCH_VERT_LIMIT as i64 {
            return Err(LoadError::TooManyPatchVerts);
        }
        control_points.clear();
        if w > 0 && h > 0 {
            let count = count_i64 as usize;
            let first = usize::try_from(raw.first_vertex)
                .ok()
                .filter(|&f| {
                    f.checked_add(count)
                        .is_some_and(|end| end <= vert_records.len())
                })
                .ok_or(LoadError::BadReference(Lump::Surfaces))?;
            control_points.reserve(count);
            for offset in 0..count {
                let v = vert_records.get(first + offset).expect("bounds checked");
                control_points.push(Vec3(v.position));
            }
        }
        let shader = usize::try_from(raw.shader)
            .ok()
            .filter(|&s| s < shaders.len())
            .ok_or(LoadError::BadReference(Lump::Surfaces))?;

        let built = PatchMesh::build(w, h, &control_points).map_err(LoadError::Patch)?;
        max_patch_planes = max_patch_planes.max(built.mesh.planes.len());
        oddities.extend(built.oddities);
        if first_mixed_quad.is_none() {
            first_mixed_quad = built.first_mixed_quad;
        }
        patches.push(Some(PatchSlot {
            contents: shaders[shader].contents,
            surface_flags: shaders[shader].surface_flags,
            mesh: built.mesh,
        }));
    }

    Ok(LoadedMap {
        data: MapData {
            planes,
            nodes,
            leaves,
            leaf_brushes,
            leaf_surfaces,
            brush_sides,
            brushes,
            submodels,
            patches,
            visibility,
            entity_text,
            num_areas,
            max_patch_planes,
        },
        oddities,
        first_mixed_quad,
    })
}

fn checked_span((first, count): bsp::Span, lump: Lump) -> Result<Range<usize>, LoadError> {
    let start = usize::try_from(first).map_err(|_| LoadError::BadReference(lump))?;
    let len = usize::try_from(count).map_err(|_| LoadError::BadReference(lump))?;
    let end = start
        .checked_add(len)
        .ok_or(LoadError::BadReference(lump))?;
    Ok(start..end)
}
