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

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use runtime::audio::voip::{CaptureOutcome, VoipCapture, VoipPacket, VoipReceive, VoipSettings};
use runtime::audio::{MixSettings, Mixer, MixerConfig, OutputSpec, SampleFormat};
use runtime::cinematics::{CinRequest, CinStatus, Cinematics};
use runtime::client::{ClientSettings, Effect, Effects};
use runtime::client_host::ui::UiFileLoader;
use runtime::client_host::{FrameArgs, QvmCgame, Request as ClientRequest, UiCall};
use runtime::engine_step::{EngineFault, StepFacts, StepLeg};
use runtime::engine_wiring::Subsystems;
use runtime::mumble::MumbleLink;
use runtime::render::gpu::Gpu;
use runtime::render::host::{Host as RenderHost, LogLevel};
use runtime::render::renderer::{RenderConfig, Renderer};
use runtime::server_host::{
    EngineRequest, FrameExternal, GameAnswer, GameCall, LifecycleFacts, LifecycleOutcome,
    PacketExternal, QvmGame, ResumeResult, SpawnKind, Step as ServerStep,
};
use runtime::shim::{AviHandle, AviLeg, AviSession};
use runtime::vfs::{Candidate, Directory, Listing, MountId, Mounts, Pack, Progress, Query};
use runtime::{ClientHost, EngineWiring, Fault, ServerHost};

use crate::CallbackTransport;
use crate::guests::{CompositionEngine, GuestServices, NoInput};

use crate::contract::{
    AudioOutputConfig, CanvasSize, FrameInput, GlCapabilities, GlContextAttributes,
    GlPowerPreference, HostEvent, HostRequest, StorageClass, StorageCompletion, StorageDurability,
    StorageKind, StorageRequest, StorageValue, controller_key_events,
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

/// Baseoa pack set the flip page fetches through storage,
/// mirroring web/ioquake3-config.json.
pub const BASEOA_PAKS: [&str; 8] = [
    "baseoa/pak0.pk3",
    "baseoa/pak1-maps.pk3",
    "baseoa/pak2-players.pk3",
    "baseoa/pak4-textures.pk3",
    "baseoa/pak5-TA.pk3",
    "baseoa/pak6-misc.pk3",
    "baseoa/pak6-patch085.pk3",
    "baseoa/pak6-patch088.pk3",
];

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
    rng: u64,
    pub avi: AviSession,
    pub avi_handle: Option<AviHandle>,
    pub mounts: Mounts,
    pub pack_bytes: BTreeMap<u32, Vec<u8>>,
    pub cinematics: Cinematics,
    pub cin_frames: BTreeMap<i32, (u32, u32, Vec<u8>)>,
    pub cin_audio: Vec<(i32, Vec<i16>, u32, u32)>,
    pub cin_alter: Vec<bool>,
}

impl Default for CompositionHost {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            requests: Vec::new(),
            clock_ms: 0,
            swaps: 0,
            gamma_ramps: 0,
            rng: 0,
            avi: AviSession::new(),
            avi_handle: None,
            mounts: Mounts::default(),
            pack_bytes: BTreeMap::new(),
            cinematics: Cinematics::new(),
            cin_frames: BTreeMap::new(),
            cin_audio: Vec::new(),
            cin_alter: Vec::new(),
        }
    }
}

impl CompositionHost {
    /// srand(seed) in the musl stream above: state is
    /// seed - 1. Com_Init seeds from harness_seed before
    /// the renderer opens; the raw set leg mirrors it.
    pub fn seed_rng(&mut self, seed: u32) {
        self.rng = u64::from(seed.wrapping_sub(1));
    }

    /// Loose cache first, then mounted packs in search
    /// order. Pack reads settle through `PackedFile`
    /// supply requests against the cache-resident pack
    /// bytes, so stored and deflated entries both read.
    pub fn read_named(&mut self, path: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.files.get(path) {
            return Some(bytes.clone());
        }
        let lower = path.to_ascii_lowercase();
        if let Some((_, bytes)) = self
            .files
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == lower)
        {
            return Some(bytes.clone());
        }
        // Game paths inside packs carry no game directory;
        // try the path as spelled and with the first
        // component stripped.
        let stripped = path.split_once('/').map(|(_, rest)| rest);
        for name in [Some(path), stripped].into_iter().flatten() {
            let query = Query {
                name: name.as_bytes(),
                restricted: false,
                packs: true,
                directories: false,
                demo: false,
            };
            let candidates: Vec<(runtime::vfs::MountId, runtime::vfs::Extent)> = self
                .mounts
                .candidates(query)
                .filter_map(|(_, candidate)| match candidate {
                    Candidate::Packed(id, extent) => Some((id, extent)),
                    Candidate::Directory(_) => None,
                })
                .collect();
            for (id, extent) in candidates {
                let Some(pack) = self.pack_bytes.get(&id.0).cloned() else {
                    continue;
                };
                // Mounts::open marks the pack referenced
                // (general, cgame, ui), the FS_ReferencedPak
                // bookkeeping the pure report reads.
                let mut file = self.mounts.open(id, extent, name.as_bytes());
                let mut out = alloc::vec![0u8; extent.size as usize];
                let mut written_total = 0usize;
                #[allow(clippy::while_let_loop)]
                loop {
                    match file.read(&mut out[written_total..]) {
                        Ok(Progress { written, needs }) => {
                            written_total += written;
                            match needs {
                                None => break,
                                Some(request) => {
                                    let start = request.offset as usize;
                                    let end = start + request.length as usize;
                                    let Some(chunk) = pack.get(start..end) else {
                                        break;
                                    };
                                    file.supply(chunk);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                if written_total == extent.size as usize {
                    return Some(out);
                }
            }
        }
        None
    }

    pub fn write_named(&mut self, path: &str, bytes: &[u8]) {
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

    pub fn list_named(&self, directory: &str, extension: &str) -> Vec<String> {
        let prefix = if directory.is_empty() || directory.ends_with('/') {
            String::from(directory)
        } else {
            alloc::format!("{directory}/")
        };
        let ext = extension.to_ascii_lowercase();
        let mut out: Vec<String> = self
            .files
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix))
            .filter(|rest| {
                !rest.contains('/') && (ext.is_empty() || rest.to_ascii_lowercase().ends_with(&ext))
            })
            .map(String::from)
            .collect();
        // Pack entries through the VFS listing collector:
        // shader scripts and menu files live inside packs,
        // not the loose cache.
        let mut listing = Listing::of_directory(
            directory.trim_end_matches('/').as_bytes(),
            extension.as_bytes(),
            true,
            true,
        );
        while self.mounts.collect(&mut listing).is_some() {}
        for name in listing.names() {
            let name = String::from_utf8_lossy(name).into_owned();
            if !name.contains('/') {
                out.push(name);
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Parse the zip central directory and mount a real
    /// pack. Returns the mount id, or None when the bytes
    /// are not a pack; the caller keeps the loose cache
    /// entry either way.
    pub fn mount_pack_bytes(&mut self, path: &str, bytes: &[u8]) -> Option<MountId> {
        let tail_len = bytes.len().min(runtime::vfs::TAIL + 22);
        let tail = &bytes[bytes.len() - tail_len..];
        let directory = Directory::locate(tail, bytes.len() as u32)?;
        let start = directory.offset as usize;
        let end = start + directory.length as usize;
        let records = bytes.get(start..end)?;
        let feed = self.mounts.feed();
        let pack = Pack::new(&directory, records, feed);
        let id = MountId(self.pack_bytes.len() as u32 + 1);
        let (game, file) = match path.rsplit_once('/') {
            Some((game, file)) => (game, file),
            None => ("", path),
        };
        self.mounts
            .mount_pack(id, game.as_bytes(), file.as_bytes(), pack);
        self.pack_bytes.insert(id.0, bytes.to_vec());
        Some(id)
    }

    /// FS_Restart(feed): remount every cached pack under
    /// the new checksum feed, so pure checksums are the
    /// ones this server generation expects. References
    /// clear with the mounts, as FS_ClearPakReferences.
    pub fn restart_packs(&mut self, feed: i32) {
        let packs: Vec<(String, Vec<u8>)> = self
            .files
            .iter()
            .filter(|(name, _)| name.ends_with(".pk3"))
            .map(|(name, bytes)| (name.clone(), bytes.clone()))
            .collect();
        self.mounts.clear(feed as u32);
        self.pack_bytes.clear();
        for (name, bytes) in &packs {
            self.mount_pack_bytes(name, bytes);
        }
    }

    /// PakChecksums from the mount table: loaded and
    /// referenced lists publish_info and the cp judge read.
    pub fn pak_checksums(&self) -> runtime::server_host::PakChecksums {
        runtime::server_host::PakChecksums {
            loaded: self.mounts.loaded_checksums(),
            referenced: self.mounts.needed_checksums(b"baseoa"),
            loaded_names: self.mounts.loaded_names(),
            referenced_names: self.mounts.needed_names(b"baseoa"),
            loaded_pure: self.mounts.loaded_pure_checksums(),
        }
    }

    pub fn settle_cin_requests_pub(&mut self, requests: Vec<CinRequest>) {
        self.settle_cin_requests(requests);
    }

    fn settle_cin_requests(&mut self, requests: Vec<CinRequest>) {
        for request in requests {
            match request {
                CinRequest::UploadFrame { handle, frame } => {
                    self.cin_frames
                        .insert(handle, (frame.width, frame.height, frame.rgba));
                }
                CinRequest::SubmitAudio {
                    handle,
                    pcm,
                    channels,
                    sample_rate,
                } => self.cin_audio.push((handle, pcm, channels, sample_rate)),
                CinRequest::AlterGameState { active } => self.cin_alter.push(active),
            }
        }
    }

    /// CIN_PlayCinematic with extents and bits.
    pub fn play_cinematic_named(
        &mut self,
        name: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        bits: i32,
    ) -> i32 {
        let normalized = Cinematics::normalized_name(name);
        let bytes = self
            .read_named(&normalized)
            .or_else(|| self.read_named(name))
            .unwrap_or_default();
        let handle = self.cinematics.play(name, bits, bytes);
        if handle >= 0 {
            self.cinematics.set_extents(handle, x, y, w, h);
        }
        handle
    }

    pub fn stop_cinematic(&mut self, handle: i32) -> i32 {
        let (status, requests) = self.cinematics.stop(handle);
        self.settle_cin_requests(requests);
        status as i32
    }

    pub fn run_cinematic_now(&mut self, handle: i32) -> i32 {
        let (status, requests) = self.cinematics.run(handle, self.clock_ms);
        self.settle_cin_requests(requests);
        status as i32
    }

    pub fn draw_cinematic(&mut self, handle: i32) {
        let _ = self.run_cinematic_now(handle);
    }

    pub fn set_cinematic_extents(&mut self, handle: i32, x: i32, y: i32, w: i32, h: i32) {
        self.cinematics.set_extents(handle, x, y, w, h);
    }

    pub fn run_cinematics(&mut self, now_ms: i32) {
        for handle in 0..16 {
            if self.cinematics.status(handle) == CinStatus::Play {
                let (_, requests) = self.cinematics.run(handle, now_ms);
                self.settle_cin_requests(requests);
            }
        }
    }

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
        self.read_named(path)
    }
    fn file_exists(&mut self, path: &str) -> bool {
        self.read_file(path).is_some()
    }
    fn list_files(&mut self, directory: &str, extension: &str) -> Vec<String> {
        self.list_named(directory, extension)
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
    fn play_cinematic(&mut self, name: &str) -> i32 {
        self.play_cinematic_named(name, 0, 0, 0, 0, 16)
    }
    fn run_cinematic(&mut self, handle: i32) {
        let _ = self.run_cinematic_now(handle);
    }
    fn upload_cinematic(&mut self, handle: i32) {
        let _ = self.run_cinematic_now(handle);
    }
    fn save_jpeg(&mut self, path: &str, q: i32, w: i32, h: i32, rgb: &[u8]) {
        let encoded = self.encode_jpeg(q, w, h, rgb);
        if !encoded.is_empty() {
            self.write_file(path, &encoded);
        }
    }
    fn encode_jpeg(&mut self, q: i32, w: i32, h: i32, rgb: &[u8]) -> Vec<u8> {
        // Renderer capture is bottom-up packed RGB; the
        // formats encoder flips explicitly (E3.1 leg).
        if w <= 0 || h <= 0 {
            return Vec::new();
        }
        runtime::formats::image::encode::encode_rgb(
            rgb,
            w as u32,
            h as u32,
            w as usize * 3,
            q,
            runtime::formats::image::encode::RowOrder::BottomUp,
        )
        .unwrap_or_default()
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
        // The product answers rand() from the Emscripten
        // libc (musl): seed = 6364136223846793005*seed + 1,
        // return seed >> 33, RAND_MAX 0x7fffffff. The raw
        // host carries the same stream so renderer noise
        // (512 draws at open) matches under harness_seed.
        self.rng = self
            .rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.rng >> 33) as i32
    }
    fn rand_max(&self) -> i32 {
        0x7fff_ffff
    }
    fn sin(&self, x: f64) -> f64 {
        runtime::render::host::sin_f64(x)
    }
    fn cos(&self, x: f64) -> f64 {
        runtime::render::host::cos_f64(x)
    }
    fn tan(&self, x: f64) -> f64 {
        runtime::render::host::tan_f64(x)
    }
    fn acos(&self, x: f64) -> f64 {
        runtime::render::host::acos_f64(x)
    }
    fn sqrt(&self, x: f64) -> f64 {
        runtime::render::host::sqrt_f64(x)
    }
    fn pow(&self, base: f64, exp: f64) -> f64 {
        runtime::render::host::pow_f64(base, exp)
    }
    fn powf(&self, base: f32, exp: f32) -> f32 {
        runtime::render::host::powf_f32(base, exp)
    }
    fn log2(&self, x: f64) -> f64 {
        runtime::render::host::log2_f64(x)
    }
}

/// The composed raw engine. `G` is the GPU leg: imported
/// `gl.*` functions in the wasm module, a recording stub
/// in native tests.
pub struct EngineComposition<G: Gpu> {
    pub wiring: EngineWiring,
    pub render_config: RenderConfig,
    pub dma_ring: Vec<u8>,
    pub dma_pos_samples: i32,
    pub audio_open: Option<AudioOutputConfig>,
    /// Client guest host: cgame and UI QVMs, trap
    /// dispatch, console, cinematics, script set, and
    /// the retained services that own renderer, host
    /// files and packs, and mixer.
    pub client_host: Box<ClientHost<CallbackTransport, QvmCgame, GuestServices<G>, NoInput>>,
    /// Server guest host: game QVM trap dispatch and bot
    /// dispatch over the composition engine services.
    pub server_host: Box<ServerHost<CompositionEngine, QvmGame>>,
    pub voip_capture: Option<Box<VoipCapture>>,
    pub voip_settings: VoipSettings,
    pub voip_packets: Vec<VoipPacket>,
    pub capture_enabled: bool,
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
    /// Flip-page menu leg state: packs requested through
    /// storage fetch, UI guest loaded and main menu active,
    /// or load failed loudly once.
    pub packs_requested: bool,
    pub ui_menu_active: bool,
    pub ui_menu_failed: bool,
    renderer_stale: bool,
    ui_snapshot: Option<Box<CompositionHost>>,
    ui_snapshot_stamp: (usize, usize, usize),
    pub pending_commands: Vec<String>,
    pub demo_feed: Option<(Vec<u8>, usize)>,
    pub demo_frames: u64,
    pub fixedtime_ms: i32,
    pub harness_scene: Option<(String, i32)>,
    pub harness_seed: u32,
    pub cmd_wait: i32,
    pub loopback_connected: bool,
    /// Client datagrams for the loopback server seat,
    /// queued by the transport send callback and drained
    /// into the server packet leg each step.
    pub loopback_client_outbox: Rc<RefCell<VecDeque<Vec<u8>>>>,
    pub server_initialized: bool,
    pub server_running: bool,
    pub voip_receive: VoipReceive,
    /// First-snapshot reseed latch: CL_FirstSnapshot pins
    /// the harness seed at first active play, per map and
    /// per demo. The map leg carried it until the loopback
    /// snapshot leg landed; now the seat snapshot does.
    pub snapshot_reseeded: bool,
    pub loopback_datagrams: u64,
    pub loopback_snapshots: u64,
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
        let services = GuestServices::new(CompositionHost::default(), mixer);
        let loopback_client_outbox: Rc<RefCell<VecDeque<Vec<u8>>>> =
            Rc::new(RefCell::new(VecDeque::new()));
        let outbox = Rc::clone(&loopback_client_outbox);
        let transport = CallbackTransport::new(
            runtime::transport::Capabilities {
                max_datagram: 16384,
                broadcast: false,
                multicast: false,
                discovery: false,
                master_server: false,
                authorize_server: false,
                resolve: false,
            },
            Vec::new(),
            Box::new(move |to, bytes| match to {
                runtime::transport::Destination::Endpoint(id) if id.0 == 1 => {
                    outbox.borrow_mut().push_back(bytes.to_vec());
                    runtime::transport::SendOutcome::Sent
                }
                _ => runtime::transport::SendOutcome::UnknownEndpoint,
            }),
        );
        Self {
            wiring: EngineWiring::new(48, 128, false),
            render_config: RenderConfig {
                // Screenshot readback bypasses the JS gamma
                // final pass, so capture applies the
                // brightness correction table, as the
                // product does with a display ramp.
                device_supports_gamma: true,
                ..RenderConfig::default()
            },
            dma_ring: alloc::vec![0u8; output.ring_bytes()],
            dma_pos_samples: 0,
            audio_open: None,
            client_host: Box::new(ClientHost::new(
                runtime::ClientCore::new(ClientSettings::default()),
                transport,
                QvmCgame::empty(),
                services,
                NoInput,
            )),
            server_host: Box::new(ServerHost::new(
                CompositionEngine::default(),
                QvmGame::empty(),
            )),
            voip_capture: VoipCapture::new().ok().map(Box::new),
            voip_settings: VoipSettings::default(),
            voip_packets: Vec::new(),
            capture_enabled: false,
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
            packs_requested: false,
            ui_menu_active: false,
            ui_menu_failed: false,
            renderer_stale: false,
            ui_snapshot: None,
            ui_snapshot_stamp: (0, 0, 0),
            pending_commands: Vec::new(),
            demo_feed: None,
            demo_frames: 0,
            fixedtime_ms: 0,
            harness_scene: None,
            harness_seed: 0,
            cmd_wait: 0,
            loopback_connected: false,
            loopback_client_outbox,
            server_initialized: false,
            server_running: false,
            voip_receive: VoipReceive::new(-1),
            snapshot_reseeded: false,
            loopback_datagrams: 0,
            loopback_snapshots: 0,
            view_origin: [0.0; 3],
            view_angles: [0.0; 3],
            make_gpu,
        }
    }

    /// Guest glconfig_t bytes from canvas and capability
    /// facts. Layout mirrors tr_types.h: three 1024-byte
    /// strings, an 8192-byte extensions string, then the
    /// int block with vidWidth/vidHeight at 11304/11308
    /// and windowAspect at 11312. Without this the UI
    /// guest draws its menu at 0x0.
    fn sync_glconfig(&mut self) {
        let (w, h) = self
            .canvas
            .map(|c| (c.width as i32, c.height as i32))
            .unwrap_or((640, 480));
        let mut buf = alloc::vec![0u8; 11332];
        let put = |buf: &mut [u8], at: usize, v: i32| {
            buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
        };
        let caps = self.gl_capabilities.clone();
        put(
            &mut buf,
            11264,
            caps.as_ref()
                .map(|c| c.max_texture_size as i32)
                .unwrap_or(8192),
        );
        put(
            &mut buf,
            11268,
            caps.as_ref()
                .map(|c| c.max_texture_units as i32)
                .unwrap_or(8),
        );
        put(&mut buf, 11272, 32);
        put(&mut buf, 11276, 24);
        put(&mut buf, 11280, 8);
        put(&mut buf, 11304, w);
        put(&mut buf, 11308, h);
        let aspect = if h > 0 {
            w as f32 / h as f32
        } else {
            4.0 / 3.0
        };
        buf[11312..11316].copy_from_slice(&aspect.to_le_bytes());
        self.client_host.core.glconfig = buf;
        self.client_host.screen_facts.vid_width = w;
        self.client_host.screen_facts.vid_height = h;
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
                        self.client_host
                            .services
                            .host
                            .files
                            .insert(request.path.clone(), bytes.clone());
                        if request.class == StorageClass::PackCache
                            && request.path.ends_with(".pk3")
                        {
                            // Real pack: central directory
                            // parsed, mounted in search
                            // order, bytes cache-resident
                            // for PackedFile supply.
                            let mounted = self
                                .client_host
                                .services
                                .host
                                .mount_pack_bytes(&request.path, bytes);
                            if mounted.is_some() {
                                // Shader scripts load at
                                // renderer open; a pack
                                // landing after open makes
                                // the renderer stale until
                                // the menu leg reopens it.
                                self.renderer_stale = true;
                            }
                            self.client_host
                                .services
                                .host
                                .requests
                                .push(HostRequest::Log {
                                    text: alloc::format!(
                                        "raw page: pack {} {} ({} bytes)",
                                        request.path,
                                        if mounted.is_some() {
                                            "mounted"
                                        } else {
                                            "not a pack"
                                        },
                                        bytes.len()
                                    ),
                                });
                        }
                    }
                    StorageValue::Written { .. } => {
                        if matches!(request.kind, StorageKind::Write | StorageKind::Append) {
                            let entry = self
                                .client_host
                                .services
                                .host
                                .files
                                .entry(request.path.clone())
                                .or_default();
                            if request.kind == StorageKind::Write {
                                *entry = request.bytes.clone();
                            } else {
                                entry.extend_from_slice(&request.bytes);
                            }
                        }
                    }
                    StorageValue::Names(_) | StorageValue::Quota { .. } | StorageValue::Done => {}
                }
            } else if let Err(error) = &completion.result {
                self.client_host
                    .services
                    .host
                    .requests
                    .push(HostRequest::Log {
                        text: alloc::format!(
                            "raw page: storage {} failed: {error:?}",
                            request.path
                        ),
                    });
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
                Effect::FileRename { from, to } => {
                    // Downloads rename temp to final: move the
                    // cache entry and write the final blob
                    // through storage; the temp delete rides
                    // the same request order.
                    let from = String::from_utf8_lossy(&from).into_owned();
                    let to = String::from_utf8_lossy(&to).into_owned();
                    let bytes = self
                        .client_host
                        .services
                        .host
                        .files
                        .remove(&from)
                        .unwrap_or_default();
                    self.client_host
                        .services
                        .host
                        .files
                        .insert(to.clone(), bytes.clone());
                    let write = self.storage_request(StorageRequest {
                        id: 0,
                        kind: StorageKind::Write,
                        class: StorageClass::UserState,
                        durability: StorageDurability::Flush,
                        path: to,
                        bytes,
                    });
                    requests.push(write);
                    let delete = self.storage_request(StorageRequest {
                        id: 0,
                        kind: StorageKind::Delete,
                        class: StorageClass::UserState,
                        durability: StorageDurability::BestEffort,
                        path: from,
                        bytes: Vec::new(),
                    });
                    requests.push(delete);
                }
                Effect::FileClose { path } => {
                    // Close is the flush point: rewrite the
                    // cache bytes with flush durability.
                    let path = String::from_utf8_lossy(&path).into_owned();
                    if let Some(bytes) = self.client_host.services.host.files.get(&path).cloned() {
                        let r = self.storage_request(StorageRequest {
                            id: 0,
                            kind: StorageKind::Write,
                            class: StorageClass::UserState,
                            durability: StorageDurability::Flush,
                            path,
                            bytes,
                        });
                        requests.push(r);
                    }
                }
                Effect::RedirectOutput { bytes, .. } => requests.push(HostRequest::Log {
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                }),
                Effect::Error { code, reason } => {
                    // Fault value, never a longjmp across a
                    // Rust frame: code 0 is the non-raising
                    // refusal line, the rest drop the demo
                    // and loopback legs and log the reason.
                    let text = String::from_utf8_lossy(&reason).into_owned();
                    if code != 0 {
                        self.demo_feed = None;
                        self.loopback_connected = false;
                        self.snapshot_reseeded = false;
                    }
                    requests.push(HostRequest::Log {
                        text: alloc::format!("raw client error {code}: {text}"),
                    });
                }
                Effect::RestartFilesystem { checksum_feed, .. } => {
                    // FS_ConditionalRestart(feed) at
                    // gamestate: remount under the feed (the
                    // spawn restart already did, so this is
                    // the same generation), re-sync server.
                    self.client_host.services.host.restart_packs(checksum_feed);
                    self.sync_server_files();
                    requests.push(HostRequest::Log {
                        text: alloc::format!("raw: filesystem restart feed {checksum_feed}"),
                    });
                }
                Effect::Voice {
                    sender,
                    generation,
                    sequence,
                    frames,
                    flags,
                    data,
                } => {
                    self.voip_receive
                        .set_demo_playing(self.client_host.core.demo_playing);
                    let legs = self
                        .voip_receive
                        .receive(sender, generation, sequence, frames, flags, &data);
                    for leg in legs {
                        let mut bytes = Vec::with_capacity(leg.samples.len() * 2);
                        for sample in &leg.samples {
                            bytes.extend_from_slice(&sample.to_le_bytes());
                        }
                        self.client_host.services.mixer.push_raw_samples(
                            leg.stream,
                            leg.samples.len(),
                            leg.sample_rate,
                            2,
                            1,
                            &bytes,
                            leg.gain,
                            leg.entity,
                            &MixSettings::default(),
                        );
                    }
                }
                Effect::Send { to, bytes } => {
                    // Session sends settle in perform through
                    // the transport; an effect reaching here
                    // came from a core call that bypassed it.
                    // Loopback queues to the server seat,
                    // anything else logs unresolved rather
                    // than faking a remote send.
                    match to {
                        runtime::transport::Destination::Endpoint(id) if id.0 == 1 => {
                            self.loopback_client_outbox.borrow_mut().push_back(bytes);
                        }
                        other => requests.push(HostRequest::Log {
                            text: alloc::format!(
                                "raw: send to {other:?} unresolved (no remote endpoint leg)"
                            ),
                        }),
                    }
                }
                // LoadLevel settles in settle_host_step with
                // the cgame init leg; Lifecycle settles in
                // perform into requests plus service calls.
                Effect::LoadLevel { .. } | Effect::Lifecycle { .. } => {}
            }
        }
    }

    /// Queue a console command line for the next step.
    /// Raw entry config/command leg: the page passes
    /// ?exec= lines and embedders call queueCommand;
    /// execution settles here, never in JS.
    pub fn queue_command(&mut self, text: &str) {
        for part in text.split(';') {
            let part = part.trim();
            if !part.is_empty() {
                self.pending_commands.push(String::from(part));
            }
        }
    }

    fn log_req(requests: &mut Vec<HostRequest>, text: String) {
        requests.push(HostRequest::Log { text });
    }

    /// Execute one command line. Returns false when the
    /// leg must wait for packs/menu (demo/map/connect
    /// queued from the URL before packs land).
    fn exec_command(&mut self, line: &str, now_ms: i32, requests: &mut Vec<HostRequest>) -> bool {
        for part in line.split(';') {
            let part = part.trim().trim_start_matches('+').trim();
            if part.is_empty() {
                continue;
            }
            let mut it = part.splitn(2, char::is_whitespace);
            let cmd = it.next().unwrap_or("").to_ascii_lowercase();
            let arg = it.next().unwrap_or("").trim().trim_matches('"');
            match cmd.as_str() {
                "wait" => {
                    // Cmd_Wait_f (cmd.c): the count is in
                    // command-buffer executions, and Com_Frame
                    // executes the buffer twice. settle_commands
                    // runs both passes, so wait 6 holds a scene
                    // for three drawn frames before a screenshot
                    // command lands, as in the product.
                    let n = arg.parse::<i32>().unwrap_or(1);
                    self.cmd_wait = if n < 0 { 1 } else { n };
                }
                "screenshotjpeg" | "screenshot" => {
                    self.client_host.services.queue_screenshot(arg);
                    Self::log_req(
                        requests,
                        alloc::format!(
                            "raw exec: screenshot {arg} queued scene_frame {}",
                            self.harness_scene.as_ref().map(|(_, f)| *f).unwrap_or(-1)
                        ),
                    );
                }
                "echo" => Self::log_req(requests, alloc::format!("raw exec: {arg}")),
                "set" | "seta" | "sets" => {
                    let mut kv = arg.splitn(2, char::is_whitespace);
                    let name = kv.next().unwrap_or("");
                    let value = kv.next().unwrap_or("").trim().trim_matches('"');
                    if name == "timedemo" {
                        self.client_host.core.settings.timedemo = value != "0";
                    }
                    if name == "harness_seed"
                        && let Ok(seed) = value.parse::<u32>()
                        && seed != 0
                    {
                        // Com_Init order: srand(seed),
                        // then qport Com_RandomBytes
                        // (4 draws under the virtual
                        // clock) and CL_GenerateQKey
                        // (2048 draws on a fresh home)
                        // run before CL_StartHunkUsers
                        // opens the renderer and draws
                        // its 512-value noise table.
                        self.harness_seed = seed;
                        let host = &mut self.client_host.services.host;
                        host.seed_rng(seed);
                        for _ in 0..(4 + 2048) {
                            let _ = host.rand_next();
                        }
                    }
                    if name == "fixedtime" {
                        self.fixedtime_ms = value.parse().unwrap_or(0);
                    }
                    if name == "harness_scene" {
                        self.harness_scene = if value.is_empty() {
                            None
                        } else {
                            Some((String::from(value), 0))
                        };
                    }
                    if name == "r_customwidth" {
                        self.render_config.vid_width = value.parse().unwrap_or(640);
                    }
                    if name == "r_customheight" {
                        self.render_config.vid_height = value.parse().unwrap_or(480);
                    }
                    // Renderer cvars settle into the config
                    // the composed renderer syncs from, the
                    // binder to_config leg in raw form.
                    let flag = value != "0";
                    match name {
                        "r_normalMapping" => self.render_config.normal_mapping = flag,
                        "r_specularMapping" => self.render_config.specular_mapping = flag,
                        "r_deluxeMapping" => self.render_config.deluxe_mapping = flag,
                        "r_picmip" => self.render_config.picmip = value.parse().unwrap_or(1),
                        "r_shadows" => self.render_config.shadows = value.parse().unwrap_or(0),
                        "r_gamma" => self.render_config.gamma = value.parse().unwrap_or(1.0),
                        "r_intensity" => {
                            self.render_config.intensity = value.parse().unwrap_or(1.0)
                        }
                        "r_overBrightBits" => {
                            self.render_config.overbright_bits = value.parse().unwrap_or(1)
                        }
                        "r_mapOverBrightBits" => {
                            self.render_config.map_overbright_bits = value.parse().unwrap_or(2)
                        }
                        "r_vertexLight" => self.render_config.vertex_light = flag,
                        "r_fastsky" => self.render_config.fastsky = flag,
                        _ => {}
                    }
                    {
                        let config = self.render_config.clone();
                        let services = &mut self.client_host.services;
                        if let Some(renderer) = services.renderer.as_mut() {
                            renderer.sync_runtime_config(config, &mut services.host);
                        }
                    }
                    let services = &mut self.client_host.services;
                    let _ = services.cvars.set_safe(
                        name.as_bytes(),
                        Some(value.as_bytes()),
                        &mut services.out,
                    );
                    Self::log_req(requests, alloc::format!("raw exec: set {name} {value}"));
                }
                "exec" => {
                    // Config execution: read through cache/packs,
                    // run each line. Missing config logs, never traps.
                    match self.client_host.services.host.read_named(arg).or_else(|| {
                        self.client_host
                            .services
                            .host
                            .read_named(&alloc::format!("{arg}.cfg"))
                    }) {
                        Some(bytes) => {
                            let text = String::from_utf8_lossy(&bytes).into_owned();
                            for l in text.lines() {
                                self.queue_command(l);
                            }
                            Self::log_req(requests, alloc::format!("raw exec: exec {arg} queued"));
                        }
                        None if !self.ui_menu_active => return false,
                        None => Self::log_req(
                            requests,
                            alloc::format!("raw exec: exec {arg} not found"),
                        ),
                    }
                }
                "demo" => {
                    if !self.ui_menu_active
                        && self
                            .client_host
                            .services
                            .host
                            .read_named(&alloc::format!("demos/{arg}.dm_68"))
                            .is_none()
                        && self
                            .client_host
                            .services
                            .host
                            .read_named(&alloc::format!("demos/{arg}"))
                            .is_none()
                    {
                        return false;
                    }
                    let bytes = ["dm_71", "dm_68", "dm_67", "dm_66"]
                        .iter()
                        .find_map(|ext| {
                            self.client_host
                                .services
                                .host
                                .read_named(&alloc::format!("demos/{arg}.{ext}"))
                        })
                        .or_else(|| {
                            self.client_host
                                .services
                                .host
                                .read_named(&alloc::format!("demos/{arg}"))
                        });
                    match bytes {
                        Some(bytes) => {
                            if !self.client_host.core.lifecycle.running {
                                let e = self.client_host.core.client_init();
                                self.settle_effects(e, requests);
                            }
                            let proto = 71;
                            let e = self.client_host.core.start_demo_playback(
                                arg.as_bytes(),
                                true,
                                proto,
                            );
                            self.settle_effects(e, requests);
                            Self::log_req(
                                requests,
                                alloc::format!(
                                    "raw exec: demo {arg} playing {} bytes",
                                    bytes.len()
                                ),
                            );
                            self.demo_feed = Some((bytes, 0));
                            self.demo_frames = 0;
                            self.snapshot_reseeded = false;
                        }
                        None => Self::log_req(
                            requests,
                            alloc::format!("raw exec: demo {arg} not found"),
                        ),
                    }
                }
                "disconnect" => {
                    self.demo_feed = None;
                    self.loopback_connected = false;
                    self.snapshot_reseeded = false;
                    let step = self.client_host.disconnect(b"");
                    self.settle_effects(step.effects, requests);
                    Self::log_req(requests, String::from("raw exec: disconnected"));
                }
                "connect" => {
                    // Transport leg: browser datagrams arrive as
                    // host events; without a resolved endpoint the
                    // honest settlement is connect_failed, named.
                    if !self.ui_menu_active {
                        return false;
                    }
                    if arg == "localhost" || arg == "127.0.0.1" || arg.is_empty() {
                        // Loopback endpoint leg: local server
                        // endpoint facts through the transport
                        // contract; datagram exchange with the
                        // composed server host is the remainder.
                        let facts = runtime::transport::EndpointFacts {
                            id: runtime::transport::EndpointId(1),
                            display: b"localhost".to_vec(),
                            locality: runtime::transport::Locality::Local,
                            ip: None,
                        };
                        if !self.client_host.core.lifecycle.running {
                            let e = self.client_host.core.client_init();
                            self.settle_effects(e, requests);
                        }
                        self.seed_userinfo(now_ms, requests);
                        self.client_host.transport.set_endpoint(facts.clone());
                        self.snapshot_reseeded = false;
                        let step = self.client_host.connect_to(facts, now_ms);
                        self.settle_effects(step.effects, requests);
                        self.loopback_connected = true;
                        Self::log_req(
                            requests,
                            String::from(
                                "raw exec: connect localhost loopback datagram exchange settled",
                            ),
                        );
                    } else {
                        let step = self.client_host.connect_failed();
                        self.settle_effects(step.effects, requests);
                        Self::log_req(
                            requests,
                            alloc::format!(
                                "raw exec: connect {arg} unresolved in raw page (transport endpoint leg pending)"
                            ),
                        );
                    }
                }
                "map" => {
                    if !self.ui_menu_active
                        || self
                            .pending_storage
                            .values()
                            .any(|r| r.class == StorageClass::PackCache)
                    {
                        return false;
                    }
                    // Local map leg: spawn the composed
                    // server (game guest, settle frames,
                    // baselines, publish), reopen the
                    // renderer as CL_FlushMemory plus
                    // CL_StartHunkUsers does, load the world,
                    // then connect the loopback seat. The
                    // harness reseed no longer rides this
                    // leg: CL_FirstSnapshot pins it when the
                    // seat snapshot first activates play.
                    let bsp = self
                        .client_host
                        .services
                        .host
                        .read_named(&alloc::format!("maps/{arg}.bsp"));
                    match bsp {
                        Some(bytes) => match self.spawn_server(arg, now_ms, requests) {
                            Ok(()) => {
                                self.reopen_renderer(requests, false);
                                let _ = self.client_host.services.load_collision(&bytes);
                                let world = self
                                    .client_host
                                    .services
                                    .load_world(&alloc::format!("maps/{arg}.bsp"));
                                Self::log_req(
                                    requests,
                                    alloc::format!(
                                        "raw exec: map {arg} world {}",
                                        if world.is_ok() {
                                            "loaded"
                                        } else {
                                            "load failed"
                                        }
                                    ),
                                );
                                Self::log_req(
                                    requests,
                                    alloc::format!(
                                        "raw exec: map {arg} loaded ({} bsp bytes, server spawned)",
                                        bytes.len()
                                    ),
                                );
                                // CL_MapLoading connects the
                                // client inside SV_SpawnServer,
                                // not through the command
                                // buffer: queueing connect here
                                // appended it behind the whole
                                // scenes script, so the seat
                                // activated maps late, the
                                // first-snapshot reseed missed
                                // its map, and the next map
                                // noise table drew at a shifted
                                // stream position (deform, sky,
                                // and terrain scenes). Settle
                                // the connect leg in place.
                                if self.loopback_connected {
                                    // CL_MapLoading on a map
                                    // change: the seat stays
                                    // connected and the server
                                    // sends the new gamestate
                                    // to it. Reconnecting here
                                    // rejects as too soon, the
                                    // seat never re-activates,
                                    // and the first-snapshot
                                    // reseed misses every later
                                    // map, shifting its noise
                                    // table (deform scenes).
                                    self.snapshot_reseeded = false;
                                    Self::log_req(
                                        requests,
                                        alloc::format!("raw exec: map {arg} seat stays connected"),
                                    );
                                } else {
                                    let _ =
                                        self.exec_command("connect localhost", now_ms, requests);
                                }
                            }
                            Err(reason) => Self::log_req(
                                requests,
                                alloc::format!("raw exec: map {arg} spawn failed {reason}"),
                            ),
                        },
                        None => Self::log_req(
                            requests,
                            alloc::format!("raw exec: map {arg} bsp not found"),
                        ),
                    }
                }
                other => Self::log_req(
                    requests,
                    alloc::format!("raw exec: unknown command {other}"),
                ),
            }
            let _ = now_ms;
        }
        true
    }

    fn settle_commands(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        // Com_Frame executes the command buffer twice: once
        // before the server frame and once before the client
        // frame (common.c). Each Cbuf_Execute pass that sees
        // cmd_wait above zero decrements it and stops, and
        // the pass that executes a wait command decrements
        // once more at the loop top before stopping (cmd.c).
        // Mirroring both passes is what makes wait counts
        // land on the same drawn frame as the product: the
        // scenes script waits 6, so the screenshot command
        // executes on the fourth frame and captures scene
        // frame 3, not frame 4.
        for _pass in 0..2 {
            if self.cmd_wait > 0 {
                self.cmd_wait -= 1;
                continue;
            }
            let pending = core::mem::take(&mut self.pending_commands);
            let mut deferred = false;
            let mut pack_deferred = false;
            for line in pending {
                if deferred {
                    // Command order is behavior: a waiting leg
                    // (map before packs, wait) defers the rest
                    // of the script behind it.
                    self.pending_commands.push(line);
                    continue;
                }
                if !self.exec_command(&line, now_ms, requests) {
                    deferred = true;
                    pack_deferred = true;
                    self.pending_commands.push(line);
                    continue;
                }
                if self.cmd_wait > 0 {
                    self.cmd_wait -= 1;
                    deferred = true;
                }
            }
            if pack_deferred {
                // A leg waiting on packs retries next step,
                // not in the second pass of this one.
                break;
            }
        }
    }

    /// Settle client-host raising requests: LoadMap loads
    /// BSP into collision and inits the cgame guest (the
    /// CL_InitCGame leg), RunCommand queues, local server
    /// and restarts log as named remainders.
    fn settle_host_step(
        &mut self,
        step: runtime::client_host::HostStep,
        requests: &mut Vec<HostRequest>,
    ) {
        let load_maps: Vec<Vec<u8>> = step
            .effects
            .effects
            .iter()
            .filter_map(|e| match e {
                Effect::LoadLevel { mapname, .. } => Some(mapname.clone()),
                _ => None,
            })
            .collect();
        self.settle_effects(step.effects, requests);
        for mapname in load_maps {
            let map = String::from_utf8_lossy(&mapname).into_owned();
            if let Some(bytes) = self
                .client_host
                .services
                .host
                .read_named(&alloc::format!("maps/{map}.bsp"))
            {
                let _ = self.client_host.services.load_collision(&bytes);
            }
            match self.init_cgame() {
                Ok(_) => Self::log_req(
                    requests,
                    alloc::format!("raw: map {map} loaded, cgame guest initialized"),
                ),
                Err(f) => Self::log_req(requests, alloc::format!("raw: cgame init failed {f:?}")),
            }
        }
        for request in step.requests {
            match request {
                ClientRequest::LoadMap { mapname } => {
                    let map = String::from_utf8_lossy(&mapname).into_owned();
                    if let Some(bytes) = self
                        .client_host
                        .services
                        .host
                        .read_named(&alloc::format!("maps/{map}.bsp"))
                    {
                        let _ = self.client_host.services.load_collision(&bytes);
                    }
                    match self.init_cgame() {
                        Ok(_) => Self::log_req(
                            requests,
                            alloc::format!("raw: map {map} loaded, cgame guest initialized"),
                        ),
                        Err(f) => {
                            Self::log_req(requests, alloc::format!("raw: cgame init failed {f:?}"))
                        }
                    }
                }
                ClientRequest::RunCommand { command, .. } => {
                    self.queue_command(&String::from_utf8_lossy(&command));
                }
                ClientRequest::DropToMenu { reason } => {
                    Self::log_req(
                        requests,
                        alloc::format!("raw: drop to menu {}", String::from_utf8_lossy(&reason)),
                    );
                    self.demo_feed = None;
                }
                ClientRequest::RestartRenderer => {
                    self.reopen_renderer(requests, true);
                }
                ClientRequest::RestartSound => {
                    self.client_host.services.mixer.flush_playback();
                    self.client_host.services.mixer.enable_session();
                }
                ClientRequest::LocalServer { start, mapname } => {
                    if start {
                        let map = String::from_utf8_lossy(&mapname).into_owned();
                        self.queue_command(&alloc::format!("map {map}"));
                    } else {
                        self.server_running = false;
                        self.loopback_connected = false;
                        Self::log_req(requests, String::from("raw: local server stopped"));
                    }
                }
            }
        }
    }

    /// Userinfo the binder console supplies in the
    /// product (Cvar_InfoString over USERINFO cvars):
    /// name, rate, snaps, and cl_guid as the MD5 of the
    /// qkey file. The raw page generates and persists a
    /// qkey through storage on first connect, as
    /// CL_GenerateQKey does on a fresh home; without a
    /// GUID the game rejects the seat.
    fn seed_userinfo(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        if !self.client_host.core.settings.userinfo.is_empty() {
            return;
        }
        let qkey = match self.client_host.services.host.read_named("qkey") {
            Some(bytes) if bytes.len() == 2048 => bytes,
            _ => {
                // QKey bytes come off the host stream:
                // Com_Init already modeled the fresh-home
                // qkey draws before the first renderer
                // open, and drawing 2048 more here would
                // shift the renderer noise stream.
                let mut state = (now_ms as u32 as u64) ^ 0x9e37_79b9_7f4a_7c15;
                let bytes: Vec<u8> = (0..2048)
                    .map(|_| {
                        state = state
                            .wrapping_mul(6_364_136_223_846_793_005)
                            .wrapping_add(1);
                        (state >> 33) as u8
                    })
                    .collect();
                self.client_host
                    .services
                    .host
                    .files
                    .insert(String::from("qkey"), bytes.clone());
                let write = self.storage_request(StorageRequest {
                    id: 0,
                    kind: StorageKind::Write,
                    class: StorageClass::UserState,
                    durability: StorageDurability::Flush,
                    path: String::from("qkey"),
                    bytes: bytes.clone(),
                });
                requests.push(write);
                bytes
            }
        };
        let guid = runtime::vfs::md5_hex(qkey.iter().copied());
        let mut info = Vec::new();
        for (key, value) in [
            (b"name".as_slice(), b"UnnamedPlayer".as_slice()),
            (b"rate".as_slice(), b"25000".as_slice()),
            (b"snaps".as_slice(), b"20".as_slice()),
            (b"cl_guid".as_slice(), guid.as_slice()),
        ] {
            info.push(b'\\');
            info.extend_from_slice(key);
            info.push(b'\\');
            info.extend_from_slice(value);
        }
        self.client_host.core.settings.userinfo = info;
    }

    fn lifecycle_facts(&mut self, now_ms: i32, spawn: bool) -> LifecycleFacts {
        // SV_SpawnServer checksum feed draws two rand()
        // values (sv_init.c:589); they come from the host
        // stream in order, as the map leg drew them before.
        let host = &mut self.client_host.services.host;
        let checksum_rand = if spawn {
            [host.rand_next() as u32, host.rand_next() as u32]
        } else {
            [0, 0]
        };
        LifecycleFacts {
            dedicated: false,
            standalone: false,
            running: self.server_running,
            max_clients: 8,
            max_clients_modified: false,
            frame_time: now_ms,
            milliseconds: now_ms,
            checksum_rand,
            // sv_pure cvar, product default 1: the scenes
            // harness sets 0, as it does for the product.
            pure: self
                .client_host
                .services
                .cvars
                .string(b"sv_pure")
                .is_empty()
                || self.client_host.services.cvars.integer(b"sv_pure") != 0,
            bot_enable: false,
            killserver: 0,
            error_entered: false,
            trig: |x| {
                (
                    runtime::render::host::sin_f64(x),
                    runtime::render::host::cos_f64(x),
                )
            },
            atan2: runtime::render::host::atan2_f64,
            real_time: 0,
            real_time_fields: [0; 9],
            harness_seed: self.harness_seed as i32,
        }
    }

    /// Settle one lifecycle outcome: console lines log,
    /// requests perform here and resume, bounded so a
    /// sequence that never finishes faults loudly.
    fn settle_lifecycle(
        &mut self,
        mut outcome: LifecycleOutcome,
        requests: &mut Vec<HostRequest>,
    ) -> Result<(), String> {
        for _ in 0..64 {
            for line in outcome.console.drain(..) {
                let text = String::from_utf8_lossy(&line).trim().to_owned();
                if !text.is_empty() {
                    Self::log_req(requests, alloc::format!("raw server: {text}"));
                }
            }
            match outcome.step {
                ServerStep::Done => return Ok(()),
                ServerStep::Request(EngineRequest::CmLoadMap { map }) => {
                    let name = String::from_utf8_lossy(&map).into_owned();
                    let bytes = self
                        .client_host
                        .services
                        .host
                        .read_named(&alloc::format!("maps/{name}.bsp"))
                        .ok_or_else(|| alloc::format!("CM_LoadMap: no maps/{name}.bsp"))?;
                    let mut space = runtime::collision::Space::default();
                    let mut scratch = runtime::collision::Scratch::default();
                    space
                        .load(&bytes, &mut scratch)
                        .map_err(|e| alloc::format!("CM_LoadMap failed: {e:?}"))?;
                    let entity_string = space.entity_bytes().unwrap_or(&[]).to_vec();
                    let checksum = runtime::vfs::block_checksum(bytes.iter().copied()) as i32;
                    self.server_host.set_space(space);
                    outcome = self.server_host.resume(ResumeResult::MapLoaded {
                        checksum,
                        entity_string,
                    });
                }
                ServerStep::Request(EngineRequest::FsRestart { checksum_feed }) => {
                    // FS_Restart(feed) in SV_SpawnServer:
                    // remount packs under the feed so pure
                    // checksums name this generation, then
                    // re-sync the server view and checksums.
                    self.client_host.services.host.restart_packs(checksum_feed);
                    self.sync_server_files();
                    outcome = self.server_host.resume(ResumeResult::Completed);
                }
                ServerStep::Request(EngineRequest::RunCommand { command, .. }) => {
                    // Operator commands settle on the server
                    // host (rehashbans at init); the rest are
                    // console lines for the composition.
                    let word = command
                        .split(|b| b.is_ascii_whitespace())
                        .next()
                        .unwrap_or(&[]);
                    if let Some(op) = runtime::server_host::OPERATOR_COMMANDS
                        .iter()
                        .position(|name| *name == word)
                    {
                        self.server_host.console_mut().tokens.split(&command, false);
                        let ext = runtime::server_host::OperatorExternal {
                            same_frame: false,
                            changed: false,
                            authorize: runtime::server_host::AuthorizeAddress::Bad,
                        };
                        match self.server_host.operator_entry(op, &ext) {
                            Ok(done) => {
                                for line in done.console {
                                    let text =
                                        String::from_utf8_lossy(&line.text).trim().to_owned();
                                    if !text.is_empty() {
                                        Self::log_req(
                                            requests,
                                            alloc::format!("raw server: {text}"),
                                        );
                                    }
                                }
                            }
                            Err(fault) => Self::log_req(
                                requests,
                                alloc::format!("raw server: operator fault {fault:?}"),
                            ),
                        }
                    } else {
                        self.queue_command(&String::from_utf8_lossy(&command));
                    }
                    outcome = self.server_host.resume(ResumeResult::Completed);
                }
                ServerStep::Request(EngineRequest::RaiseDrop(message))
                | ServerStep::Request(EngineRequest::RaiseFatal(message)) => {
                    return Err(message);
                }
                ServerStep::Request(other) => {
                    // ClientMapLoading, ClientShutdownAll,
                    // HunkClear/SetMark, FsRestart,
                    // ObserverSetup, multicast, master and
                    // disconnect legs: composition state
                    // already holds what they name, so they
                    // complete as values. Spawn/Shutdown/
                    // MapRestart re-entries never arrive
                    // here; the map command calls spawn.
                    let _ = other;
                    outcome = self.server_host.resume(ResumeResult::Completed);
                }
            }
        }
        Err(String::from("lifecycle sequence did not finish"))
    }

    /// SV_Init once, then SV_SpawnServer for the map leg.
    fn spawn_server(
        &mut self,
        map: &str,
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
    ) -> Result<(), String> {
        self.sync_server_files();
        self.server_host.set_record_traps(false);
        if !self.server_initialized {
            self.server_initialized = true;
            let facts = self.lifecycle_facts(now_ms, false);
            let outcome = self.server_host.init(&facts);
            self.settle_lifecycle(outcome, requests)?;
            // Common cvars the binder console shares with
            // the server host in the product; the raw
            // server console is its own, so stamp the
            // protocol the client speaks.
            let console = self.server_host.console_mut();
            let _ = console
                .cvars
                .set_safe(b"com_protocol", Some(b"71"), &mut console.out);
            let _ = console
                .cvars
                .set_safe(b"com_gamename", Some(b"baseoa"), &mut console.out);
            // sv_pure stays at its product default: the
            // referenced-pack report joins from the mount
            // table (pak_facts, pak_checksums).
        }
        let facts = self.lifecycle_facts(now_ms, true);
        let order = runtime::server::MapOrder {
            single_player: false,
            cheats: false,
            kick_bots: false,
            gametype: None,
        };
        let outcome = self
            .server_host
            .spawn(map.as_bytes(), order, SpawnKind::Ordered, &facts);
        self.settle_lifecycle(outcome, requests)?;
        self.server_running = true;
        self.snapshot_reseeded = false;
        Ok(())
    }

    /// First-snapshot reseed: when the client first
    /// reaches Active play (loopback seat snapshot or demo
    /// snapshot), pin the harness seed, CL_FirstSnapshot.
    fn note_snapshot_seat(&mut self, requests: &mut Vec<HostRequest>) {
        if self.snapshot_reseeded
            || self.client_host.core.state != runtime::client::SessionState::Active
        {
            return;
        }
        self.snapshot_reseeded = true;
        self.loopback_snapshots += 1;
        if self.harness_seed != 0 {
            self.client_host.services.host.seed_rng(self.harness_seed);
        }
        Self::log_req(
            requests,
            alloc::format!(
                "raw: first snapshot seat active server_time {}",
                self.client_host.core.server_time_ms
            ),
        );
    }

    /// Loopback datagram exchange: client sends drain into
    /// the server packet leg, server sends drain into the
    /// client packet leg, server frame and queued sends
    /// settle between rounds, bounded per step. The seat
    /// snapshot arriving here is what activates play.
    fn pak_facts(&self) -> runtime::client::PakFacts {
        // Referenced-pack pure report from the mount table:
        // cgame and ui pure checksums, general referenced
        // pure checksums, and the proof text, all under the
        // gamestate checksum feed the packs remounted with
        // at FS_Restart. The raw local server runs sv_pure
        // and judges this report at the moves gate.
        let host = &self.client_host.services.host;
        let checksums = host.pak_checksums();
        runtime::client::PakFacts {
            server_id: self.client_host.core.server_id,
            checksum_feed: self.client_host.core.checksum_feed,
            cgame_pure_checksum: host
                .mounts
                .pure_checksum_of(b"vm/cgame.qvm")
                .map(|sum| sum as i32),
            ui_pure_checksum: host
                .mounts
                .pure_checksum_of(b"vm/ui.qvm")
                .map(|sum| sum as i32),
            general_pure_checksums: host
                .mounts
                .referenced_pure_checksums()
                .into_iter()
                .map(|sum| sum as i32)
                .collect(),
            referenced_names: checksums
                .referenced_names
                .split(|b| *b == b' ')
                .filter(|name| !name.is_empty())
                .map(|name| name.to_vec())
                .collect(),
            referenced_checksums: checksums.referenced,
            referenced_pure_report: host.mounts.proof(),
            base_dir: b"baseoa".to_vec(),
            base_paks: 1,
            current_game_dir: b"baseoa".to_vec(),
            ..runtime::client::PakFacts::default()
        }
    }

    fn drain_client_datagrams(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) -> bool {
        let client_datagrams: Vec<Vec<u8>> =
            self.loopback_client_outbox.borrow_mut().drain(..).collect();
        let moved = !client_datagrams.is_empty();
        for packet in client_datagrams {
            self.loopback_datagrams += 1;
            if self.loopback_datagrams <= 40 {
                Self::log_req(
                    requests,
                    alloc::format!(
                        "raw loopback: client datagram {} bytes client state {:?}",
                        packet.len(),
                        self.client_host.core.state
                    ),
                );
            }
            self.sync_server_files();
            self.server_host.engine_mut().clock_ms = now_ms;
            let ext = PacketExternal {
                clock_ms: now_ms,
                from_text: b"localhost".to_vec(),
                from_lan: true,
                from_local: true,
                dedicated: 0,
                authorize: None,
                purity_game: {
                    let packs = &self.server_host.engine_mut().packs;
                    match (
                        packs.mounts.pure_checksum_of(b"vm/cgame.qvm"),
                        packs.mounts.pure_checksum_of(b"vm/ui.qvm"),
                    ) {
                        (Some(cgame), Some(ui)) => Some((cgame as i32, ui as i32)),
                        _ => None,
                    }
                },
                game_dir: b"baseq3",
                game_paks: 0,
                mission_paks: None,
            };
            let from = runtime::server::Peer {
                kind: runtime::server::peer_kind::LOOPBACK,
                address: [0; 16],
                port: 0,
                scope: 0,
            };
            let host = &mut self.client_host.services.host;
            match self
                .server_host
                .packet_entry(from, &packet, &ext, &mut || host.rand_next())
            {
                Ok(outcome) => {
                    for line in outcome.console {
                        let text = String::from_utf8_lossy(&line.text).trim().to_owned();
                        if !text.is_empty() {
                            Self::log_req(requests, alloc::format!("raw server: {text}"));
                        }
                    }
                    if let ServerStep::Request(req) = outcome.step {
                        Self::log_req(
                            requests,
                            alloc::format!("raw server: packet request {req:?}"),
                        );
                    }
                }
                Err(fault) => Self::log_req(
                    requests,
                    alloc::format!("raw server: packet fault {fault:?}"),
                ),
            }
        }
        moved
    }

    fn drain_server_datagrams(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) -> bool {
        let server_datagrams: Vec<Vec<u8>> =
            core::mem::take(&mut self.server_host.engine_mut().loopback_outbox);
        let moved = !server_datagrams.is_empty();
        for packet in server_datagrams {
            self.loopback_datagrams += 1;
            let size = packet.len();
            let inbound = runtime::transport::Inbound {
                from: runtime::transport::EndpointFacts {
                    id: runtime::transport::EndpointId(1),
                    display: b"localhost".to_vec(),
                    locality: runtime::transport::Locality::Local,
                    ip: None,
                },
                bytes: packet,
            };
            let paks = self.pak_facts();
            let step = self.client_host.packet(inbound, now_ms, &paks);
            self.settle_host_step(step, requests);
            if self.loopback_datagrams <= 40 {
                Self::log_req(
                    requests,
                    alloc::format!(
                        "raw loopback: server datagram {size} bytes client state {:?}",
                        self.client_host.core.state
                    ),
                );
            }
            self.note_snapshot_seat(requests);
        }
        moved
    }

    fn settle_loopback(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        if !self.server_running {
            // Connect without a spawned local server: the
            // challenge datagrams have nowhere to go. Drop
            // them loudly once, as a loopback queue with no
            // server behind it would, instead of answering
            // from an uninitialized lobby.
            if self.loopback_connected {
                self.loopback_connected = false;
                self.loopback_client_outbox.borrow_mut().clear();
                Self::log_req(
                    requests,
                    String::from("raw: connect localhost with no local server running"),
                );
            }
            return;
        }
        let msec = if self.fixedtime_ms > 0 {
            self.fixedtime_ms
        } else {
            50
        };
        // One server frame per step, as Com_Frame settles
        // SV_Frame once; datagram drains around it settle
        // the challenge/connect/cp sequence without running
        // sixteen server frames per composition step.
        for round in 0..4 {
            let moved_client = self.drain_client_datagrams(now_ms, requests);
            if round == 0 {
                self.server_host.engine_mut().clock_ms = now_ms;
                let ext = FrameExternal {
                    dedicated: 0,
                    cl_paused: false,
                    heartbeat_public: false,
                    masters: Vec::new(),
                    master_names: Vec::new(),
                    heartbeat_message: Vec::new(),
                    serverinfo: None,
                    systeminfo: None,
                };
                match self.server_host.frame_entry(msec, &ext) {
                    Ok(outcome) => {
                        for line in outcome.console {
                            let text = String::from_utf8_lossy(&line.text).trim().to_owned();
                            if !text.is_empty() {
                                Self::log_req(requests, alloc::format!("raw server: {text}"));
                            }
                        }
                    }
                    Err(fault) => Self::log_req(
                        requests,
                        alloc::format!("raw server: frame fault {fault:?}"),
                    ),
                }
                if let Err(fault) = self.server_host.send_queued_entry() {
                    Self::log_req(
                        requests,
                        alloc::format!("raw server: send queued fault {fault:?}"),
                    );
                }
            }
            let moved_server = self.drain_server_datagrams(now_ms, requests);
            if !moved_client && !moved_server {
                break;
            }
        }
        // Client frame for the loopback seat: usercmd,
        // snapshot ack, cgame draw. Demo frames own their
        // own leg in settle_demo.
        if self.loopback_connected && self.demo_feed.is_none() {
            self.client_host.screen_suppressed = self.harness_scene.is_some();
            let paks = self.pak_facts();
            match self.client_host.frame(msec, now_ms, &paks) {
                Ok(step) => {
                    self.settle_host_step(step, requests);
                    self.note_snapshot_seat(requests);
                }
                Err(fault) => Self::log_req(
                    requests,
                    alloc::format!("raw loopback frame fault: {fault:?}"),
                ),
            }
            // Tail drain so the usercmd the frame wrote
            // reaches the seat this step; its snapshot
            // settles next step, one frame of loopback
            // latency as the product queue carries.
            for _ in 0..4 {
                let moved_client = self.drain_client_datagrams(now_ms, requests);
                let moved_server = self.drain_server_datagrams(now_ms, requests);
                if !moved_client && !moved_server {
                    break;
                }
            }
        }
    }

    /// Demo feed + client frame leg. Feeds one chunk per
    /// step (whole records parse in the domain), runs the
    /// client frame so cgame time/screen settle, counts
    /// frames for seeded evidence.
    fn settle_demo(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        if self.demo_feed.is_none() {
            return;
        }
        let paks = runtime::client::PakFacts::default();
        if let Some((bytes, at)) = self.demo_feed.as_mut() {
            // One demo record per step: feeding faster
            // parses the whole file in a few frames and
            // eof ends playback before cgame draws it.
            let record = if bytes.len() - *at >= 8 {
                let len = i32::from_le_bytes(bytes[*at + 4..*at + 8].try_into().unwrap());
                if len < 0 { 8 } else { 8 + len as usize }
            } else {
                bytes.len() - *at
            };
            let end = (*at + record).min(bytes.len());
            let chunk = bytes[*at..end].to_vec();
            let eof = end >= bytes.len();
            *at = end;
            let step = self.client_host.feed_demo(&chunk, eof, now_ms, &paks);
            self.settle_host_step(step, requests);
            if eof { /* keep feeding empty until domain ends */ }
        }
        let msec = if self.fixedtime_ms > 0 {
            self.fixedtime_ms
        } else {
            50
        };
        match self.client_host.frame(msec, now_ms, &paks) {
            Ok(step) => self.settle_host_step(step, requests),
            Err(f) => Self::log_req(requests, alloc::format!("raw demo frame fault: {f:?}")),
        }
        self.note_snapshot_seat(requests);
        self.demo_frames += 1;
        if self.demo_frames.is_multiple_of(60) {
            Self::log_req(
                requests,
                alloc::format!(
                    "raw demo: frame {} server_time {}",
                    self.demo_frames,
                    self.client_host.core.server_time_ms
                ),
            );
        }
        if !self.client_host.core.demo_playing {
            Self::log_req(
                requests,
                alloc::format!("raw demo: playback ended after {} frames", self.demo_frames),
            );
            self.demo_feed = None;
        }
    }

    /// Flip-page legs before host events settle: pack
    /// fetch requests, renderer reopen after pack mount,
    /// UI guest load and main menu activation. Split from
    /// step so the debug frame stays small; the opus
    /// encode leg below is stack-hungry unoptimized.
    fn reopen_renderer(&mut self, requests: &mut Vec<HostRequest>, carry_noise: bool) {
        if self.client_host.services.renderer.is_none() {
            return;
        }
        self.renderer_stale = false;
        // A pack-arrival reopen exists only to load shader
        // scripts from a late pack; it is not a product
        // renderer restart, so it carries the noise table.
        // A map-load reopen mirrors CL_FlushMemory plus
        // CL_StartHunkUsers and redraws the table.
        let mut carried_noise = None;
        if let Some(mut renderer) = self.client_host.services.renderer.take() {
            if carry_noise {
                carried_noise = Some(renderer.noise.clone());
            }
            renderer.shutdown();
        }
        match Renderer::open_with_noise(
            (self.make_gpu)(),
            self.render_config.clone(),
            &mut self.client_host.services.host,
            carried_noise,
        ) {
            Ok(renderer) => self.client_host.services.renderer = Some(Box::new(renderer)),
            Err(fault) => requests.push(HostRequest::Log {
                text: alloc::format!("renderer reopen failed: {}", fault.message),
            }),
        }
    }

    fn settle_flip_page(&mut self, requests: &mut Vec<HostRequest>) {
        // Flip-page pack leg: first step requests the
        // baseoa pack set through storage fetch (OPFS
        // cache-first, same-origin URL on miss). Paths
        // mirror web/ioquake3-config.json; the raw page is
        // served beside the packs, so fetch resolves.
        if !self.packs_requested {
            self.packs_requested = true;
            // Device legs: GL context and audio output are
            // requests; grants land as host events and
            // settle into renderer and mixer above. Audio
            // may stay suspended until a user gesture; the
            // grant still reports its shape.
            requests.push(HostRequest::CreateGlContext {
                attributes: GlContextAttributes {
                    alpha: false,
                    depth_bits: 24,
                    stencil_bits: 8,
                    antialias: false,
                    preserve_drawing_buffer: false,
                    power_preference: GlPowerPreference::Default,
                },
            });
            requests.push(HostRequest::OpenAudioOutput {
                config: AudioOutputConfig {
                    sample_rate: 48_000,
                    channels: DMA_CHANNELS as u8,
                },
            });
            for pak in BASEOA_PAKS {
                let request = self.storage_request(StorageRequest {
                    id: 0,
                    kind: StorageKind::Fetch,
                    class: StorageClass::PackCache,
                    durability: StorageDurability::BestEffort,
                    path: String::from(pak),
                    bytes: Vec::new(),
                });
                requests.push(request);
            }
        }
        if self.renderer_stale && !self.ui_menu_active {
            self.reopen_renderer(requests, true);
        }
        // Menu leg: once vm/ui.qvm is readable from cache
        // or a mounted pack and a renderer exists, load
        // the UI guest, init it, and set the main menu,
        // the CL_InitUI sequence. Failure logs once and
        // does not retry every frame.
        if !self.ui_menu_active
            && !self.ui_menu_failed
            && self.client_host.services.renderer.is_some()
            && self
                .client_host
                .services
                .host
                .read_named("vm/ui.qvm")
                .is_some()
        {
            let loaded = self.load_ui().and_then(|()| {
                self.call_ui(UiCall::Init {
                    in_game_load: false,
                })?;
                // UIMENU_MAIN is 1 in ui_public.h.
                self.call_ui(UiCall::SetActiveMenu { menu: 1 })
            });
            match loaded {
                Ok(_) => {
                    self.ui_menu_active = true;
                    requests.push(HostRequest::Log {
                        text: String::from("raw page: UI guest loaded, main menu active"),
                    });
                }
                Err(fault) => {
                    self.ui_menu_failed = true;
                    requests.push(HostRequest::Log {
                        text: alloc::format!("raw page: UI load failed: {fault:?}"),
                    });
                }
            }
        }
    }

    /// One composed step. Returns host requests in settle
    /// order and the settled leg count.
    pub fn step(&mut self, frame: &FrameInput) -> (usize, Vec<HostRequest>) {
        let mut requests = Vec::new();
        self.client_host.services.host.clock_ms = frame.now_ms as i32;
        self.settle_storage(frame);
        self.settle_flip_page(&mut requests);
        self.settle_commands(frame.now_ms as i32, &mut requests);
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
                    let config = self.render_config.clone();
                    let services = &mut self.client_host.services;
                    if let Some(renderer) = services.renderer.as_mut() {
                        renderer.sync_runtime_config(config, &mut services.host);
                    }
                    self.sync_glconfig();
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
                    self.sync_glconfig();
                    if self.client_host.services.renderer.is_none() {
                        match Renderer::open(
                            (self.make_gpu)(),
                            self.render_config.clone(),
                            &mut self.client_host.services.host,
                        ) {
                            Ok(renderer) => {
                                self.client_host.services.renderer = Some(Box::new(renderer))
                            }
                            Err(fault) => requests.push(HostRequest::Log {
                                text: alloc::format!("renderer open failed: {}", fault.message),
                            }),
                        }
                    }
                }
                HostEvent::GlContextLost => {
                    self.gl_lost = true;
                    if let Some(mut renderer) = self.client_host.services.renderer.take() {
                        renderer.shutdown();
                    }
                }
                HostEvent::AudioOutputOpened { config, .. } => {
                    self.audio_open = Some(*config);
                    self.client_host.services.mixer.enable_session();
                }
                HostEvent::AudioOutputClosed { .. } => {
                    self.audio_open = None;
                    self.client_host.services.mixer.suspend_playback();
                }
                HostEvent::AudioCaptureStarted { .. } => {
                    self.capture_enabled = true;
                    self.voip_settings.send = true;
                    self.voip_settings.mumble_active = self.mumble.suppresses_voip_capture();
                    if let Some(capture) = self.voip_capture.as_mut() {
                        capture.begin(&self.voip_settings, -1, -1);
                    }
                }
                HostEvent::AudioCaptureFrames {
                    samples, channels, ..
                } => {
                    // Capture into VoIP encode: mono
                    // downmix, opus packet values queued
                    // for the send leg in step order.
                    if self.capture_enabled
                        && let Some(capture) = self.voip_capture.as_mut()
                    {
                        let mono: Vec<i16> = if *channels >= 2 {
                            samples
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .map(|pair| ((i32::from(pair[0]) + i32::from(pair[1])) / 2) as i16)
                                .collect()
                        } else {
                            samples.clone()
                        };
                        if let Ok(CaptureOutcome::Packet { packet, .. }) =
                            capture.capture(&self.voip_settings, &mono, false)
                        {
                            self.voip_packets.push(packet);
                        }
                    }
                }
                HostEvent::AudioCaptureEnded { .. } => {
                    self.capture_enabled = false;
                    if let Some(capture) = self.voip_capture.as_mut() {
                        if let Ok(CaptureOutcome::Packet { packet, .. }) =
                            capture.capture(&self.voip_settings, &[], true)
                        {
                            self.voip_packets.push(packet);
                        }
                        capture.end();
                    }
                }
                HostEvent::Key(key) => {
                    if self.ui_menu_active {
                        let _ = self.call_ui(UiCall::KeyEvent {
                            key: i32::from(key.key),
                            down: key.down,
                        });
                    }
                    let effects =
                        self.client_host
                            .core
                            .key_event(i32::from(key.key), key.down, key.time_ms);
                    self.settle_effects(effects, &mut requests);
                }
                HostEvent::MouseMotion { dx, dy, .. } => {
                    if self.ui_menu_active {
                        let _ = self.call_ui(UiCall::MouseEvent { dx: *dx, dy: *dy });
                    }
                    self.client_host.core.mouse_event(*dx, *dy);
                }
                HostEvent::MouseButton {
                    button,
                    down,
                    time_ms,
                } => {
                    if *button < 5 {
                        let effects = self.client_host.core.key_event(
                            178 + i32::from(*button),
                            *down,
                            *time_ms,
                        );
                        self.settle_effects(effects, &mut requests);
                    }
                }
                HostEvent::Wheel { dy, time_ms, .. } => {
                    if *dy != 0 {
                        let key = if *dy > 0 { 184 } else { 183 };
                        let down = self.client_host.core.key_event(key, true, *time_ms);
                        self.settle_effects(down, &mut requests);
                        let up = self.client_host.core.key_event(key, false, *time_ms);
                        self.settle_effects(up, &mut requests);
                    }
                }
                HostEvent::DropFile { name, bytes } => {
                    self.client_host
                        .services
                        .host
                        .files
                        .insert(name.clone(), bytes.clone());
                }
                _ => {}
            }
        }
        for snapshot in &frame.controllers {
            if let Some(prev) = prev_controllers.get(&snapshot.id) {
                for key in controller_key_events(prev, snapshot, frame.now_ms) {
                    let effects =
                        self.client_host
                            .core
                            .key_event(i32::from(key.key), key.down, key.time_ms);
                    self.settle_effects(effects, &mut requests);
                }
            }
            prev_controllers.insert(snapshot.id, *snapshot);
            if snapshot.connected {
                for axis in 0..4 {
                    self.client_host
                        .core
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
            let clocks = self.server_host.server_mut().clocks_mut();
            clocks.server_time = clocks.server_time.wrapping_add(server_msec as i32);
            clocks.map_time = clocks.map_time.wrapping_add(server_msec as i32);
        }
        requests.extend(wiring_requests(&outcome));

        // Audio DMA settlement: mixer paints the ring from
        // the host DMA position; painted frames submit as
        // interleaved i16. AVI audio legs ride the same
        // painted bytes when recording.
        if self.audio_open.is_some() {
            // Background track streams into raw stream 0
            // before the DMA paint, intro then loop.
            self.client_host
                .services
                .feed_background(&MixSettings::default());
            let mut avi_pcm: Vec<u8> = Vec::new();
            let report = self.client_host.services.mixer.step_dma(
                frame.now_ms as i32,
                self.dma_pos_samples,
                None,
                &MixSettings::default(),
                &mut self.dma_ring,
                if self.client_host.services.host.avi.recording() {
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
                && let Some(handle) = self.client_host.services.host.avi_handle
            {
                let legs = self
                    .client_host
                    .services
                    .host
                    .avi
                    .write_audio(handle, &avi_pcm);
                let mut id = self.storage_next_id;
                self.client_host
                    .services
                    .host
                    .settle_avi_legs(legs, &mut id);
                self.storage_next_id = id;
            }
        }

        self.settle_demo(frame.now_ms as i32, &mut requests);
        self.settle_loopback(frame.now_ms as i32, &mut requests);
        // Renderer frame settlement: begin, gamma values,
        // present. Scene submission (cgame traps) is the
        // guest-host remainder named in the module doc.
        if !self.gl_lost && self.client_host.services.renderer.is_some() {
            {
                let services = &mut self.client_host.services;
                let renderer = services.renderer.as_mut().expect("checked");
                renderer.begin_frame(&mut services.host);
            }
            // Menu draw leg: UI_REFRESH between begin and
            // end frame, where CL_DrawScreen settles it in
            // the product. Trap settlement draws through
            // the composed renderer.
            if let Some((name, scene_frame)) = self.harness_scene.clone() {
                // Harness scene drawn instead of cgame/UI,
                // the cl_harness.c contract. Frame-locked:
                // scene time advances 50ms per step.
                match self.client_host.services.host.read_named(&name) {
                    Some(bytes) => {
                        match self
                            .client_host
                            .services
                            .draw_harness_scene(&bytes, scene_frame)
                        {
                            Ok(pieces) => {
                                if scene_frame == 0 {
                                    requests.push(HostRequest::Log {
                                        text: alloc::format!("HARNESS_SCENE {name} marks={pieces}"),
                                    });
                                }
                                self.harness_scene = Some((name, scene_frame + 1));
                            }
                            Err(e) => {
                                requests.push(HostRequest::Log { text: e });
                                self.harness_scene = None;
                            }
                        }
                    }
                    None => {
                        requests.push(HostRequest::Log {
                            text: alloc::format!("harness_scene: no file '{name}'"),
                        });
                        self.harness_scene = None;
                    }
                }
            } else if self.ui_menu_active && self.demo_feed.is_none() && !self.loopback_connected {
                let _ = self.call_ui(UiCall::Refresh {
                    time_ms: frame.now_ms as i32,
                });
            }
            let gamma = runtime::render::gamma_postprocess(
                self.render_config.gamma,
                self.render_config.intensity,
            );
            requests.push(HostRequest::Gamma {
                exponent: gamma.exponent,
                intensity: gamma.intensity,
                enabled: gamma.enabled,
            });
            let services = &mut self.client_host.services;
            if let Some(renderer) = services.renderer.as_mut() {
                renderer.end_frame(&mut services.host);
            }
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
        let host_requests: Vec<HostRequest> =
            core::mem::take(&mut self.client_host.services.host.requests);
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

    /// Sync the server engine file cache from the client
    /// host cache and packs, so game and bot file legs
    /// read the same bytes cgame and UI traps read.
    pub fn sync_server_files(&mut self) {
        let files = self.client_host.services.host.files.clone();
        // Pack-only server reads: rebuild the server pack
        // mounts from the pk3 cache entries, the UI
        // snapshot shape, so game reads of files that
        // exist only inside a pack resolve.
        let mut packs = CompositionHost::default();
        // Server packs mount under the same checksum feed
        // as the client mounts, or pure checksums differ
        // across the loopback seat.
        packs
            .mounts
            .clear(self.client_host.services.host.mounts.feed());
        for (name, bytes) in files.iter().filter(|(n, _)| n.ends_with(".pk3")) {
            packs.mount_pack_bytes(name, bytes);
        }
        let checksums = packs.pak_checksums();
        let engine = self.server_host.engine_mut();
        engine.files = files;
        *engine.packs = packs;
        engine.checksums = checksums;
        engine.clock_ms = self.client_host.services.host.clock_ms;
    }

    fn frame_args(&self) -> FrameArgs {
        FrameArgs {
            now_ms: self.client_host.services.host.clock_ms,
            server_time_ms: self.client_host.core.server_time_ms,
            snapshot_num: 0,
            usercmd_time_ms: 0,
        }
    }

    /// Load and init the cgame guest from cache or pack
    /// bytes (`vm/cgame.qvm`).
    pub fn init_cgame(&mut self) -> Result<usize, Fault> {
        let image = self.client_host.services.host.read_named("vm/cgame.qvm");
        let step = self.client_host.init_cgame(image.as_deref())?;
        Ok(step.effects.effects.len())
    }

    pub fn draw_cgame(&mut self) -> Result<usize, Fault> {
        let step = self
            .client_host
            .cgame_rendering(runtime::client::StereoFrame::Center)?;
        Ok(step.effects.effects.len())
    }

    /// Load the UI guest (`vm/ui.qvm`) and run one UI
    /// entry with the composition file loader.
    pub fn load_ui(&mut self) -> Result<(), Fault> {
        let image = self
            .client_host
            .services
            .host
            .read_named("vm/ui.qvm")
            .ok_or_else(|| Fault::Drop(String::from("VM_Create on UI failed")))?;
        self.client_host.load_ui(&image)
    }

    pub fn call_ui(&mut self, call: UiCall) -> Result<i32, Fault> {
        struct Loader<'a>(&'a mut CompositionHost);
        impl UiFileLoader for Loader<'_> {
            fn load(&mut self, name: &str) -> Option<Vec<u8>> {
                self.0.read_named(name)
            }
        }
        // Loader borrows host files; call_ui needs the
        // client host mutably, so the loader reads a
        // snapshot. The snapshot is cached and rebuilt
        // only when the file cache shape changes, because
        // UI_REFRESH settles every frame and cloning pack
        // bytes per frame would dwarf the frame.
        let host = &self.client_host.services.host;
        let stamp = (
            host.files.len(),
            host.pack_bytes.len(),
            host.files.values().map(Vec::len).sum::<usize>(),
        );
        if self.ui_snapshot.is_none() || self.ui_snapshot_stamp != stamp {
            let mut snapshot = CompositionHost {
                files: host.files.clone(),
                mounts: Mounts::default(),
                pack_bytes: host.pack_bytes.clone(),
                ..CompositionHost::default()
            };
            let packs: Vec<(String, Vec<u8>)> = host
                .files
                .iter()
                .filter(|(name, _)| name.ends_with(".pk3"))
                .map(|(name, bytes)| (name.clone(), bytes.clone()))
                .collect();
            for (name, bytes) in &packs {
                snapshot.mount_pack_bytes(name, bytes);
            }
            self.ui_snapshot = Some(Box::new(snapshot));
            self.ui_snapshot_stamp = stamp;
        }
        let mut snapshot = self.ui_snapshot.take().expect("snapshot built");
        let frame = self.frame_args();
        let mut loader = Loader(&mut snapshot);
        let outcome = self.client_host.call_ui(call, &mut loader, frame);
        self.ui_snapshot = Some(snapshot);
        let (value, _effects, _requests, cin_requests, _draws) = outcome?;
        self.client_host
            .services
            .host
            .settle_cin_requests_pub(cin_requests);
        Ok(value)
    }

    /// Load the game guest (`vm/qagame.qvm`) into the
    /// server host and run one game entry; trap dispatch
    /// and bot dispatch settle inside ServerHost.
    pub fn load_game(&mut self) -> Result<(), Fault> {
        self.sync_server_files();
        let image = self
            .client_host
            .services
            .host
            .read_named("vm/qagame.qvm")
            .ok_or_else(|| Fault::Drop(String::from("VM_Create on game failed")))?;
        let game = QvmGame::load(&image)
            .map_err(|_| Fault::Drop(String::from("VM_Create on game failed")))?;
        *self.server_host.game_mut() = game;
        Ok(())
    }

    pub fn call_game(&mut self, call: GameCall) -> Result<GameAnswer, Fault> {
        self.sync_server_files();
        self.server_host.call_game(call)
    }
}

impl<G: Gpu> Subsystems for EngineComposition<G> {
    fn settle(&mut self, leg: &StepLeg) -> Result<(), EngineFault> {
        match leg {
            StepLeg::StepServer { msec } => {
                self.server_msec_total += i64::from(*msec);
                let clocks = self.server_host.server_mut().clocks_mut();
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
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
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
        assert!(
            engine.client_host.services.renderer.is_some(),
            "renderer opened on GL grant"
        );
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
        assert!(engine.client_host.core.input.keys_down[65]);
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

    /// Stored (method 0) zip with one entry, CRC zero:
    /// PackedFile checks header fields, not CRC, on the
    /// stored path.
    fn stored_pack(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        // Local header.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // method stored
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // crc
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        let central = out.len() as u32;
        // Central directory record.
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // local header offset
        out.extend_from_slice(name.as_bytes());
        let central_len = out.len() as u32 - central;
        // End record.
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&central_len.to_le_bytes());
        out.extend_from_slice(&central.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn storage_completion_lands_in_cache_and_mounts_pack() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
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
        let pack = stored_pack("vm/cgame.qvm", b"guest-bytes");
        let frame = FrameInput {
            now_ms: 16,
            storage: alloc::vec![StorageCompletion {
                id,
                result: Ok(StorageValue::Bytes(pack.clone())),
            }],
            ..FrameInput::default()
        };
        engine.step(&frame);
        assert_eq!(
            engine.client_host.services.host.files["baseoa/pak0.pk3"],
            pack
        );
        assert_eq!(
            engine.client_host.services.host.mounts.summaries().count(),
            1
        );
        // Real pack read through PackedFile supply.
        assert_eq!(
            engine
                .client_host
                .services
                .host
                .read_named("vm/cgame.qvm")
                .as_deref(),
            Some(&b"guest-bytes"[..])
        );
        // The completed fetch settled; the flip-page pack
        // leg's own fetches are the pending remainder.
        assert_eq!(engine.pending_storage.len(), BASEOA_PAKS.len());
        assert!(engine.packs_requested);
        assert!(!engine.ui_menu_active);
    }

    #[test]
    fn pack_listing_finds_shader_scripts() {
        let mut host = CompositionHost::default();
        let pack = stored_pack("scripts/test.shader", b"white { }");
        assert!(host.mount_pack_bytes("baseoa/pak0.pk3", &pack).is_some());
        assert_eq!(
            host.list_named("scripts", ".shader"),
            alloc::vec![String::from("test.shader")]
        );
    }

    #[test]
    fn pure_report_names_referenced_packs_under_feed() {
        // FS_Restart(feed) remounts, reads mark references,
        // and the proof folds feed with the general list.
        // A different feed must change every pure checksum:
        // that is what keeps reports from being reused
        // across server generations.
        let mut host = CompositionHost::default();
        let pack = stored_pack("vm/cgame.qvm", b"guest-bytes");
        host.files
            .insert(String::from("baseoa/pak0.pk3"), pack.clone());
        host.restart_packs(111);
        assert!(host.read_named("vm/cgame.qvm").is_some());
        let first = host.mounts.proof();
        let general = host.mounts.referenced_pure_checksums();
        assert_eq!(general.len(), 1);
        let cgame = host.mounts.pure_checksum_of(b"vm/cgame.qvm").unwrap();
        assert_eq!(general[0], cgame);
        let checksums = host.pak_checksums();
        assert_eq!(
            checksums.loaded_pure,
            alloc::format!("{} ", cgame as i32).into_bytes()
        );
        host.restart_packs(222);
        assert!(host.read_named("vm/cgame.qvm").is_some());
        assert_ne!(host.mounts.proof(), first);
        // Unreferenced after restart until read again.
        host.restart_packs(222);
        assert!(host.mounts.referenced_pure_checksums().is_empty());
    }

    #[test]
    fn jpeg_encode_and_voip_capture_settle() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let rgb = alloc::vec![128u8; 8 * 8 * 3];
        let encoded = {
            use runtime::render::host::Host as _;
            engine.client_host.services.host.encode_jpeg(90, 8, 8, &rgb)
        };
        assert_eq!(&encoded[..2], &[0xff, 0xd8], "JPEG SOI");
        assert_eq!(&encoded[encoded.len() - 2..], &[0xff, 0xd9], "JPEG EOI");

        // Capture frames encode into VoIP packets.
        let frame = FrameInput {
            now_ms: 0,
            events: alloc::vec![
                HostEvent::AudioCaptureStarted {
                    sample_rate: 48000,
                    channels: 1,
                },
                HostEvent::AudioCaptureFrames {
                    samples: alloc::vec![4000i16; 2880],
                    sample_rate: 48000,
                    channels: 1,
                    time_ms: 0,
                },
            ],
            ..FrameInput::default()
        };
        engine.step(&frame);
        assert_eq!(engine.voip_packets.len(), 1);
        assert_eq!(engine.voip_packets[0].frames, 3);
        assert!(!engine.voip_packets[0].data.is_empty());
    }

    #[test]
    fn guest_service_traps_settle_scene_and_cvars() {
        use runtime::client_host::RetainedServices as _;
        use runtime::server_host::{GuestAccess, Trap};
        #[derive(Default)]
        struct Guest(Vec<u8>);
        impl GuestAccess for Guest {
            fn size(&self) -> u32 {
                self.0.len() as u32
            }
            fn byte(&self, address: u32) -> u8 {
                self.0[(address as usize) & (self.0.len() - 1)]
            }
            fn set_byte(&mut self, address: u32, value: u8) {
                let at = (address as usize) & (self.0.len() - 1);
                self.0[at] = value;
            }
            fn data_mut(&mut self) -> &mut [u8] {
                &mut self.0
            }
            fn data(&self) -> &[u8] {
                &self.0
            }
        }
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        // Open the renderer through a GL grant.
        let frame = FrameInput {
            now_ms: 0,
            events: alloc::vec![gl_event()],
            ..FrameInput::default()
        };
        engine.step(&frame);
        let mut guest = Guest(alloc::vec![0u8; 65536]);
        // Cvar register: copy at 1024, name at 2048,
        // default at 3072.
        guest.0[2048..2055].copy_from_slice(b"cg_test");
        guest.0[3072..3074].copy_from_slice(b"42");
        let trap = Trap::new(3, &[1024, 2048, 3072, 0]);
        engine
            .client_host
            .services
            .cgame_trap(&trap, &mut guest)
            .expect("cvar register");
        assert_eq!(guest.word(1024 + 12), 42, "guest cvar integer");
        // Scene traps: clear, add light, render with
        // RDF_NOWORLDMODEL refdef at 4096.
        guest.set_word(4096 + 76, 1); // rdflags
        guest.set_float(4096 + 16, 90.0);
        guest.set_float(4096 + 20, 75.0);
        guest.set_word(4096 + 8, 640);
        guest.set_word(4096 + 12, 480);
        for trap in [
            Trap::new(40, &[]),
            Trap::new(
                43,
                &[
                    8192,
                    100.0f32.to_bits() as i32,
                    1.0f32.to_bits() as i32,
                    0,
                    0,
                ],
            ),
            Trap::new(44, &[4096]),
        ] {
            engine
                .client_host
                .services
                .cgame_trap(&trap, &mut guest)
                .expect("scene trap");
        }
        assert_eq!(engine.client_host.services.scene_traps, 3);
        // Collision traps settle on the composed world:
        // no map loaded answers empty contents, zero
        // inline models, visible in PVS, and a clear
        // box trace written into the guest trace_t.
        let services = &mut engine.client_host.services;
        assert_eq!(
            services
                .cgame_trap(&Trap::new(23, &[8192, 0]), &mut guest)
                .expect("point contents"),
            0
        );
        assert_eq!(
            services
                .cgame_trap(&Trap::new(19, &[]), &mut guest)
                .expect("inline models"),
            0
        );
        assert_eq!(
            services
                .cgame_trap(&Trap::new(88, &[8192, 8204]), &mut guest)
                .expect("in pvs"),
            1
        );
        // Temp box handle, then box trace into 16384.
        guest.set_float(8192, -16.0);
        guest.set_float(8196, -16.0);
        guest.set_float(8200, -16.0);
        guest.set_float(8204, 16.0);
        guest.set_float(8208, 16.0);
        guest.set_float(8212, 16.0);
        assert_eq!(
            services
                .cgame_trap(&Trap::new(22, &[8192, 8204]), &mut guest)
                .expect("temp box"),
            255
        );
        services
            .cgame_trap(
                &Trap::new(25, &[16384, 8192, 8204, 8192, 8204, 0, -1]),
                &mut guest,
            )
            .expect("box trace");
        assert_eq!(guest.float(16384 + 8), 1.0, "clear trace fraction");
        assert!(services.collision_traps >= 5);
        // Load model has no C case and drops loudly.
        assert!(
            services
                .cgame_trap(&Trap::new(21, &[8192]), &mut guest)
                .is_err()
        );
    }

    #[test]
    fn pc_traps_and_background_stream_settle() {
        use runtime::client_host::RetainedServices as _;
        use runtime::server_host::{GuestAccess, Trap};
        #[derive(Default)]
        struct Guest(Vec<u8>);
        impl GuestAccess for Guest {
            fn size(&self) -> u32 {
                self.0.len() as u32
            }
            fn byte(&self, address: u32) -> u8 {
                self.0[(address as usize) & (self.0.len() - 1)]
            }
            fn set_byte(&mut self, address: u32, value: u8) {
                let at = (address as usize) & (self.0.len() - 1);
                self.0[at] = value;
            }
            fn data_mut(&mut self) -> &mut [u8] {
                &mut self.0
            }
            fn data(&self) -> &[u8] {
                &self.0
            }
        }
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let services = &mut engine.client_host.services;
        services
            .host
            .files
            .insert(String::from("scripts/test.txt"), b"hello 42".to_vec());
        let mut guest = Guest(alloc::vec![0u8; 65536]);
        guest.0[2048..2064].copy_from_slice(b"scripts/test.txt");
        let handle = services
            .cgame_trap(&Trap::new(65, &[2048]), &mut guest)
            .expect("pc load");
        assert!(handle > 0, "pc handle {handle}");
        assert_eq!(
            services
                .cgame_trap(&Trap::new(67, &[handle, 4096]), &mut guest)
                .expect("pc read"),
            1
        );
        assert_eq!(&guest.0[4096 + 16..4096 + 21], b"hello");
        assert_eq!(
            services
                .cgame_trap(&Trap::new(66, &[handle]), &mut guest)
                .expect("pc free"),
            1
        );

        // Background track: a small WAV intro streams
        // into raw stream 0 on feed, then rolls to loop.
        let mut wav = Vec::new();
        let pcm: Vec<u8> = (0..4800i16).flat_map(|i| (i * 4).to_le_bytes()).collect();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&96000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(&pcm);
        services
            .host
            .files
            .insert(String::from("music/intro.wav"), wav);
        services.start_background("music/intro.wav", "");
        assert!(services.background.is_some());
        services.mixer.enable_session();
        services.feed_background(&runtime::audio::MixSettings::default());
        assert!(
            services.mixer.raw_stream_end(0) > 0,
            "background fed raw stream 0"
        );
        services.stop_background();
        assert!(services.background.is_none());
    }

    #[test]
    fn bot_pc_traps_serve_from_script_set() {
        use runtime::bots::dispatch::CBackend as _;
        let mut backend = crate::guests::NoCBackend::default();
        backend
            .files
            .insert(String::from("botfiles/test.txt"), b"botword".to_vec());
        let mut guest = alloc::vec![0u8; 65536];
        guest[2048..2065].copy_from_slice(b"botfiles/test.txt");
        let mut args = [0i32; 16];
        args[0] = 578;
        args[1] = 2048;
        let answer = backend.trap(&args, &mut guest);
        assert!(answer.value > 0, "bot pc handle {}", answer.value);
        let handle = answer.value;
        args[0] = 580;
        args[1] = handle;
        args[2] = 4096;
        let answer = backend.trap(&args, &mut guest);
        assert_eq!(answer.value, 1);
        assert_eq!(&guest[4096 + 16..4096 + 23], b"botword");
        assert_eq!(backend.pc_traps, 2);
    }

    #[test]
    fn c_botlib_selection_faults_instead_of_substituting() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        engine.botlib = BotlibSelection::C;
        let (_legs, requests) = engine.step(&FrameInput::default());
        assert!(
            requests.iter().any(|r| matches!(r, HostRequest::Fatal(_))),
            "C escape hatch faults in raw module: {requests:?}"
        );
    }

    #[test]
    fn raw_commands_set_exec_and_demo_missing() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        engine.client_host.services.host.files.insert(
            String::from("autoexec.cfg"),
            b"echo from-config\nset fixedtime 50\n".to_vec(),
        );
        engine
            .queue_command("set timedemo 1; exec autoexec; demo nope; connect 127.0.0.1; map nope");
        let (_l, requests) = engine.step(&FrameInput::default());
        let logs: Vec<String> = requests
            .iter()
            .filter_map(|r| match r {
                HostRequest::Log { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(engine.client_host.core.settings.timedemo);
        assert!(
            logs.iter().any(|l| l.contains("set timedemo 1")),
            "{logs:?}"
        );
        // demo/map/connect wait for menu/packs, still pending.
        assert_eq!(engine.pending_commands.len(), 5);
        engine.ui_menu_active = true;
        engine.pending_storage.clear();
        let (_l, requests) = engine.step(&FrameInput::default());
        let logs: Vec<String> = requests
            .iter()
            .filter_map(|r| match r {
                HostRequest::Log { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(logs.iter().any(|l| l.contains("from-config")), "{logs:?}");
        assert!(
            logs.iter().any(|l| l.contains("demo nope not found")),
            "{logs:?}"
        );
        assert!(
            logs.iter()
                .any(|l| l.contains("connect localhost loopback datagram exchange settled")),
            "{logs:?}"
        );
        assert!(
            logs.iter().any(|l| l.contains("map nope bsp not found")),
            "{logs:?}"
        );
        assert_eq!(engine.fixedtime_ms, 50);
        // No local server spawned, so the loopback leg
        // drops the challenge loudly instead of answering
        // from an uninitialized lobby.
        assert!(!engine.loopback_connected);
        assert!(
            logs.iter().any(|l| l.contains("no local server running")),
            "{logs:?}"
        );
    }

    #[test]
    fn raw_wait_defers_commands_and_scene_bad_record_is_loud() {
        let mut engine = EngineComposition::new(StubGpu::default);
        engine.ui_menu_active = true;
        engine.queue_command("wait 4");
        engine.queue_command("echo after-wait");
        let (_l, requests) = engine.step(&FrameInput::default());
        assert!(!requests.iter().any(|r| matches!(r,
            HostRequest::Log { text } if text.contains("after-wait"))));
        for _ in 0..3 {
            let (_l, requests) = engine.step(&FrameInput::default());
            if requests.iter().any(|r| {
                matches!(r,
                HostRequest::Log { text } if text.contains("after-wait"))
            }) {
                // Scene leg without renderer errors loudly.
                engine.client_host.services.host.files.insert(
                    String::from("scenes/bad.bin"),
                    alloc::vec![99, 0, 0, 0, 0, 0, 0, 0],
                );
                engine.queue_command("set harness_scene scenes/bad.bin");
                let (_l, requests) = engine.step(&FrameInput::default());
                assert!(
                    requests.iter().any(|r| matches!(r,
                    HostRequest::Log { text } if text.contains("harness_scene"))),
                    "{requests:?}"
                );
                return;
            }
        }
        panic!("wait never released the queued command");
    }

    #[test]
    fn wait_counts_command_buffer_passes_like_the_product() {
        // Cmd_Wait_f counts Cbuf_Execute passes and Com_Frame
        // runs two passes per frame. wait 6 therefore holds
        // the next command for three frames and releases it
        // on the fourth; the scenes script screenshot lands
        // on scene frame 3. wait 1 releases in the second
        // pass of the same frame. The old raw shape settled
        // commands once per step and captured one frame late.
        let echo_step = |wait: &str| {
            let mut engine = EngineComposition::new(StubGpu::default);
            engine.ui_menu_active = true;
            engine.queue_command(wait);
            engine.queue_command("echo after-wait");
            for step in 1..=6 {
                let (_l, requests) = engine.step(&FrameInput::default());
                if requests
                    .iter()
                    .any(|r| matches!(r, HostRequest::Log { text } if text.contains("after-wait")))
                {
                    return step;
                }
            }
            panic!("wait never released");
        };
        assert_eq!(echo_step("wait 1"), 1);
        assert_eq!(echo_step("wait 2"), 2);
        assert_eq!(echo_step("wait 6"), 4);
    }

    #[test]
    fn host_rand_is_the_musl_stream() {
        // Product rand() is Emscripten musl rand. Values
        // verified against emcc-compiled srand(1337)/rand().
        let mut host = CompositionHost::default();
        host.seed_rng(1337);
        assert_eq!(host.rand_max(), 0x7fff_ffff);
        assert_eq!(host.rand_next(), 1_977_165_363);
        assert_eq!(host.rand_next(), 94_060_754);
        assert_eq!(host.rand_next(), 534_509_767);
    }

    #[test]
    fn host_powf_roundtrips_the_mip_halver_curve() {
        // Regression: the composition host approximated pow by
        // treating a fractional exponent as a square root, so
        // powf(c, 2.2) then powf(.., 1.0 / 2.2) darkened c at
        // every mip level and raw scenes rendered systematically
        // darker than the product. The host math contract is
        // libm accuracy; this pins it at the composition seat.
        let host = CompositionHost::default();
        for byte in 0..=255u32 {
            let c = byte as f32 / 255.0;
            let back = host.powf(host.powf(c, 2.2), 1.0 / 2.2) * 255.0;
            assert!(
                (back - byte as f32).abs() < 1.0,
                "byte {byte} roundtrips to {back}"
            );
        }
    }
}
