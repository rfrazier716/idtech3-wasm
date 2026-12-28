//! Top-level Rust WebGL2 renderer session.
//!
//! Owns GPU state ([`Device`]), uploaded textures ([`TextureStore`]), shader
//! scripts and compiled materials ([`MaterialLibrary`], [`Catalog`]), font
//! cache ([`TypefaceCache`]), wave/fog tables, 2D batcher, and pending
//! screenshot execution.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::brightness::{Brightness, Gamma};
use crate::decal::{Projection, Room};
use crate::definition::{LONGEST_PATH, Note, Settings as ParseSettings};
use crate::device::{CullState, Device, PipelineState, StreamVertex, identity_mat4, ortho_mat4};
use crate::gpu::{ClearMask, Gpu};
use crate::host::{Host, LogLevel, RenderFault};
use crate::level::{Level, LevelLoadOpts};
use crate::library::{MaterialLibrary, ScriptFault, ScriptSet};
use crate::light::Light;
use crate::material::catalog::{Catalog, Handle as MaterialHandle};
use crate::material::compile::{
    AssetFound, AssetQuery, AtlasLayout, FinishSettings, Pass, PassProgram, TextureSlot,
};
use crate::material::{Alpha, Color, Mapping, Motion as StageMotion, Wave, WaveShape};
use crate::models::{ModelStore, SkinStore};
use crate::motion::{Motion, TABLE_SIZE, Table, Wave as MotionWave};
use crate::noise::Noise;
use crate::programs::{
    AGEN_PORTAL, AGEN_SPECULAR, CGEN_LIGHTING_DIFFUSE, GenericKey, TCGEN_ENVIRONMENT,
    TCGEN_LIGHTMAP, TCGEN_TEXTURE, TCGEN_VECTOR,
};
use crate::scene3d::{
    SceneBuffer, SceneDef, SceneEntity, SceneLight, ScenePoly, ScenePolyVert, poly_fog_index,
    render_scene, sample_light_for_point,
};
use crate::textures::{FOG_TABLE_LEN, FilterMode, TextureStore, UploadSettings, build_fog_table};
use crate::typeface::{FontData, TypefaceCache};
use crate::vector::Vec3;

const SHADER_FILE_LIMIT: usize = 4096;
const BATCH_VERT_LIMIT: usize = 4000;
const BATCH_INDEX_LIMIT: usize = 24_000;

/// Renderer configuration synchronized from engine cvars.
#[derive(Clone, Debug)]
pub struct RenderConfig {
    pub vid_width: i32,
    pub vid_height: i32,
    pub device_supports_gamma: bool,
    pub overbright_bits: i32,
    pub map_overbright_bits: i32,
    pub gamma: f32,
    pub intensity: f32,
    pub picmip: i32,
    pub round_images_down: bool,
    pub color_mip_levels: bool,
    pub texture_mode: String,
    pub max_anisotropy: i32,
    pub detail_textures: bool,
    pub vertex_light: bool,
    pub ui_fullscreen: bool,
    pub normal_mapping: bool,
    pub specular_mapping: bool,
    pub deluxe_mapping: bool,
    pub merge_lightmaps: bool,
    pub sunlight_mode: bool,
    pub print_shaders: bool,
    pub gen_normal_maps: bool,
    pub clear: bool,
    pub finish: bool,
    pub offset_factor: f32,
    pub offset_units: f32,
    pub screenshot_jpeg_quality: i32,
    pub avi_motion_jpeg_quality: i32,
    pub in_game_video: bool,
    pub subdivisions: f32,
    pub lod_curve_error: f32,
    pub lod_bias: i32,
    pub lod_scale: f32,
    pub znear: f32,
    pub zproj: f32,
    pub fastsky: bool,
    pub draw_sun: bool,
    pub dynamic_light: bool,
    pub dlight_backs: bool,
    pub face_plane_cull: bool,
    pub draw_world: bool,
    pub draw_entities: bool,
    pub no_curves: bool,
    pub lightmap_only: i32,
    pub portal_only: bool,
    pub no_portals: bool,
    pub no_cull: bool,
    pub no_vis: bool,
    pub lock_pvs: bool,
    pub ambient_scale: f32,
    pub directed_scale: f32,
    pub rail_width: f32,
    pub rail_core_width: f32,
    pub rail_segment_length: f32,
    pub shadows: i32,
    pub fullbright: bool,
    pub single_shader: bool,
    pub greyscale: f32,
    pub base_normal_x: f32,
    pub base_normal_y: f32,
    pub base_parallax: f32,
    pub base_specular: f32,
    pub base_gloss: f32,
    pub pbr: bool,
    pub parallax_mapping: bool,
    pub marks_on_triangle_meshes: bool,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            vid_width: 640,
            vid_height: 480,
            device_supports_gamma: false,
            overbright_bits: 1,
            map_overbright_bits: 2,
            gamma: 1.0,
            intensity: 1.0,
            picmip: 1,
            round_images_down: true,
            color_mip_levels: false,
            texture_mode: String::from("GL_LINEAR_MIPMAP_LINEAR"),
            max_anisotropy: 0,
            detail_textures: true,
            vertex_light: false,
            ui_fullscreen: false,
            normal_mapping: true,
            specular_mapping: true,
            deluxe_mapping: true,
            merge_lightmaps: true,
            sunlight_mode: true,
            print_shaders: false,
            gen_normal_maps: false,
            clear: false,
            finish: false,
            offset_factor: -1.0,
            offset_units: -2.0,
            screenshot_jpeg_quality: 90,
            avi_motion_jpeg_quality: 90,
            in_game_video: true,
            subdivisions: 4.0,
            lod_curve_error: 250.0,
            lod_bias: 0,
            lod_scale: 5.0,
            znear: 4.0,
            zproj: 64.0,
            fastsky: false,
            draw_sun: false,
            dynamic_light: true,
            dlight_backs: true,
            face_plane_cull: true,
            draw_world: true,
            draw_entities: true,
            no_curves: false,
            lightmap_only: 0,
            portal_only: false,
            no_portals: false,
            no_cull: false,
            no_vis: false,
            lock_pvs: false,
            ambient_scale: 0.6,
            directed_scale: 1.0,
            rail_width: 16.0,
            rail_core_width: 6.0,
            rail_segment_length: 32.0,
            shadows: 1,
            fullbright: false,
            single_shader: false,
            greyscale: 0.0,
            base_normal_x: 1.0,
            base_normal_y: 1.0,
            base_parallax: 0.05,
            base_specular: 0.04,
            base_gloss: 0.3,
            pbr: false,
            parallax_mapping: false,
            marks_on_triangle_meshes: false,
        }
    }
}

/// Precomputed 1024-entry wave function tables matching Q3's `tr.*Table`.
pub struct WaveTables {
    pub sin: Table,
    pub square: Table,
    pub triangle: Table,
    pub sawtooth: Table,
    pub inverse_sawtooth: Table,
}

impl WaveTables {
    pub fn build(host: &impl Host) -> Self {
        let sin = core::array::from_fn(|i| {
            let deg = i as f64 * 360.0 / (TABLE_SIZE - 1) as f64;
            host.sin(deg * core::f64::consts::PI / 180.0) as f32
        });
        let square = core::array::from_fn(|i| if i < TABLE_SIZE / 2 { 1.0 } else { -1.0 });
        let sawtooth = core::array::from_fn(|i| i as f32 / TABLE_SIZE as f32);
        let inverse_sawtooth = core::array::from_fn(|i| 1.0 - sawtooth[i]);
        let mut triangle = [0.0f32; TABLE_SIZE];
        let quarter = TABLE_SIZE / 4;
        let half = TABLE_SIZE / 2;
        for (i, slot) in triangle.iter_mut().enumerate().take(quarter) {
            *slot = i as f32 / quarter as f32;
        }
        for i in quarter..half {
            triangle[i] = 1.0 - triangle[i - quarter];
        }
        for i in half..TABLE_SIZE {
            triangle[i] = -triangle[i - half];
        }
        Self {
            sin,
            square,
            triangle,
            sawtooth,
            inverse_sawtooth,
        }
    }

    pub fn for_shape(&self, shape: WaveShape) -> Option<&Table> {
        match shape {
            WaveShape::Sine => Some(&self.sin),
            WaveShape::Square => Some(&self.square),
            WaveShape::Triangle => Some(&self.triangle),
            WaveShape::Sawtooth => Some(&self.sawtooth),
            WaveShape::InverseSawtooth => Some(&self.inverse_sawtooth),
            WaveShape::Noise => None,
        }
    }
}

#[derive(Clone, Debug)]
struct PendingScreenshot {
    path: String,
    jpeg: bool,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// Decaled fragments returned from [`Renderer::mark_fragments`].
pub struct MarkOutput {
    pub points: Vec<Vec3>,
    pub fragments: Vec<(i32, i32)>,
}

/// Complete WebGL2 renderer instance owned behind the `refexport_t` seam.
pub struct Renderer<G: Gpu> {
    pub device: Device<G>,
    pub config: RenderConfig,
    pub textures: TextureStore,
    pub scripts: MaterialLibrary,
    pub catalog: Catalog,
    pub brightness: Brightness,
    pub waves: WaveTables,
    pub noise: Noise,
    pub fog_table: [f32; FOG_TABLE_LEN],
    pub fonts: TypefaceCache,
    pub atlas: AtlasLayout,
    pub(crate) level: Option<Level>,
    pub(crate) scene: SceneBuffer,
    external_vis: Option<Vec<u8>>,
    pub(crate) models: ModelStore,
    pub(crate) skins: SkinStore,
    /// Lighting last worked out for each entity slot, kept across frames and
    /// scenes. Sprites, beams and rails never light themselves, so a
    /// `rgbGen lightingDiffuse` stage on one shows what the last lit model in
    /// the same slot left behind: the C build reads the stale
    /// `backEndData->entities[i]` there, and the pictures depend on it.
    pub(crate) slot_lighting: Vec<(Light, Vec3)>,

    overbright_bits: i32,
    identity_light: f32,
    frame_count: u32,
    in_2d: bool,
    color_2d: [f32; 4],
    scene_time_ms: i32,
    scene_time: f64,

    batch_shader: Option<MaterialHandle>,
    batch_verts: Vec<StreamVertex>,
    batch_indices: Vec<u16>,

    pending_screenshot: Option<PendingScreenshot>,
    last_shot_tga: i32,
    last_shot_jpg: i32,
}

impl<G: Gpu> Renderer<G> {
    /// Initialize GPU defaults, built-in textures, shader scripts, and catalog.
    pub fn open(gpu: G, config: RenderConfig, host: &mut impl Host) -> Result<Self, RenderFault> {
        Self::open_with_noise(gpu, config, host, None)
    }

    /// Open with a noise field carried over from a previous
    /// renderer in the same engine run. The product redraws
    /// the table at every renderer open, and CL_FlushMemory
    /// shuts the renderer down on each map load, so the
    /// table in force is the 512 rand() draws at the latest
    /// map-load reopen. A host reopening only to pick up
    /// late-arriving shader scripts passes the old table
    /// here instead of drawing a new one from a stream
    /// position the product never had.
    pub fn open_with_noise(
        gpu: G,
        config: RenderConfig,
        host: &mut impl Host,
        carried_noise: Option<Noise>,
    ) -> Result<Self, RenderFault> {
        let mut device = Device::open(gpu, config.offset_factor, config.offset_units);
        let waves = WaveTables::build(host);
        let noise = match carried_noise {
            Some(noise) => noise,
            None => {
                let draws: [i32; 512] = core::array::from_fn(|_| host.rand_next());
                Noise::new(&draws, host.rand_max())
            }
        };
        let fog_table = build_fog_table(host);

        let overbright_bits = compute_overbright_bits(&config);
        let identity_light = 1.0f32 / (1 << overbright_bits) as f32;
        let identity_light_byte = (255.0 * identity_light) as u8;

        let gamma = config.gamma.clamp(0.5, 3.0);
        let intensity = config.intensity.max(1.0);
        let brightness = Brightness::new(gamma, intensity, |b, e| host.pow(b, e));
        if config.device_supports_gamma {
            host.set_gamma_ramp(brightness.ramp());
        }

        let upload = upload_settings(&config);
        let max_tex = device.limits.max_texture_size as usize;
        let mut textures = TextureStore::open(
            &mut device.gpu,
            max_tex,
            &brightness,
            upload,
            identity_light_byte,
            &fog_table,
            host,
        );
        device.forget_unit_zero();

        let scripts = load_shader_scripts(host)?;
        let finish = finish_settings(&config);
        let atlas = AtlasLayout::default();

        let (catalog, notes) = Catalog::open(&scripts, &finish, &atlas, |query| {
            resolve_asset(
                query,
                &mut textures,
                &mut device.gpu,
                max_tex,
                &brightness,
                upload,
                config.in_game_video,
                host,
            )
        })
        .map_err(|fatal| {
            emit_notes(host, &fatal.notes);
            RenderFault::fatal_error(String::from_utf8_lossy(&fatal.message))
        })?;
        device.forget_unit_zero();
        emit_notes(host, &notes);

        Ok(Self {
            device,
            config,
            textures,
            scripts,
            catalog,
            brightness,
            waves,
            noise,
            fog_table,
            fonts: TypefaceCache::default(),
            atlas,
            level: None,
            scene: SceneBuffer::default(),
            external_vis: None,
            models: ModelStore::default(),
            skins: SkinStore::default(),
            slot_lighting: Vec::new(),
            overbright_bits,
            identity_light,
            frame_count: 0,
            in_2d: false,
            color_2d: [1.0, 1.0, 1.0, 1.0],
            scene_time_ms: 0,
            scene_time: 0.0,
            batch_shader: None,
            batch_verts: Vec::with_capacity(256),
            batch_indices: Vec::with_capacity(384),
            pending_screenshot: None,
            last_shot_tga: -1,
            last_shot_jpg: -1,
        })
    }

    pub fn shutdown(&mut self) {
        self.batch_verts.clear();
        self.batch_indices.clear();
        self.batch_shader = None;
        self.level = None;
        self.scene.clear();
        self.external_vis = None;
        self.models.clear();
        self.skins.clear();
        self.textures.release(&mut self.device.gpu);
        self.fonts.clear();
        self.device.shutdown();
    }

    pub fn load_world(&mut self, name: &str, host: &mut impl Host) -> Result<(), RenderFault> {
        self.flush_2d_batch(host);
        let bytes = host
            .read_file(name)
            .ok_or_else(|| RenderFault::drop_error(format!("RE_LoadWorldMap: {name} not found")))?;
        let opts = LevelLoadOpts {
            overbright_bits: self.overbright_bits,
            map_overbright_bits: self.config.map_overbright_bits,
            merge_lightmaps: self.config.merge_lightmaps,
            vertex_light: self.config.vertex_light,
            fullbright: self.config.fullbright,
            single_shader: self.config.single_shader,
            lightmap_mode: self.config.lightmap_only,
            subdivisions: self.config.subdivisions,
            max_texture_size: self.device.limits.max_texture_size as usize,
        };
        let finish = finish_settings(&self.config);
        let upload = upload_settings(&self.config);
        let (level, atlas, notes) = Level::load_map(
            name,
            &bytes,
            self.external_vis.as_deref(),
            opts,
            &finish,
            self.config.in_game_video,
            upload,
            &self.brightness,
            &self.waves.sin,
            &self.scripts,
            &mut self.catalog,
            &mut self.textures,
            &mut self.device.gpu,
            host,
        )?;
        self.device.forget_all_textures();
        emit_notes(host, &notes);
        self.atlas = atlas;
        self.models.register_brush_models(level.bmodels.len());
        self.level = Some(level);
        self.scene.has_areamask = false;
        Ok(())
    }

    pub fn set_world_vis_data(&mut self, vis: Option<&[u8]>) {
        self.external_vis = vis.map(|v| v.to_vec());
    }

    pub fn end_registration(&mut self) {
        self.device.forget_all_textures();
    }

    pub fn clear_scene(&mut self) {
        self.scene.clear();
    }

    pub fn add_ref_entity(&mut self, entity: SceneEntity, host: &mut impl Host) {
        if self.scene.entities.len() >= 1023 {
            host.log(
                LogLevel::Developer,
                "RE_AddRefEntityToScene: Dropping refEntity, reached MAX_REFENTITIES\n",
            );
            return;
        }
        if entity.origin.iter().any(|c| c.is_nan()) {
            return;
        }
        self.scene.entities.push(entity);
    }

    pub fn add_poly(&mut self, h_shader: i32, verts: &[ScenePolyVert], host: &mut impl Host) {
        if verts.len() < 3 {
            return;
        }
        let (handle, note) = self.catalog.checked_handle(h_shader);
        if let Some(note) = note {
            emit_note(host, &note);
        }
        let fog_index = poly_fog_index(self.level.as_ref(), verts);
        self.scene.polys.push(ScenePoly {
            shader: handle,
            fog_index,
            verts: verts.to_vec(),
        });
    }

    pub fn add_light(&mut self, origin: Vec3, radius: f32, color: Vec3, additive: bool) {
        if radius <= 0.0 || self.scene.lights.len() >= 32 {
            return;
        }
        self.scene.lights.push(SceneLight {
            origin,
            color,
            radius,
            additive,
        });
    }

    pub fn light_for_point(&self, point: Vec3) -> Option<Light> {
        sample_light_for_point(
            self.level.as_ref(),
            point,
            self.config.ambient_scale,
            self.config.directed_scale,
        )
    }

    pub fn render_scene(
        &mut self,
        scene: &SceneDef,
        host: &mut impl Host,
    ) -> Result<(), RenderFault> {
        self.flush_2d_batch(host);
        if self.level.is_none() && (scene.rdflags & crate::scene3d::RDF_NOWORLDMODEL) == 0 {
            return Err(RenderFault::drop_error("R_RenderScene: NULL worldmodel"));
        }
        host.mark("idt3:scene-submit");
        render_scene(self, scene, host);
        host.mark("idt3:scene-done");
        self.scene.clear();
        Ok(())
    }

    pub fn mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        max_points: usize,
        max_fragments: usize,
    ) -> Option<MarkOutput> {
        let marked = self.level.as_mut()?.marked.as_mut()?;
        let proj = Projection::new(points, projection)?;
        let pieces = marked.project(
            &proj,
            self.config.marks_on_triangle_meshes,
            Room {
                points: max_points,
                pieces: max_fragments,
            },
        );
        let points = pieces.points().to_vec();
        let fragments: Vec<(i32, i32)> = pieces
            .ranges()
            .map(|r| (r.start as i32, (r.end - r.start) as i32))
            .collect();
        Some(MarkOutput { points, fragments })
    }

    pub fn get_entity_token(&mut self) -> Option<Vec<u8>> {
        self.level.as_mut()?.next_entity_token()
    }

    pub fn register_model(&mut self, name: &str, host: &mut impl Host) -> i32 {
        self.flush_2d_batch(host);
        let finish = finish_settings(&self.config);
        let upload = upload_settings(&self.config);
        let max_tex = self.device.limits.max_texture_size as usize;
        let (handle, notes) = self.models.register(
            name,
            self.level.as_ref(),
            &self.waves.sin,
            &self.scripts,
            &finish,
            &self.atlas,
            &mut self.catalog,
            &mut self.textures,
            &mut self.device.gpu,
            max_tex,
            &self.brightness,
            upload,
            self.config.in_game_video,
            host,
        );
        self.device.forget_unit_zero();
        emit_notes(host, &notes);
        handle
    }

    pub fn register_skin(&mut self, name: &str, host: &mut impl Host) -> i32 {
        self.flush_2d_batch(host);
        let finish = finish_settings(&self.config);
        let upload = upload_settings(&self.config);
        let max_tex = self.device.limits.max_texture_size as usize;
        let (handle, notes) = self.skins.register(
            name,
            &self.scripts,
            &finish,
            &self.atlas,
            &mut self.catalog,
            &mut self.textures,
            &mut self.device.gpu,
            max_tex,
            &self.brightness,
            upload,
            self.config.in_game_video,
            host,
        );
        self.device.forget_unit_zero();
        emit_notes(host, &notes);
        handle
    }

    pub fn lerp_tag(
        &self,
        handle: i32,
        start_frame: i32,
        end_frame: i32,
        frac: f32,
        tag_name: &str,
        host: &impl Host,
    ) -> Option<formats::model::Placement> {
        self.models
            .lerp_tag(handle, start_frame, end_frame, frac, tag_name, host)
    }

    pub fn model_bounds(&self, handle: i32) -> [Vec3; 2] {
        self.models.model_bounds(handle, self.level.as_ref())
    }

    pub(crate) fn identity_light(&self) -> f32 {
        self.identity_light
    }

    pub(crate) fn leave_2d(&mut self) {
        self.in_2d = false;
    }

    pub fn overbright_bits(&self) -> i32 {
        self.overbright_bits
    }

    pub fn sync_runtime_config(&mut self, updated: RenderConfig, host: &mut impl Host) {
        let gamma_changed = (updated.gamma - self.config.gamma).abs() > 1e-5
            || (updated.intensity - self.config.intensity).abs() > 1e-5;
        let texmode_changed = !updated
            .texture_mode
            .eq_ignore_ascii_case(&self.config.texture_mode);
        let offset_changed = (updated.offset_factor - self.config.offset_factor).abs() > 1e-5
            || (updated.offset_units - self.config.offset_units).abs() > 1e-5;

        self.config = updated;

        if gamma_changed {
            let gamma = self.config.gamma.clamp(0.5, 3.0);
            let intensity = self.config.intensity.max(1.0);
            self.brightness = Brightness::new(gamma, intensity, |b, e| host.pow(b, e));
            if self.config.device_supports_gamma {
                host.set_gamma_ramp(self.brightness.ramp());
            }
        }
        if texmode_changed {
            if let Some(mode) = FilterMode::parse(&self.config.texture_mode) {
                self.textures.set_filter_mode(&mut self.device.gpu, mode);
                self.device.forget_unit_zero();
            } else {
                host.log(LogLevel::All, "bad filter name\n");
            }
        }
        if offset_changed {
            self.device
                .set_polygon_offset(self.config.offset_factor, self.config.offset_units);
        }
    }

    pub fn register_shader(
        &mut self,
        name: &str,
        mip: bool,
        host: &mut impl Host,
    ) -> Result<i32, RenderFault> {
        let finish = finish_settings(&self.config);
        let upload = upload_settings(&self.config);
        let max_tex = self.device.limits.max_texture_size as usize;
        let in_game_video = self.config.in_game_video;
        let brightness = &self.brightness;
        let textures = &mut self.textures;
        let gpu = &mut self.device.gpu;

        let res = if mip {
            self.catalog
                .register_2d(name.as_bytes(), &self.scripts, &finish, &self.atlas, |q| {
                    resolve_asset(
                        q,
                        textures,
                        gpu,
                        max_tex,
                        brightness,
                        upload,
                        in_game_video,
                        host,
                    )
                })
        } else {
            self.catalog.register_2d_nomip(
                name.as_bytes(),
                &self.scripts,
                &finish,
                &self.atlas,
                |q| {
                    resolve_asset(
                        q,
                        textures,
                        gpu,
                        max_tex,
                        brightness,
                        upload,
                        in_game_video,
                        host,
                    )
                },
            )
        };
        self.device.forget_unit_zero();
        let outcome = res.map_err(|fatal| {
            emit_notes(host, &fatal.notes);
            RenderFault::fatal_error(String::from_utf8_lossy(&fatal.message))
        })?;
        emit_notes(host, &outcome.notes);
        Ok(outcome.handle.raw() as i32)
    }

    pub fn remap_shader(
        &mut self,
        old_name: &str,
        new_name: &str,
        time_offset: &str,
        host: &mut impl Host,
    ) -> Result<(), RenderFault> {
        let finish = finish_settings(&self.config);
        let upload = upload_settings(&self.config);
        let max_tex = self.device.limits.max_texture_size as usize;
        let in_game_video = self.config.in_game_video;
        let brightness = &self.brightness;
        let textures = &mut self.textures;
        let gpu = &mut self.device.gpu;

        let offset_arg = (!time_offset.is_empty()).then_some(time_offset.as_bytes());
        let res = self.catalog.remap(
            old_name.as_bytes(),
            new_name.as_bytes(),
            offset_arg,
            &self.scripts,
            &finish,
            &self.atlas,
            |q| {
                resolve_asset(
                    q,
                    textures,
                    gpu,
                    max_tex,
                    brightness,
                    upload,
                    in_game_video,
                    host,
                )
            },
        );
        self.device.forget_unit_zero();
        let (notes, _insertions, _changes) = res.map_err(|fatal| {
            emit_notes(host, &fatal.notes);
            RenderFault::fatal_error(String::from_utf8_lossy(&fatal.message))
        })?;
        emit_notes(host, &notes);
        Ok(())
    }

    pub fn register_font(
        &mut self,
        font_name: &str,
        point_size: i32,
        host: &mut impl Host,
    ) -> Option<FontData> {
        self.flush_2d_batch(host);
        let mut fonts = core::mem::take(&mut self.fonts);
        let result = fonts.register(font_name, point_size, host, |shader_name, h| {
            self.register_shader(shader_name, false, h).unwrap_or(0)
        });
        self.fonts = fonts;
        result
    }

    pub fn begin_frame(&mut self, host: &mut impl Host) {
        host.mark("idt3:begin-frame");
        self.frame_count = self.frame_count.wrapping_add(1);
        self.in_2d = false;
        self.color_2d = [1.0, 1.0, 1.0, 1.0];

        if self.config.clear {
            self.device.set_viewport_and_scissor(
                0,
                0,
                self.config.vid_width,
                self.config.vid_height,
            );
            self.device.clear(
                Some([1.0, 0.0, 0.5, 1.0]),
                ClearMask {
                    color: true,
                    depth: false,
                    stencil: false,
                },
            );
        }
        let _ = host;
    }

    pub fn end_frame(&mut self, host: &mut impl Host) {
        host.mark("idt3:end-frame");
        self.flush_2d_batch(host);
        self.scene.clear();

        if let Some(shot) = self.pending_screenshot.take() {
            self.capture_screenshot(&shot, host);
        }

        if self.config.finish {
            self.device.gpu.finish();
        }
        host.swap_buffers();
    }

    pub fn set_color(&mut self, rgba: Option<[f32; 4]>) {
        self.color_2d = rgba.unwrap_or([1.0, 1.0, 1.0, 1.0]);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_stretch_pic(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
        h_shader: i32,
        host: &mut impl Host,
    ) {
        self.enter_2d(host);

        let (handle, note) = self.catalog.checked_handle(h_shader);
        if let Some(note) = note {
            emit_note(host, &note);
        }
        let effective = self.catalog.effective(handle);

        if self.batch_shader != Some(effective)
            || self.batch_verts.len() + 4 > BATCH_VERT_LIMIT
            || self.batch_indices.len() + 6 > BATCH_INDEX_LIMIT
        {
            self.flush_2d_batch(host);
            self.batch_shader = Some(effective);
        }

        let base = self.batch_verts.len() as u16;
        let color = [
            ((self.color_2d[0] * 255.0) as u8) as f32 / 255.0,
            ((self.color_2d[1] * 255.0) as u8) as f32 / 255.0,
            ((self.color_2d[2] * 255.0) as u8) as f32 / 255.0,
            ((self.color_2d[3] * 255.0) as u8) as f32 / 255.0,
        ];

        self.batch_verts.push(StreamVertex {
            xyz: [x, y, 0.0],
            st: [s1, t1],
            color,
            ..StreamVertex::default()
        });
        self.batch_verts.push(StreamVertex {
            xyz: [x + w, y, 0.0],
            st: [s2, t1],
            color,
            ..StreamVertex::default()
        });
        self.batch_verts.push(StreamVertex {
            xyz: [x + w, y + h, 0.0],
            st: [s2, t2],
            color,
            ..StreamVertex::default()
        });
        self.batch_verts.push(StreamVertex {
            xyz: [x, y + h, 0.0],
            st: [s1, t2],
            color,
            ..StreamVertex::default()
        });

        self.batch_indices
            .extend_from_slice(&[base + 3, base, base + 2, base + 2, base, base + 1]);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upload_cinematic(
        &mut self,
        cols: i32,
        rows: i32,
        rgba: &[u8],
        client: i32,
        dirty: bool,
        host: &mut impl Host,
    ) {
        if client < 0 || (client as usize) >= self.textures.builtins.scratch.len() {
            host.log(
                LogLevel::Warning,
                "RE_UploadCinematic: scratch images not initialized\n",
            );
            return;
        }
        if cols <= 0 || rows <= 0 {
            return;
        }
        let expected = (cols as usize) * (rows as usize) * 4;
        if rgba.len() < expected {
            return;
        }
        self.textures.upload_scratch(
            &mut self.device.gpu,
            client as usize,
            cols as u32,
            rows as u32,
            &rgba[..expected],
            dirty,
        );
        self.device.forget_unit_zero();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_stretch_raw(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        rgba: &[u8],
        client: i32,
        dirty: bool,
        host: &mut impl Host,
    ) -> Result<(), RenderFault> {
        self.flush_2d_batch(host);
        if cols <= 0
            || rows <= 0
            || !(cols as u32).is_power_of_two()
            || !(rows as u32).is_power_of_two()
        {
            return Err(RenderFault::drop_error(format!(
                "Draw_StretchRaw: size not a power of 2: {cols} by {rows}"
            )));
        }

        self.upload_cinematic(cols, rows, rgba, client, dirty, host);
        self.enter_2d(host);

        let tex = self
            .textures
            .handle_of(self.textures.builtins.scratch[client as usize]);
        self.device.bind_texture_2d(0, tex);
        let prog = self
            .device
            .program_texture_color()
            .map_err(RenderFault::fatal_error)?;
        self.device.use_program(prog.handle);
        let mvp = *self.device.mvp();
        self.device.set_uniform_mat4(prog.uniforms.mvp, &mvp);
        self.device
            .set_uniform_v4(prog.uniforms.color, [1.0, 1.0, 1.0, 1.0]);

        let (fx, fy, fw, fh) = (x as f32, y as f32, w as f32, h as f32);
        let (fc, fr) = (cols as f32, rows as f32);
        let u0 = 0.5 / fc;
        let u1 = (fc - 0.5) / fc;
        let v0 = 0.5 / fr;
        let v1 = (fr - 0.5) / fr;

        self.device.draw_instant_quad(
            [
                [fx, fy, 0.0],
                [fx + fw, fy, 0.0],
                [fx + fw, fy + fh, 0.0],
                [fx, fy + fh, 0.0],
            ],
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            [1.0, 1.0, 1.0, 1.0],
        );
        Ok(())
    }

    pub fn queue_screenshot(&mut self, arg: Option<&str>, jpeg: bool, host: &mut impl Host) {
        let silent = arg == Some("silent");
        let path = if let Some(explicit) = arg.filter(|a| !a.is_empty() && !silent) {
            let ext = if jpeg { "jpg" } else { "tga" };
            format!("screenshots/{explicit}.{ext}")
        } else {
            let counter = if jpeg {
                &mut self.last_shot_jpg
            } else {
                &mut self.last_shot_tga
            };
            if *counter < 0 {
                *counter = 0;
            }
            let ext = if jpeg { "jpg" } else { "tga" };
            let mut found = None;
            while *counter <= 9999 {
                let candidate = format!("screenshots/shot{:04}.{ext}", *counter);
                if !host.file_exists(&candidate) {
                    found = Some(candidate);
                    *counter += 1;
                    break;
                }
                *counter += 1;
            }
            match found {
                Some(p) => p,
                None => {
                    host.log(LogLevel::All, "ScreenShot: Couldn't create a file\n");
                    return;
                }
            }
        };

        self.pending_screenshot = Some(PendingScreenshot {
            path: path.clone(),
            jpeg,
            x: 0,
            y: 0,
            width: self.config.vid_width,
            height: self.config.vid_height,
        });
        if !silent {
            host.log(LogLevel::All, &format!("Wrote {path}\n"));
        }
    }

    pub fn has_pending_screenshot(&self) -> bool {
        self.pending_screenshot.is_some()
    }

    pub fn take_video_frame(
        &mut self,
        width: i32,
        height: i32,
        motion_jpeg: bool,
        host: &mut impl Host,
    ) {
        self.flush_2d_batch(host);
        let mut rgb = self.device.read_screen_rgb(0, 0, width, height);
        if self.config.device_supports_gamma {
            self.brightness.screen(&mut rgb);
        }
        if motion_jpeg {
            let encoded =
                host.encode_jpeg(self.config.avi_motion_jpeg_quality, width, height, &rgb);
            host.write_avi_frame(&encoded);
        } else {
            // AVI uncompressed BGR24 with 4-byte line padding.
            let line_bytes = (width as usize) * 3;
            let padded_line = (line_bytes + 3) & !3;
            let pad = padded_line - line_bytes;
            let mut out = Vec::with_capacity(padded_line * (height as usize));
            for row in rgb.chunks_exact(line_bytes) {
                for px in row.as_chunks::<3>().0 {
                    out.push(px[2]);
                    out.push(px[1]);
                    out.push(px[0]);
                }
                out.resize(out.len() + pad, 0);
            }
            host.write_avi_frame(&out);
        }
    }

    pub fn list_images(&self, host: &mut impl Host) {
        host.log(
            LogLevel::All,
            "\n      -w-- -h-- -type-- -size- --name-------\n",
        );
        let mut total = 0usize;
        for (i, rec) in self.textures.records().iter().enumerate() {
            let mut est = rec.upload_width as usize * rec.upload_height as usize * 4;
            if rec
                .flags
                .contains(crate::material::compile::ImageFlags::MIPMAP)
            {
                est += est / 2;
            }
            total += est;
            host.log(
                LogLevel::All,
                &format!(
                    "{i:4}: {:4}x{:4} RGBA   {:4}kb {}\n",
                    rec.upload_width,
                    rec.upload_height,
                    est / 1024,
                    rec.name
                ),
            );
        }
        host.log(
            LogLevel::All,
            &format!(
                " ---------\n approx {total} bytes\n {} total images\n\n",
                self.textures.records().len()
            ),
        );
    }

    pub fn list_shaders(&self, sorted: bool, host: &mut impl Host) {
        for line in self.catalog.format_listing(sorted) {
            if let Ok(text) = core::str::from_utf8(&line) {
                host.log(LogLevel::All, text);
            }
        }
    }

    fn enter_2d(&mut self, host: &mut impl Host) {
        if self.in_2d {
            return;
        }
        self.in_2d = true;
        let (w, h) = (self.config.vid_width, self.config.vid_height);
        self.device.set_viewport_and_scissor(0, 0, w, h);
        self.device
            .set_projection(ortho_mat4(0.0, w as f32, h as f32, 0.0, 0.0, 1.0));
        self.device.set_modelview(identity_mat4());
        self.device.apply_state(PipelineState::OVERLAY_2D);
        self.device.set_cull(CullState::TwoSided);
        self.scene_time_ms = host.milliseconds();
        self.scene_time = self.scene_time_ms as f64 * 0.001;
    }

    fn flush_2d_batch(&mut self, host: &mut impl Host) {
        let Some(handle) = self.batch_shader.take() else {
            return;
        };
        if self.batch_indices.is_empty() || self.batch_verts.is_empty() {
            self.batch_verts.clear();
            self.batch_indices.clear();
            return;
        }

        // 2D passes draw with the generic program only.
        self.device
            .upload_stream(&self.batch_verts, &self.batch_indices, true);
        let index_count = self.batch_indices.len();

        let entry = self.catalog.entry(handle);
        let mut shader_time = self.scene_time - entry.time_offset;
        if entry.material.last_moment != 0.0 && shader_time >= entry.material.last_moment {
            shader_time = entry.material.last_moment;
        }
        let cull = CullState::from_sides(entry.material.sides, false);
        let raised = entry.material.raised;
        let passes = entry.material.passes.clone();

        self.device.set_cull(cull);

        for pass in &passes {
            self.draw_pass_2d(pass, shader_time, raised, index_count, host);
        }

        self.batch_verts.clear();
        self.batch_indices.clear();
    }

    fn draw_pass_2d(
        &mut self,
        pass: &Pass,
        shader_time: f64,
        polygon_offset: bool,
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
        self.device.apply_state(state);

        let diffuse_tex = self.resolve_slot_texture(&pass.diffuse, shader_time, host);
        self.device.bind_texture_2d(0, diffuse_tex);

        let has_tcmod =
            !pass.diffuse.motions.is_empty() || pass.diffuse.mapping != Mapping::Surface;
        let needs_rgbagen = matches!(pass.color, Color::LitByGrid)
            || matches!(pass.alpha, Alpha::Highlight | Alpha::Portal);
        let key = GenericKey::new(has_tcmod, false, needs_rgbagen);

        let prog = match self.device.program_generic(key) {
            Ok(p) => p,
            Err(err) => {
                host.log(LogLevel::Warning, &format!("renderer: {err}\n"));
                return;
            }
        };
        self.device.use_program(prog.handle);

        let mvp = *self.device.mvp();
        self.device.set_uniform_mat4(prog.uniforms.mvp, &mvp);
        self.device
            .set_uniform_i(prog.uniforms.alpha_test, state.alpha_test_code());

        let (base_color, vert_color) = self.compute_pass_colors(
            pass,
            state.is_color_blend(),
            true,
            [255, 255, 255, 255],
            shader_time,
        );
        self.device
            .set_uniform_v4(prog.uniforms.base_color, base_color);
        self.device
            .set_uniform_v4(prog.uniforms.vert_color, vert_color);

        if needs_rgbagen {
            self.device.set_uniform_i(
                prog.uniforms.color_gen,
                if matches!(pass.color, Color::LitByGrid) {
                    CGEN_LIGHTING_DIFFUSE
                } else {
                    0
                },
            );
            self.device.set_uniform_i(
                prog.uniforms.alpha_gen,
                match pass.alpha {
                    Alpha::Highlight => AGEN_SPECULAR,
                    Alpha::Portal => AGEN_PORTAL,
                    _ => 0,
                },
            );
        }

        if has_tcmod {
            self.upload_tcgen_and_tcmod(&prog.uniforms, &pass.diffuse, shader_time, [0.0, 0.0]);
        }

        if matches!(pass.program, PassProgram::Lit(_)) {
            self.device
                .bind_texture_2d(1, self.textures.handle_of(self.textures.builtins.white));
        }

        self.device.draw_stream(index_count);
    }

    pub(crate) fn resolve_slot_texture(
        &mut self,
        slot: &TextureSlot,
        shader_time: f64,
        host: &mut impl Host,
    ) -> crate::gpu::TextureHandle {
        if let Some(video_handle) = slot.video {
            let h = video_handle as i32;
            host.run_cinematic(h);
            host.upload_cinematic(h);
            return self
                .textures
                .resolve(crate::material::compile::TextureRef::Video(video_handle));
        }
        if slot.pictures.is_empty() {
            return self.textures.handle_of(self.textures.builtins.default);
        }
        let count = slot.anim_count as usize;
        if count <= 1 || slot.pictures.len() <= 1 {
            return self.textures.resolve(slot.pictures[0]);
        }
        let mut idx =
            (shader_time * f64::from(slot.pictures_per_second) * TABLE_SIZE as f64) as i64;
        idx >>= 10;
        if idx < 0 {
            idx = 0;
        }
        let frame = (idx as usize) % count.min(slot.pictures.len());
        self.textures.resolve(slot.pictures[frame])
    }

    pub(crate) fn compute_pass_colors(
        &self,
        pass: &Pass,
        is_blend: bool,
        is_2d: bool,
        entity_rgba: [u8; 4],
        shader_time: f64,
    ) -> ([f32; 4], [f32; 4]) {
        let overbright = if is_blend || is_2d {
            1.0
        } else {
            (1 << self.overbright_bits) as f32
        };
        let mut base = [1.0f32; 4];
        let mut vert = [0.0f32; 4];

        match pass.color {
            Color::VertexExact | Color::VertexExactLit => {
                base = [0.0; 4];
                vert = [overbright, overbright, overbright, 1.0];
            }
            Color::Constant([r, g, b]) => {
                base[0] = f32::from(r) / 255.0;
                base[1] = f32::from(g) / 255.0;
                base[2] = f32::from(b) / 255.0;
                base[3] = 1.0;
            }
            Color::Vertex | Color::VertexLit => {
                base = [0.0; 4];
                vert = [1.0; 4];
            }
            Color::VertexInverse => {
                base = [1.0, 1.0, 1.0, 1.0];
                vert = [-1.0, -1.0, -1.0, 0.0];
            }
            Color::Wave(wave) => {
                let glow = self.eval_wave_glow(wave, shader_time);
                base[0] = glow;
                base[1] = glow;
                base[2] = glow;
            }
            Color::Entity => {
                base = [
                    f32::from(entity_rgba[0]) / 255.0,
                    f32::from(entity_rgba[1]) / 255.0,
                    f32::from(entity_rgba[2]) / 255.0,
                    f32::from(entity_rgba[3]) / 255.0,
                ];
            }
            Color::EntityInverse => {
                base = [
                    1.0 - f32::from(entity_rgba[0]) / 255.0,
                    1.0 - f32::from(entity_rgba[1]) / 255.0,
                    1.0 - f32::from(entity_rgba[2]) / 255.0,
                    1.0 - f32::from(entity_rgba[3]) / 255.0,
                ];
            }
            Color::Full | Color::LitByGrid => {
                base[0] = overbright;
                base[1] = overbright;
                base[2] = overbright;
            }
            Color::FullLighting | Color::Unset => {}
        }

        match pass.alpha {
            Alpha::Implied => {}
            Alpha::Constant(a) => {
                base[3] = f32::from(a) / 255.0;
                vert[3] = 0.0;
            }
            Alpha::Wave(wave) => {
                base[3] = self.eval_wave_alpha(wave, shader_time);
                vert[3] = 0.0;
            }
            Alpha::Entity => {
                base[3] = f32::from(entity_rgba[3]) / 255.0;
                vert[3] = 0.0;
            }
            Alpha::EntityInverse => {
                base[3] = 1.0 - f32::from(entity_rgba[3]) / 255.0;
                vert[3] = 0.0;
            }
            Alpha::Vertex => {
                base[3] = 0.0;
                vert[3] = 1.0;
            }
            Alpha::VertexInverse => {
                base[3] = 1.0;
                vert[3] = -1.0;
            }
            Alpha::Full | Alpha::Highlight | Alpha::Portal => {
                base[3] = 1.0;
                vert[3] = 0.0;
            }
        }

        (base, vert)
    }

    pub(crate) fn upload_tcgen_and_tcmod(
        &mut self,
        uniforms: &crate::programs::Uniforms,
        slot: &TextureSlot,
        shader_time: f64,
        entity_tex_coord: [f32; 2],
    ) {
        let tc_code = match slot.mapping {
            Mapping::Surface => TCGEN_TEXTURE,
            Mapping::Lightmap => TCGEN_LIGHTMAP,
            Mapping::Reflection => TCGEN_ENVIRONMENT,
            Mapping::World([v0, v1]) => {
                self.device.set_uniform_v3(uniforms.tc_vec0, v0);
                self.device.set_uniform_v3(uniforms.tc_vec1, v1);
                TCGEN_VECTOR
            }
        };
        self.device.set_uniform_i(uniforms.tc_gen, tc_code);

        let mats = self.compute_tex_matrices(&slot.motions, shader_time, entity_tex_coord);
        for (i, m) in mats.iter().enumerate() {
            self.device.set_uniform_v4(uniforms.tex_matrix[i], *m);
        }
    }

    fn compute_tex_matrices(
        &self,
        motions: &[StageMotion],
        shader_time: f64,
        entity_tex_coord: [f32; 2],
    ) -> [[f32; 4]; 8] {
        let mut out = [[0.0f32; 4]; 8];
        let mut current = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
        let mut has_turb = false;
        let count = motions.len().min(4);

        for (tm, motion) in motions.iter().take(count).enumerate() {
            match *motion {
                StageMotion::Turbulence(wave) => {
                    let now =
                        (f64::from(wave.phase) + shader_time * f64::from(wave.frequency)) as f32;
                    out[tm * 2] = [1.0, 0.0, 0.0, wave.amplitude];
                    out[tm * 2 + 1] = [0.0, 1.0, 0.0, now];
                    has_turb = true;
                }
                other => {
                    let m = match other {
                        StageMotion::Nothing => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                        StageMotion::Scroll(s) => {
                            Motion::Scroll(s).matrix(shader_time, &self.waves.sin)
                        }
                        StageMotion::Entity => {
                            Motion::Scroll(entity_tex_coord).matrix(shader_time, &self.waves.sin)
                        }
                        StageMotion::Scale(s) => {
                            Motion::Scale(s).matrix(shader_time, &self.waves.sin)
                        }
                        StageMotion::Stretch(wave) => {
                            let table = wave
                                .shape
                                .and_then(|s| self.waves.for_shape(s))
                                .unwrap_or(&self.waves.sin);
                            Motion::Stretch(to_motion_wave(wave)).matrix(shader_time, table)
                        }
                        StageMotion::Transform { matrix, shift } => {
                            Motion::Transform { matrix, shift }.matrix(shader_time, &self.waves.sin)
                        }
                        StageMotion::Rotate(deg) => {
                            Motion::Rotate(deg).matrix(shader_time, &self.waves.sin)
                        }
                        StageMotion::Turbulence(_) => unreachable!(),
                    };
                    out[tm * 2] = [m[0], m[2], m[4], 0.0];
                    out[tm * 2 + 1] = [m[1], m[3], m[5], 0.0];

                    current = [
                        m[0] * current[0] + m[2] * current[1],
                        m[1] * current[0] + m[3] * current[1],
                        m[0] * current[2] + m[2] * current[3],
                        m[1] * current[2] + m[3] * current[3],
                        m[0] * current[4] + m[2] * current[5] + m[4],
                        m[1] * current[4] + m[3] * current[5] + m[5],
                    ];
                }
            }
        }

        let start = if !has_turb {
            out[0] = [current[0], current[2], current[4], 0.0];
            out[1] = [current[1], current[3], current[5], 0.0];
            1
        } else {
            count
        };
        for tm in start..4 {
            out[tm * 2] = [1.0, 0.0, 0.0, 0.0];
            out[tm * 2 + 1] = [0.0, 1.0, 0.0, 0.0];
        }
        out
    }

    fn eval_wave_glow(&self, wave: Wave, shader_time: f64) -> f32 {
        if wave.shape == Some(WaveShape::Noise) {
            let v = wave.base
                + self.noise.get(
                    0.0,
                    0.0,
                    0.0,
                    (shader_time + f64::from(wave.phase)) * f64::from(wave.frequency),
                ) * wave.amplitude;
            return (v * self.identity_light).clamp(0.0, 1.0);
        }
        let table = wave
            .shape
            .and_then(|s| self.waves.for_shape(s))
            .unwrap_or(&self.waves.sin);
        to_motion_wave(wave).glow(shader_time, table, self.identity_light)
    }

    fn eval_wave_alpha(&self, wave: Wave, shader_time: f64) -> f32 {
        if wave.shape == Some(WaveShape::Noise) {
            let v = wave.base
                + self.noise.get(
                    0.0,
                    0.0,
                    0.0,
                    (shader_time + f64::from(wave.phase)) * f64::from(wave.frequency),
                ) * wave.amplitude;
            return v.clamp(0.0, 1.0);
        }
        let table = wave
            .shape
            .and_then(|s| self.waves.for_shape(s))
            .unwrap_or(&self.waves.sin);
        to_motion_wave(wave).alpha(shader_time, table)
    }

    fn capture_screenshot(&mut self, shot: &PendingScreenshot, host: &mut impl Host) {
        let err = self.device.gpu.get_error();
        if err != 0 {
            host.log(
                LogLevel::Warning,
                &format!("rust-renderer: glGetError=0x{err:x} before screenshot\n"),
            );
        }
        let mut rgb = self
            .device
            .read_screen_rgb(shot.x, shot.y, shot.width, shot.height);
        if self.config.device_supports_gamma {
            self.brightness.screen(&mut rgb);
        }
        if shot.jpeg {
            host.save_jpeg(
                &shot.path,
                self.config.screenshot_jpeg_quality,
                shot.width,
                shot.height,
                &rgb,
            );
        } else {
            let mut tga = vec![0u8; 18 + rgb.len()];
            tga[2] = 2;
            tga[12] = (shot.width & 0xff) as u8;
            tga[13] = ((shot.width >> 8) & 0xff) as u8;
            tga[14] = (shot.height & 0xff) as u8;
            tga[15] = ((shot.height >> 8) & 0xff) as u8;
            tga[16] = 24;
            for (dst, src) in tga[18..]
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(rgb.as_chunks::<3>().0)
            {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
            }
            host.write_file(&shot.path, &tga);
        }
    }
}

fn to_motion_wave(w: Wave) -> MotionWave {
    MotionWave {
        base: w.base,
        amplitude: w.amplitude,
        phase: w.phase,
        frequency: w.frequency,
    }
}

fn compute_overbright_bits(config: &RenderConfig) -> i32 {
    config
        .overbright_bits
        .clamp(0, 2)
        .min(config.map_overbright_bits.max(0))
}

fn upload_settings(config: &RenderConfig) -> UploadSettings {
    UploadSettings {
        picmip: config.picmip,
        round_down: config.round_images_down,
        color_mip_levels: config.color_mip_levels,
        gamma_mode: if config.device_supports_gamma {
            Gamma::Display
        } else {
            Gamma::Pictures
        },
        filter: FilterMode::parse(&config.texture_mode).unwrap_or_default(),
        max_anisotropy: config.max_anisotropy,
    }
}

fn finish_settings(config: &RenderConfig) -> FinishSettings {
    FinishSettings {
        parse: ParseSettings {
            ignore_screen_alpha: true,
            derive_normals: config.gen_normal_maps,
            parallax: config.parallax_mapping,
            normal_scale: [config.base_normal_x, config.base_normal_y],
            parallax_depth: config.base_parallax,
            reflectance: config.base_specular,
            gloss: config.base_gloss,
            metallic: config.pbr,
            sun_shadows: false,
            greyscale: config.greyscale,
            details: config.detail_textures,
        },
        normal_mapping: config.normal_mapping,
        specular_mapping: config.specular_mapping,
        deluxe_mapping: config.deluxe_mapping,
        vertex_light: config.vertex_light,
        ui_fullscreen: config.ui_fullscreen,
        merge_lightmaps: config.merge_lightmaps,
        sunlight_mode: config.sunlight_mode,
        print_shaders: config.print_shaders,
        permedia2: false,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_asset(
    query: AssetQuery<'_>,
    textures: &mut TextureStore,
    gpu: &mut impl Gpu,
    max_tex: usize,
    brightness: &Brightness,
    upload: UploadSettings,
    in_game_video: bool,
    host: &mut impl Host,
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

fn load_shader_scripts(host: &mut impl Host) -> Result<MaterialLibrary, RenderFault> {
    let files = host.list_files("scripts", ".shader");
    if files.is_empty() {
        host.log(LogLevel::Warning, "WARNING: no shader files found\n");
        return Ok(MaterialLibrary::default());
    }

    let mut set = ScriptSet::default();
    for file in files.iter().take(SHADER_FILE_LIMIT) {
        let mut path = format!("scripts/{file}");
        if let Some(dot) = path.rfind('.') {
            let mtr = format!("{}.mtr", &path[..dot]);
            if host.file_exists(&mtr) {
                path = mtr;
            }
        }
        host.log(LogLevel::Developer, &format!("...loading '{path}'\n"));
        let Some(bytes) = host.read_file(&path) else {
            return Err(RenderFault::drop_error(format!("Couldn't load {path}")));
        };
        if let Err(fault) = set.add(&bytes) {
            warn_script_fault(&path, fault, host);
        }
    }
    Ok(set.into_library())
}

fn warn_script_fault(filename: &str, fault: ScriptFault<'_>, host: &mut impl Host) {
    match fault {
        ScriptFault::NotClosed { name, line } => {
            let cut = &name[..name.len().min(LONGEST_PATH)];
            let name_s = core::str::from_utf8(cut).unwrap_or("");
            host.log(
                LogLevel::Warning,
                &format!(
                    "WARNING: Ignoring shader file {filename}. Shader \"{name_s}\" on line {line} missing closing brace.\n"
                ),
            );
        }
        ScriptFault::NotOpened { name, line, found } => {
            let cut = &name[..name.len().min(LONGEST_PATH)];
            let name_s = core::str::from_utf8(cut).unwrap_or("");
            let suffix = match found {
                Some((tok, fline)) => {
                    let tok_s = core::str::from_utf8(tok).unwrap_or("");
                    format!(" (found \"{tok_s}\" on line {fline})")
                }
                None => String::new(),
            };
            host.log(
                LogLevel::Warning,
                &format!(
                    "WARNING: Ignoring shader file {filename}. Shader \"{name_s}\" on line {line} missing opening brace{suffix}.\n"
                ),
            );
        }
    }
}

fn emit_note(host: &mut impl Host, note: &Note) {
    if let Ok(text) = core::str::from_utf8(&note.text) {
        let level = if note.developer {
            LogLevel::Developer
        } else {
            LogLevel::Warning
        };
        host.log(level, text);
    }
}

fn emit_notes(host: &mut impl Host, notes: &[Note]) {
    for note in notes {
        emit_note(host, note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::MockGpu;
    use crate::host::MemoryHost;

    fn make_tga_2x2() -> Vec<u8> {
        let mut tga = vec![0u8; 18 + 4 * 4];
        tga[2] = 2;
        tga[12] = 2;
        tga[14] = 2;
        tga[16] = 32;
        for px in tga[18..].as_chunks_mut::<4>().0 {
            *px = [64, 128, 255, 255];
        }
        tga
    }

    #[test]
    fn boots_and_batches_2d_stretch_pics() {
        let mut host = MemoryHost::default();
        host.add_file("gfx/2d/tile.tga", make_tga_2x2());
        let mut renderer =
            Renderer::open(MockGpu::default(), RenderConfig::default(), &mut host).unwrap();

        let h = renderer
            .register_shader("gfx/2d/tile", false, &mut host)
            .unwrap();
        assert!(h > 0);

        renderer.begin_frame(&mut host);
        renderer.set_color(Some([1.0, 0.5, 0.25, 1.0]));
        renderer.draw_stretch_pic(0.0, 0.0, 64.0, 64.0, 0.0, 0.0, 1.0, 1.0, h, &mut host);
        renderer.draw_stretch_pic(64.0, 0.0, 64.0, 64.0, 0.0, 0.0, 1.0, 1.0, h, &mut host);
        renderer.end_frame(&mut host);

        assert_eq!(host.swaps, 1);
        assert_eq!(renderer.device.gpu.draws.len(), 1);
        assert_eq!(renderer.device.gpu.draws[0].count, 12);
        assert!(!renderer.device.gpu.draws[0].depth_test);
        assert!(renderer.device.gpu.draws[0].blend);
    }

    #[test]
    fn defers_screenshot_until_before_swap() {
        let mut host = MemoryHost::default();
        let mut renderer =
            Renderer::open(MockGpu::default(), RenderConfig::default(), &mut host).unwrap();

        renderer.queue_screenshot(Some("menu"), true, &mut host);
        assert!(host.saved_jpegs.is_empty());

        renderer.begin_frame(&mut host);
        renderer.draw_stretch_pic(0.0, 0.0, 10.0, 10.0, 0.0, 0.0, 1.0, 1.0, 0, &mut host);
        renderer.end_frame(&mut host);

        assert_eq!(host.saved_jpegs.len(), 1);
        assert_eq!(host.saved_jpegs[0].0, "screenshots/menu.jpg");
        assert_eq!(host.saved_jpegs[0].1, 640);
        assert_eq!(host.saved_jpegs[0].2, 480);
        assert_eq!(host.swaps, 1);
    }

    #[test]
    fn registers_prebaked_font_dat() {
        let mut host = MemoryHost::default();
        host.add_file("fonts/fontImage_0_16.tga", make_tga_2x2());
        let mut dat = vec![0u8; crate::typeface::FONT_DISK_BYTES];
        // Glyph 65 ('A'): height=16, shaderName="fonts/fontImage_0_16.tga"
        let off = 65 * 80;
        dat[off..off + 4].copy_from_slice(&16i32.to_le_bytes());
        let name_bytes = b"fonts/fontImage_0_16.tga";
        dat[off + 48..off + 48 + name_bytes.len()].copy_from_slice(name_bytes);
        let scale_off = 256 * 80;
        dat[scale_off..scale_off + 4].copy_from_slice(&3.0f32.to_le_bytes());
        host.add_file("fonts/fontImage_16.dat", dat);

        let mut renderer =
            Renderer::open(MockGpu::default(), RenderConfig::default(), &mut host).unwrap();
        let font = renderer
            .register_font("fonts/font.ttf", 16, &mut host)
            .unwrap();
        assert_eq!(font.glyphs[65].height, 16);
        assert!(font.glyphs[65].glyph > 0);
        assert_eq!(font.glyph_scale, 3.0);
    }
}
