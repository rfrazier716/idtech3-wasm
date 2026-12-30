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
//! player. Collision traps settle on a composed
//! `collision::Space` loaded from cache or packs, PC
//! parser traps on a shared script `SourceSet` fed by
//! the same files, and the background track streams
//! decoded PCM into mixer raw stream 0, intro then loop.
//!
//! `CompositionEngine` is the server host's `Engine`:
//! filesystem over the same cache shape, packets queued
//! as values for the transport leg, and bot traps served
//! by the Rust `BotDispatch` with an all-Rust assignment.
//! The C backend dispatch still names serves the PC
//! parser traps (204, 578-581) from the shared script
//! `SourceSet` over the composition files, so bot PC
//! traps no longer route to a C stub; lifecycle fan-out
//! answers success-shaped zero and any other trap
//! routed there answers 0 and is counted, never a
//! silent success claim. Selecting C botlib still
//! faults at server init in composition.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use runtime::audio::MixSettings;
use runtime::audio::Mixer;
use runtime::audio::bank::Reservation;
use runtime::audio::spatial::SpatialVec;
use runtime::bots::dispatch::{BotDispatch, CBackend, DispatchAnswer};
use runtime::bots::instance::{BotHost, HostTrace};
use runtime::client::Step;
use runtime::collision::{Bounds, Pose, Rules, Scratch, Space, Sweep, Trace, Vec3};
use runtime::engine::client::services::{FrameArgs, InputService, RetainedServices};
use runtime::engine::server::{
    Address, BotTrapAnswer, BotWorld, Engine, FileHandle, FsSeek, FsWriteMode, HarnessTick,
    PakChecksums, VmExport,
};
use runtime::guest::{GuestAccess, Trap};
use runtime::render::gpu::Gpu;
use runtime::render::renderer::Renderer;
use runtime::render::scene3d::{SceneDef, SceneEntity, ScenePolyVert};
use runtime::script::{FileLoader, SourceSet};
use runtime::{ClientCore, Cvars, Fault, GuestCopy, Output};

use crate::composition::CompositionHost;
use crate::contract::HostRequest;
use crate::instrument::{self, Guest, Instrument};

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

/// Decoded background track streaming into mixer raw
/// stream 0. Whole-file decode beside the product, the
/// same shape background sound install uses; the feed
/// leg tops the ring up per step and rolls intro into
/// loop, then loop into itself, as `S_UpdateBackgroundTrack`
/// does over codec streams.
pub struct BackgroundTrack {
    pcm: Vec<u8>,
    rate: u32,
    width: u8,
    channels: u16,
    pos_frames: usize,
    loop_name: String,
}

impl BackgroundTrack {
    fn frames(&self) -> usize {
        let frame_bytes = usize::from(self.width) * usize::from(self.channels);
        self.pcm.len().checked_div(frame_bytes).unwrap_or(0)
    }
}

/// Decode a background track file: WAV directly, Ogg
/// Vorbis and Ogg Opus through the formats decoders.
/// Returns interleaved PCM, rate, sample width, channels.
fn decode_track(bytes: &[u8]) -> Option<(Vec<u8>, u32, u8, u16)> {
    if let Ok(wav) = runtime::formats::wav::parse_wav(bytes) {
        return Some((
            wav.pcm.to_vec(),
            wav.meta.sample_rate,
            wav.meta.sample_width,
            wav.meta.channels,
        ));
    }
    if let Ok(mut decoder) = runtime::formats::vorbis::VorbisDecoder::new(bytes) {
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
            return Some((raw, info.sample_rate, 2, info.channels as u16));
        }
    }
    if let Ok((info, pcm)) = runtime::formats::opus::decode_opus_file(bytes)
        && !pcm.is_empty()
    {
        let raw: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
        return Some((raw, info.sample_rate, 2, info.channels as u16));
    }
    None
}

/// Script file loader over the composition cache and
/// mounted packs, the cgame PC trap feed.
struct HostLoader<'a>(&'a mut CompositionHost);

impl FileLoader for HostLoader<'_> {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        self.0.read_named(filename)
    }
}

/// Script file loader over a synced file snapshot, the
/// bot PC trap feed.
struct SnapshotLoader<'a>(&'a BTreeMap<String, Vec<u8>>);

impl FileLoader for SnapshotLoader<'_> {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        self.0.get(filename).cloned().or_else(|| {
            let lower = filename.to_ascii_lowercase();
            self.0
                .iter()
                .find(|(k, _)| k.to_ascii_lowercase() == lower)
                .map(|(_, v)| v.clone())
        })
    }
}

/// The retained services of the composed client host.
pub struct GuestServices<G: Gpu + 'static> {
    pub renderer: Option<Box<Renderer<G>>>,
    pub host: CompositionHost,
    pub mixer: Mixer,
    pub cvars: Cvars,
    pub out: Output,
    files: BTreeMap<i32, OpenFile>,
    next_file: i32,
    pub scene_traps: u64,
    pub sound_traps: u64,
    pub collision_traps: u64,
    pub background_track: Option<(String, String)>,
    pub background: Option<BackgroundTrack>,
    pub space: Space,
    scratch: Scratch,
    pub script: SourceSet,
    pub instruments: instrument::Shared,
}

impl<G: Gpu> GuestServices<G> {
    pub fn new(host: CompositionHost, mixer: Mixer) -> Self {
        Self::with_instruments(host, mixer, instrument::shared())
    }
    pub fn with_instruments(
        host: CompositionHost,
        mixer: Mixer,
        instruments: instrument::Shared,
    ) -> Self {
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
            collision_traps: 0,
            background_track: None,
            background: None,
            space: Space::new(),
            scratch: Scratch::default(),
            script: SourceSet::new(),
            instruments,
        }
    }

    pub fn load_collision(&mut self, bytes: &[u8]) -> bool {
        self.space.load(bytes, &mut self.scratch).is_ok()
    }

    /// Cbot navigation offer over the composed collision
    /// world. Profiling feature only; distribution builds
    /// carry none of this.
    #[cfg(feature = "cbot")]
    pub fn cbot_load_map(
        &mut self,
        host: &mut runtime::CbotHost,
        aas: Option<&[u8]>,
        expected_checksum: i32,
    ) -> runtime::cbot_host::NavLoad {
        host.load_map(aas, &self.space, expected_checksum)
    }

    /// One cbot decision over the composed collision
    /// world, lending the existing space and scratch.
    #[cfg(feature = "cbot")]
    pub fn cbot_decide(
        &mut self,
        host: &mut runtime::CbotHost,
        settings: &runtime::cbot_host::CbotSettings,
        frame: &runtime::cbot_host::CbotFrame<'_>,
    ) -> runtime::cbot_host::CbotAnswer {
        host.decide(settings, frame, &self.space, &mut self.scratch)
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
            runtime::guest::BufferFill::Strncpyz,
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
                    runtime::guest::BufferFill::Strncpyz,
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
                            // Nullable handle pointer: C
                            // FS_FOpenFileByMode with a null
                            // file only tests existence.
                            if trap.arg(2) != 0 {
                                guest.set_word(trap.arg(2) as u32, 0);
                            }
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
                if trap.arg(2) != 0 {
                    guest.set_word(trap.arg(2) as u32, handle);
                }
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
        let name = Self::guest_string(guest, trap, 1);
        Ok(self.register_sound_named(&name))
    }

    fn register_sound_named(&mut self, name: &str) -> i32 {
        self.sound_traps += 1;
        let now = self.host.clock_ms;
        match self.mixer.reserve_sound(name) {
            Ok(Reservation::Ready(id)) => id.0 as i32,
            Ok(Reservation::NeedsLoad(id)) => {
                // Install from the cache and packs: WAV
                // directly, Ogg Vorbis and Opus through
                // the formats decoders (E3 legs).
                let installed = self.host.read_named(name).is_some_and(|bytes| {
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
                    return 0;
                }
                id.0 as i32
            }
            Err(_) => 0,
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

    /// `S_StartBackgroundTrack(intro, loop)`: empty intro
    /// stops, empty loop loops the intro. Decode failure
    /// leaves no stream, as a codec open failure does.
    pub fn start_background(&mut self, intro: &str, loop_name: &str) {
        self.sound_traps += 1;
        if intro.is_empty() {
            self.stop_background();
            return;
        }
        let loop_name = if loop_name.is_empty() {
            intro
        } else {
            loop_name
        };
        self.background_track = Some((String::from(intro), String::from(loop_name)));
        self.background = self
            .host
            .read_named(intro)
            .and_then(|bytes| decode_track(&bytes))
            .map(|(pcm, rate, width, channels)| BackgroundTrack {
                pcm,
                rate,
                width,
                channels,
                pos_frames: 0,
                loop_name: String::from(loop_name),
            });
    }

    /// `S_StopBackgroundTrack`: close the stream and
    /// reset raw stream 0.
    pub fn stop_background(&mut self) {
        self.background_track = None;
        self.background = None;
        self.mixer.reset_raw_stream(0);
    }

    /// `S_UpdateBackgroundTrack`: top mixer raw stream 0
    /// up from the decoded track at music volume, rolling
    /// intro into loop and loop into itself at the end.
    pub fn feed_background(&mut self, settings: &MixSettings) {
        loop {
            let Some(track) = self.background.as_ref() else {
                return;
            };
            let want =
                self.mixer
                    .music_pull_frames(track.rate, track.width, track.channels, 64 * 1024);
            if want == 0 {
                return;
            }
            let track = self.background.as_mut().expect("checked");
            let remaining = track.frames().saturating_sub(track.pos_frames);
            if remaining == 0 {
                // Roll into the loop track; a loop that
                // will not decode ends the stream.
                let loop_name = track.loop_name.clone();
                match self
                    .host
                    .read_named(&loop_name)
                    .and_then(|bytes| decode_track(&bytes))
                {
                    Some((pcm, rate, width, channels)) => {
                        self.background = Some(BackgroundTrack {
                            pcm,
                            rate,
                            width,
                            channels,
                            pos_frames: 0,
                            loop_name,
                        });
                        continue;
                    }
                    None => {
                        self.background = None;
                        return;
                    }
                }
            }
            let take = want.min(remaining);
            let frame_bytes = usize::from(track.width) * usize::from(track.channels);
            let start = track.pos_frames * frame_bytes;
            let chunk: Vec<u8> = track.pcm[start..start + take * frame_bytes].to_vec();
            let (rate, width, channels) = (track.rate, track.width, track.channels);
            track.pos_frames += take;
            self.mixer.push_raw_samples(
                0,
                take,
                rate,
                width,
                channels,
                &chunk,
                settings.music_volume,
                -1,
                settings,
            );
            if take < want {
                continue;
            }
            return;
        }
    }

    fn pose(guest: &dyn GuestAccess, origin_addr: i32, angles_addr: i32) -> Pose {
        let origin = Vec3(Self::vec3(guest, origin_addr));
        let axes = if angles_addr == 0 {
            None
        } else {
            // AngleVectors forward, right, up; the pose
            // basis is [forward, -right, up].
            let (forward, right, up) =
                runtime::shim::shared::angle_vectors(Self::vec3(guest, angles_addr));
            Some([
                Vec3(forward),
                Vec3([-right[0], -right[1], -right[2]]),
                Vec3(up),
            ])
        };
        Pose { origin, axes }
    }

    fn bounds(guest: &dyn GuestAccess, mins_addr: i32, maxs_addr: i32) -> Bounds {
        Bounds {
            mins: Vec3(Self::vec3(guest, mins_addr)),
            maxs: Vec3(Self::vec3(guest, maxs_addr)),
        }
    }

    /// Collision traps 18-27, 82-84, and in-PVS 88,
    /// settled on the composed collision world. Load
    /// model (21) has no C case in the retained dispatch
    /// and drops loudly here too.
    fn collision_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        self.collision_traps += 1;
        match trap.number {
            18 => {
                // CM_LoadMap(name): BSP bytes from cache
                // or packs into the collision world.
                let name = Self::guest_string(guest, trap, 1);
                let bytes = self
                    .host
                    .read_named(&name)
                    .ok_or_else(|| Fault::Drop(alloc::format!("CM_LoadMap: {name} not found")))?;
                self.space
                    .load(&bytes, &mut self.scratch)
                    .map_err(|_| Fault::Drop(alloc::format!("CM_LoadMap: {name} is not a BSP")))?;
                Ok(0)
            }
            19 => Ok(self.space.submodel_count() as i32),
            20 => self.space.submodel_handle(trap.arg(1)).map_err(|_| {
                Fault::Drop(alloc::format!("CM_InlineModel: bad index {}", trap.arg(1)))
            }),
            22 | 82 => {
                let bounds = Self::bounds(guest, trap.arg(1), trap.arg(2));
                Ok(self.space.set_temp_box(bounds, trap.number == 82).handle())
            }
            23 => {
                let point = Vec3(Self::vec3(guest, trap.arg(1)));
                match self.space.contents_at(point, trap.arg(2)) {
                    Ok((contents, _)) => Ok(contents),
                    Err(_) => Err(Fault::Drop(alloc::format!(
                        "CM_PointContents: bad handle {}",
                        trap.arg(2)
                    ))),
                }
            }
            24 => {
                let point = Vec3(Self::vec3(guest, trap.arg(1)));
                let pose = Self::pose(guest, trap.arg(3), trap.arg(4));
                match self.space.contents_at_pose(point, trap.arg(2), pose) {
                    Ok((contents, _)) => Ok(contents),
                    Err(_) => Err(Fault::Drop(alloc::format!(
                        "CM_TransformedPointContents: bad handle {}",
                        trap.arg(2)
                    ))),
                }
            }
            25 | 83 => {
                let sweep = Sweep {
                    start: Vec3(Self::vec3(guest, trap.arg(2))),
                    end: Vec3(Self::vec3(guest, trap.arg(3))),
                    bounds: Self::bounds(guest, trap.arg(4), trap.arg(5)),
                    mask: trap.arg(7),
                    capsule: trap.number == 83,
                };
                if !self.space.is_loaded() {
                    // No map: clear miss, the contents
                    // and in-PVS no-map shape.
                    let trace = Trace {
                        fraction: 1.0,
                        end_pos: sweep.end,
                        ..Trace::default()
                    };
                    write_trace(guest, trap.arg(1) as u32, &trace);
                    return Ok(0);
                }
                let outcome = self
                    .space
                    .sweep(trap.arg(6), sweep, Rules::default(), &mut self.scratch)
                    .map_err(|_| {
                        Fault::Drop(alloc::format!("CM_BoxTrace: bad handle {}", trap.arg(6)))
                    })?;
                self.space.record_outcome(&outcome);
                write_trace(guest, trap.arg(1) as u32, &outcome.trace);
                Ok(0)
            }
            26 | 84 => {
                let sweep = Sweep {
                    start: Vec3(Self::vec3(guest, trap.arg(2))),
                    end: Vec3(Self::vec3(guest, trap.arg(3))),
                    bounds: Self::bounds(guest, trap.arg(4), trap.arg(5)),
                    mask: trap.arg(7),
                    capsule: trap.number == 84,
                };
                let pose = Self::pose(guest, trap.arg(8), trap.arg(9));
                if !self.space.is_loaded() {
                    let trace = Trace {
                        fraction: 1.0,
                        end_pos: sweep.end,
                        ..Trace::default()
                    };
                    write_trace(guest, trap.arg(1) as u32, &trace);
                    return Ok(0);
                }
                let outcome = self
                    .space
                    .sweep_transformed(
                        trap.arg(6),
                        sweep,
                        pose,
                        Rules::default(),
                        &mut self.scratch,
                    )
                    .map_err(|_| {
                        Fault::Drop(alloc::format!(
                            "CM_TransformedBoxTrace: bad handle {}",
                            trap.arg(6)
                        ))
                    })?;
                self.space.record_outcome(&outcome);
                write_trace(guest, trap.arg(1) as u32, &outcome.trace);
                Ok(0)
            }
            27 => {
                // MarkFragments(numPoints, points,
                // projection, maxPoints, pointBuffer,
                // maxFragments, fragmentBuffer) on the
                // renderer world, as re.MarkFragments.
                let num_points = trap.arg(1).max(0) as usize;
                let base = trap.arg(2) as u32;
                let points: Vec<[f32; 3]> = (0..num_points)
                    .map(|i| guest.vec3(base + (i * 12) as u32))
                    .collect();
                let proj = Self::vec3(guest, trap.arg(3));
                let Some(mut renderer) = self.renderer.take() else {
                    return Ok(0);
                };
                let output = renderer.mark_fragments(
                    &points,
                    proj,
                    trap.arg(4).max(0) as usize,
                    trap.arg(6).max(0) as usize,
                );
                self.renderer = Some(renderer);
                let Some(output) = output else {
                    return Ok(0);
                };
                for (i, point) in output.points.iter().enumerate() {
                    guest.write_bytes(trap.arg(5) as u32 + (i * 12) as u32, &vec3_bytes(*point));
                }
                for (i, (first, count)) in output.fragments.iter().enumerate() {
                    let at = trap.arg(7) as u32 + (i * 8) as u32;
                    guest.set_word(at, *first);
                    guest.set_word(at + 4, *count);
                }
                Ok(output.fragments.len() as i32)
            }
            88 => {
                // R_inPVS(p1, p2): no map or no visibility
                // data answers visible, as CM_InViewPVS.
                let eye = Vec3(Self::vec3(guest, trap.arg(1)));
                let target = Vec3(Self::vec3(guest, trap.arg(2)));
                Ok(i32::from(self.space.sees(eye, target).unwrap_or(true)))
            }
            _ => Err(self.bad("cgame", trap.number)),
        }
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

/// Slice-backed GuestAccess so harness scene records
/// reuse the guest layout parsers verbatim.
#[cfg(feature = "harness")]
struct SliceGuest<'a>(&'a [u8]);
#[cfg(feature = "harness")]
impl GuestAccess for SliceGuest<'_> {
    fn size(&self) -> u32 {
        self.0.len() as u32
    }
    fn byte(&self, a: u32) -> u8 {
        self.0.get(a as usize).copied().unwrap_or(0)
    }
    fn set_byte(&mut self, _a: u32, _v: u8) {}
    fn data_mut(&mut self) -> &mut [u8] {
        &mut []
    }
    fn data(&self) -> &[u8] {
        self.0
    }
}

#[cfg(feature = "harness")]
impl<G: Gpu> GuestServices<G> {
    /// Harness scene leg (cl_harness.c Harness_DrawScene
    /// port): records of op, size, data in 32-bit words;
    /// media numbered from 1; drawn instead of cgame while
    /// harness_scene names the file. Returns mark pieces.
    /// Bad records error loudly, never silently skip.
    pub fn draw_harness_scene(&mut self, bytes: &[u8], frame: i32) -> Result<i32, String> {
        let Some(mut renderer) = self.renderer.take() else {
            return Err(String::from("harness_scene: no renderer"));
        };
        let result = self.draw_harness_scene_live(&mut renderer, bytes, frame);
        self.renderer = Some(renderer);
        result
    }

    fn draw_harness_scene_live(
        &mut self,
        renderer: &mut Renderer<G>,
        bytes: &[u8],
        frame: i32,
    ) -> Result<i32, String> {
        let word = |at: usize| -> i32 {
            bytes
                .get(at..at + 4)
                .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
                .unwrap_or(0)
        };
        let float = |at: usize| f32::from_bits(word(at) as u32);
        let vec3 = |at: usize| [float(at), float(at + 4), float(at + 8)];
        let mut media = [0i32; 128];
        let mut num_media = 1usize;
        let mut pieces = 0i32;
        renderer.clear_scene();
        let mut at = 0usize;
        while at + 8 <= bytes.len() {
            let op = word(at);
            let size = word(at + 4);
            if size < 0 || at + 8 + size as usize > bytes.len() {
                return Err(alloc::format!("harness_scene: bad record {op} size {size}"));
            }
            let data = at + 8;
            let guest = SliceGuest(bytes);
            match op {
                1..=3 if num_media < 128 => {
                    let name: String = bytes[data..data + size as usize]
                        .iter()
                        .take_while(|b| **b != 0)
                        .map(|b| *b as char)
                        .collect();
                    media[num_media] = match op {
                        1 => renderer.register_model(&name, &mut self.host),
                        2 => renderer.register_skin(&name, &mut self.host),
                        _ => renderer
                            .register_shader(&name, true, &mut self.host)
                            .map_err(|f| f.message)?,
                    };
                    num_media += 1;
                }
                4 if size == 140 => {
                    let mut ent = parse_ref_entity(&guest, data as u32);
                    let map = |h: i32| media.get(h.max(0) as usize).copied().unwrap_or(0);
                    ent.h_model = map(ent.h_model);
                    ent.custom_skin = map(ent.custom_skin);
                    ent.custom_shader = map(ent.custom_shader);
                    renderer.add_ref_entity(ent, &mut self.host);
                }
                5 => {
                    let shader = media.get(word(data).max(0) as usize).copied().unwrap_or(0);
                    let count = ((size - 4) / 24).max(0) as usize;
                    let verts: Vec<ScenePolyVert> = (0..count)
                        .map(|v| {
                            let va = data + 4 + v * 24;
                            let mut modulate = [0u8; 4];
                            modulate.copy_from_slice(&bytes[va + 20..va + 24]);
                            ScenePolyVert {
                                xyz: vec3(va),
                                st: [float(va + 12), float(va + 16)],
                                modulate,
                            }
                        })
                        .collect();
                    renderer.add_poly(shader, &verts, &mut self.host);
                }
                6 if size == 28 => {
                    renderer.add_light(
                        vec3(data),
                        float(data + 24),
                        [float(data + 12), float(data + 16), float(data + 20)],
                        false,
                    );
                }
                7 if size == 108 => {
                    let shader = media.get(word(data).max(0) as usize).copied().unwrap_or(0);
                    let corners: Vec<[f32; 3]> = (0..4).map(|i| vec3(data + 4 + i * 12)).collect();
                    if let Some(out) = renderer.mark_fragments(&corners, vec3(data + 52), 384, 128)
                    {
                        pieces += out.fragments.len() as i32;
                        for (first, count) in &out.fragments {
                            let count = (*count).min(10);
                            let verts: Vec<ScenePolyVert> = (0..count)
                                .map(|j| {
                                    let xyz = out.points[(*first + j) as usize];
                                    let delta = [
                                        xyz[0] - float(data + 64),
                                        xyz[1] - float(data + 68),
                                        xyz[2] - float(data + 72),
                                    ];
                                    let dot = |axis: usize| {
                                        delta[0] * float(axis)
                                            + delta[1] * float(axis + 4)
                                            + delta[2] * float(axis + 8)
                                    };
                                    let mut modulate = [0u8; 4];
                                    modulate.copy_from_slice(&bytes[data + 104..data + 108]);
                                    ScenePolyVert {
                                        xyz,
                                        modulate,
                                        st: [
                                            0.5 + dot(data + 76) * float(data + 100),
                                            0.5 + dot(data + 88) * float(data + 100),
                                        ],
                                    }
                                })
                                .collect();
                            renderer.add_poly(shader, &verts, &mut self.host);
                        }
                    }
                }
                8 if size == 368 => {
                    let mut scene = parse_ref_def(&guest, data as u32);
                    scene.time += frame * 50;
                    renderer
                        .render_scene(&scene, &mut self.host)
                        .map_err(|f| f.message)?;
                }
                _ => return Err(alloc::format!("harness_scene: bad record {op}")),
            }
            at += 8 + size as usize;
        }
        Ok(pieces)
    }
}

impl<G: Gpu> GuestServices<G> {
    /// Renderer load_world leg for the map command, so
    /// harness scenes and cgame draw the world geometry.
    pub fn load_world(&mut self, name: &str) -> Result<(), String> {
        let Some(mut renderer) = self.renderer.take() else {
            return Err(String::from("load_world: no renderer"));
        };
        let result = renderer
            .load_world(name, &mut self.host)
            .map_err(|f| f.message);
        self.renderer = Some(renderer);
        result
    }

    pub fn queue_screenshot(&mut self, name: &str) {
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.queue_screenshot(Some(name), true, &mut self.host);
        }
    }
}

/// Writes `trace_t` (56 bytes: allsolid 0, startsolid
/// 4, fraction 8, endpos 12, plane normal 24, dist 36,
/// type 40, signbits 41, surfaceFlags 44, contents 48,
/// entityNum 52), the server host layout.
fn write_trace(guest: &mut dyn GuestAccess, at: u32, trace: &Trace) {
    guest.set_word(at, i32::from(trace.all_solid));
    guest.set_word(at + 4, i32::from(trace.start_solid));
    guest.set_float(at + 8, trace.fraction);
    guest.write_bytes(at + 12, &vec3_bytes(trace.end_pos.0));
    guest.write_bytes(at + 24, &vec3_bytes(trace.plane.normal.0));
    guest.set_float(at + 36, trace.plane.dist);
    guest.set_byte(at + 40, trace.plane.plane_type);
    guest.set_byte(at + 41, trace.plane.sign_mask);
    guest.set_byte(at + 42, 0);
    guest.set_byte(at + 43, 0);
    guest.set_word(at + 44, trace.surface_flags);
    guest.set_word(at + 48, trace.contents);
    guest.set_word(at + 52, trace.entity_num);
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
    fn pak_facts(&mut self) -> Option<runtime::client::PakFacts> {
        Some(self.host.pak_facts())
    }

    fn guest_call_hook(
        &mut self,
        kind: i32,
        after: bool,
        export: (i32, [i32; 3], usize),
        guest: &dyn GuestAccess,
        value: i32,
    ) {
        let mut instruments = self.instruments.borrow_mut();
        if kind == 0 {
            instruments.cgame_call(after, export, guest.data(), value);
        } else {
            instruments.ui_call(after, export, guest.data(), value);
        }
    }
    fn guest_trap_hook(
        &mut self,
        kind: i32,
        after: bool,
        trap: &Trap,
        guest: &dyn GuestAccess,
        value: i32,
    ) {
        let mut instruments = self.instruments.borrow_mut();
        let which = if kind == 0 { Guest::Cgame } else { Guest::Ui };
        if after {
            instruments.trap_answered(which, trap, guest.data(), value);
            if kind == 0 {
                instruments.cgame_trap_answered(trap, guest, value);
            }
        } else {
            instruments.trap(which, trap, guest.data());
        }
    }
    fn guest_load_hook(
        &mut self,
        kind: i32,
        guest: &[u8],
        restart: bool,
        code_len: i32,
        stack: i32,
    ) {
        let which = if kind == 0 { Guest::Cgame } else { Guest::Ui };
        self.instruments
            .borrow_mut()
            .guest_load(which, guest, restart, code_len, stack);
    }
    fn guest_free_hook(&mut self, kind: i32, _guest: &[u8]) {
        let which = if kind == 0 { Guest::Cgame } else { Guest::Ui };
        self.instruments.borrow_mut().guest_free(which);
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    // Typed native capability surface: the same renderer, mixer,
    // pack and cvar state the trap methods settle against, so a
    // native registration and a QVM registration are one call.
    // Counters bump as the trap legs bump them.
    fn native_register_model(&mut self, name: &[u8]) -> runtime::engine::contracts::ModelHandle {
        self.scene_traps += 1;
        let name = String::from_utf8_lossy(name).into_owned();
        let Some(mut renderer) = self.renderer.take() else {
            return runtime::engine::contracts::ModelHandle(0);
        };
        let handle = renderer.register_model(&name, &mut self.host);
        self.renderer = Some(renderer);
        runtime::engine::contracts::ModelHandle(handle)
    }
    fn native_register_skin(&mut self, name: &[u8]) -> runtime::engine::contracts::SkinHandle {
        self.scene_traps += 1;
        let name = String::from_utf8_lossy(name).into_owned();
        let Some(mut renderer) = self.renderer.take() else {
            return runtime::engine::contracts::SkinHandle(0);
        };
        let handle = renderer.register_skin(&name, &mut self.host);
        self.renderer = Some(renderer);
        runtime::engine::contracts::SkinHandle(handle)
    }
    fn native_register_shader(
        &mut self,
        name: &[u8],
        no_mip: bool,
    ) -> runtime::engine::contracts::ShaderHandle {
        self.scene_traps += 1;
        let name = String::from_utf8_lossy(name).into_owned();
        let Some(mut renderer) = self.renderer.take() else {
            return runtime::engine::contracts::ShaderHandle(0);
        };
        // register_shader's mip flag is the trap table's:
        // CG_R_REGISTERSHADER (39) passes true, NOMIP (57) false.
        let handle = renderer
            .register_shader(&name, !no_mip, &mut self.host)
            .unwrap_or(0);
        self.renderer = Some(renderer);
        runtime::engine::contracts::ShaderHandle(handle)
    }
    fn native_register_font(&mut self, name: &[u8], point_size: i32) {
        self.scene_traps += 1;
        let name = String::from_utf8_lossy(name).into_owned();
        if let Some(mut renderer) = self.renderer.take() {
            let _ = renderer.register_font(&name, point_size, &mut self.host);
            self.renderer = Some(renderer);
        }
    }
    fn native_register_sound(&mut self, name: &[u8]) -> runtime::engine::contracts::SoundHandle {
        let name = String::from_utf8_lossy(name).into_owned();
        runtime::engine::contracts::SoundHandle(self.register_sound_named(&name))
    }
    fn native_model_bounds(
        &mut self,
        model: runtime::engine::contracts::ModelHandle,
    ) -> Option<([f32; 3], [f32; 3])> {
        self.scene_traps += 1;
        let renderer = self.renderer.as_ref()?;
        let bounds = renderer.model_bounds(model.0);
        Some((bounds[0], bounds[1]))
    }
    fn native_tag_transform(
        &mut self,
        model: runtime::engine::contracts::ModelHandle,
        start_frame: i32,
        end_frame: i32,
        fraction: f32,
        tag: &[u8],
    ) -> Option<([[f32; 3]; 3], [f32; 3])> {
        self.scene_traps += 1;
        let tag = String::from_utf8_lossy(tag).into_owned();
        let renderer = self.renderer.as_ref()?;
        renderer
            .lerp_tag(model.0, start_frame, end_frame, fraction, &tag, &self.host)
            .map(|placement| (placement.axes, placement.origin))
    }
    fn native_remap_shader(&mut self, old: &[u8], new: &[u8], offset: &[u8]) {
        self.scene_traps += 1;
        let old = String::from_utf8_lossy(old).into_owned();
        let new = String::from_utf8_lossy(new).into_owned();
        let offset = String::from_utf8_lossy(offset).into_owned();
        if let Some(mut renderer) = self.renderer.take() {
            let _ = renderer.remap_shader(&old, &new, &offset, &mut self.host);
            self.renderer = Some(renderer);
        }
    }
    fn native_load_world(&mut self, name: &[u8]) -> Result<(), Fault> {
        self.scene_traps += 1;
        let name = String::from_utf8_lossy(name).into_owned();
        let Some(mut renderer) = self.renderer.take() else {
            return Ok(());
        };
        let result = renderer
            .load_world(&name, &mut self.host)
            .map_err(|f| Fault::Drop(f.message));
        self.renderer = Some(renderer);
        result
    }
    fn native_scene_clear(&mut self) {
        self.scene_traps += 1;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.clear_scene();
        }
    }
    fn native_scene_add_entity(&mut self, entity: &runtime::engine::contracts::SceneEntity) {
        self.scene_traps += 1;
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };
        let axis = entity.axis;
        let cross = [
            axis[0][1] * axis[1][2] - axis[0][2] * axis[1][1],
            axis[0][2] * axis[1][0] - axis[0][0] * axis[1][2],
            axis[0][0] * axis[1][1] - axis[0][1] * axis[1][0],
        ];
        let det = axis[2][0] * cross[0] + axis[2][1] * cross[1] + axis[2][2] * cross[2];
        renderer.add_ref_entity(
            SceneEntity {
                re_type: entity.kind,
                renderfx: entity.render_fx,
                h_model: entity.model.0,
                lighting_origin: entity.lighting_origin,
                shadow_plane: entity.shadow_plane,
                axis,
                non_normalized_axes: entity.non_normalized_axes,
                origin: entity.origin,
                frame: entity.frame,
                old_origin: entity.old_origin,
                old_frame: entity.old_frame,
                backlerp: entity.back_lerp,
                skin_num: entity.skin_num,
                custom_skin: entity.custom_skin.0,
                custom_shader: entity.custom_shader.0,
                shader_rgba: entity.shader_rgba,
                shader_tex_coord: entity.shader_tex_coord,
                shader_time: entity.shader_time,
                radius: entity.radius,
                rotation: entity.rotation,
                mirrored: det < 0.0,
            },
            &mut self.host,
        );
        self.renderer = Some(renderer);
    }
    fn native_scene_add_poly(
        &mut self,
        shader: runtime::engine::contracts::ShaderHandle,
        verts: &[runtime::engine::contracts::SceneVertex],
    ) {
        self.scene_traps += 1;
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };
        let verts: Vec<ScenePolyVert> = verts
            .iter()
            .map(|v| ScenePolyVert {
                xyz: v.xyz,
                st: v.st,
                modulate: v.modulate,
            })
            .collect();
        renderer.add_poly(shader.0, &verts, &mut self.host);
        self.renderer = Some(renderer);
    }
    fn native_scene_add_light(
        &mut self,
        origin: [f32; 3],
        radius: f32,
        color: [f32; 3],
        additive: bool,
    ) {
        self.scene_traps += 1;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.add_light(origin, radius, color, additive);
        }
    }
    fn native_scene_render(&mut self, view: &runtime::engine::contracts::SceneView) {
        self.scene_traps += 1;
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };
        let scene = SceneDef {
            x: view.x,
            y: view.y,
            width: view.width,
            height: view.height,
            fov_x: view.fov_x,
            fov_y: view.fov_y,
            vieworg: view.view_origin,
            viewaxis: view.view_axis,
            time: view.time_ms,
            rdflags: view.flags,
            areamask: view.areamask,
            text: view.text,
        };
        let _ = renderer.render_scene(&scene, &mut self.host);
        self.renderer = Some(renderer);
    }
    fn native_light_for_point(
        &mut self,
        point: [f32; 3],
    ) -> runtime::engine::contracts::PointLight {
        self.scene_traps += 1;
        match self
            .renderer
            .as_ref()
            .and_then(|r| r.light_for_point(point))
        {
            Some(light) => runtime::engine::contracts::PointLight {
                ambient: light.ambient,
                directed: light.directed,
                direction: light.toward,
            },
            None => runtime::engine::contracts::PointLight {
                ambient: [0.0; 3],
                directed: [0.0; 3],
                direction: [0.0; 3],
            },
        }
    }
    fn native_in_pvs(&mut self, a: [f32; 3], b: [f32; 3]) -> bool {
        self.collision_traps += 1;
        self.space.sees(Vec3(a), Vec3(b)).unwrap_or(true)
    }
    fn native_set_color(&mut self, color: Option<[f32; 4]>) {
        self.scene_traps += 1;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_color(color);
        }
    }
    fn native_display(&self) -> runtime::engine::contracts::DisplayConfig {
        // The native display leg (S4, #203): the renderer config
        // carries the canvas size the composition synced, the
        // same facts glconfig gives the QVM guests. Without this
        // override the trait default answers 0x0 and a native
        // game draws its shell and scene into nothing.
        let (width, height) = self
            .renderer
            .as_ref()
            .map(|r| (r.config.vid_width, r.config.vid_height))
            .unwrap_or((640, 480));
        runtime::engine::contracts::DisplayConfig {
            width,
            height,
            window_aspect: if height > 0 {
                width as f32 / height as f32
            } else {
                4.0 / 3.0
            },
            display_frequency: 0,
            fullscreen: false,
            stereo_enabled: false,
        }
    }
    fn native_draw_pic(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        st: [f32; 4],
        shader: runtime::engine::contracts::ShaderHandle,
    ) {
        self.scene_traps += 1;
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };
        renderer.draw_stretch_pic(
            x,
            y,
            w,
            h,
            st[0],
            st[1],
            st[2],
            st[3],
            shader.0,
            &mut self.host,
        );
        self.renderer = Some(renderer);
    }
    fn native_start_sound(
        &mut self,
        origin: Option<[f32; 3]>,
        entity: i32,
        channel: i32,
        sound: runtime::engine::contracts::SoundHandle,
    ) {
        self.sound_traps += 1;
        let now = self.host.clock_ms;
        let _ =
            self.mixer
                .play_spatial(origin.map(SpatialVec), entity, channel, sound.0, false, now);
    }
    fn native_start_local_sound(
        &mut self,
        sound: runtime::engine::contracts::SoundHandle,
        channel: i32,
    ) {
        self.sound_traps += 1;
        let now = self.host.clock_ms;
        let _ = self.mixer.play_local(sound.0, channel, now);
    }
    fn native_clear_looping(&mut self) {
        self.sound_traps += 1;
        self.mixer.prune_loops(true);
    }
    fn native_add_looping(
        &mut self,
        entity: i32,
        origin: [f32; 3],
        velocity: [f32; 3],
        sound: runtime::engine::contracts::SoundHandle,
        real: bool,
    ) {
        self.sound_traps += 1;
        let now = self.host.clock_ms;
        if real {
            let _ = self.mixer.attach_ambient_loop(
                entity,
                SpatialVec(origin),
                SpatialVec(velocity),
                sound.0,
            );
        } else {
            let _ = self.mixer.attach_frame_loop(
                entity,
                SpatialVec(origin),
                SpatialVec(velocity),
                sound.0,
                now,
                false,
            );
        }
    }
    fn native_stop_looping(&mut self, entity: i32) {
        self.sound_traps += 1;
        self.mixer.halt_entity_loop(entity);
    }
    fn native_update_entity_position(&mut self, entity: i32, origin: [f32; 3]) {
        self.sound_traps += 1;
        let _ = self.mixer.move_entity(entity, SpatialVec(origin));
    }
    fn native_respatialize(&mut self, entity: i32, origin: [f32; 3], axis: [[f32; 3]; 3]) {
        self.sound_traps += 1;
        let now = self.host.clock_ms;
        self.mixer.update_listener(
            entity,
            SpatialVec(origin),
            [
                SpatialVec(axis[0]),
                SpatialVec(axis[1]),
                SpatialVec(axis[2]),
            ],
            now,
        );
    }
    fn native_start_background_track(&mut self, intro: &[u8], loop_track: &[u8]) {
        let intro = String::from_utf8_lossy(intro).into_owned();
        let loop_track = String::from_utf8_lossy(loop_track).into_owned();
        self.start_background(&intro, &loop_track);
    }
    fn native_stop_background_track(&mut self) {
        self.sound_traps += 1;
        self.stop_background();
    }
    fn native_read_file(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        let name = String::from_utf8_lossy(name).into_owned();
        self.host.read_named(&name)
    }
    fn native_list_files(&mut self, dir: &[u8], extension: &[u8]) -> Vec<Vec<u8>> {
        let dir = String::from_utf8_lossy(dir).into_owned();
        let extension = String::from_utf8_lossy(extension).into_owned();
        self.host
            .list_named(&dir, &extension)
            .into_iter()
            .map(|name| name.into_bytes())
            .collect()
    }
    fn native_clock_ms(&mut self) -> i32 {
        self.host.clock_ms
    }
    fn native_cvar_register(
        &mut self,
        name: &[u8],
        default: &[u8],
        flags: u32,
    ) -> Result<i32, Fault> {
        let handle = self.cvars.register(name, default, flags, &mut self.out)?;
        Ok(handle as i32)
    }
    fn native_cvar_read(&self, handle: i32) -> Option<(i32, f32, i32, &[u8])> {
        self.cvars.slot(handle as usize).map(|cvar| {
            (
                cvar.modification_count,
                cvar.value,
                cvar.integer,
                cvar.string.as_slice(),
            )
        })
    }
    fn native_cvar_set(&mut self, name: &[u8], value: Option<&[u8]>) -> Result<(), Fault> {
        self.cvars.set_safe(name, value, &mut self.out)
    }
    fn native_cvar_integer(&self, name: &[u8]) -> i32 {
        self.cvars.integer(name)
    }
    fn native_cvar_string(&self, name: &[u8]) -> Option<&[u8]> {
        self.cvars.by_name(name).map(|cvar| cvar.string.as_slice())
    }
    fn native_cvar_serverinfo(&self) -> Vec<u8> {
        let mut out = Output::default();
        self.cvars
            .info_string(runtime::flag::SERVERINFO, false, &mut out)
    }
    fn native_log(&mut self, text: &[u8]) {
        // The native game log leg (S4, #203): a log request joins
        // the host request stream in order. Writing the shared
        // cvar Output instead dropped the text, since that buffer
        // is only drained and discarded by cvar callers.
        let text = String::from_utf8_lossy(text);
        for line in text.lines() {
            if !line.is_empty() {
                self.host.requests.push(HostRequest::Log {
                    text: String::from(line),
                });
            }
        }
    }

    fn cgame_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        match trap.number {
            2 => Ok(self.host.clock_ms),
            3..=6 => self.cvar_trap(trap, guest),
            10..=13 | 89 => self.fs_trap(trap.number, trap, guest),
            28..=33 | 69 | 80 | 81 => {
                if trap.number == 69 {
                    self.stop_background();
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
                let intro = Self::guest_string(guest, trap, 1);
                let loop_name = Self::guest_string(guest, trap, 2);
                self.start_background(&intro, &loop_name);
                Ok(0)
            }
            18..=20 | 22..=27 | 82..=84 | 88 => self.collision_trap(trap, guest),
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
                            runtime::guest::BufferFill::Strncpyz,
                        );
                        Ok(1)
                    }
                    None => Ok(0),
                }
            }
            103..=108 | 111 => self.math_trap(trap, guest),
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
                self.stop_background();
                Ok(0)
            }
            63 => {
                let intro = Self::guest_string(guest, trap, 1);
                let loop_name = Self::guest_string(guest, trap, 2);
                self.start_background(&intro, &loop_name);
                Ok(0)
            }
            2 => Ok(self.host.clock_ms),
            // UI cvar table 3-9 (cl_ui.c shapes): set,
            // variable value as float bits, string buffer,
            // set value, reset to default, create, info
            // string buffer. Same runtime cvar table the
            // register/update legs settle.
            3 => {
                let name = guest.string(trap.arg(1) as u32);
                let value = guest.string(trap.arg(2) as u32);
                self.cvars.set_safe(&name, Some(&value), &mut self.out)?;
                Ok(0)
            }
            4 => {
                let name = guest.string(trap.arg(1) as u32);
                Ok(self.cvars.value(&name).to_bits() as i32)
            }
            5 => {
                let name = guest.string(trap.arg(1) as u32);
                let value = self.cvars.string(&name).to_vec();
                guest.write_buffer(
                    trap.arg(2) as u32,
                    trap.arg(3),
                    &value,
                    runtime::guest::BufferFill::Strncpyz,
                );
                Ok(0)
            }
            6 => {
                let name = guest.string(trap.arg(1) as u32);
                let value = f32::from_bits(trap.arg(2) as u32);
                let text = alloc::format!("{value}");
                self.cvars
                    .set_safe(&name, Some(text.as_bytes()), &mut self.out)?;
                Ok(0)
            }
            7 => {
                let name = guest.string(trap.arg(1) as u32);
                if let Some(cvar) = self.cvars.by_name(&name) {
                    let reset = cvar.reset.clone();
                    self.cvars.set(&name, Some(&reset), true, &mut self.out);
                }
                Ok(0)
            }
            8 => {
                let name = guest.string(trap.arg(1) as u32);
                let value = guest.string(trap.arg(2) as u32);
                self.cvars
                    .register(&name, &value, trap.arg(3) as u32, &mut self.out)?;
                Ok(0)
            }
            9 => {
                let info = self
                    .cvars
                    .info_string(trap.arg(1) as u32, false, &mut self.out);
                guest.write_buffer(
                    trap.arg(2) as u32,
                    trap.arg(3),
                    &info,
                    runtime::guest::BufferFill::Strncpyz,
                );
                Ok(0)
            }
            // Clipboard data: empty until the read leg
            // settles through the host request queue.
            42 => {
                if trap.arg(2) > 0 {
                    guest.set_byte(trap.arg(1) as u32, 0);
                }
                Ok(0)
            }
            // Configstring: empty until client state
            // composition feeds the table.
            44 => {
                if trap.arg(3) > 0 {
                    guest.set_byte(trap.arg(2) as u32, 0);
                }
                Ok(0)
            }
            // Real time: zeroed qtime until the host clock
            // leg carries wall time.
            64 => Ok(0),
            // LAN cache load/save: no-op until the server
            // cache storage leg settles in composition.
            71 | 72 => Ok(0),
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
    /// Cgame PC parser traps 64-68 on the shared script
    /// set, fed by the composition cache and packs. The
    /// UI dispatch owns its set on ClientHost; both are
    /// the same `SourceSet` contract over the same files.
    fn pc_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        // Take the set out so the loader can borrow the
        // host files while the set mutates.
        let mut script = core::mem::replace(&mut self.script, SourceSet::new());
        let result = pc_trap_on(&mut script, &mut HostLoader(&mut self.host), trap, guest);
        self.script = script;
        match result {
            Some(value) => Ok(value),
            None => Err(self.bad("cgame", trap.number)),
        }
    }
}

/// One PC parser trap against a script set. Trap
/// numbers arrive normalized: 64 add global define,
/// 65 load source, 66 free source, 67 read token,
/// 68 source file and line. `None` is a bad trap.
fn pc_trap_on(
    script: &mut SourceSet,
    loader: &mut dyn FileLoader,
    trap: &Trap,
    guest: &mut dyn GuestAccess,
) -> Option<i32> {
    Some(match trap.number {
        64 => {
            let define = String::from_utf8_lossy(&guest.string(trap.arg(1) as u32)).into_owned();
            i32::from(script.add_global_define(&define).is_ok())
        }
        65 => {
            let name = String::from_utf8_lossy(&guest.string(trap.arg(1) as u32)).into_owned();
            script.load(loader, &name).unwrap_or(0)
        }
        66 => i32::from(script.free(trap.arg(1)).is_ok()),
        67 => match script.read_token(loader, trap.arg(1)) {
            Ok(Some(token)) => {
                // pc_token_t: type, subtype, intvalue,
                // floatvalue, string[1024] at offset 16.
                let at = trap.arg(2) as u32;
                guest.set_word(at, token.ty as i32);
                guest.set_word(at + 4, token.subtype);
                guest.set_word(at + 8, token.int_value);
                guest.set_float(at + 12, token.float_value);
                let bytes: Vec<u8> = token.text.chars().map(|c| c as u32 as u8).collect();
                guest.write_buffer(at + 16, 1024, &bytes, runtime::guest::BufferFill::Strncpyz);
                1
            }
            _ => 0,
        },
        68 => match script.file_and_line(trap.arg(1)) {
            Ok((filename, line)) => {
                guest.write_buffer(
                    trap.arg(2) as u32,
                    1024,
                    filename.as_bytes(),
                    runtime::guest::BufferFill::Strncpyz,
                );
                guest.set_word(trap.arg(3) as u32, line);
                1
            }
            Err(_) => 0,
        },
        _ => return None,
    })
}

/// The C backend raw dispatch still names. PC parser
/// traps (204 add global define, 578 load, 579 free,
/// 580 read token, 581 file and line) settle on the
/// shared script set over the synced composition
/// files, so the bot dispatch PC route is off the C
/// stub. Lifecycle fan-out answers success-shaped
/// zero; any other trap routed here answers 0 and
/// counts, never a silent success claim in evidence.
#[derive(Default)]
pub struct NoCBackend {
    pub traps: u64,
    pub pc_traps: u64,
    pub script: SourceSet,
    pub files: BTreeMap<String, Vec<u8>>,
}

impl NoCBackend {
    fn pc_trap(&mut self, args: &[i32; 16], guest: &mut [u8]) -> i32 {
        self.pc_traps += 1;
        // Normalize bot PC numbers onto the shared
        // 64-68 shape and settle through a guest view
        // over the raw slice.
        let number = match args[0] {
            204 => 64,
            578 => 65,
            579 => 66,
            580 => 67,
            581 => 68,
            _ => return 0,
        };
        struct SliceGuest<'a>(&'a mut [u8]);
        impl GuestAccess for SliceGuest<'_> {
            fn size(&self) -> u32 {
                self.0.len() as u32
            }
            fn byte(&self, address: u32) -> u8 {
                self.0.get(address as usize).copied().unwrap_or(0)
            }
            fn set_byte(&mut self, address: u32, value: u8) {
                if let Some(slot) = self.0.get_mut(address as usize) {
                    *slot = value;
                }
            }
            fn data_mut(&mut self) -> &mut [u8] {
                self.0
            }
            fn data(&self) -> &[u8] {
                self.0
            }
        }
        let trap = Trap::new(number, &args[1..4]);
        let mut script = core::mem::replace(&mut self.script, SourceSet::new());
        let files = self.files.clone();
        let value = pc_trap_on(
            &mut script,
            &mut SnapshotLoader(&files),
            &trap,
            &mut SliceGuest(guest),
        )
        .unwrap_or(0);
        self.script = script;
        value
    }
}

impl CBackend for NoCBackend {
    fn trap(&mut self, args: &[i32; 16], guest: &mut [u8]) -> DispatchAnswer {
        self.traps += 1;
        let value = match args[0] {
            204 | 578..=581 => self.pc_trap(args, guest),
            _ => 0,
        };
        DispatchAnswer {
            value,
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
    packs: &'a mut CompositionHost,
    commands: Vec<(i32, String)>,
}

impl runtime::script::FileLoader for WorldBotHost<'_> {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        self.files
            .get(filename)
            .cloned()
            .or_else(|| {
                let lower = filename.to_ascii_lowercase();
                self.files
                    .iter()
                    .find(|(k, _)| k.to_ascii_lowercase() == lower)
                    .map(|(_, v)| v.clone())
            })
            .or_else(|| self.packs.read_named(filename))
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
/// One seat's netchan in the raw composition, the binder
/// SeatChannel shape: sequencing and fragmentation are
/// netcode values, datagrams queue to the loopback client
/// instead of a socket.
pub struct SeatChannel {
    pub peer: runtime::server::Peer,
    pub challenge: i32,
    pub compat: bool,
    pub sending: runtime::netcode::channel::Sending,
    pub receiving: runtime::netcode::channel::Receiving,
    pub held: Vec<u8>,
    pub pieces: Vec<u8>,
}

impl SeatChannel {
    fn link(&self) -> runtime::netcode::channel::Link {
        runtime::netcode::channel::Link {
            client: false,
            port: 0,
            challenge: self.challenge,
            checksummed: !self.compat,
        }
    }
}

pub struct CompositionEngine {
    pub clock_ms: i32,
    /// Datagrams for the loopback client seat, in send
    /// order: OOB replies and netchan-wrapped messages.
    /// Composition drains them into the client packet leg
    /// each step; nothing here touches a socket.
    pub loopback_outbox: Vec<Vec<u8>>,
    pub channels: Vec<Option<SeatChannel>>,
    pub files: BTreeMap<String, Vec<u8>>,
    /// Mounted packs for pack-only server reads: game
    /// files that exist only inside a pk3 resolve here,
    /// the same read_named shape the client host uses.
    pub packs: alloc::boxed::Box<CompositionHost>,
    pub sent: Vec<(Address, Vec<u8>)>,
    pub transmitted: Vec<(usize, Vec<u8>)>,
    open: BTreeMap<u32, OpenFile>,
    next_handle: u32,
    pub checksums: PakChecksums,
    pub bots: BotDispatch,
    pub c_backend: NoCBackend,
    pub instruments: instrument::Shared,
}

impl CompositionEngine {
    pub fn with_instruments(instruments: instrument::Shared) -> Self {
        let mut engine = Self::default();
        engine.instruments = instruments;
        engine
    }
}

impl Default for CompositionEngine {
    fn default() -> Self {
        Self {
            clock_ms: 0,
            loopback_outbox: Vec::new(),
            channels: Vec::new(),
            files: BTreeMap::new(),
            packs: alloc::boxed::Box::default(),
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
            instruments: instrument::shared(),
        }
    }
}

impl CompositionEngine {
    fn seat_channel(&mut self, seat: usize) -> &mut Option<SeatChannel> {
        if self.channels.len() <= seat {
            self.channels.resize_with(seat + 1, || None);
        }
        &mut self.channels[seat]
    }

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
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn milliseconds(&mut self) -> i32 {
        self.clock_ms
    }
    fn send_packet(&mut self, to: &Address, packet: &[u8]) {
        self.sent.push((*to, packet.to_vec()));
        // Loopback is the only peer the raw page serves
        // today; its datagrams queue to the client seat.
        // Other kinds stay recorded values until a remote
        // transport endpoint leg exists.
        if to.kind == runtime::engine::server::AddressKind::Loopback {
            self.loopback_outbox.push(packet.to_vec());
        }
    }
    fn netchan_setup(
        &mut self,
        seat: usize,
        peer: &runtime::server::Peer,
        _qport: i32,
        challenge: i32,
        compat: bool,
    ) {
        *self.seat_channel(seat) = Some(SeatChannel {
            peer: *peer,
            challenge,
            compat,
            sending: runtime::netcode::channel::Sending::new(),
            receiving: runtime::netcode::channel::Receiving::default(),
            held: alloc::vec![0; 16384],
            pieces: alloc::vec![0; 16384],
        });
    }
    fn netchan_transmit(&mut self, seat: usize, message: &[u8]) {
        self.transmitted.push((seat, message.to_vec()));
        if let Some(chan) = self.seat_channel(seat).as_mut() {
            let link = chan.link();
            let datagram = chan.sending.emit(&link, message, &mut chan.held);
            self.loopback_outbox.push(datagram.bytes);
        }
    }
    fn netchan_transmit_next_fragment(&mut self, seat: usize) -> (bool, usize) {
        let Some(chan) = self.seat_channel(seat).as_mut() else {
            return (false, 0);
        };
        let link = chan.link();
        let datagram = chan.sending.next_fragment(&link, &chan.held);
        let result = (
            chan.sending.unfinished,
            if chan.sending.unfinished {
                chan.sending.length
            } else {
                0
            },
        );
        self.loopback_outbox.push(datagram.bytes);
        result
    }
    fn netchan_process(&mut self, seat: usize, packet: &[u8], message: &mut Vec<u8>) -> bool {
        use runtime::netcode::channel::Verdict;
        let Some(chan) = self.seat_channel(seat).as_mut() else {
            return false;
        };
        let link = chan.link();
        let mut buffer = alloc::vec![0u8; 16384];
        let size = packet.len().min(buffer.len());
        buffer[..size].copy_from_slice(&packet[..size]);
        let arrival = chan
            .receiving
            .arrive(&link, &mut buffer, size, &mut chan.pieces);
        match arrival.verdict {
            Verdict::Whole | Verdict::Assembled => {
                let start = arrival.position.min(arrival.size);
                message.clear();
                message.extend_from_slice(&buffer[start..arrival.size]);
                true
            }
            _ => false,
        }
    }
    fn fs_open_read(&mut self, name: &[u8]) -> Option<(FileHandle, usize)> {
        let name = String::from_utf8_lossy(name).into_owned();
        let bytes = self
            .files
            .get(&name)
            .cloned()
            .or_else(|| {
                let lower = name.to_ascii_lowercase();
                self.files
                    .iter()
                    .find(|(k, _)| k.to_ascii_lowercase() == lower)
                    .map(|(_, v)| v.clone())
            })
            .or_else(|| self.packs.read_named(&name))?;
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
        let Self {
            files,
            packs,
            bots,
            c_backend,
            ..
        } = self;
        let mut host = WorldBotHost {
            world,
            files,
            packs,
            commands: Vec::new(),
        };
        // Guest bytes ride the world view; dispatch reads
        // and writes them through the masked slice. The
        // slice aliases the world guest allocation, as in
        // C: botlib writes guest structs and trace reads
        // shared entities from the same memory. Cloning
        // the whole guest per bot trap dominated match
        // wall time. The allocation outlives the trap and
        // no guest reference is held across a host call
        // except the dispatch slice itself.
        let (guest_ptr, guest_len) = {
            let guest = host.world.guest_data();
            (guest.as_mut_ptr(), guest.len())
        };
        // SAFETY: guest_ptr and guest_len come from the
        // live world guest allocation above; the world
        // is not resized or freed during bots.trap.
        let guest = unsafe { core::slice::from_raw_parts_mut(guest_ptr, guest_len) };
        let result = bots.trap(&mut host, c_backend, &args, guest);
        let captured = core::mem::take(&mut host.commands);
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
        let Self {
            files,
            packs,
            bots,
            c_backend,
            ..
        } = self;
        let mut host = WorldBotHost {
            world,
            files,
            packs,
            commands: Vec::new(),
        };
        let answer = bots.setup(&mut host, c_backend);
        let captured = core::mem::take(&mut host.commands);
        self.bot_answer(world, answer, captured)
    }
    fn bot_shutdown(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        let answer = self.bots.shutdown(&mut self.c_backend);
        self.bot_answer(world, answer, Vec::new())
    }
    fn bot_load_map(&mut self, world: &mut dyn BotWorld, name: &[u8]) -> BotTrapAnswer {
        let Self {
            files,
            packs,
            bots,
            c_backend,
            ..
        } = self;
        let mut host = WorldBotHost {
            world,
            files,
            packs,
            commands: Vec::new(),
        };
        let name = String::from_utf8_lossy(name).into_owned();
        let answer = bots.load_map(&mut host, c_backend, &name);
        let captured = core::mem::take(&mut host.commands);
        self.bot_answer(world, answer, captured)
    }
    fn set_bot_seed(&mut self, seed: i32) {
        if seed != 0 {
            self.bots.reseed(u64::from(seed as u32) ^ 0x7275_7374);
        }
    }
    fn harness_game_trap(&mut self, trap: &Trap, ret: i32, guest: &mut [u8]) -> Option<i32> {
        let guest = runtime::guest::GuestSlice::new(guest);
        self.instruments
            .borrow_mut()
            .game_trap(trap, ret, &guest, &mut self.bots);
        None
    }
    fn bot_spoil_goal(&mut self, handle: i32) {
        self.bots.spoil_goal(handle, &mut self.c_backend);
    }
    fn harness_usercmd(&mut self, seat: usize, loopback: bool, cmd: &mut runtime::server::UserCmd) {
        self.instruments.borrow_mut().usercmd(seat, loopback, cmd);
    }
    fn harness_entity_fault(&mut self, bots_in_play: &[usize]) -> Option<usize> {
        self.instruments.borrow_mut().entity_fault(bots_in_play)
    }
    fn harness_tick(&mut self, tick: &HarnessTick) -> (i32, i32) {
        if !instrument::Instruments::ON {
            return (0, 0);
        }
        let mut tick = tick.clone();
        if tick.net.present
            && let Some(Some(chan)) = self.channels.get(tick.net.seat)
        {
            tick.net.incoming_sequence = chan.receiving.sequence;
        }
        self.instruments.borrow_mut().tick(&tick)
    }
    fn transcript_load(&mut self, guest: &[u8], restart: bool, code_len: i32, stack: i32) {
        self.instruments
            .borrow_mut()
            .guest_load(Guest::Game, guest, restart, code_len, stack);
    }
    fn transcript_free(&mut self, _guest: &[u8]) {
        self.instruments.borrow_mut().guest_free(Guest::Game);
    }
    fn transcript_before_call(&mut self, call: VmExport, depth: usize, guest: &[u8]) {
        self.instruments
            .borrow_mut()
            .game_call(false, call, depth, guest, 0);
    }
    fn transcript_after_call(&mut self, call: VmExport, value: i32, depth: usize, guest: &[u8]) {
        self.instruments
            .borrow_mut()
            .game_call(true, call, depth, guest, value);
    }
    fn transcript_before_trap(&mut self, trap: &Trap, guest: &[u8]) {
        self.instruments.borrow_mut().trap(Guest::Game, trap, guest);
    }
    fn transcript_after_trap(&mut self, trap: &Trap, value: i32, guest: &[u8]) {
        self.instruments
            .borrow_mut()
            .trap_answered(Guest::Game, trap, guest, value);
    }
    fn bot_debug_polygon_create(&mut self, _color: i32, _points: &[[f32; 3]]) -> i32 {
        0
    }
    fn bot_debug_polygon_delete(&mut self, _id: i32) {}
}
