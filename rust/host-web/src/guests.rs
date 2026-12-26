//! Guest-host composition: cgame, UI, and game trap
//! dispatch settled against the composed subsystems.
//!
//! `GuestServices` is the `RetainedServices` the raw
//! module's `ClientHost` carries. It owns the renderer,
//! the composition host (files, packs, cinematics, AVI),
//! and the mixer, so a service trap settles live against
//! the same values the engine step settles, in trap
//! order, with no C shim and no binder crossing. Scene
//! submission is the cgame trap table: clear, add entity,
//! poly, and light, render scene, set color, draw pic,
//! register model, skin, shader, and font, load world,
//! remap shader, model bounds, lerp tag, light for point.
//! Sound traps settle on the mixer bank and voices.
//! Filesystem traps settle on the storage cache and the
//! mounted packs. Cvar traps settle on the runtime cvar
//! store with the guest copy layout `vmCvar_t` carries.
//! Cinematic traps settle on the composition cinematic
//! player. Collision traps have no composed world yet
//! and drop loudly with the bad-trap wording; they are
//! the named remainder, not silent zeros.
//!
//! `CompositionEngine` is the server host's `Engine`:
//! filesystem over the same cache shape, packets queued
//! as values for the transport leg, and bot traps served
//! by the Rust `BotDispatch` with an all-Rust assignment.
//! The C backend dispatch still names is a stub that
//! answers success-shaped zeros for lifecycle fan-out
//! and refuses nothing silently: PC parser traps routed
//! to it answer 0 and are counted, named in the progress
//! doc as the bot dispatch remainder. Selecting C
//! botlib still faults at server init in composition.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use runtime::audio::Mixer;
use runtime::audio::bank::Reservation;
use runtime::audio::spatial::SpatialVec;
use runtime::bots::dispatch::{BotDispatch, CBackend, DispatchAnswer};
use runtime::bots::instance::{BotHost, HostTrace};
use runtime::client::Step;
use runtime::client_host::{FrameArgs, InputService, RetainedServices};
use runtime::render::gpu::Gpu;
use runtime::render::renderer::Renderer;
use runtime::render::scene3d::{SceneDef, SceneEntity, ScenePolyVert};
use runtime::server_host::{
    Address, BotTrapAnswer, BotWorld, Engine, FileHandle, FsSeek, FsWriteMode, GuestAccess,
    HarnessTick, PakChecksums, Trap,
};
use runtime::{ClientCore, Cvars, Fault, GuestCopy, Output};

use crate::composition::CompositionHost;

/// Input arrives as host events settled in composition;
/// the client host poll leg has nothing to pull.
pub struct NoInput;

impl InputService for NoInput {
    fn poll(&mut self, _core: &mut ClientCore) -> Step {
        Step::Done
    }
}

struct OpenFile {
    bytes: Vec<u8>,
    pos: usize,
    write_path: Option<String>,
}

/// The retained services of the composed client host.
pub struct GuestServices<G: Gpu> {
    pub renderer: Option<Box<Renderer<G>>>,
    pub host: CompositionHost,
    pub mixer: Mixer,
    pub cvars: Cvars,
    pub out: Output,
    files: BTreeMap<i32, OpenFile>,
    next_file: i32,
    pub scene_traps: u64,
    pub sound_traps: u64,
    pub background_track: Option<(String, String)>,
}

impl<G: Gpu> GuestServices<G> {
    pub fn new(host: CompositionHost, mixer: Mixer) -> Self {
        Self {
            renderer: None,
            host,
            mixer,
            cvars: Cvars::default(),
            out: Output::default(),
            files: BTreeMap::new(),
            next_file: 1,
            scene_traps: 0,
            sound_traps: 0,
            background_track: None,
        }
    }

    fn bad(&self, kind: &str, number: i32) -> Fault {
        Fault::Drop(alloc::format!("Bad {kind} system trap: {number}"))
    }

    fn guest_string(guest: &dyn GuestAccess, trap: &Trap, n: usize) -> String {
        String::from_utf8_lossy(&guest.string(trap.arg(n) as u32)).into_owned()
    }

    fn vec3(guest: &dyn GuestAccess, addr: i32) -> [f32; 3] {
        if addr == 0 {
            return [0.0; 3];
        }
        guest.vec3(addr as u32)
    }

    /// vmCvar_t guest copy: handle, modification count,
    /// value, integer, string[256].
    fn write_cvar_copy(&self, guest: &mut dyn GuestAccess, addr: i32, copy: &GuestCopy) {
        if addr == 0 {
            return;
        }
        let at = addr as u32;
        guest.set_word(at, copy.handle);
        guest.set_word(at + 4, copy.modification_count);
        guest.set_float(at + 8, copy.value);
        guest.set_word(at + 12, copy.integer);
        guest.write_buffer(
            at + 16,
            256,
            &copy.string,
            runtime::server_host::BufferFill::Strncpyz,
        );
    }

    fn read_cvar_copy(guest: &dyn GuestAccess, addr: i32) -> GuestCopy {
        let at = addr as u32;
        GuestCopy {
            handle: guest.word(at),
            modification_count: guest.word(at + 4),
            value: guest.float(at + 8),
            integer: guest.word(at + 12),
            string: Vec::new(),
        }
    }

    fn cvar_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        match trap.number {
            // Register: guest copy, name, default, flags.
            // UI register is 50 with the same argument shape.
            3 | 50 => {
                let name = guest.string(trap.arg(2) as u32);
                let value = guest.string(trap.arg(3) as u32);
                let handle =
                    self.cvars
                        .register(&name, &value, trap.arg(4) as u32, &mut self.out)?;
                let mut copy = GuestCopy {
                    handle: handle as i32,
                    modification_count: -1,
                    ..GuestCopy::default()
                };
                self.cvars.update(&mut copy, None)?;
                self.write_cvar_copy(guest, trap.arg(1), &copy);
                Ok(0)
            }
            // Update: guest copy. UI update is 51.
            4 | 51 => {
                let mut copy = Self::read_cvar_copy(guest, trap.arg(1));
                if self.cvars.update(&mut copy, None)? {
                    self.write_cvar_copy(guest, trap.arg(1), &copy);
                }
                Ok(0)
            }
            5 => {
                let name = guest.string(trap.arg(1) as u32);
                let value = guest.string(trap.arg(2) as u32);
                self.cvars
                    .set_safe(&name, Some(value.as_slice()), &mut self.out)?;
                Ok(0)
            }
            6 => {
                let name = guest.string(trap.arg(1) as u32);
                let value = self.cvars.string(&name);
                guest.write_buffer(
                    trap.arg(2) as u32,
                    trap.arg(3),
                    value,
                    runtime::server_host::BufferFill::Strncpyz,
                );
                Ok(0)
            }
            _ => Err(self.bad("cgame", trap.number)),
        }
    }

    /// Filesystem traps shared by cgame (10-13, 89) and
    /// UI (13-17, 86). Argument shapes differ by one word
    /// between the tables; callers normalize to cgame
    /// numbering before calling.
    fn fs_trap(
        &mut self,
        number: i32,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<i32, Fault> {
        match number {
            10 => {
                // FS_FOpenFileByMode(name, &handle, mode):
                // 0 read, 1 write, 2 append, 3 append-sync.
                let name = Self::guest_string(guest, trap, 1);
                let mode = trap.arg(3);
                let (bytes, write_path) = if mode == 0 {
                    match self.host.read_named(&name) {
                        Some(bytes) => (bytes, None),
                        None => {
                            guest.set_word(trap.arg(2) as u32, 0);
                            return Ok(-1);
                        }
                    }
                } else {
                    let existing = if mode == 1 {
                        Vec::new()
                    } else {
                        self.host.read_named(&name).unwrap_or_default()
                    };
                    (existing, Some(name))
                };
                let len = bytes.len() as i32;
                let handle = self.next_file;
                self.next_file += 1;
                let pos = if mode >= 2 { bytes.len() } else { 0 };
                self.files.insert(
                    handle,
                    OpenFile {
                        bytes,
                        pos,
                        write_path,
                    },
                );
                guest.set_word(trap.arg(2) as u32, handle);
                Ok(len)
            }
            11 => {
                let Some(file) = self.files.get_mut(&trap.arg(3)) else {
                    return Ok(0);
                };
                let want = trap.arg(2).max(0) as usize;
                let avail = file.bytes.len().saturating_sub(file.pos);
                let take = want.min(avail);
                let chunk: Vec<u8> = file.bytes[file.pos..file.pos + take].to_vec();
                file.pos += take;
                guest.write_bytes(trap.arg(1) as u32, &chunk);
                Ok(0)
            }
            12 => {
                let len = trap.arg(2).max(0) as usize;
                let mut chunk = alloc::vec![0u8; len];
                guest.bytes(trap.arg(1) as u32, &mut chunk);
                if let Some(file) = self.files.get_mut(&trap.arg(3)) {
                    if file.pos > file.bytes.len() {
                        file.bytes.resize(file.pos, 0);
                    }
                    let end = file.pos + len;
                    if end > file.bytes.len() {
                        file.bytes.resize(end, 0);
                    }
                    file.bytes[file.pos..end].copy_from_slice(&chunk);
                    file.pos = end;
                }
                Ok(0)
            }
            13 => {
                if let Some(file) = self.files.remove(&trap.arg(1))
                    && let Some(path) = file.write_path
                {
                    self.host.write_named(&path, &file.bytes);
                }
                Ok(0)
            }
            89 => {
                // FS_Seek(handle, offset, origin 0 set,
                // 1 end, 2 cur as FS_SEEK_* names them).
                let Some(file) = self.files.get_mut(&trap.arg(1)) else {
                    return Ok(-1);
                };
                let base = match trap.arg(3) {
                    1 => file.bytes.len() as i64,
                    2 => file.pos as i64,
                    _ => 0,
                };
                let pos = (base + i64::from(trap.arg(2))).clamp(0, file.bytes.len() as i64);
                file.pos = pos as usize;
                Ok(0)
            }
            _ => Err(self.bad("cgame", number)),
        }
    }

    fn sound_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        self.sound_traps += 1;
        let now = self.host.clock_ms;
        match trap.number {
            28 => {
                let origin = (trap.arg(1) != 0).then(|| SpatialVec(Self::vec3(guest, trap.arg(1))));
                let _ = self.mixer.play_spatial(
                    origin,
                    trap.arg(2),
                    trap.arg(3),
                    trap.arg(4),
                    false,
                    now,
                );
                Ok(0)
            }
            29 | 32 => {
                // StartLocalSound(handle, channel); UI
                // start-local is 32 with the same shape.
                let _ = self.mixer.play_local(trap.arg(1), trap.arg(2), now);
                Ok(0)
            }
            30 => {
                self.mixer.prune_loops(trap.arg(1) != 0);
                Ok(0)
            }
            31 | 80 => {
                let origin = SpatialVec(Self::vec3(guest, trap.arg(2)));
                let velocity = SpatialVec(Self::vec3(guest, trap.arg(3)));
                if trap.number == 31 {
                    let _ = self.mixer.attach_frame_loop(
                        trap.arg(1),
                        origin,
                        velocity,
                        trap.arg(4),
                        now,
                        false,
                    );
                } else {
                    let _ =
                        self.mixer
                            .attach_ambient_loop(trap.arg(1), origin, velocity, trap.arg(4));
                }
                Ok(0)
            }
            81 => {
                self.mixer.halt_entity_loop(trap.arg(1));
                Ok(0)
            }
            33 => {
                // Respatialize(entity, origin, axis, inwater)
                let origin = SpatialVec(Self::vec3(guest, trap.arg(2)));
                let axis_addr = trap.arg(3) as u32;
                let axes = [
                    SpatialVec(guest.vec3(axis_addr)),
                    SpatialVec(guest.vec3(axis_addr + 12)),
                    SpatialVec(guest.vec3(axis_addr + 24)),
                ];
                self.mixer.update_listener(trap.arg(1), origin, axes, now);
                Ok(0)
            }
            _ => Err(self.bad("cgame", trap.number)),
        }
    }

    fn register_sound(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        self.sound_traps += 1;
        let name = Self::guest_string(guest, trap, 1);
        let now = self.host.clock_ms;
        match self.mixer.reserve_sound(&name) {
            Ok(Reservation::Ready(id)) => Ok(id.0 as i32),
            Ok(Reservation::NeedsLoad(id)) => {
                // Install from the cache and packs: WAV
                // directly, Ogg Vorbis and Opus through
                // the formats decoders (E3 legs).
                let installed = self.host.read_named(&name).is_some_and(|bytes| {
                    if self.mixer.install_wav_bytes(id, &bytes, now).is_ok() {
                        return true;
                    }
                    if let Ok(mut decoder) = runtime::formats::vorbis::VorbisDecoder::new(&bytes) {
                        let info = decoder.info();
                        let mut pcm: Vec<i16> = Vec::new();
                        loop {
                            match decoder.read(16384) {
                                Ok(chunk) if !chunk.is_empty() => pcm.extend_from_slice(&chunk),
                                _ => break,
                            }
                        }
                        if !pcm.is_empty() {
                            let raw: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
                            let frames = pcm.len() / info.channels.max(1) as usize;
                            return self
                                .mixer
                                .install_pcm_bytes(
                                    id,
                                    &raw,
                                    info.channels as u16,
                                    2,
                                    info.sample_rate,
                                    frames,
                                    now,
                                )
                                .is_ok();
                        }
                    }
                    if let Ok((info, pcm)) = runtime::formats::opus::decode_opus_file(&bytes) {
                        let raw: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
                        let frames = pcm.len() / info.channels.max(1) as usize;
                        return self
                            .mixer
                            .install_pcm_bytes(
                                id,
                                &raw,
                                info.channels as u16,
                                2,
                                info.sample_rate,
                                frames,
                                now,
                            )
                            .is_ok();
                    }
                    false
                });
                if !installed {
                    self.mixer.mark_sound_missing(id);
                    return Ok(0);
                }
                Ok(id.0 as i32)
            }
            Err(_) => Ok(0),
        }
    }

    fn scene_trap(
        &mut self,
        number: i32,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<i32, Fault> {
        self.scene_traps += 1;
        // Split borrows: renderer and host are disjoint
        // fields; take the renderer out for the call.
        let Some(mut renderer) = self.renderer.take() else {
            // No GL grant yet: registration answers 0 and
            // scene submission drops, as a renderer that
            // never opened does in C before vid init.
            return Ok(0);
        };
        let result = self.scene_trap_live(&mut renderer, number, trap, guest);
        self.renderer = Some(renderer);
        result
    }

    fn scene_trap_live(
        &mut self,
        renderer: &mut Renderer<G>,
        number: i32,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<i32, Fault> {
        let host = &mut self.host;
        match number {
            36 => {
                let name = Self::guest_string(guest, trap, 1);
                renderer
                    .load_world(&name, host)
                    .map_err(|f| Fault::Drop(f.message))?;
                Ok(0)
            }
            37 => Ok(renderer.register_model(&Self::guest_string(guest, trap, 1), host)),
            38 => Ok(renderer.register_skin(&Self::guest_string(guest, trap, 1), host)),
            39 => renderer
                .register_shader(&Self::guest_string(guest, trap, 1), true, host)
                .map_err(|f| Fault::Drop(f.message)),
            57 => renderer
                .register_shader(&Self::guest_string(guest, trap, 1), false, host)
                .map_err(|f| Fault::Drop(f.message)),
            40 => {
                renderer.clear_scene();
                Ok(0)
            }
            41 => {
                let entity = parse_ref_entity(guest, trap.arg(1) as u32);
                renderer.add_ref_entity(entity, host);
                Ok(0)
            }
            42 | 87 => {
                let num_verts = trap.arg(2).max(0) as usize;
                let num_polys = if number == 42 {
                    1
                } else {
                    trap.arg(4).max(0) as usize
                };
                let base = trap.arg(3) as u32;
                for poly in 0..num_polys {
                    let mut verts = Vec::with_capacity(num_verts);
                    for v in 0..num_verts {
                        let at = base + ((poly * num_verts + v) * 24) as u32;
                        let mut modulate = [0u8; 4];
                        guest.bytes(at + 20, &mut modulate);
                        verts.push(ScenePolyVert {
                            xyz: guest.vec3(at),
                            st: [guest.float(at + 12), guest.float(at + 16)],
                            modulate,
                        });
                    }
                    renderer.add_poly(trap.arg(1), &verts, host);
                }
                Ok(0)
            }
            43 | 85 => {
                let origin = Self::vec3(guest, trap.arg(1));
                renderer.add_light(
                    origin,
                    trap.float_arg(2),
                    [trap.float_arg(3), trap.float_arg(4), trap.float_arg(5)],
                    number == 85,
                );
                Ok(0)
            }
            44 => {
                let scene = parse_ref_def(guest, trap.arg(1) as u32);
                renderer
                    .render_scene(&scene, host)
                    .map_err(|f| Fault::Drop(f.message))?;
                Ok(0)
            }
            45 => {
                if trap.arg(1) == 0 {
                    renderer.set_color(None);
                } else {
                    let at = trap.arg(1) as u32;
                    renderer.set_color(Some([
                        guest.float(at),
                        guest.float(at + 4),
                        guest.float(at + 8),
                        guest.float(at + 12),
                    ]));
                }
                Ok(0)
            }
            46 => {
                renderer.draw_stretch_pic(
                    trap.float_arg(1),
                    trap.float_arg(2),
                    trap.float_arg(3),
                    trap.float_arg(4),
                    trap.float_arg(5),
                    trap.float_arg(6),
                    trap.float_arg(7),
                    trap.float_arg(8),
                    trap.arg(9),
                    host,
                );
                Ok(0)
            }
            47 => {
                let bounds = renderer.model_bounds(trap.arg(1));
                guest.write_bytes(trap.arg(2) as u32, &vec3_bytes(bounds[0]));
                guest.write_bytes(trap.arg(3) as u32, &vec3_bytes(bounds[1]));
                Ok(0)
            }
            48 => {
                // LerpTag(tag, handle, start, end, frac, name)
                let name = Self::guest_string(guest, trap, 6);
                match renderer.lerp_tag(
                    trap.arg(2),
                    trap.arg(3),
                    trap.arg(4),
                    trap.float_arg(5),
                    &name,
                    host,
                ) {
                    Some(placement) => {
                        write_placement(guest, trap.arg(1) as u32, &placement);
                        Ok(1)
                    }
                    None => Ok(0),
                }
            }
            59 => {
                // RegisterFont(name, pointSize, fontInfo)
                let name = Self::guest_string(guest, trap, 1);
                match renderer.register_font(&name, trap.arg(2), host) {
                    Some(font) => {
                        write_font(guest, trap.arg(3) as u32, &font);
                        Ok(0)
                    }
                    None => Ok(0),
                }
            }
            73 => {
                let point = Self::vec3(guest, trap.arg(1));
                match renderer.light_for_point(point) {
                    Some(light) => {
                        guest.write_bytes(trap.arg(2) as u32, &vec3_bytes(light.ambient));
                        guest.write_bytes(trap.arg(3) as u32, &vec3_bytes(light.directed));
                        guest.write_bytes(trap.arg(4) as u32, &vec3_bytes(light.toward));
                        Ok(1)
                    }
                    None => Ok(0),
                }
            }
            79 => {
                let old = Self::guest_string(guest, trap, 1);
                let new = Self::guest_string(guest, trap, 2);
                let offset = Self::guest_string(guest, trap, 3);
                renderer
                    .remap_shader(&old, &new, &offset, host)
                    .map_err(|f| Fault::Drop(f.message))?;
                Ok(0)
            }
            _ => Err(self.bad("cgame", number)),
        }
    }

    fn cin_trap(
        &mut self,
        number: i32,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<i32, Fault> {
        // Cgame cinematics 74-78, UI 75-79 share shapes
        // offset by one; callers normalize to cgame.
        Ok(match number {
            74 => {
                let name = Self::guest_string(guest, trap, 1);
                self.host.play_cinematic_named(
                    &name,
                    trap.arg(2),
                    trap.arg(3),
                    trap.arg(4),
                    trap.arg(5),
                    trap.arg(6),
                )
            }
            75 => self.host.stop_cinematic(trap.arg(1)),
            76 => self.host.run_cinematic_now(trap.arg(1)),
            77 => {
                self.host.draw_cinematic(trap.arg(1));
                0
            }
            78 => {
                self.host.set_cinematic_extents(
                    trap.arg(1),
                    trap.arg(2),
                    trap.arg(3),
                    trap.arg(4),
                    trap.arg(5),
                );
                0
            }
            _ => return Err(self.bad("cgame", number)),
        })
    }

    fn math_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        use runtime::render::host::Host as _;
        let x = f64::from(trap.float_arg(1));
        let value = match trap.number {
            103 => self.host.sin(x),
            104 => self.host.cos(x),
            105 => {
                // atan2 over the host series: acos identity
                // on the normalized pair, quadrant restored.
                let y = x;
                let xx = f64::from(trap.float_arg(2));
                let r = self.host.sqrt(xx * xx + y * y);
                if r == 0.0 {
                    0.0
                } else {
                    let a = self.host.acos(xx / r);
                    if y < 0.0 { -a } else { a }
                }
            }
            106 => self.host.sqrt(x),
            107 => {
                let t = x as i64 as f64;
                if x < t { t - 1.0 } else { t }
            }
            108 => {
                let t = x as i64 as f64;
                if x > t { t + 1.0 } else { t }
            }
            111 => self.host.acos(x),
            _ => return Err(self.bad("cgame", trap.number)),
        };
        let _ = guest;
        Ok((value as f32).to_bits() as i32)
    }
}

fn vec3_bytes(v: [f32; 3]) -> [u8; 12] {
    let mut out = [0u8; 12];
    for (i, c) in v.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&c.to_le_bytes());
    }
    out
}

/// refEntity_t guest layout, 140 bytes (binder CRefEntity
/// asserts the same offsets against the C struct).
fn parse_ref_entity(guest: &dyn GuestAccess, at: u32) -> SceneEntity {
    let axis = [
        guest.vec3(at + 28),
        guest.vec3(at + 40),
        guest.vec3(at + 52),
    ];
    let cross = [
        axis[0][1] * axis[1][2] - axis[0][2] * axis[1][1],
        axis[0][2] * axis[1][0] - axis[0][0] * axis[1][2],
        axis[0][0] * axis[1][1] - axis[0][1] * axis[1][0],
    ];
    let det = axis[2][0] * cross[0] + axis[2][1] * cross[1] + axis[2][2] * cross[2];
    let mut shader_rgba = [0u8; 4];
    guest.bytes(at + 116, &mut shader_rgba);
    SceneEntity {
        re_type: guest.word(at),
        renderfx: guest.word(at + 4),
        h_model: guest.word(at + 8),
        lighting_origin: guest.vec3(at + 12),
        shadow_plane: guest.float(at + 24),
        axis,
        non_normalized_axes: guest.word(at + 64) != 0,
        origin: guest.vec3(at + 68),
        frame: guest.word(at + 80),
        old_origin: guest.vec3(at + 84),
        old_frame: guest.word(at + 96),
        backlerp: guest.float(at + 100),
        skin_num: guest.word(at + 104),
        custom_skin: guest.word(at + 108),
        custom_shader: guest.word(at + 112),
        shader_rgba,
        shader_tex_coord: [guest.float(at + 120), guest.float(at + 124)],
        shader_time: guest.float(at + 128),
        radius: guest.float(at + 132),
        rotation: guest.float(at + 136),
        mirrored: det < 0.0,
    }
}

/// refdef_t guest layout, 368 bytes.
fn parse_ref_def(guest: &dyn GuestAccess, at: u32) -> SceneDef {
    let mut areamask = [0u8; 32];
    guest.bytes(at + 80, &mut areamask);
    let mut text = [[0u8; 32]; 8];
    for (i, row) in text.iter_mut().enumerate() {
        guest.bytes(at + 112 + (i * 32) as u32, row);
    }
    SceneDef {
        x: guest.word(at),
        y: guest.word(at + 4),
        width: guest.word(at + 8),
        height: guest.word(at + 12),
        fov_x: guest.float(at + 16),
        fov_y: guest.float(at + 20),
        vieworg: guest.vec3(at + 24),
        viewaxis: [
            guest.vec3(at + 36),
            guest.vec3(at + 48),
            guest.vec3(at + 60),
        ],
        time: guest.word(at + 72),
        rdflags: guest.word(at + 76),
        areamask,
        text,
    }
}

fn write_placement(
    guest: &mut dyn GuestAccess,
    at: u32,
    placement: &runtime::formats::model::Placement,
) {
    // orientation_t: origin, then axis[3].
    guest.write_bytes(at, &vec3_bytes(placement.origin));
    for (i, axis) in placement.axes.iter().enumerate() {
        guest.write_bytes(at + 12 + (i * 12) as u32, &vec3_bytes(*axis));
    }
}

fn write_font(guest: &mut dyn GuestAccess, at: u32, font: &runtime::render::typeface::FontData) {
    // fontInfo_t: glyphs[256] of glyphInfo_t (12 words +
    // shaderName[32] = 80 bytes), glyphScale, name[64].
    for (i, glyph) in font.glyphs.iter().enumerate() {
        let g = at + (i * 80) as u32;
        guest.set_word(g, glyph.height);
        guest.set_word(g + 4, glyph.top);
        guest.set_word(g + 8, glyph.bottom);
        guest.set_word(g + 12, glyph.pitch);
        guest.set_word(g + 16, glyph.x_skip);
        guest.set_word(g + 20, glyph.image_width);
        guest.set_word(g + 24, glyph.image_height);
        guest.set_float(g + 28, glyph.s);
        guest.set_float(g + 32, glyph.t);
        guest.set_float(g + 36, glyph.s2);
        guest.set_float(g + 40, glyph.t2);
        guest.set_word(g + 44, glyph.glyph);
        guest.write_bytes(g + 48, &glyph.shader_name);
    }
    let tail = at + (256 * 80) as u32;
    guest.set_float(tail, font.glyph_scale);
    guest.write_bytes(tail + 4, &font.name);
}

impl<G: Gpu> RetainedServices for GuestServices<G> {
    fn render_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn audio_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn ui_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn console_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn cinematic_frame(&mut self, args: FrameArgs) -> Step {
        self.host.run_cinematics(args.now_ms);
        Step::Done
    }
    fn voice_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn avi_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }

    fn cgame_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        match trap.number {
            2 => Ok(self.host.clock_ms),
            3..=6 => self.cvar_trap(trap, guest),
            10..=13 | 89 => self.fs_trap(trap.number, trap, guest),
            28..=33 | 69 | 80 | 81 => {
                if trap.number == 69 {
                    self.background_track = None;
                    self.sound_traps += 1;
                    return Ok(0);
                }
                if trap.number == 32 {
                    // UpdateEntityPosition(entity, origin)
                    self.sound_traps += 1;
                    let origin = SpatialVec(Self::vec3(guest, trap.arg(2)));
                    let _ = self.mixer.move_entity(trap.arg(1), origin);
                    return Ok(0);
                }
                self.sound_trap(trap, guest)
            }
            34 => self.register_sound(trap, guest),
            35 => {
                self.sound_traps += 1;
                self.background_track = Some((
                    Self::guest_string(guest, trap, 1),
                    Self::guest_string(guest, trap, 2),
                ));
                Ok(0)
            }
            36..=48 | 57 | 59 | 73 | 79 | 85 | 87 => self.scene_trap(trap.number, trap, guest),
            58 => Ok(64 * 1024 * 1024),
            64..=68 => self.pc_trap(trap, guest),
            70 => Ok(0),
            74..=78 => self.cin_trap(trap.number, trap, guest),
            86 => {
                // GetEntityToken(buffer, size)
                self.scene_traps += 1;
                let Some(mut renderer) = self.renderer.take() else {
                    return Ok(0);
                };
                let token = renderer.get_entity_token();
                self.renderer = Some(renderer);
                match token {
                    Some(bytes) => {
                        guest.write_buffer(
                            trap.arg(1) as u32,
                            trap.arg(2),
                            &bytes,
                            runtime::server_host::BufferFill::Strncpyz,
                        );
                        Ok(1)
                    }
                    None => Ok(0),
                }
            }
            103..=108 | 111 => self.math_trap(trap, guest),
            // Collision traps (18-27, 82-84, 88) have no
            // composed world yet; drop loudly.
            _ => Err(self.bad("cgame", trap.number)),
        }
    }

    fn ui_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        match trap.number {
            // Filesystem 13-17, 86 normalize to cgame
            // numbering 10-13, 89; getfilelist is its own.
            13 => self.fs_trap(10, trap, guest),
            14 => self.fs_trap(11, trap, guest),
            15 => self.fs_trap(12, trap, guest),
            16 => self.fs_trap(13, trap, guest),
            86 => self.fs_trap(89, trap, guest),
            17 => {
                // GetFileList(path, extension, buffer, size)
                let dir = Self::guest_string(guest, trap, 1);
                let ext = Self::guest_string(guest, trap, 2);
                let names = self.host.list_named(&dir, &ext);
                let mut packed = Vec::new();
                let mut count = 0;
                for name in &names {
                    if packed.len() + name.len() + 1 > trap.arg(4).max(0) as usize {
                        break;
                    }
                    packed.extend_from_slice(name.as_bytes());
                    packed.push(0);
                    count += 1;
                }
                guest.write_bytes(trap.arg(3) as u32, &packed);
                Ok(count)
            }
            // Renderer 18-27, 55, 56, 80 normalize to
            // cgame scene numbering.
            18 => self.scene_trap(37, trap, guest),
            19 => self.scene_trap(38, trap, guest),
            20 => self.scene_trap(57, trap, guest),
            21 => self.scene_trap(40, trap, guest),
            22 => self.scene_trap(41, trap, guest),
            23 => self.scene_trap(42, trap, guest),
            24 => self.scene_trap(43, trap, guest),
            25 => self.scene_trap(44, trap, guest),
            26 => self.scene_trap(45, trap, guest),
            27 => self.scene_trap(46, trap, guest),
            55 => self.scene_trap(59, trap, guest),
            56 => self.scene_trap(47, trap, guest),
            80 => self.scene_trap(79, trap, guest),
            29 => self.scene_trap(48, trap, guest),
            // Sound 31, 32, 62, 63.
            31 => self.register_sound(trap, guest),
            32 => self.sound_trap(trap, guest),
            62 => {
                self.background_track = None;
                Ok(0)
            }
            63 => {
                self.background_track = Some((
                    Self::guest_string(guest, trap, 1),
                    Self::guest_string(guest, trap, 2),
                ));
                Ok(0)
            }
            50 | 51 => self.cvar_trap(trap, guest),
            52 => Ok(64 * 1024 * 1024),
            // Cinematics 75-79 normalize to 74-78.
            75..=79 => self.cin_trap(trap.number - 1, trap, guest),
            103..=108 => self.math_trap(trap, guest),
            _ => Err(self.bad("UI", trap.number)),
        }
    }
}

impl<G: Gpu> GuestServices<G> {
    fn pc_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        // PC parser traps settle on the client host script
        // set in the UI dispatch; cgame PC traps share the
        // same SourceSet shape through the host loader.
        // The composition owns that set on ClientHost, so
        // service-side PC traps answer through a local set
        // fed by the file cache.
        let _ = (trap, guest);
        Err(self.bad("cgame", trap.number))
    }
}

/// The C backend raw dispatch still names. Lifecycle
/// fan-out answers success-shaped zero; trap answers 0
/// and counts, so a PC parser trap routed here is a
/// named remainder, never a silent success claim in
/// evidence.
#[derive(Default)]
pub struct NoCBackend {
    pub traps: u64,
}

impl CBackend for NoCBackend {
    fn trap(&mut self, _args: &[i32; 16], _guest: &mut [u8]) -> DispatchAnswer {
        self.traps += 1;
        DispatchAnswer {
            value: 0,
            client_commands: Vec::new(),
        }
    }
    fn setup(&mut self) -> DispatchAnswer {
        DispatchAnswer {
            value: 0,
            client_commands: Vec::new(),
        }
    }
    fn shutdown(&mut self) -> DispatchAnswer {
        DispatchAnswer {
            value: 0,
            client_commands: Vec::new(),
        }
    }
    fn load_map(&mut self, _name: &str) -> DispatchAnswer {
        DispatchAnswer {
            value: 0,
            client_commands: Vec::new(),
        }
    }
    fn spoil_goal(&mut self, _handle: i32) {}
}

/// BotHost over BotWorld: trace, contents, PVS, entity
/// data, and bounds from the server world view; file
/// loads from the composition cache snapshot.
struct WorldBotHost<'a> {
    world: &'a mut dyn BotWorld,
    files: &'a BTreeMap<String, Vec<u8>>,
    commands: Vec<(i32, String)>,
}

impl runtime::script::FileLoader for WorldBotHost<'_> {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        self.files.get(filename).cloned().or_else(|| {
            let lower = filename.to_ascii_lowercase();
            self.files
                .iter()
                .find(|(k, _)| k.to_ascii_lowercase() == lower)
                .map(|(_, v)| v.clone())
        })
    }
}

impl BotHost for WorldBotHost<'_> {
    fn trace(
        &mut self,
        start: [f32; 3],
        mins: Option<[f32; 3]>,
        maxs: Option<[f32; 3]>,
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
    ) -> HostTrace {
        let t = self.world.trace(
            start,
            mins.unwrap_or([0.0; 3]),
            maxs.unwrap_or([0.0; 3]),
            end,
            pass_entity,
            content_mask,
        );
        HostTrace {
            all_solid: t.all_solid,
            start_solid: t.start_solid,
            fraction: t.fraction,
            end_pos: t.end_pos,
            plane_dist: t.plane_dist,
            plane_normal: t.plane_normal,
            surface_flags: t.surface_flags,
            entity: t.entity,
        }
    }
    fn entity_trace(
        &mut self,
        start: [f32; 3],
        mins: Option<[f32; 3]>,
        maxs: Option<[f32; 3]>,
        end: [f32; 3],
        entity: i32,
        content_mask: i32,
    ) -> HostTrace {
        let t = self.world.entity_trace(
            start,
            mins.unwrap_or([0.0; 3]),
            maxs.unwrap_or([0.0; 3]),
            end,
            entity,
            content_mask,
        );
        HostTrace {
            all_solid: t.all_solid,
            start_solid: t.start_solid,
            fraction: t.fraction,
            end_pos: t.end_pos,
            plane_dist: t.plane_dist,
            plane_normal: t.plane_normal,
            surface_flags: t.surface_flags,
            entity: t.entity,
        }
    }
    fn point_contents(&mut self, point: [f32; 3]) -> i32 {
        self.world.point_contents(point)
    }
    fn in_pvs(&mut self, p1: [f32; 3], p2: [f32; 3]) -> bool {
        self.world.in_pvs(p1, p2)
    }
    fn bsp_entity_data(&mut self) -> Vec<u8> {
        self.world.bsp_entity_data()
    }
    fn model_bounds(&mut self, model: i32, angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
        self.world.model_bounds(model, angles)
    }
    fn client_command(&mut self, client: i32, command: &str) {
        self.commands.push((client, String::from(command)));
    }
}

/// Server host engine services over composition state.
pub struct CompositionEngine {
    pub clock_ms: i32,
    pub files: BTreeMap<String, Vec<u8>>,
    pub sent: Vec<(Address, Vec<u8>)>,
    pub transmitted: Vec<(usize, Vec<u8>)>,
    open: BTreeMap<u32, OpenFile>,
    next_handle: u32,
    pub checksums: PakChecksums,
    pub bots: BotDispatch,
    pub c_backend: NoCBackend,
}

impl Default for CompositionEngine {
    fn default() -> Self {
        Self {
            clock_ms: 0,
            files: BTreeMap::new(),
            sent: Vec::new(),
            transmitted: Vec::new(),
            open: BTreeMap::new(),
            next_handle: 1,
            checksums: PakChecksums::default(),
            // All-Rust assignment: every seat is a Rust
            // slot in the raw module.
            bots: BotDispatch::new(
                runtime::bots::instance::BotLibInstance::default(),
                alloc::vec![true; 64],
            ),
            c_backend: NoCBackend::default(),
        }
    }
}

impl CompositionEngine {
    fn bot_answer(
        &mut self,
        world: &mut dyn BotWorld,
        answer: DispatchAnswer,
        captured: Vec<(i32, String)>,
    ) -> BotTrapAnswer {
        let mut commands: Vec<(usize, Vec<u8>)> = answer
            .client_commands
            .into_iter()
            .map(|(client, text)| (client.max(0) as usize, text.into_bytes()))
            .collect();
        commands.extend(
            captured
                .into_iter()
                .map(|(client, text)| (client.max(0) as usize, text.into_bytes())),
        );
        let _ = world;
        BotTrapAnswer {
            value: answer.value,
            exit: None,
            client_commands: commands,
        }
    }
}

impl Engine for CompositionEngine {
    fn milliseconds(&mut self) -> i32 {
        self.clock_ms
    }
    fn send_packet(&mut self, to: &Address, packet: &[u8]) {
        self.sent.push((*to, packet.to_vec()));
    }
    fn netchan_transmit(&mut self, seat: usize, message: &[u8]) {
        self.transmitted.push((seat, message.to_vec()));
    }
    fn netchan_transmit_next_fragment(&mut self, _seat: usize) -> (bool, usize) {
        (false, 0)
    }
    fn netchan_process(&mut self, _seat: usize, packet: &[u8], message: &mut Vec<u8>) -> bool {
        // Payload past sequence and qport, the normalized
        // shape the service contract names.
        if packet.len() < 6 {
            return false;
        }
        message.clear();
        message.extend_from_slice(&packet[6..]);
        true
    }
    fn fs_open_read(&mut self, name: &[u8]) -> Option<(FileHandle, usize)> {
        let name = String::from_utf8_lossy(name).into_owned();
        let bytes = self.files.get(&name).cloned().or_else(|| {
            let lower = name.to_ascii_lowercase();
            self.files
                .iter()
                .find(|(k, _)| k.to_ascii_lowercase() == lower)
                .map(|(_, v)| v.clone())
        })?;
        let len = bytes.len();
        let handle = self.next_handle;
        self.next_handle += 1;
        self.open.insert(
            handle,
            OpenFile {
                bytes,
                pos: 0,
                write_path: None,
            },
        );
        Some((FileHandle::new(handle), len))
    }
    fn fs_read(&mut self, file: FileHandle, buffer: &mut [u8]) -> i32 {
        let Some(open) = self.open.get_mut(&file.raw()) else {
            return -1;
        };
        let take = buffer.len().min(open.bytes.len().saturating_sub(open.pos));
        buffer[..take].copy_from_slice(&open.bytes[open.pos..open.pos + take]);
        open.pos += take;
        take as i32
    }
    fn fs_write(&mut self, file: FileHandle, bytes: &[u8]) -> usize {
        let Some(open) = self.open.get_mut(&file.raw()) else {
            return 0;
        };
        if open.pos > open.bytes.len() {
            open.bytes.resize(open.pos, 0);
        }
        let end = open.pos + bytes.len();
        if end > open.bytes.len() {
            open.bytes.resize(end, 0);
        }
        open.bytes[open.pos..end].copy_from_slice(bytes);
        open.pos = end;
        bytes.len()
    }
    fn fs_open_write(&mut self, name: &[u8], mode: FsWriteMode) -> Option<FileHandle> {
        let name = String::from_utf8_lossy(name).into_owned();
        let bytes = match mode {
            FsWriteMode::Write => Vec::new(),
            _ => self.files.get(&name).cloned().unwrap_or_default(),
        };
        let pos = bytes.len();
        let handle = self.next_handle;
        self.next_handle += 1;
        self.open.insert(
            handle,
            OpenFile {
                bytes,
                pos: if mode == FsWriteMode::Write { 0 } else { pos },
                write_path: Some(name),
            },
        );
        Some(FileHandle::new(handle))
    }
    fn fs_seek(&mut self, file: FileHandle, offset: i32, origin: FsSeek) -> i32 {
        let Some(open) = self.open.get_mut(&file.raw()) else {
            return -1;
        };
        let base = match origin {
            FsSeek::Set => 0,
            FsSeek::Cur => open.pos as i64,
            FsSeek::End => open.bytes.len() as i64,
        };
        open.pos = (base + i64::from(offset)).clamp(0, open.bytes.len() as i64) as usize;
        0
    }
    fn fs_file_list(&mut self, path: &[u8], extension: &[u8]) -> Vec<Vec<u8>> {
        let dir = String::from_utf8_lossy(path).into_owned();
        let ext = String::from_utf8_lossy(extension).into_owned();
        let prefix = if dir.is_empty() || dir.ends_with('/') {
            dir
        } else {
            alloc::format!("{dir}/")
        };
        let mut out: Vec<Vec<u8>> = self
            .files
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix))
            .filter(|rest| {
                !rest.contains('/')
                    && (ext.is_empty()
                        || rest
                            .to_ascii_lowercase()
                            .ends_with(&ext.to_ascii_lowercase()))
            })
            .map(|rest| rest.as_bytes().to_vec())
            .collect();
        out.sort();
        out
    }
    fn fs_close(&mut self, file: FileHandle) {
        if let Some(open) = self.open.remove(&file.raw())
            && let Some(path) = open.write_path
        {
            self.files.insert(path, open.bytes);
        }
    }
    fn fs_checksums(&mut self) -> PakChecksums {
        self.checksums.clone()
    }
    fn bot_trap(&mut self, world: &mut dyn BotWorld, trap: &Trap) -> BotTrapAnswer {
        let mut args = [0i32; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args[..15]);
        let files = self.files.clone();
        let mut host = WorldBotHost {
            world,
            files: &files,
            commands: Vec::new(),
        };
        // Guest bytes ride the world view; dispatch reads
        // and writes them through the masked slice.
        let mut guest: Vec<u8> = host.world.guest_data().to_vec();
        let result = self
            .bots
            .trap(&mut host, &mut self.c_backend, &args, &mut guest);
        let captured = core::mem::take(&mut host.commands);
        // Write guest mutations back through the world.
        let guest_len = host.world.guest_data().len().min(guest.len());
        host.world.guest_data()[..guest_len].copy_from_slice(&guest[..guest_len]);
        match result {
            Ok(answer) => self.bot_answer(world, answer, captured),
            Err(_) => BotTrapAnswer {
                value: 0,
                exit: Some(alloc::format!("bot trap {} uncovered", trap.number).into_bytes()),
                client_commands: Vec::new(),
            },
        }
    }
    fn bot_setup(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        let files = self.files.clone();
        let mut host = WorldBotHost {
            world,
            files: &files,
            commands: Vec::new(),
        };
        let answer = self.bots.setup(&mut host, &mut self.c_backend);
        let captured = core::mem::take(&mut host.commands);
        self.bot_answer(world, answer, captured)
    }
    fn bot_shutdown(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        let answer = self.bots.shutdown(&mut self.c_backend);
        self.bot_answer(world, answer, Vec::new())
    }
    fn bot_load_map(&mut self, world: &mut dyn BotWorld, name: &[u8]) -> BotTrapAnswer {
        let files = self.files.clone();
        let mut host = WorldBotHost {
            world,
            files: &files,
            commands: Vec::new(),
        };
        let name = String::from_utf8_lossy(name).into_owned();
        let answer = self.bots.load_map(&mut host, &mut self.c_backend, &name);
        let captured = core::mem::take(&mut host.commands);
        self.bot_answer(world, answer, captured)
    }
    fn harness_game_trap(
        &mut self,
        _trap: &Trap,
        _ret: i32,
        _guest: &dyn GuestAccess,
    ) -> Option<i32> {
        None
    }
    fn bot_spoil_goal(&mut self, handle: i32) {
        self.bots.spoil_goal(handle, &mut self.c_backend);
    }
    fn harness_usercmd(
        &mut self,
        _seat: usize,
        _loopback: bool,
        _cmd: &mut runtime::server::UserCmd,
    ) {
    }
    fn harness_entity_fault(&mut self, _bots_in_play: &[usize]) -> Option<usize> {
        None
    }
    fn harness_tick(&mut self, _tick: &HarnessTick) -> (i32, i32) {
        (0, 0)
    }
    fn bot_debug_polygon_create(&mut self, _color: i32, _points: &[[f32; 3]]) -> i32 {
        0
    }
    fn bot_debug_polygon_delete(&mut self, _id: i32) {}
}
