//! Loaded models (MD3, MDR, IQM, and inline BSP brush models) and `.skin`
//! material overrides.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use formats::model::{
    IqmMesh, IqmTransform, Md3Frame, MdrFrame, MdrVertex, Model as RigReader, Placement, parse_iqm,
    parse_md3, parse_mdr,
};

use crate::definition::{LONGEST_PATH, Note};
use crate::device::StreamVertex;
use crate::gpu::Gpu;
use crate::host::{Host, LogLevel};
use crate::level::Level;
use crate::library::MaterialLibrary;
use crate::material::catalog::{Catalog, Handle as MaterialHandle};
use crate::material::compile::{AssetFound, AssetQuery, AtlasLayout, FinishSettings, Lighting};
use crate::motion::{TABLE_SIZE, Table};
use crate::rig::Rig;
use crate::tangent::{VertexFrame, picture_axes};
use crate::textures::{TextureStore, UploadSettings};
use crate::vector::{Vec3, dot, plus, square_root, times, unit};

const MAX_MODELS: usize = 1024;
const MAX_SKINS: usize = 1024;
const MAX_SKIN_SURFACES: usize = 32;
const MD3_MAX_LODS: usize = 3;
const MD3_XYZ_SCALE: f32 = 1.0 / 64.0;
const SHADER_MAX_VERTEXES: usize = 1000;
const SHADER_MAX_INDEXES: usize = 6000;

/// One loaded MD3 surface with decoded per-frame vertex positions, normals, and
/// tangent frames ready for streaming.
#[derive(Clone, Debug)]
pub struct Md3RuntimeSurface {
    pub name: Vec<u8>,
    pub shaders: Vec<MaterialHandle>,
    pub sts: Vec<[f32; 2]>,
    pub indices: Vec<u16>,
    pub num_verts: usize,
    /// `num_frames * num_verts` frame-major.
    pub xyz: Vec<Vec3>,
    pub normal: Vec<Vec3>,
    pub tangent: Vec<[f32; 4]>,
}

/// One LOD level of an MD3 model.
#[derive(Clone, Debug)]
pub struct Md3Lod {
    pub frames: Vec<Md3Frame>,
    pub surfaces: Vec<Md3RuntimeSurface>,
}

/// One MDR surface with its resolved default shader and vertex weights.
#[derive(Clone, Debug)]
pub struct MdrRuntimeSurface {
    pub name: Vec<u8>,
    pub shader: MaterialHandle,
    pub indices: Vec<u16>,
    pub verts: Vec<MdrVertex>,
}

/// Loaded MDR skeletal model.
#[derive(Clone, Debug)]
pub struct MdrRuntime {
    pub frames: Vec<MdrFrame>,
    pub lods: Vec<Vec<MdrRuntimeSurface>>,
}

/// Loaded IQM v2 skeletal model with precomputed bind / inverse-bind matrices.
#[derive(Clone, Debug)]
pub struct IqmRuntime {
    pub data: IqmMesh,
    pub bind_mats: Vec<[f32; 12]>,
    pub inv_bind_mats: Vec<[f32; 12]>,
    pub surface_names: Vec<Vec<u8>>,
    pub surface_shaders: Vec<MaterialHandle>,
}

impl IqmRuntime {
    fn from_mesh(mut data: IqmMesh, surface_shaders: Vec<MaterialHandle>) -> Self {
        let num_joints = data.joints.len();
        let mut bind_mats = vec![[0.0f32; 12]; num_joints];
        let mut inv_bind_mats = vec![[0.0f32; 12]; num_joints];
        for i in 0..num_joints {
            data.joints[i].bind.rotate = quat_normalize(data.joints[i].bind.rotate);
            let base = joint_to_matrix(
                data.joints[i].bind.rotate,
                data.joints[i].bind.scale,
                data.joints[i].bind.translate,
            );
            let inv_base = mat34_invert(&base);
            let parent = data.joints[i].parent;
            if parent >= 0 {
                let p = parent as usize;
                bind_mats[i] = mat34_mul(&bind_mats[p], &base);
                inv_bind_mats[i] = mat34_mul(&inv_base, &inv_bind_mats[p]);
            } else {
                bind_mats[i] = base;
                inv_bind_mats[i] = inv_base;
            }
        }
        for pose in &mut data.poses {
            pose.rotate = quat_normalize(pose.rotate);
        }
        let surface_names = data
            .surfaces
            .iter()
            .map(|s| s.name.to_ascii_lowercase())
            .collect();
        Self {
            data,
            bind_mats,
            inv_bind_mats,
            surface_names,
            surface_shaders,
        }
    }

    pub fn bounds(&self, frame: usize) -> [Vec3; 2] {
        if self.data.bounds.is_empty() {
            [[-10.0; 3], [10.0; 3]]
        } else {
            let idx = frame.min(self.data.bounds.len() - 1);
            self.data.bounds[idx]
        }
    }

    pub fn compute_pose_mats(
        &self,
        frame: usize,
        old_frame: usize,
        backlerp: f32,
        host: &impl Host,
    ) -> Vec<[f32; 12]> {
        let n = self.data.num_poses;
        if n == 0 || self.data.num_frames == 0 {
            return Vec::new();
        }
        let f = frame % self.data.num_frames;
        let of = old_frame % self.data.num_frames;
        let mut rel = Vec::with_capacity(n);
        if f == of {
            let start = f * n;
            rel.extend_from_slice(&self.data.poses[start..start + n]);
        } else {
            let lerp = 1.0 - backlerp;
            let p_new = &self.data.poses[f * n..(f + 1) * n];
            let p_old = &self.data.poses[of * n..(of + 1) * n];
            for (old_p, new_p) in p_old.iter().zip(p_new.iter()) {
                rel.push(IqmTransform {
                    translate: plus(
                        times(old_p.translate, backlerp),
                        times(new_p.translate, lerp),
                    ),
                    rotate: quat_slerp(old_p.rotate, new_p.rotate, lerp, host),
                    scale: plus(times(old_p.scale, backlerp), times(new_p.scale, lerp)),
                });
            }
        }

        let mut pose_mats = vec![[0.0f32; 12]; n];
        for i in 0..n {
            let m1 = joint_to_matrix(rel[i].rotate, rel[i].scale, rel[i].translate);
            let parent = self.data.joints[i].parent;
            if parent >= 0 {
                let p = parent as usize;
                let m2 = mat34_mul(&self.bind_mats[p], &m1);
                let m3 = mat34_mul(&m2, &self.inv_bind_mats[i]);
                pose_mats[i] = mat34_mul(&pose_mats[p], &m3);
            } else {
                pose_mats[i] = mat34_mul(&m1, &self.inv_bind_mats[i]);
            }
        }
        pose_mats
    }

    pub fn lerp_tag(
        &self,
        tag_name: &[u8],
        start_frame: i32,
        end_frame: i32,
        frac: f32,
        host: &impl Host,
    ) -> Option<Placement> {
        let joint = self
            .data
            .joints
            .iter()
            .position(|j| j.name.as_slice() == tag_name)?;
        let mat = if self.data.num_poses == 0 || self.data.num_frames == 0 {
            self.bind_mats[joint]
        } else {
            let f0 = usize::try_from(start_frame).unwrap_or(0);
            let f1 = usize::try_from(end_frame).unwrap_or(0);
            let pose = self.compute_pose_mats(f0, f1, frac, host);
            mat34_mul(&pose[joint], &self.bind_mats[joint])
        };
        Some(Placement {
            origin: [mat[3], mat[7], mat[11]],
            axes: [
                [mat[0], mat[4], mat[8]],
                [mat[1], mat[5], mat[9]],
                [mat[2], mat[6], mat[10]],
            ],
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_surface(
        &self,
        surf_idx: usize,
        frame: usize,
        old_frame: usize,
        backlerp: f32,
        host: &impl Host,
        out_verts: &mut Vec<StreamVertex>,
        out_indices: &mut Vec<u16>,
    ) {
        let Some(surf) = self.data.surfaces.get(surf_idx) else {
            return;
        };
        let base = out_verts.len() as u16;
        let pose_mats = if self.data.num_poses > 0 {
            Some(self.compute_pose_mats(frame, old_frame, backlerp, host))
        } else {
            None
        };

        for local_i in 0..surf.num_vertexes {
            let v = surf.first_vertex + local_i;
            let pos = self.data.positions[v];
            let nrm = self.data.normals[v];
            let tan = self.data.tangents[v];
            let st = self.data.texcoords[v];
            let col = self
                .data
                .colors
                .as_ref()
                .map_or([0.0; 4], |c| c[v].map(|b| f32::from(b) / 255.0));

            let (xyz, normal, tangent) = if let Some(ref pm) = pose_mats {
                let idxs = self.data.blend_indexes[v];
                let wts = self.data.blend_weights[v];
                let vm = if wts[0] <= 0.0 {
                    IDENTITY_MAT34
                } else {
                    let mut acc = [0.0f32; 12];
                    for k in 0..4 {
                        let w = wts[k];
                        if w <= 0.0 {
                            break;
                        }
                        let m = &pm[usize::from(idxs[k]).min(pm.len() - 1)];
                        for c in 0..12 {
                            acc[c] += w * m[c];
                        }
                    }
                    acc
                };
                let nm = [
                    vm[5] * vm[10] - vm[6] * vm[9],
                    vm[6] * vm[8] - vm[4] * vm[10],
                    vm[4] * vm[9] - vm[5] * vm[8],
                    vm[2] * vm[9] - vm[1] * vm[10],
                    vm[0] * vm[10] - vm[2] * vm[8],
                    vm[1] * vm[8] - vm[0] * vm[9],
                    vm[1] * vm[6] - vm[2] * vm[5],
                    vm[2] * vm[4] - vm[0] * vm[6],
                    vm[0] * vm[5] - vm[1] * vm[4],
                ];
                let out_pos = [
                    vm[0] * pos[0] + vm[1] * pos[1] + vm[2] * pos[2] + vm[3],
                    vm[4] * pos[0] + vm[5] * pos[1] + vm[6] * pos[2] + vm[7],
                    vm[8] * pos[0] + vm[9] * pos[1] + vm[10] * pos[2] + vm[11],
                ];
                let out_nrm = unit([
                    nm[0] * nrm[0] + nm[1] * nrm[1] + nm[2] * nrm[2],
                    nm[3] * nrm[0] + nm[4] * nrm[1] + nm[5] * nrm[2],
                    nm[6] * nrm[0] + nm[7] * nrm[1] + nm[8] * nrm[2],
                ]);
                let t3 = unit([
                    nm[0] * tan[0] + nm[1] * tan[1] + nm[2] * tan[2],
                    nm[3] * tan[0] + nm[4] * tan[1] + nm[5] * tan[2],
                    nm[6] * tan[0] + nm[7] * tan[1] + nm[8] * tan[2],
                ]);
                (out_pos, out_nrm, [t3[0], t3[1], t3[2], tan[3]])
            } else {
                (pos, nrm, tan)
            };

            out_verts.push(StreamVertex {
                xyz,
                st,
                lightmap: st,
                normal,
                tangent,
                lightdir: normal,
                color: col,
            });
        }

        for tri in
            &self.data.triangles[surf.first_triangle..surf.first_triangle + surf.num_triangles]
        {
            for &idx in tri {
                out_indices.push(base.wrapping_add((idx as usize - surf.first_vertex) as u16));
            }
        }
    }
}

/// Discriminated model payload stored in [`ModelStore`].
pub enum ModelKind {
    Bad,
    Brush(usize),
    Md3 { lods: Vec<Md3Lod>, rig: Option<Rig> },
    Mdr { data: MdrRuntime, rig: Option<Rig> },
    Iqm(Box<IqmRuntime>),
}

pub struct ModelEntry {
    pub name: String,
    pub kind: ModelKind,
}

/// Model registry owned by the renderer (handle 0 is always [`ModelKind::Bad`]).
pub struct ModelStore {
    entries: Vec<ModelEntry>,
}

impl Default for ModelStore {
    fn default() -> Self {
        Self {
            entries: vec![ModelEntry {
                name: String::new(),
                kind: ModelKind::Bad,
            }],
        }
    }
}

impl ModelStore {
    pub fn clear(&mut self) {
        self.entries.truncate(1);
    }

    pub fn get(&self, handle: i32) -> &ModelEntry {
        if handle < 1 || handle as usize >= self.entries.len() {
            &self.entries[0]
        } else {
            &self.entries[handle as usize]
        }
    }

    pub fn get_index(&self, idx: usize) -> Option<&ModelEntry> {
        self.entries.get(idx)
    }

    /// Pre-register inline brush models `*1..*N` after a BSP map loads so
    /// `RE_RegisterModel("*N")` finds them immediately and re-binds cleanly on
    /// map changes.
    pub fn register_brush_models(&mut self, count: usize) {
        for idx in 1..count {
            let name = format!("*{idx}");
            if let Some(existing) = self.entries.iter_mut().skip(1).find(|m| m.name == name) {
                existing.kind = ModelKind::Brush(idx);
            } else if self.entries.len() < MAX_MODELS {
                self.entries.push(ModelEntry {
                    name,
                    kind: ModelKind::Brush(idx),
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register<G: Gpu>(
        &mut self,
        name: &str,
        level: Option<&Level>,
        sin_table: &Table,
        scripts: &MaterialLibrary,
        finish: &FinishSettings,
        atlas: &AtlasLayout,
        catalog: &mut Catalog,
        textures: &mut TextureStore,
        gpu: &mut G,
        max_tex: usize,
        brightness: &crate::brightness::Brightness,
        upload: UploadSettings,
        in_game_video: bool,
        host: &mut impl Host,
    ) -> (i32, Vec<Note>) {
        let mut notes = Vec::new();
        if name.is_empty() {
            host.log(LogLevel::All, "RE_RegisterModel: NULL name\n");
            return (0, notes);
        }
        if name.len() >= LONGEST_PATH {
            host.log(LogLevel::All, "Model name exceeds MAX_QPATH\n");
            return (0, notes);
        }

        // Exact-name cache lookup (matches `strcmp(mod->name, name)` in tr_model.c).
        if let Some((idx, entry)) = self
            .entries
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, m)| m.name == name)
        {
            if matches!(entry.kind, ModelKind::Bad) {
                return (0, notes);
            }
            return (idx as i32, notes);
        }

        // Inline brush model `*N`.
        if let Some(rest) = name.strip_prefix('*')
            && let Ok(bidx) = rest.parse::<usize>()
            && let Some(lvl) = level
            && bidx < lvl.bmodels.len()
        {
            if self.entries.len() >= MAX_MODELS {
                return (0, notes);
            }
            let handle = self.entries.len() as i32;
            self.entries.push(ModelEntry {
                name: String::from(name),
                kind: ModelKind::Brush(bidx),
            });
            return (handle, notes);
        }

        if self.entries.len() >= MAX_MODELS {
            host.log(
                LogLevel::Warning,
                &format!("RE_RegisterModel: R_AllocModel() failed for '{name}'\n"),
            );
            return (0, notes);
        }

        let handle = self.entries.len();
        self.entries.push(ModelEntry {
            name: String::from(name),
            kind: ModelKind::Bad,
        });

        let mut assets = AssetLoader {
            textures,
            gpu,
            max_tex,
            brightness,
            upload,
            in_game_video,
        };

        // Match tr_model.c extension preference: try given ext first, then iqm/mdr/md3.
        const LOADERS: [&str; 3] = ["iqm", "mdr", "md3"];
        let (stem, ext) = split_ext(name);
        let mut tried_loader: Option<usize> = None;
        let mut loaded: Option<ModelKind> = None;

        if let Some(e) = ext
            && let Some(li) = LOADERS.iter().position(|&l| l.eq_ignore_ascii_case(e))
        {
            tried_loader = Some(li);
            loaded = load_by_kind(
                li,
                name,
                sin_table,
                scripts,
                finish,
                atlas,
                catalog,
                &mut assets,
                &mut notes,
                host,
            );
        }

        if loaded.is_none() {
            for (li, ext_str) in LOADERS.iter().enumerate() {
                if tried_loader == Some(li) {
                    continue;
                }
                let alt = format!("{stem}.{ext_str}");
                if let Some(kind) = load_by_kind(
                    li,
                    &alt,
                    sin_table,
                    scripts,
                    finish,
                    atlas,
                    catalog,
                    &mut assets,
                    &mut notes,
                    host,
                ) {
                    if tried_loader.is_some() {
                        host.log(
                            LogLevel::Developer,
                            &format!("WARNING: {name} not present, using {alt} instead\n"),
                        );
                    }
                    loaded = Some(kind);
                    break;
                }
            }
        }

        if let Some(kind) = loaded {
            self.entries[handle].kind = kind;
            (handle as i32, notes)
        } else {
            (0, notes)
        }
    }

    pub fn lerp_tag(
        &self,
        handle: i32,
        start_frame: i32,
        end_frame: i32,
        frac: f32,
        tag_name: &str,
        host: &impl Host,
    ) -> Option<Placement> {
        let entry = self.get(handle);
        match &entry.kind {
            ModelKind::Md3 { rig: Some(rig), .. } | ModelKind::Mdr { rig: Some(rig), .. } => {
                rig.place(tag_name.as_bytes(), [start_frame, end_frame], frac)
            }
            ModelKind::Iqm(iqm) => {
                iqm.lerp_tag(tag_name.as_bytes(), start_frame, end_frame, frac, host)
            }
            _ => None,
        }
    }

    pub fn model_bounds(&self, handle: i32, level: Option<&Level>) -> [Vec3; 2] {
        let entry = self.get(handle);
        match &entry.kind {
            ModelKind::Brush(idx) => level
                .and_then(|l| l.bmodels.get(*idx))
                .map_or([[0.0; 3]; 2], |b| b.bounds),
            ModelKind::Md3 { rig: Some(rig), .. } | ModelKind::Mdr { rig: Some(rig), .. } => {
                rig.bounds()
            }
            ModelKind::Md3 { lods, rig: None } => lods
                .first()
                .and_then(|l| l.frames.first())
                .map_or([[0.0; 3]; 2], |f| f.bounds),
            ModelKind::Mdr { data, rig: None } => {
                data.frames.first().map_or([[0.0; 3]; 2], |f| f.bounds)
            }
            ModelKind::Iqm(iqm) => iqm.data.bounds.first().copied().unwrap_or([[0.0; 3]; 2]),
            ModelKind::Bad => [[0.0; 3]; 2],
        }
    }
}

/// One surface override entry inside a `.skin`.
#[derive(Clone, Debug)]
pub struct SkinSurface {
    pub name: Vec<u8>,
    pub shader: MaterialHandle,
}

#[derive(Clone, Debug)]
pub struct SkinEntry {
    pub name: String,
    pub surfaces: Vec<SkinSurface>,
}

/// Skin registry owned by the renderer (handle 0 is `<default skin>`).
pub struct SkinStore {
    entries: Vec<SkinEntry>,
}

impl Default for SkinStore {
    fn default() -> Self {
        Self {
            entries: vec![SkinEntry {
                name: String::from("<default skin>"),
                surfaces: vec![SkinSurface {
                    name: Vec::new(),
                    shader: MaterialHandle::DEFAULT,
                }],
            }],
        }
    }
}

impl SkinStore {
    pub fn clear(&mut self) {
        self.entries.truncate(1);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register<G: Gpu>(
        &mut self,
        name: &str,
        scripts: &MaterialLibrary,
        finish: &FinishSettings,
        atlas: &AtlasLayout,
        catalog: &mut Catalog,
        textures: &mut TextureStore,
        gpu: &mut G,
        max_tex: usize,
        brightness: &crate::brightness::Brightness,
        upload: UploadSettings,
        in_game_video: bool,
        host: &mut impl Host,
    ) -> (i32, Vec<Note>) {
        let mut notes = Vec::new();
        if name.is_empty() {
            host.log(
                LogLevel::Developer,
                "Empty name passed to RE_RegisterSkin\n",
            );
            return (0, notes);
        }
        if name.len() >= LONGEST_PATH {
            host.log(LogLevel::Developer, "Skin name exceeds MAX_QPATH\n");
            return (0, notes);
        }

        if let Some((idx, entry)) = self
            .entries
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, s)| s.name.eq_ignore_ascii_case(name))
        {
            if entry.surfaces.is_empty() {
                return (0, notes);
            }
            return (idx as i32, notes);
        }

        if self.entries.len() >= MAX_SKINS {
            host.log(
                LogLevel::Warning,
                &format!("WARNING: RE_RegisterSkin( '{name}' ) MAX_SKINS hit\n"),
            );
            return (0, notes);
        }

        let handle = self.entries.len();
        self.entries.push(SkinEntry {
            name: String::from(name),
            surfaces: Vec::new(),
        });

        let mut assets = AssetLoader {
            textures,
            gpu,
            max_tex,
            brightness,
            upload,
            in_game_video,
        };

        // Non-`.skin` name loads as a single shader (matching `strcmp(name + len - 5, ".skin")`).
        if !name.ends_with(".skin") {
            let shader = find_skin_shader(
                name.as_bytes(),
                scripts,
                finish,
                atlas,
                catalog,
                &mut assets,
                &mut notes,
                host,
            );
            self.entries[handle].surfaces.push(SkinSurface {
                name: Vec::new(),
                shader,
            });
            return (handle as i32, notes);
        }

        let Some(bytes) = host.read_file(name) else {
            return (0, notes);
        };

        let mut pos = 0usize;
        let mut total = 0usize;
        let mut parsed = Vec::new();
        while pos < bytes.len() {
            let Some(surf_tok) = comma_parse(&bytes, &mut pos) else {
                break;
            };
            if surf_tok.is_empty() {
                break;
            }
            let surf_lower = surf_tok.to_ascii_lowercase();
            if pos < bytes.len() && bytes[pos] == b',' {
                pos += 1;
            }
            if contains_bytes(&surf_tok, b"tag_") {
                continue;
            }
            let shader_tok = comma_parse(&bytes, &mut pos).unwrap_or_default();
            if parsed.len() < MAX_SKIN_SURFACES {
                // Keep the handle returned by `catalog.find` even when defaulted
                // (empty passes), matching C's `skins/missing.skin` behavior.
                let shader = find_skin_shader(
                    &shader_tok,
                    scripts,
                    finish,
                    atlas,
                    catalog,
                    &mut assets,
                    &mut notes,
                    host,
                );
                parsed.push(SkinSurface {
                    name: surf_lower,
                    shader,
                });
            }
            total += 1;
        }

        if total > MAX_SKIN_SURFACES {
            host.log(
                LogLevel::Warning,
                &format!(
                    "WARNING: Ignoring excess surfaces (found {total}, max is {MAX_SKIN_SURFACES}) in skin '{name}'!\n"
                ),
            );
        }

        if parsed.is_empty() {
            return (0, notes);
        }

        self.entries[handle].surfaces = parsed;
        (handle as i32, notes)
    }

    pub fn lookup_surface(&self, handle: i32, surface_name: &[u8]) -> MaterialHandle {
        if handle < 1 || handle as usize >= self.entries.len() {
            return MaterialHandle::DEFAULT;
        }
        let skin = &self.entries[handle as usize];
        for surf in &skin.surfaces {
            if surf.name.as_slice() == surface_name {
                return surf.shader;
            }
        }
        MaterialHandle::DEFAULT
    }
}

// ---------------------------------------------------------------------------
// Loaders and helpers
// ---------------------------------------------------------------------------

struct AssetLoader<'a, G: Gpu> {
    textures: &'a mut TextureStore,
    gpu: &'a mut G,
    max_tex: usize,
    brightness: &'a crate::brightness::Brightness,
    upload: UploadSettings,
    in_game_video: bool,
}

#[allow(clippy::too_many_arguments)]
fn load_by_kind<G: Gpu>(
    loader: usize,
    path: &str,
    sin_table: &Table,
    scripts: &MaterialLibrary,
    finish: &FinishSettings,
    atlas: &AtlasLayout,
    catalog: &mut Catalog,
    assets: &mut AssetLoader<'_, G>,
    notes: &mut Vec<Note>,
    host: &mut impl Host,
) -> Option<ModelKind> {
    match loader {
        0 => load_iqm(path, scripts, finish, atlas, catalog, assets, notes, host),
        1 => load_mdr(path, scripts, finish, atlas, catalog, assets, notes, host),
        2 => load_md3(
            path, sin_table, scripts, finish, atlas, catalog, assets, notes, host,
        ),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn load_md3<G: Gpu>(
    name: &str,
    sin_table: &Table,
    scripts: &MaterialLibrary,
    finish: &FinishSettings,
    atlas: &AtlasLayout,
    catalog: &mut Catalog,
    assets: &mut AssetLoader<'_, G>,
    notes: &mut Vec<Note>,
    host: &mut impl Host,
) -> Option<ModelKind> {
    let (stem, ext) = split_ext(name);
    let fext = ext.unwrap_or("md3");

    let mut slots: [Option<Md3Lod>; MD3_MAX_LODS] = [None, None, None];
    let mut rig: Option<Rig> = None;
    let mut num_loaded = 0usize;
    let mut last_lod: i32 = MD3_MAX_LODS as i32;

    for lod in (0..MD3_MAX_LODS).rev() {
        let candidate = if lod > 0 {
            format!("{stem}_{lod}.{fext}")
        } else {
            format!("{stem}.{fext}")
        };
        let Some(bytes) = host.read_file(&candidate) else {
            continue;
        };
        let Ok(parsed) = parse_md3(&bytes) else {
            host.log(
                LogLevel::Warning,
                &format!("R_LoadMD3: failed to parse {candidate}\n"),
            );
            last_lod = lod as i32;
            break;
        };
        if (lod == 0 || rig.is_none())
            && let Ok(r) = RigReader::open(&bytes)
        {
            rig = Some(Rig::new(&r));
        }
        let Some(runtime_lod) = build_md3_lod(
            &parsed, name, sin_table, scripts, finish, atlas, catalog, assets, notes, host,
        ) else {
            last_lod = lod as i32;
            break;
        };
        slots[lod] = Some(runtime_lod);
        num_loaded += 1;
        last_lod = lod as i32;
    }

    if num_loaded == 0 {
        return None;
    }

    // Match `R_RegisterMD3`: duplicate coarser loaded LOD into any missing finer slots.
    if last_lod > 0 {
        let mut idx = (last_lod - 1) as usize;
        loop {
            slots[idx] = slots[idx + 1].clone();
            if idx == 0 {
                break;
            }
            idx -= 1;
        }
    }

    // Collect contiguous LODs from 0 up to the highest populated slot.
    let mut lods = Vec::with_capacity(MD3_MAX_LODS);
    for slot in slots {
        if let Some(lod) = slot {
            lods.push(lod);
        } else {
            break;
        }
    }
    if lods.is_empty() {
        return None;
    }
    Some(ModelKind::Md3 { lods, rig })
}

#[allow(clippy::too_many_arguments)]
fn build_md3_lod<G: Gpu>(
    parsed: &formats::model::Md3Mesh,
    mod_name: &str,
    sin_table: &Table,
    scripts: &MaterialLibrary,
    finish: &FinishSettings,
    atlas: &AtlasLayout,
    catalog: &mut Catalog,
    assets: &mut AssetLoader<'_, G>,
    notes: &mut Vec<Note>,
    host: &mut impl Host,
) -> Option<Md3Lod> {
    let num_frames = parsed.frames.len();
    let mut surfaces = Vec::with_capacity(parsed.surfaces.len());

    for surf in &parsed.surfaces {
        if surf.num_verts >= SHADER_MAX_VERTEXES {
            host.log(
                LogLevel::Warning,
                &format!(
                    "R_LoadMD3: {mod_name} has more than {} verts ({}).\n",
                    SHADER_MAX_VERTEXES - 1,
                    surf.num_verts
                ),
            );
            return None;
        }
        if surf.triangles.len() * 3 >= SHADER_MAX_INDEXES {
            host.log(
                LogLevel::Warning,
                &format!(
                    "R_LoadMD3: {mod_name} has more than {} triangles ({}).\n",
                    SHADER_MAX_INDEXES / 3 - 1,
                    surf.triangles.len()
                ),
            );
            return None;
        }

        // Lowercase and strip trailing `_<char>` (q3data crutch in tr_model.c).
        let mut name = surf.name.to_ascii_lowercase();
        if name.len() > 2 && name[name.len() - 2] == b'_' {
            name.truncate(name.len() - 2);
        }

        let mut shaders = Vec::with_capacity(surf.shader_names.len());
        for sname in &surf.shader_names {
            let h = find_model_shader(sname, scripts, finish, atlas, catalog, assets, notes, host);
            shaders.push(h);
        }

        let mut indices = Vec::with_capacity(surf.triangles.len() * 3);
        for &[a, b, c] in &surf.triangles {
            indices.push(a as u16);
            indices.push(b as u16);
            indices.push(c as u16);
        }

        let total = surf.num_verts * num_frames;
        let mut xyz = Vec::with_capacity(total);
        let mut normal = Vec::with_capacity(total);
        let mask = TABLE_SIZE - 1;
        let scale = TABLE_SIZE / 256;

        for v in &surf.verts {
            xyz.push([
                f32::from(v.xyz[0]) * MD3_XYZ_SCALE,
                f32::from(v.xyz[1]) * MD3_XYZ_SCALE,
                f32::from(v.xyz[2]) * MD3_XYZ_SCALE,
            ]);
            let lat = ((usize::from(v.normal) >> 8) & 0xff) * scale;
            let lng = (usize::from(v.normal) & 0xff) * scale;
            normal.push([
                sin_table[(lat + TABLE_SIZE / 4) & mask] * sin_table[lng & mask],
                sin_table[lat & mask] * sin_table[lng & mask],
                sin_table[(lng + TABLE_SIZE / 4) & mask],
            ]);
        }

        // Compute per-frame tangent space (matching tr_model.c:R_LoadMD3).
        let mut sdirs = vec![[0.0f32; 3]; total];
        let mut tdirs = vec![[0.0f32; 3]; total];
        for f in 0..num_frames {
            let base = f * surf.num_verts;
            for &[a, b, c] in &surf.triangles {
                let (i0, i1, i2) = (base + a as usize, base + b as usize, base + c as usize);
                let (sdir, tdir) = picture_axes(
                    [xyz[i0], xyz[i1], xyz[i2]],
                    [
                        surf.sts[a as usize],
                        surf.sts[b as usize],
                        surf.sts[c as usize],
                    ],
                );
                for idx in [i0, i1, i2] {
                    sdirs[idx] = plus(sdirs[idx], sdir);
                    tdirs[idx] = plus(tdirs[idx], tdir);
                }
            }
        }
        let mut tangent = Vec::with_capacity(total);
        for j in 0..total {
            let frame = VertexFrame::at(normal[j], unit(sdirs[j]), unit(tdirs[j]));
            tangent.push([
                frame.tangent[0],
                frame.tangent[1],
                frame.tangent[2],
                frame.handedness,
            ]);
        }

        surfaces.push(Md3RuntimeSurface {
            name,
            shaders,
            sts: surf.sts.clone(),
            indices,
            num_verts: surf.num_verts,
            xyz,
            normal,
            tangent,
        });
    }

    Some(Md3Lod {
        frames: parsed.frames.clone(),
        surfaces,
    })
}

#[allow(clippy::too_many_arguments)]
fn load_mdr<G: Gpu>(
    name: &str,
    scripts: &MaterialLibrary,
    finish: &FinishSettings,
    atlas: &AtlasLayout,
    catalog: &mut Catalog,
    assets: &mut AssetLoader<'_, G>,
    notes: &mut Vec<Note>,
    host: &mut impl Host,
) -> Option<ModelKind> {
    let bytes = host.read_file(name)?;
    let parsed = match parse_mdr(&bytes) {
        Ok(m) => m,
        Err(_) => {
            host.log(
                LogLevel::Warning,
                &format!("R_RegisterMDR: couldn't load mdr file {name}\n"),
            );
            return None;
        }
    };
    let rig = RigReader::open(&bytes).ok().map(|r| Rig::new(&r));
    let mut lods = Vec::with_capacity(parsed.lods.len());
    for lod in parsed.lods {
        let mut surfaces = Vec::with_capacity(lod.len());
        for s in lod {
            if s.verts.len() >= SHADER_MAX_VERTEXES || s.triangles.len() * 3 >= SHADER_MAX_INDEXES {
                return None;
            }
            let shader = find_model_shader(
                &s.shader_name,
                scripts,
                finish,
                atlas,
                catalog,
                assets,
                notes,
                host,
            );
            let mut indices = Vec::with_capacity(s.triangles.len() * 3);
            for &[a, b, c] in &s.triangles {
                indices.push(a as u16);
                indices.push(b as u16);
                indices.push(c as u16);
            }
            surfaces.push(MdrRuntimeSurface {
                name: s.name.to_ascii_lowercase(),
                shader,
                indices,
                verts: s.verts,
            });
        }
        lods.push(surfaces);
    }
    Some(ModelKind::Mdr {
        data: MdrRuntime {
            frames: parsed.frames,
            lods,
        },
        rig,
    })
}

#[allow(clippy::too_many_arguments)]
fn load_iqm<G: Gpu>(
    name: &str,
    scripts: &MaterialLibrary,
    finish: &FinishSettings,
    atlas: &AtlasLayout,
    catalog: &mut Catalog,
    assets: &mut AssetLoader<'_, G>,
    notes: &mut Vec<Note>,
    host: &mut impl Host,
) -> Option<ModelKind> {
    let bytes = host.read_file(name)?;
    let parsed = match parse_iqm(&bytes) {
        Ok(m) => m,
        Err(_) => {
            host.log(
                LogLevel::Warning,
                &format!("R_RegisterIQM: couldn't load iqm file {name}\n"),
            );
            return None;
        }
    };
    let mut shaders = Vec::with_capacity(parsed.surfaces.len());
    for s in &parsed.surfaces {
        if s.num_vertexes >= SHADER_MAX_VERTEXES || s.num_triangles * 3 >= SHADER_MAX_INDEXES {
            return None;
        }
        let h = find_model_shader(
            &s.material,
            scripts,
            finish,
            atlas,
            catalog,
            assets,
            notes,
            host,
        );
        shaders.push(h);
    }
    Some(ModelKind::Iqm(Box::new(IqmRuntime::from_mesh(
        parsed, shaders,
    ))))
}

#[allow(clippy::too_many_arguments)]
fn find_model_shader<G: Gpu>(
    name: &[u8],
    scripts: &MaterialLibrary,
    finish: &FinishSettings,
    atlas: &AtlasLayout,
    catalog: &mut Catalog,
    assets: &mut AssetLoader<'_, G>,
    notes: &mut Vec<Note>,
    host: &mut impl Host,
) -> MaterialHandle {
    let mut lookup = |q: AssetQuery<'_>| -> Option<AssetFound> {
        crate::renderer::resolve_asset(
            q,
            assets.textures,
            assets.gpu,
            assets.max_tex,
            assets.brightness,
            assets.upload,
            assets.in_game_video,
            host,
        )
    };
    match catalog.find(
        name,
        Lighting::None.to_raw(),
        true,
        scripts,
        finish,
        atlas,
        &mut lookup,
    ) {
        Ok(out) => {
            notes.extend(out.notes);
            if catalog.entry(out.handle).defaulted {
                MaterialHandle::DEFAULT
            } else {
                out.handle
            }
        }
        Err(fatal) => {
            notes.extend(fatal.notes);
            MaterialHandle::DEFAULT
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn find_skin_shader<G: Gpu>(
    name: &[u8],
    scripts: &MaterialLibrary,
    finish: &FinishSettings,
    atlas: &AtlasLayout,
    catalog: &mut Catalog,
    assets: &mut AssetLoader<'_, G>,
    notes: &mut Vec<Note>,
    host: &mut impl Host,
) -> MaterialHandle {
    let mut lookup = |q: AssetQuery<'_>| -> Option<AssetFound> {
        crate::renderer::resolve_asset(
            q,
            assets.textures,
            assets.gpu,
            assets.max_tex,
            assets.brightness,
            assets.upload,
            assets.in_game_video,
            host,
        )
    };
    match catalog.find(
        name,
        Lighting::None.to_raw(),
        true,
        scripts,
        finish,
        atlas,
        &mut lookup,
    ) {
        Ok(out) => {
            notes.extend(out.notes);
            out.handle
        }
        Err(fatal) => {
            notes.extend(fatal.notes);
            MaterialHandle::DEFAULT
        }
    }
}

fn split_ext(path: &str) -> (&str, Option<&str>) {
    let last_slash = path.rfind(['/', '\\']);
    let dot = path.rfind('.');
    if let Some(d) = dot
        && last_slash.is_none_or(|s| d > s)
    {
        (&path[..d], Some(&path[d + 1..]))
    } else {
        (path, None)
    }
}

/// Comma-delimited parser matching Q3's `CommaParse` (stops at comma, whitespace,
/// or control characters; skips leading `<= ' '`).
fn comma_parse(bytes: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    while *pos < bytes.len() && bytes[*pos] <= b' ' {
        *pos += 1;
    }
    if *pos >= bytes.len() {
        return None;
    }
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos] > b' ' && bytes[*pos] != b',' {
        *pos += 1;
    }
    Some(bytes[start..*pos].to_vec())
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

const IDENTITY_MAT34: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

fn mat34_mul(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    [
        a[0] * b[0] + a[1] * b[4] + a[2] * b[8],
        a[0] * b[1] + a[1] * b[5] + a[2] * b[9],
        a[0] * b[2] + a[1] * b[6] + a[2] * b[10],
        a[0] * b[3] + a[1] * b[7] + a[2] * b[11] + a[3],
        a[4] * b[0] + a[5] * b[4] + a[6] * b[8],
        a[4] * b[1] + a[5] * b[5] + a[6] * b[9],
        a[4] * b[2] + a[5] * b[6] + a[6] * b[10],
        a[4] * b[3] + a[5] * b[7] + a[6] * b[11] + a[7],
        a[8] * b[0] + a[9] * b[4] + a[10] * b[8],
        a[8] * b[1] + a[9] * b[5] + a[10] * b[9],
        a[8] * b[2] + a[9] * b[6] + a[10] * b[10],
        a[8] * b[3] + a[9] * b[7] + a[10] * b[11] + a[11],
    ]
}

fn joint_to_matrix(rot: [f32; 4], scale: Vec3, trans: Vec3) -> [f32; 12] {
    let xx = 2.0 * rot[0] * rot[0];
    let yy = 2.0 * rot[1] * rot[1];
    let zz = 2.0 * rot[2] * rot[2];
    let xy = 2.0 * rot[0] * rot[1];
    let xz = 2.0 * rot[0] * rot[2];
    let yz = 2.0 * rot[1] * rot[2];
    let wx = 2.0 * rot[3] * rot[0];
    let wy = 2.0 * rot[3] * rot[1];
    let wz = 2.0 * rot[3] * rot[2];
    [
        scale[0] * (1.0 - (yy + zz)),
        scale[0] * (xy - wz),
        scale[0] * (xz + wy),
        trans[0],
        scale[1] * (xy + wz),
        scale[1] * (1.0 - (xx + zz)),
        scale[1] * (yz - wx),
        trans[1],
        scale[2] * (xz - wy),
        scale[2] * (yz + wx),
        scale[2] * (1.0 - (xx + yy)),
        trans[2],
    ]
}

fn mat34_invert(m: &[f32; 12]) -> [f32; 12] {
    let mut r0 = [m[0], m[4], m[8]];
    let mut r1 = [m[1], m[5], m[9]];
    let mut r2 = [m[2], m[6], m[10]];
    for row in [&mut r0, &mut r1, &mut r2] {
        let len_sq = dot(*row, *row);
        if len_sq != 0.0 {
            *row = times(*row, 1.0 / len_sq);
        }
    }
    let t = [m[3], m[7], m[11]];
    [
        r0[0],
        r0[1],
        r0[2],
        -dot(r0, t),
        r1[0],
        r1[1],
        r1[2],
        -dot(r1, t),
        r2[0],
        r2[1],
        r2[2],
        -dot(r2, t),
    ]
}

fn quat_normalize(q: [f32; 4]) -> [f32; 4] {
    let len_sq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if len_sq > 0.0 {
        let inv = 1.0 / square_root(len_sq);
        [q[0] * inv, q[1] * inv, q[2] * inv, q[3] * inv]
    } else {
        [0.0, 0.0, 0.0, -1.0]
    }
}

fn quat_slerp(from: [f32; 4], to_in: [f32; 4], fraction: f32, host: &impl Host) -> [f32; 4] {
    let mut cos_a =
        from[0] * to_in[0] + from[1] * to_in[1] + from[2] * to_in[2] + from[3] * to_in[3];
    let to = if cos_a < 0.0 {
        cos_a = -cos_a;
        [-to_in[0], -to_in[1], -to_in[2], -to_in[3]]
    } else {
        to_in
    };
    let (back, fwd) = if cos_a < 0.999_999 {
        let angle = host.acos(f64::from(cos_a));
        let sin_a = host.sin(angle);
        (
            (host.sin((1.0 - f64::from(fraction)) * angle) / sin_a) as f32,
            (host.sin(f64::from(fraction) * angle) / sin_a) as f32,
        )
    } else {
        (1.0 - fraction, fraction)
    };
    [
        from[0] * back + to[0] * fwd,
        from[1] * back + to[1] * fwd,
        from[2] * back + to[2] * fwd,
        from[3] * back + to[3] * fwd,
    ]
}
