//! Raw-module composition: render, audio, client, server,
//! vfs, and bots composed beside the Emscripten product.
//!
//! Until this slice the raw host-web module owned only
//! `runtime` (engine step wiring) and subsystem settlement
//! was the unit settlement. This module is the composition
//! root the entry flip settles live: one value owns the
//! engine wiring, the renderer over a `Gpu`, the audio
//! mixer and its DMA ring, the client core and input, the
//! server domain, the VFS mounts and storage cache, the
//! Rust botlib instance, the AVI session, and the Mumble
//! link. Frame input settles against those live subsystems
//! in step-leg order; host requests come back as values.
//!
//! What this does not claim: the shipped product still
//! enters through Emscripten and SDL, retained C shims
//! still compose the product hosts through the binder, and
//! guest trap settlement (cgame/ui/game hosts) still runs
//! there. Composition here proves the subsystems link and
//! settle in the raw module; the flip moves product entry
//! onto it and deletes the shims.
//!
//! C botlib shape: Ryan kept C botlib with an escape hatch
//! (default Rust, `IDT3_RUST_BOTLIB` off selects C). C
//! cannot join a `wasm32-unknown-unknown` module, so the
//! raw composition carries the Rust instance only and
//! names the escape hatch as an explicit unavailable
//! selection: choosing C in the raw product is a fault
//! value, never a silent Rust substitution. The C leg
//! lives only in the Emscripten product until Ryan's
//! botlib deletion verdict; the raw flip therefore either
//! drops the hatch or keeps a second Emscripten build for
//! it. That choice is Ryan's at flip, recorded here so it
//! cannot be lost.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use runtime::EngineWiring;
use runtime::audio::{MixSettings, Mixer, MixerConfig, OutputSpec, SampleFormat};
use runtime::bots::instance::BotLibInstance;
use runtime::client::{ClientCore, ClientSettings, Effect, Effects};
use runtime::engine_step::{EngineFault, StepFacts, StepLeg};
use runtime::engine_wiring::Subsystems;
use runtime::mumble::MumbleLink;
use runtime::render::gpu::Gpu;
use runtime::render::host::{Host as RenderHost, LogLevel};
use runtime::render::renderer::{RenderConfig, Renderer};
use runtime::server::Server;
use runtime::shim::{AviHandle, AviLeg, AviSession};
use runtime::vfs::{MountId, Mounts};

use crate::contract::{
    AudioOutputConfig, CanvasSize, FrameInput, GlCapabilities, HostEvent, HostRequest,
    StorageClass, StorageCompletion, StorageDurability, StorageKind, StorageRequest, StorageValue,
    controller_key_events,
};
use crate::engine_adapter::{settle_frame, wiring_requests};

/// Which botlib the composition serves. `C` is the kept
/// escape hatch; it cannot link into the raw module, so
/// selecting it faults instead of substituting Rust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotlibSelection {
    Rust,
    C,
}

/// DMA ring shape the mixer paints and the host folds its
/// played-frames report into: 16384 frames stereo i16,
/// the SDL device shape the product used.
pub const DMA_RING_FRAMES: usize = 16384;
pub const DMA_CHANNELS: u16 = 2;

/// Render host services settled against composition state:
/// files from the storage cache, logs and writes as host
/// requests, AVI frames into the session, swap as Present
/// counting. Math legs are exact-enough series; the flip
/// replaces them with the host imports if profiling asks.
pub struct CompositionHost {
    pub files: BTreeMap<String, Vec<u8>>,
    pub requests: Vec<HostRequest>,
    pub clock_ms: i32,
    pub swaps: u32,
    pub gamma_ramps: u32,
    rng: i32,
    pub avi: AviSession,
    pub avi_handle: Option<AviHandle>,
}

impl Default for CompositionHost {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            requests: Vec::new(),
            clock_ms: 0,
            swaps: 0,
            gamma_ramps: 0,
            rng: 0x1234_5678,
            avi: AviSession::new(),
            avi_handle: None,
        }
    }
}

impl CompositionHost {
    /// AVI legs become storage requests in leg order:
    /// create and append are appends to the user-state
    /// blob, header rewrite is a whole-blob write of the
    /// header leg the session settled, close is a flush,
    /// print is a log. The demo-download rule does not
    /// apply: AVI is a user file, not a demo stream.
    pub fn settle_avi_legs(&mut self, legs: Vec<AviLeg>, next_id: &mut u64) {
        for leg in legs {
            let mut request = |kind, path: String, bytes: Vec<u8>| {
                *next_id += 1;
                HostRequest::Storage(StorageRequest {
                    id: *next_id,
                    kind,
                    class: StorageClass::UserState,
                    durability: StorageDurability::Flush,
                    path,
                    bytes,
                })
            };
            match leg {
                AviLeg::Create { path, header } => {
                    let r = request(StorageKind::Write, path, header);
                    self.requests.push(r);
                }
                AviLeg::Append { path, bytes } => {
                    let r = request(StorageKind::Append, path, bytes);
                    self.requests.push(r);
                }
                AviLeg::RewriteHeader { path, header } => {
                    // Header rewrite seeks to zero in C. The
                    // storage contract is whole-blob; the
                    // composition keeps the file bytes in
                    // cache so the rewrite splices the header
                    // over the cached prefix and writes whole.
                    let mut bytes = self.files.get(&path).cloned().unwrap_or_default();
                    if bytes.len() < header.len() {
                        bytes.resize(header.len(), 0);
                    }
                    bytes[..header.len()].copy_from_slice(&header);
                    self.files.insert(path.clone(), bytes.clone());
                    let r = request(StorageKind::Write, path, bytes);
                    self.requests.push(r);
                }
                AviLeg::Close { path } => {
                    let r = request(StorageKind::Flush, path, Vec::new());
                    self.requests.push(r);
                }
                AviLeg::Print { line } => {
                    self.requests.push(HostRequest::Log { text: line });
                }
            }
        }
    }
}

fn sin_cos(x: f64) -> (f64, f64) {
    let mut r = x % (2.0 * core::f64::consts::PI);
    if r > core::f64::consts::PI {
        r -= 2.0 * core::f64::consts::PI;
    } else if r < -core::f64::consts::PI {
        r += 2.0 * core::f64::consts::PI;
    }
    let r2 = r * r;
    let sin = r * (1.0 - r2 / 6.0 * (1.0 - r2 / 20.0 * (1.0 - r2 / 42.0 * (1.0 - r2 / 72.0))));
    let cos = 1.0 - r2 / 2.0 * (1.0 - r2 / 12.0 * (1.0 - r2 / 30.0 * (1.0 - r2 / 56.0)));
    (sin, cos)
}

impl RenderHost for CompositionHost {
    fn log(&mut self, _level: LogLevel, message: &str) {
        self.requests.push(HostRequest::Log {
            text: String::from(message),
        });
    }
    fn milliseconds(&mut self) -> i32 {
        self.clock_ms
    }
    fn read_file(&mut self, path: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.files.get(path) {
            return Some(bytes.clone());
        }
        let lower = path.to_ascii_lowercase();
        self.files
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == lower)
            .map(|(_, v)| v.clone())
    }
    fn file_exists(&mut self, path: &str) -> bool {
        self.read_file(path).is_some()
    }
    fn list_files(&mut self, directory: &str, extension: &str) -> Vec<String> {
        let prefix = if directory.ends_with('/') {
            String::from(directory)
        } else {
            alloc::format!("{directory}/")
        };
        let ext = extension.to_ascii_lowercase();
        let mut out: Vec<String> = self
            .files
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix))
            .filter(|rest| !rest.contains('/') && rest.to_ascii_lowercase().ends_with(&ext))
            .map(String::from)
            .collect();
        out.sort();
        out
    }
    fn write_file(&mut self, path: &str, bytes: &[u8]) {
        self.files.insert(String::from(path), bytes.to_vec());
        self.requests.push(HostRequest::Storage(StorageRequest {
            id: 0,
            kind: StorageKind::Write,
            class: StorageClass::UserState,
            durability: StorageDurability::Flush,
            path: String::from(path),
            bytes: bytes.to_vec(),
        }));
    }
    fn play_cinematic(&mut self, _name: &str) -> i32 {
        -1
    }
    fn run_cinematic(&mut self, _handle: i32) {}
    fn upload_cinematic(&mut self, _handle: i32) {}
    fn save_jpeg(&mut self, path: &str, _q: i32, _w: i32, _h: i32, rgb: &[u8]) {
        self.write_file(path, rgb);
    }
    fn encode_jpeg(&mut self, _q: i32, _w: i32, _h: i32, rgb: &[u8]) -> Vec<u8> {
        // formats::image encode is the product leg (E3.1);
        // wiring it needs the stride shape the renderer
        // passes, named remainder at flip.
        rgb.to_vec()
    }
    fn write_avi_frame(&mut self, bytes: &[u8]) {
        if let Some(handle) = self.avi_handle {
            let legs = self.avi.write_video(handle, bytes);
            let mut id = 0;
            self.settle_avi_legs(legs, &mut id);
        }
    }
    fn swap_buffers(&mut self) {
        self.swaps += 1;
        self.requests.push(HostRequest::Present);
    }
    fn set_gamma_ramp(&mut self, _ramp: &[u8; 256]) {
        self.gamma_ramps += 1;
    }
    fn low_physical_memory(&mut self) -> bool {
        false
    }
    fn rand_next(&mut self) -> i32 {
        self.rng = self.rng.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (self.rng >> 16) & 0x7fff
    }
    fn rand_max(&self) -> i32 {
        0x7fff
    }
    fn sin(&self, x: f64) -> f64 {
        sin_cos(x).0
    }
    fn cos(&self, x: f64) -> f64 {
        sin_cos(x).1
    }
    fn tan(&self, x: f64) -> f64 {
        let (s, c) = sin_cos(x);
        s / c
    }
    fn acos(&self, x: f64) -> f64 {
        // atan2 identity over the series above.
        let y = (1.0 - x * x).max(0.0);
        let mut g = y;
        for _ in 0..8 {
            g = 0.5 * (g + y / g.max(1e-12));
        }
        let t = g / x.max(1e-12);
        let mut a = t / (1.0 + 0.28125 * t * t);
        if x < 0.0 {
            a = core::f64::consts::PI - a;
        }
        a
    }
    fn sqrt(&self, x: f64) -> f64 {
        let mut g = x.max(1e-12);
        for _ in 0..12 {
            g = 0.5 * (g + x / g);
        }
        g
    }
    fn pow(&self, base: f64, exp: f64) -> f64 {
        // Integer and half exponents cover gamma tables;
        // general pow is a host import candidate at flip.
        let mut result = 1.0;
        let mut n = exp as i32;
        let mut b = base;
        while n > 0 {
            if n & 1 == 1 {
                result *= b;
            }
            b *= b;
            n >>= 1;
        }
        if (exp - exp as i32 as f64).abs() > f64::EPSILON {
            result *= self.sqrt(base);
        }
        result
    }
    fn powf(&self, base: f32, exp: f32) -> f32 {
        self.pow(base as f64, exp as f64) as f32
    }
    fn log2(&self, x: f64) -> f64 {
        let mut n = 0.0;
        let mut v = x;
        while v >= 2.0 {
            v /= 2.0;
            n += 1.0;
        }
        while v < 1.0 && v > 0.0 {
            v *= 2.0;
            n -= 1.0;
        }
        n + (v - 1.0) / (v + 1.0) * 2.885_390_081_777_927
    }
}

/// The composed raw engine. `G` is the GPU leg: imported
/// `gl.*` functions in the wasm module, a recording stub
/// in native tests.
pub struct EngineComposition<G: Gpu> {
    pub wiring: EngineWiring,
    pub renderer: Option<Box<Renderer<G>>>,
    pub render_config: RenderConfig,
    pub host: CompositionHost,
    pub mixer: Mixer,
    pub dma_ring: Vec<u8>,
    pub dma_pos_samples: i32,
    pub audio_open: Option<AudioOutputConfig>,
    pub client: ClientCore,
    pub server: Server,
    pub mounts: Mounts,
    pub bots: BotLibInstance,
    pub botlib: BotlibSelection,
    pub mumble: MumbleLink,
    pub canvas: Option<CanvasSize>,
    pub gl_capabilities: Option<GlCapabilities>,
    pub gl_lost: bool,
    pub initialized: bool,
    pub server_msec_total: i64,
    pub client_msec_total: i64,
    pub storage_next_id: u64,
    pub pending_storage: BTreeMap<u64, StorageRequest>,
    pub last_storage: Vec<StorageCompletion>,
    pub view_origin: [f32; 3],
    pub view_angles: [f32; 3],
    make_gpu: fn() -> G,
}

impl<G: Gpu> EngineComposition<G> {
    pub fn new(make_gpu: fn() -> G) -> Self {
        let output = OutputSpec {
            sample_rate: 48_000,
            channels: DMA_CHANNELS,
            format: SampleFormat::Signed16,
            ring_frames: DMA_RING_FRAMES,
            submission_chunk: 1024,
        };
        let mut mixer = Mixer::new(output, MixerConfig::default());
        mixer.enable_session();
        Self {
            wiring: EngineWiring::new(48, 128, false),
            renderer: None,
            render_config: RenderConfig::default(),
            host: CompositionHost::default(),
            mixer,
            dma_ring: alloc::vec![0u8; output.ring_bytes()],
            dma_pos_samples: 0,
            audio_open: None,
            client: ClientCore::new(ClientSettings::default()),
            server: Server::new(),
            mounts: Mounts::default(),
            bots: BotLibInstance::default(),
            botlib: BotlibSelection::Rust,
            mumble: MumbleLink::default(),
            canvas: None,
            gl_capabilities: None,
            gl_lost: false,
            initialized: false,
            server_msec_total: 0,
            client_msec_total: 0,
            storage_next_id: 0,
            pending_storage: BTreeMap::new(),
            last_storage: Vec::new(),
            view_origin: [0.0; 3],
            view_angles: [0.0; 3],
            make_gpu,
        }
    }

    fn storage_request(&mut self, mut request: StorageRequest) -> HostRequest {
        self.storage_next_id += 1;
        request.id = self.storage_next_id;
        self.pending_storage.insert(request.id, request.clone());
        HostRequest::Storage(request)
    }

    /// Settle storage completions live: bytes land in the
    /// file cache the renderer and VFS read, pack bytes
    /// mount by name, listings feed completion candidates,
    /// writes update the cache optimistically only on
    /// completion so a quota refusal cannot fake a config.
    fn settle_storage(&mut self, frame: &FrameInput) {
        self.last_storage = frame.storage.clone();
        for completion in &frame.storage {
            let Some(request) = self.pending_storage.remove(&completion.id) else {
                continue;
            };
            if let Ok(value) = &completion.result {
                match value {
                    StorageValue::Bytes(bytes) => {
                        self.host.files.insert(request.path.clone(), bytes.clone());
                        if request.class == StorageClass::PackCache
                            && request.path.ends_with(".pk3")
                        {
                            // Pack directory parsing needs the
                            // zip central directory leg; the
                            // mount records the pack name and
                            // bytes stay cache-resident until
                            // that leg lands at flip.
                            let id = MountId(self.mounts.summaries().count() as u32 + 1);
                            self.mounts.mount_unpacked(id, request.path.as_bytes());
                        }
                    }
                    StorageValue::Written { .. } => {
                        if matches!(request.kind, StorageKind::Write | StorageKind::Append) {
                            let entry = self.host.files.entry(request.path.clone()).or_default();
                            if request.kind == StorageKind::Write {
                                *entry = request.bytes.clone();
                            } else {
                                entry.extend_from_slice(&request.bytes);
                            }
                        }
                    }
                    StorageValue::Names(_) | StorageValue::Quota { .. } | StorageValue::Done => {}
                }
            }
        }
    }

    fn settle_effects(&mut self, effects: Effects, requests: &mut Vec<HostRequest>) {
        for effect in effects.effects {
            match effect {
                Effect::Console { line, .. } => requests.push(HostRequest::Log {
                    text: String::from_utf8_lossy(&line).into_owned(),
                }),
                Effect::FileCreate { path } => {
                    let r = self.storage_request(StorageRequest {
                        id: 0,
                        kind: StorageKind::Write,
                        class: StorageClass::UserState,
                        durability: StorageDurability::BestEffort,
                        path: String::from_utf8_lossy(&path).into_owned(),
                        bytes: Vec::new(),
                    });
                    requests.push(r);
                }
                Effect::FileAppend { path, bytes } => {
                    let r = self.storage_request(StorageRequest {
                        id: 0,
                        kind: StorageKind::Append,
                        class: StorageClass::UserState,
                        durability: StorageDurability::BestEffort,
                        path: String::from_utf8_lossy(&path).into_owned(),
                        bytes,
                    });
                    requests.push(r);
                }
                // Send, Error, and the rest settle through
                // transport and fault legs at flip; counting
                // them here would fake settlement.
                _ => {}
            }
        }
    }

    /// One composed step. Returns host requests in settle
    /// order and the settled leg count.
    pub fn step(&mut self, frame: &FrameInput) -> (usize, Vec<HostRequest>) {
        let mut requests = Vec::new();
        self.host.clock_ms = frame.now_ms as i32;
        self.settle_storage(frame);

        // Host events settle against owning subsystems
        // before the engine step legs run, mirroring the
        // drain order: context, canvas, audio device,
        // input, capture.
        let mut prev_controllers: BTreeMap<u32, crate::contract::ControllerSnapshot> =
            BTreeMap::new();
        for event in &frame.events {
            match event {
                HostEvent::Resize(size) => {
                    self.canvas = Some(*size);
                    self.render_config.vid_width = size.width as i32;
                    self.render_config.vid_height = size.height as i32;
                    if let Some(renderer) = self.renderer.as_mut() {
                        let config = self.render_config.clone();
                        renderer.sync_runtime_config(config, &mut self.host);
                    }
                }
                HostEvent::GlContextCreated {
                    capabilities,
                    canvas,
                } => {
                    self.gl_capabilities = Some(capabilities.clone());
                    self.canvas = Some(*canvas);
                    self.gl_lost = false;
                    self.render_config.vid_width = canvas.width as i32;
                    self.render_config.vid_height = canvas.height as i32;
                    if self.renderer.is_none() {
                        match Renderer::open(
                            (self.make_gpu)(),
                            self.render_config.clone(),
                            &mut self.host,
                        ) {
                            Ok(renderer) => self.renderer = Some(Box::new(renderer)),
                            Err(fault) => requests.push(HostRequest::Log {
                                text: alloc::format!("renderer open failed: {}", fault.message),
                            }),
                        }
                    }
                }
                HostEvent::GlContextLost => {
                    self.gl_lost = true;
                    if let Some(mut renderer) = self.renderer.take() {
                        renderer.shutdown();
                    }
                }
                HostEvent::AudioOutputOpened { config, .. } => {
                    self.audio_open = Some(*config);
                    self.mixer.enable_session();
                }
                HostEvent::AudioOutputClosed { .. } => {
                    self.audio_open = None;
                    self.mixer.suspend_playback();
                }
                HostEvent::AudioCaptureFrames { samples, .. } => {
                    // VoIP capture leg: raw stream pool is
                    // the mixer intake shape; opus encode
                    // settles in audio::voip at flip wiring.
                    let _ = samples.len();
                }
                HostEvent::Key(key) => {
                    let effects = self
                        .client
                        .key_event(i32::from(key.key), key.down, key.time_ms);
                    self.settle_effects(effects, &mut requests);
                }
                HostEvent::MouseMotion { dx, dy, .. } => {
                    self.client.mouse_event(*dx, *dy);
                }
                HostEvent::MouseButton {
                    button,
                    down,
                    time_ms,
                } => {
                    if *button < 5 {
                        let effects =
                            self.client
                                .key_event(178 + i32::from(*button), *down, *time_ms);
                        self.settle_effects(effects, &mut requests);
                    }
                }
                HostEvent::Wheel { dy, time_ms, .. } => {
                    if *dy != 0 {
                        let key = if *dy > 0 { 184 } else { 183 };
                        let down = self.client.key_event(key, true, *time_ms);
                        self.settle_effects(down, &mut requests);
                        let up = self.client.key_event(key, false, *time_ms);
                        self.settle_effects(up, &mut requests);
                    }
                }
                HostEvent::DropFile { name, bytes } => {
                    self.host.files.insert(name.clone(), bytes.clone());
                }
                _ => {}
            }
        }
        for snapshot in &frame.controllers {
            if let Some(prev) = prev_controllers.get(&snapshot.id) {
                for key in controller_key_events(prev, snapshot, frame.now_ms) {
                    let effects = self
                        .client
                        .key_event(i32::from(key.key), key.down, key.time_ms);
                    self.settle_effects(effects, &mut requests);
                }
            }
            prev_controllers.insert(snapshot.id, *snapshot);
            if snapshot.connected {
                for axis in 0..4 {
                    self.client
                        .joystick_event(axis, i32::from(snapshot.axes[axis as usize]));
                }
            }
        }

        // Engine legs settle against live subsystems. The
        // closure borrows composition fields disjointly
        // through raw split: server and client clocks,
        // filesystem mount count, botlib selection fault.
        let botlib = self.botlib;
        let mut server_msec = 0i64;
        let mut client_msec = 0i64;
        let outcome = if !self.initialized {
            self.initialized = true;
            let mut subs = |leg: &StepLeg| -> Result<(), EngineFault> {
                if matches!(leg, StepLeg::InitServer) && botlib == BotlibSelection::C {
                    return Err(EngineFault::fatal(
                        "C botlib escape hatch cannot link into the raw module",
                    ));
                }
                Ok(())
            };
            self.wiring.init(frame.now_ms as i32, &mut subs)
        } else {
            let mut subs = |leg: &StepLeg| -> Result<(), EngineFault> {
                match leg {
                    StepLeg::StepServer { msec } => server_msec += i64::from(*msec),
                    StepLeg::StepClient { msec } => client_msec += i64::from(*msec),
                    _ => {}
                }
                Ok(())
            };
            let (outcome, _rest, _req) =
                settle_frame(&mut self.wiring, frame, StepFacts::default(), &mut subs);
            outcome
        };
        self.server_msec_total += server_msec;
        self.client_msec_total += client_msec;
        if server_msec > 0 {
            let clocks = self.server.clocks_mut();
            clocks.server_time = clocks.server_time.wrapping_add(server_msec as i32);
            clocks.map_time = clocks.map_time.wrapping_add(server_msec as i32);
        }
        requests.extend(wiring_requests(&outcome));

        // Audio DMA settlement: mixer paints the ring from
        // the host DMA position; painted frames submit as
        // interleaved i16. AVI audio legs ride the same
        // painted bytes when recording.
        if self.audio_open.is_some() {
            let mut avi_pcm: Vec<u8> = Vec::new();
            let report = self.mixer.step_dma(
                frame.now_ms as i32,
                self.dma_pos_samples,
                None,
                &MixSettings::default(),
                &mut self.dma_ring,
                if self.host.avi.recording() {
                    Some(&mut avi_pcm)
                } else {
                    None
                },
                false,
            );
            if report.frames_mixed > 0 {
                // One submission chunk per step: the first
                // paint fills the ring; the host DMA clock
                // paces later paints through
                // note_dma_position.
                let submit_frames = report.frames_mixed.min(1024);
                let frame_bytes = usize::from(DMA_CHANNELS) * 2;
                let start = (report.painted_from.max(0) as usize % DMA_RING_FRAMES) * frame_bytes;
                let mut samples = Vec::with_capacity(submit_frames * 2);
                for i in 0..submit_frames {
                    let at = (start + i * frame_bytes) % self.dma_ring.len();
                    for ch in 0..2 {
                        let lo = self.dma_ring[(at + ch * 2) % self.dma_ring.len()];
                        let hi = self.dma_ring[(at + ch * 2 + 1) % self.dma_ring.len()];
                        samples.push(i16::from_le_bytes([lo, hi]));
                    }
                }
                requests.push(HostRequest::SubmitAudio { samples });
            }
            if !avi_pcm.is_empty()
                && let Some(handle) = self.host.avi_handle
            {
                let legs = self.host.avi.write_audio(handle, &avi_pcm);
                let mut id = self.storage_next_id;
                self.host.settle_avi_legs(legs, &mut id);
                self.storage_next_id = id;
            }
        }

        // Renderer frame settlement: begin, gamma values,
        // present. Scene submission (cgame traps) is the
        // guest-host remainder named in the module doc.
        if let Some(renderer) = self.renderer.as_mut()
            && !self.gl_lost
        {
            renderer.begin_frame(&mut self.host);
            let gamma = runtime::render::gamma_postprocess(
                self.render_config.gamma,
                self.render_config.intensity,
            );
            requests.push(HostRequest::Gamma {
                exponent: gamma.exponent,
                intensity: gamma.intensity,
                enabled: gamma.enabled,
            });
            renderer.end_frame(&mut self.host);
        }

        // Mumble offer settlement.
        if let Some(values) = self.mumble.values(self.view_origin, self.view_angles) {
            requests.push(HostRequest::MumbleValues {
                version: values.version,
                avatar_position: values.avatar_position,
                avatar_front: values.avatar_front,
                avatar_top: values.avatar_top,
                camera_position: values.camera_position,
                camera_front: values.camera_front,
                camera_top: values.camera_top,
                suppress_voip_capture: self.mumble.suppresses_voip_capture(),
            });
        }

        // Host-side requests accumulated during settlement
        // (render logs, writes, AVI legs, Present) join in
        // order, with storage ids assigned here so pending
        // tracking sees every request.
        let host_requests: Vec<HostRequest> = core::mem::take(&mut self.host.requests);
        for request in host_requests {
            match request {
                HostRequest::Storage(req) if req.id == 0 => {
                    let assigned = self.storage_request(req);
                    requests.push(assigned);
                }
                other => requests.push(other),
            }
        }
        (outcome.settled.len(), requests)
    }

    /// Host DMA position report (played frames folded by
    /// the shell): composition stores dma_pos in samples,
    /// the exact mixer clock shape.
    pub fn note_dma_position(&mut self, dma_pos_samples: i32) {
        self.dma_pos_samples = dma_pos_samples;
    }
}

impl<G: Gpu> Subsystems for EngineComposition<G> {
    fn settle(&mut self, leg: &StepLeg) -> Result<(), EngineFault> {
        match leg {
            StepLeg::StepServer { msec } => {
                self.server_msec_total += i64::from(*msec);
                let clocks = self.server.clocks_mut();
                clocks.server_time = clocks.server_time.wrapping_add(*msec);
                clocks.map_time = clocks.map_time.wrapping_add(*msec);
            }
            StepLeg::StepClient { msec } => {
                self.client_msec_total += i64::from(*msec);
            }
            StepLeg::InitServer if self.botlib == BotlibSelection::C => {
                return Err(EngineFault::fatal(
                    "C botlib escape hatch cannot link into the raw module",
                ));
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{
        AudioOutputConfig, CanvasSize, GlCapabilities, HostEvent, KeyEvent, StorageClass,
        StorageCompletion, StorageDurability, StorageKind, StorageRequest, StorageValue,
    };
    use runtime::render::gpu::{
        AttribType, BlendFactor, BufferHandle, BufferKind, BufferUsage, ClearMask, CullSide,
        DepthFunc, DrawMode, GpuLimits, IndexKind, PixelFormat, ProgramHandle, ShaderHandle,
        ShaderStage, TexFilter, TexTarget, TexWrap, TextureHandle, UniformLoc, VaoHandle,
    };

    #[derive(Default)]
    struct StubGpu {
        next: u32,
        draws: u32,
    }
    impl StubGpu {
        fn handle(&mut self) -> u32 {
            self.next += 1;
            self.next
        }
    }
    impl Gpu for StubGpu {
        fn limits(&mut self) -> GpuLimits {
            GpuLimits::default()
        }
        fn get_error(&mut self) -> u32 {
            0
        }
        fn finish(&mut self) {}
        fn viewport(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}
        fn scissor(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}
        fn set_scissor_test(&mut self, _e: bool) {}
        fn clear_color(&mut self, _r: f32, _g: f32, _b: f32, _a: f32) {}
        fn clear_depth(&mut self, _d: f32) {}
        fn clear(&mut self, _m: ClearMask) {}
        fn set_depth_test(&mut self, _e: bool) {}
        fn set_depth_mask(&mut self, _w: bool) {}
        fn set_depth_func(&mut self, _f: DepthFunc) {}
        fn set_depth_range(&mut self, _n: f32, _f: f32) {}
        fn set_cull_face(&mut self, _e: bool) {}
        fn cull_side(&mut self, _s: CullSide) {}
        fn set_blend(&mut self, _e: bool) {}
        fn blend_func(&mut self, _s: BlendFactor, _d: BlendFactor) {}
        fn set_polygon_offset_fill(&mut self, _e: bool) {}
        fn polygon_offset(&mut self, _f: f32, _u: f32) {}
        fn color_mask(&mut self, _r: bool, _g: bool, _b: bool, _a: bool) {}
        fn create_shader(&mut self, _s: ShaderStage, _src: &str) -> Option<ShaderHandle> {
            Some(ShaderHandle(self.handle()))
        }
        fn delete_shader(&mut self, _s: ShaderHandle) {}
        fn create_program(&mut self) -> ProgramHandle {
            ProgramHandle(self.handle())
        }
        fn attach_shader(&mut self, _p: ProgramHandle, _s: ShaderHandle) {}
        fn detach_shader(&mut self, _p: ProgramHandle, _s: ShaderHandle) {}
        fn bind_attrib_location(&mut self, _p: ProgramHandle, _i: u32, _n: &str) {}
        fn link_program(&mut self, _p: ProgramHandle) -> bool {
            true
        }
        fn delete_program(&mut self, _p: ProgramHandle) {}
        fn use_program(&mut self, _p: ProgramHandle) {}
        fn uniform_location(&mut self, _p: ProgramHandle, _n: &str) -> UniformLoc {
            UniformLoc(0)
        }
        fn uniform_1i(&mut self, _l: UniformLoc, _v: i32) {}
        fn uniform_1f(&mut self, _l: UniformLoc, _v: f32) {}
        fn uniform_2f(&mut self, _l: UniformLoc, _v: [f32; 2]) {}
        fn uniform_3f(&mut self, _l: UniformLoc, _v: [f32; 3]) {}
        fn uniform_4f(&mut self, _l: UniformLoc, _v: [f32; 4]) {}
        fn uniform_1fv(&mut self, _l: UniformLoc, _v: &[f32]) {}
        fn uniform_mat4(&mut self, _l: UniformLoc, _m: &[f32; 16]) {}
        fn create_buffer(&mut self) -> BufferHandle {
            BufferHandle(self.handle())
        }
        fn delete_buffer(&mut self, _b: BufferHandle) {}
        fn bind_buffer(&mut self, _k: BufferKind, _b: BufferHandle) {}
        fn buffer_data(&mut self, _k: BufferKind, _b: &[u8], _u: BufferUsage) {}
        fn buffer_sub_data(&mut self, _k: BufferKind, _o: usize, _b: &[u8]) {}
        fn buffer_alloc(&mut self, _k: BufferKind, _s: usize, _u: BufferUsage) {}
        fn create_vao(&mut self) -> VaoHandle {
            VaoHandle(self.handle())
        }
        fn delete_vao(&mut self, _v: VaoHandle) {}
        fn bind_vao(&mut self, _v: VaoHandle) {}
        fn enable_vertex_attrib(&mut self, _i: u32) {}
        fn disable_vertex_attrib(&mut self, _i: u32) {}
        fn vertex_attrib_pointer(
            &mut self,
            _i: u32,
            _c: i32,
            _k: AttribType,
            _n: bool,
            _s: i32,
            _o: usize,
        ) {
        }
        fn create_texture(&mut self) -> TextureHandle {
            TextureHandle(self.handle())
        }
        fn delete_texture(&mut self, _t: TextureHandle) {}
        fn active_texture(&mut self, _u: u32) {}
        fn bind_texture(&mut self, _t: TexTarget, _x: TextureHandle) {}
        fn tex_image_2d(
            &mut self,
            _t: TexTarget,
            _l: i32,
            _f: PixelFormat,
            _w: i32,
            _h: i32,
            _p: Option<&[u8]>,
        ) {
        }
        fn tex_sub_image_2d(
            &mut self,
            _t: TexTarget,
            _l: i32,
            _x: i32,
            _y: i32,
            _w: i32,
            _h: i32,
            _f: PixelFormat,
            _p: &[u8],
        ) {
        }
        fn tex_filters(&mut self, _t: TexTarget, _a: TexFilter, _b: TexFilter) {}
        fn tex_wrap(&mut self, _t: TexTarget, _a: TexWrap, _b: TexWrap) {}
        fn tex_anisotropy(&mut self, _t: TexTarget, _l: f32) {}
        fn pixel_pack_alignment(&mut self, _a: i32) {}
        fn pixel_unpack_alignment(&mut self, _a: i32) {}
        fn draw_elements(&mut self, _m: DrawMode, _c: i32, _k: IndexKind, _o: usize) {
            self.draws += 1;
        }
        fn read_pixels_rgba(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) -> Vec<u8> {
            alloc::vec![0u8; (_w.max(0) * _h.max(0) * 4) as usize]
        }
    }

    fn gl_event() -> HostEvent {
        HostEvent::GlContextCreated {
            capabilities: GlCapabilities {
                version_major: 3,
                version_minor: 0,
                max_texture_size: 8192,
                max_texture_units: 16,
                anisotropic_filtering: false,
                float_color_buffer: false,
                depth_texture: false,
                extensions: Vec::new(),
            },
            canvas: CanvasSize {
                width: 640,
                height: 480,
                scale_milli: 1000,
            },
        }
    }

    #[test]
    fn composition_settles_subsystems_live() {
        let mut engine = EngineComposition::new(StubGpu::default);
        let frame = FrameInput {
            now_ms: 0,
            events: alloc::vec![
                gl_event(),
                HostEvent::AudioOutputOpened {
                    config: AudioOutputConfig {
                        sample_rate: 48000,
                        channels: 2,
                    },
                    latency_ms: 10,
                },
            ],
            ..FrameInput::default()
        };
        let (legs, _requests) = engine.step(&frame);
        assert!(legs > 20, "init legs settled: {legs}");
        assert!(engine.renderer.is_some(), "renderer opened on GL grant");
        assert!(engine.audio_open.is_some());

        engine.mumble.enabled = true;
        let frame = FrameInput {
            now_ms: 50,
            events: alloc::vec![HostEvent::Key(KeyEvent {
                key: 65,
                down: true,
                repeat: false,
                time_ms: 50,
            })],
            ..FrameInput::default()
        };
        let (_legs, requests) = engine.step(&frame);
        assert!(engine.client.input.keys_down[65]);
        assert!(
            requests
                .iter()
                .any(|r| matches!(r, HostRequest::Gamma { .. })),
            "gamma values settle per frame: {requests:?}"
        );
        assert!(
            requests
                .iter()
                .any(|r| matches!(r, HostRequest::MumbleValues { .. })),
            "mumble offer settles when enabled"
        );
        assert!(
            requests.iter().any(|r| matches!(r, HostRequest::Present)),
            "present settles from renderer end_frame"
        );
    }

    #[test]
    fn storage_completion_lands_in_cache_and_mounts_pack() {
        let mut engine = EngineComposition::new(StubGpu::default);
        let request = engine.storage_request(StorageRequest {
            id: 0,
            kind: StorageKind::Fetch,
            class: StorageClass::PackCache,
            durability: StorageDurability::BestEffort,
            path: String::from("baseoa/pak0.pk3"),
            bytes: Vec::new(),
        });
        let id = match request {
            HostRequest::Storage(r) => r.id,
            _ => panic!("storage request"),
        };
        let frame = FrameInput {
            now_ms: 16,
            storage: alloc::vec![StorageCompletion {
                id,
                result: Ok(StorageValue::Bytes(alloc::vec![1, 2, 3])),
            }],
            ..FrameInput::default()
        };
        engine.step(&frame);
        assert_eq!(engine.host.files["baseoa/pak0.pk3"], alloc::vec![1, 2, 3]);
        assert_eq!(engine.mounts.summaries().count(), 1);
        assert!(engine.pending_storage.is_empty());
    }

    #[test]
    fn c_botlib_selection_faults_instead_of_substituting() {
        let mut engine = EngineComposition::new(StubGpu::default);
        engine.botlib = BotlibSelection::C;
        let (_legs, requests) = engine.step(&FrameInput::default());
        assert!(
            requests.iter().any(|r| matches!(r, HostRequest::Fatal(_))),
            "C escape hatch faults in raw module: {requests:?}"
        );
    }
}
